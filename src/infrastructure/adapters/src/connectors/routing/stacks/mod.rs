use base64::Engine as _;
use citadel_platforms::PlatformInventoryPort;
use citadel_stacks::{
    ComposeProjectRuntimeService, StackAction, StackApplySource, StackDeletionClaim, StackDrift,
    StackDriftPolicy, StackError, StackImportClaim, StackImportKind, StackOperationClaim,
    StackOrchestrationMode, StackProgressItem, StackReconciliationAction,
    StackReconciliationActionType, StackReleaseStatus, StackRuntime, StackRuntimeContainer,
    StackRuntimeResult, StackRuntimeSnapshot,
};
use futures_util::{FutureExt, StreamExt, future::BoxFuture, stream};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::connectors::agent::client::AgentClient;
use crate::connectors::agent::client::AgentContainerAction;
use crate::connectors::agent::client::AgentStackRegistry;
use crate::persistence::postgres::stacks::release_resources;
use citadel_docker::client::DockerClient;
mod drift_observation;
mod image_inventory;
mod import;
pub(crate) mod update_scanner;
mod worker_storage;
pub use update_scanner::StackUpdateRuntime;

use citadel_docker::stacks::run_docker;

#[derive(Clone)]
pub struct StackRuntimeRouter {
    pool: PgPool,
    docker: DockerClient,
    runtime: super::platforms::runtime::PlatformRuntimeRouter,
    local_calls: std::sync::Arc<tokio::sync::Semaphore>,
    image_cache: std::sync::Arc<crate::connectors::registries::digest_cache::ImageDigestCache>,
}

impl StackRuntimeRouter {
    #[must_use]
    pub fn new(pool: PgPool, docker: DockerClient, agent: Option<AgentClient>) -> Self {
        Self {
            runtime: super::platforms::runtime::PlatformRuntimeRouter::new(
                pool.clone(),
                docker.clone(),
                agent,
                Default::default(),
            ),
            pool,
            docker,
            local_calls: std::sync::Arc::new(tokio::sync::Semaphore::new(
                citadel_platforms::containers::CONTAINER_IO_CONCURRENCY,
            )),
            image_cache: Default::default(),
        }
    }

    pub fn with_runtime_router(
        mut self,
        runtime: super::platforms::runtime::PlatformRuntimeRouter,
    ) -> Self {
        self.runtime = runtime;
        self
    }

    pub fn with_image_cache(
        mut self,
        cache: std::sync::Arc<crate::connectors::registries::digest_cache::ImageDigestCache>,
    ) -> Self {
        self.image_cache = cache;
        self
    }

    #[must_use]
    pub fn with_edge(mut self, edge: crate::connectors::edge::EdgeRegistry) -> Self {
        self.runtime = self.runtime.with_edge(edge);
        self
    }

    async fn platform(&self, platform_id: Uuid) -> Result<PlatformTarget, StackError> {
        let target =
            crate::persistence::postgres::platforms::connection::load(&self.pool, platform_id)
                .await
                .map_err(storage)?
                .ok_or(StackError::NotFound)?;
        if target.status != citadel_primitives::PlatformStatus::Online {
            return Err(StackError::Conflict(
                "The Stack Platform is offline.".to_owned(),
            ));
        }
        Ok(target)
    }

    async fn agent_for(
        &self,
        target: &PlatformTarget,
        cancellation: &CancellationToken,
    ) -> Result<crate::connectors::agent::execution::AgentExecutionClient, StackError> {
        self.runtime
            .execution_agent_for(target, cancellation)
            .await
            .map_err(|error| {
                if error.kind == citadel_platforms::RuntimeErrorKind::Cancelled {
                    StackError::Cancelled
                } else {
                    StackError::Runtime(error.message)
                }
            })
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_local(
        &self,
        admission: citadel_platforms::security::WorkloadAdmission,
        claim: &StackOperationClaim,
        source: &StackApplySource,
        environment: &[String],
        registry: Option<&AgentStackRegistry>,
        cancellation: &CancellationToken,
        progress: Option<&citadel_stacks::StackProgress>,
    ) -> Result<StackRuntimeResult, StackError> {
        let common = claim.spec.common();
        citadel_docker::stacks::LocalStackApply {
            admission,
            docker: "docker".into(),
            client: self.docker.clone(),
            project_name: claim.project_name.clone(),
            orchestration: orchestration(&claim.platform_type),
            destroy_before_deploy: common.destroy_before_deploy,
            pre_deploy: common.pre_deploy.clone(),
            post_deploy: common.post_deploy.clone(),
            service_names: claim.service_names.clone(),
            pull_images: true,
        }
        .apply(
            source,
            environment,
            registry.map(|registry| (registry.host.as_str(), registry.auth.as_str())),
            cancellation,
            progress,
        )
        .await
    }

    async fn containers_with_label(
        &self,
        platform_id: Uuid,
        label: &str,
        cancellation: &CancellationToken,
    ) -> Result<Vec<citadel_platforms::RuntimeContainerSummary>, StackError> {
        let target = self.platform(platform_id).await?;
        Ok(
            if target.connector == citadel_platforms::ConnectorKind::Local {
                let filters = serde_json::json!({ "label": [label] }).to_string();
                self.docker
                    .list_containers_filtered(true, Some(&filters))
                    .await
                    .map_err(runtime_io)?
                    .into_iter()
                    .map(citadel_docker::client::runtime::map_container)
                    .collect()
            } else {
                self.agent_for(&target, cancellation)
                    .await?
                    .list_containers_by_label(label, cancellation)
                    .await
                    .map_err(agent_error)?
            },
        )
    }

    async fn snapshot(
        &self,
        platform_id: Uuid,
        project: &str,
        orchestration: StackOrchestrationMode,
        cancellation: &CancellationToken,
    ) -> Result<StackRuntimeSnapshot, StackError> {
        match orchestration {
            StackOrchestrationMode::DockerCompose => {
                // Read live state: inventory may lag immediately after an apply.
                let label = format!("com.docker.compose.project={project}");
                let containers = self
                    .containers_with_label(platform_id, &label, cancellation)
                    .await?;
                Ok(compose_snapshot(containers, project))
            }
            StackOrchestrationMode::DockerSwarm => {
                crate::persistence::postgres::stacks::runtime_inventory::swarm_snapshot(
                    &self.pool,
                    platform_id,
                    project,
                )
                .await
            }
        }
    }

    async fn check_existing(
        &self,
        platform: Uuid,
        stack: Uuid,
        actor: Uuid,
        ids: &[String],
        operation: Uuid,
        action: &str,
        cancel: &CancellationToken,
    ) -> Result<citadel_stacks::PreparedStackState, StackError> {
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let (revision, admission) =
            crate::persistence::postgres::platforms::security::execution_admission(
                &self.pool,
                platform,
                citadel_primitives::ResourceType::Stack,
                stack,
                actor,
            )
            .await
            .map_err(storage)?;
        let runtime = self
            .runtime
            .resolve(platform, None, true, cancel)
            .await
            .map_err(agent_error)?;
        let started = chrono::Utc::now();
        let mut prepared = citadel_stacks::PreparedStackState {
            policy_revision: Some(revision),
            ..Default::default()
        };
        let mut findings = Vec::new();
        for chunk in ids.chunks(citadel_platforms::containers::MAX_CONTAINER_BATCH) {
            let targets = chunk
                .iter()
                .map(|id| (id.clone(), admission.clone()))
                .collect::<Vec<_>>();
            for decision in runtime
                .check_container_batch(&targets, cancel)
                .await
                .map_err(agent_error)?
            {
                if let Some(reason) = decision.denial {
                    if !decision.authorization_denied
                        && admission.policy.mode
                            != citadel_platforms::security::PolicyMode::Disabled
                        && !decision.findings.is_empty()
                    {
                        // Only the checked container contributes evidence. Sibling findings stay current.
                        crate::persistence::postgres::platforms::containers::admission::record_stack(
                            &self.pool, operation, stack, actor, platform, action,
                            vec![(decision.id, decision.findings)], revision, started,
                        ).await.map_err(agent_error)?;
                    }
                    return Err(StackError::RuntimeRejected(reason));
                }
                if let Some(end) = decision.grant_deadline_ms {
                    prepared.grant_deadlines_ms.insert(decision.id.clone(), end);
                }
                findings.push((decision.id, decision.findings));
            }
        }
        if admission.policy.mode == citadel_platforms::security::PolicyMode::Disabled {
            return Ok(prepared);
        }
        prepared.findings =
            crate::persistence::postgres::platforms::containers::admission::record_stack(
                &self.pool, operation, stack, actor, platform, action, findings, revision, started,
            )
            .await
            .map_err(agent_error)?;
        Ok(prepared)
    }

    async fn compose_container_ids(
        &self,
        platform_id: Uuid,
        project: &str,
    ) -> Result<Vec<String>, StackError> {
        crate::persistence::postgres::stacks::runtime_inventory::compose_container_ids(
            &self.pool,
            platform_id,
            project,
        )
        .await
    }

    async fn swarm_service_ids(
        &self,
        platform_id: Uuid,
        project: &str,
    ) -> Result<Vec<String>, StackError> {
        crate::persistence::postgres::stacks::runtime_inventory::swarm_service_ids(
            &self.pool,
            platform_id,
            project,
        )
        .await
    }

    async fn delete_compose_networks<F, Fut>(
        &self,
        networks: Vec<citadel_platforms::RuntimeNetworkSummary>,
        project: &str,
        delete: F,
    ) -> Result<(), StackError>
    where
        F: Fn(String) -> Fut,
        Fut: std::future::Future<Output = Result<(), citadel_platforms::RuntimeCapabilityError>>,
    {
        for network in networks.into_iter().filter(|network| {
            network
                .labels
                .get("com.docker.compose.project")
                .is_some_and(|value| value == project)
        }) {
            delete(network.id).await.map_err(agent_error)?;
        }
        Ok(())
    }
}

impl StackRuntime for StackRuntimeRouter {
    fn apply<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        source: &'a StackApplySource,
        environment: &'a [String],
        cancellation: &'a CancellationToken,
        progress: Option<&'a citadel_stacks::StackProgress>,
    ) -> BoxFuture<'a, Result<StackRuntimeResult, StackError>> {
        Box::pin(async move {
            crate::connectors::routing::resource_copies::verify_destination(
                &self.pool,
                &self.runtime,
                claim.stack_id,
                claim.platform_id,
                None,
                cancellation,
            )
            .await
            .map_err(StackError::Runtime)?;
            validate_stack_execution(claim)?;
            crate::persistence::postgres::platforms::security::wait_for_prior_policy_write(
                &self.pool,
                claim.platform_id,
            )
            .await
            .map_err(storage)?;
            let checked_at = chrono::Utc::now();
            let (revision, mut admission) =
                crate::persistence::postgres::platforms::security::execution_admission(
                    &self.pool,
                    claim.platform_id,
                    citadel_primitives::ResourceType::Stack,
                    claim.stack_id,
                    claim.actor_id,
                )
                .await
                .map_err(storage)?;
            if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm {
                admission.worker_volumes = self.worker_volumes(claim, source, cancellation).await?;
            }
            if claim.actor_id == citadel_identity::SYSTEM_ACTOR_ID {
                admission.stack_storage = Some(
                    crate::persistence::postgres::stacks::runtime_inventory::storage_continuity(
                        &self.pool, claim,
                    )
                    .await?,
                );
            }
            let target = self.platform(claim.platform_id).await?;
            let registry = self.stack_registry(claim.spec.common().registry_id).await?;
            let mut result = if target.connector == citadel_platforms::ConnectorKind::Local {
                self.apply_local(
                    admission,
                    claim,
                    source,
                    environment,
                    registry.as_ref(),
                    cancellation,
                    progress,
                )
                .await
            } else if matches!(
                target.connector,
                citadel_platforms::ConnectorKind::Agent
                    | citadel_platforms::ConnectorKind::EdgeAgent
            ) {
                self.agent_for(&target, cancellation)
                    .await?
                    .apply_stack(
                        &admission,
                        claim,
                        source,
                        environment,
                        registry.as_ref(),
                        cancellation,
                        progress,
                    )
                    .await
                    .map_err(agent_error)
            } else {
                Err(StackError::Runtime("Edge Agent Stack mutations are not available until the inbound command transport migrates.".to_owned()))
            }?;
            let mut requests = Vec::new();
            result.messages.retain_mut(|item| {
                if let Some(mut request) = item.host_request.take() {
                    if requests.len() < 64 {
                        request.checked_commit = source.resolved_commit_sha.clone();
                        requests.push(request);
                    }
                    return false;
                }
                true
            });
            let mut checked = false;
            let mut findings = Vec::new();
            let mut services = std::collections::BTreeMap::new();
            let redactions = environment
                .iter()
                .filter_map(|entry| entry.split_once('=').map(|(_, value)| value.to_owned()))
                .collect::<Vec<_>>();
            for item in &mut result.messages {
                if item.event_type != citadel_stacks::StackApplyEventType::PolicyFinding {
                    continue;
                }
                checked = true;
                item.redact_message(&redactions);
                let Some(message) = &item.message else {
                    continue;
                };
                if findings.len() >= 64 {
                    continue;
                }
                let key = if let (Some(service), Some(rule)) = (&item.service, &item.policy_rule) {
                    let key = format!("{service}:{}", rule.id());
                    services.insert(
                        key.clone(),
                        crate::persistence::postgres::platforms::security::StackFindingScope {
                            service: service.clone(),
                            message: message.clone(),
                        },
                    );
                    key
                } else {
                    message.clone()
                };
                if !findings.contains(&key) {
                    findings.push(key);
                }
            }
            if checked {
                // The runtime has already acted. A reporting failure must not
                // turn a completed apply into an ambiguous retry.
                if let Err(e) =
                    crate::persistence::postgres::platforms::security::record_workload_check(
                        &self.pool,
                        claim.platform_id,
                        citadel_primitives::ResourceType::Stack,
                        claim.stack_id,
                        revision,
                        checked_at,
                        (
                            &findings,
                            &requests,
                            (!claim.service_names.is_empty())
                                .then_some(claim.service_names.as_slice()),
                            Some(&services),
                        ),
                    )
                    .await
                {
                    tracing::warn!(platform_id=%claim.platform_id,stack_id=%claim.stack_id,error=%e,"Could not record Stack workload assessment");
                }
            }
            if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm
                && result.status == StackReleaseStatus::Healthy
            {
                let runtime: Box<dyn PlatformInventoryPort> =
                    if target.connector == citadel_platforms::ConnectorKind::Local {
                        Box::new(self.docker.clone())
                    } else {
                        match self.agent_for(&target, cancellation).await? {
                            crate::connectors::agent::execution::AgentExecutionClient::Direct(
                                agent,
                            ) => Box::new((*agent).clone()),
                            crate::connectors::agent::execution::AgentExecutionClient::Edge(
                                session,
                            ) => Box::new(crate::connectors::edge::EdgeRuntime { session }),
                        }
                    };
                tokio::time::timeout(
                    std::time::Duration::from_secs(30),
                    release_resources::capture(&self.pool, claim, runtime.as_ref(), cancellation),
                )
                .await
                .map_err(|_| {
                    StackError::Runtime(
                        "Timed out recording immutable Swarm release resources.".into(),
                    )
                })??;
            }
            Ok(result)
        })
    }

    fn observe<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<StackRuntimeResult>, StackError>> {
        async move {
            let snapshot = self
                .snapshot(
                    claim.platform_id,
                    &claim.project_name,
                    orchestration(&claim.platform_type),
                    cancellation,
                )
                .await?;
            let status = if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm {
                if snapshot.services.is_empty() {
                    return Ok(None);
                }
                if snapshot.services.iter().any(|service| {
                    matches!(
                        service.update_state.to_ascii_lowercase().as_str(),
                        "paused" | "rollback_paused" | "rollbackcompleted" | "rollback_completed"
                    )
                }) {
                    StackReleaseStatus::Failed
                } else if snapshot
                    .services
                    .iter()
                    .all(|service| service.desired_tasks == service.running_tasks)
                {
                    StackReleaseStatus::Healthy
                } else {
                    StackReleaseStatus::Degraded
                }
            } else {
                if snapshot.containers.is_empty() {
                    return Ok(None);
                }
                if snapshot
                    .containers
                    .iter()
                    .all(|container| container.state.eq_ignore_ascii_case("Running"))
                {
                    StackReleaseStatus::Healthy
                } else {
                    StackReleaseStatus::Degraded
                }
            };
            let messages = if status == StackReleaseStatus::Failed {
                snapshot
                    .services
                    .iter()
                    .filter_map(|service| service.update_message.as_ref())
                    .map(|message| StackProgressItem::system(message.clone()))
                    .collect()
            } else {
                Vec::new()
            };
            Ok(Some(StackRuntimeResult { status, messages }))
        }
        .boxed()
    }

    fn delete<'a>(
        &'a self,
        claim: &'a StackDeletionClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        async move {
            let target = self.platform(claim.platform_id).await?;
            if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm
                && (target.connector == citadel_platforms::ConnectorKind::Local)
            {
                let args = vec![
                    "stack".to_owned(),
                    "rm".to_owned(),
                    claim.project_name.clone(),
                ];
                let result = run_docker(
                    self.docker.endpoint(),
                    &args,
                    &std::env::temp_dir(),
                    &[],
                    cancellation,
                    None,
                )
                .await?;
                return if result.status == StackReleaseStatus::Healthy {
                    Ok(())
                } else {
                    Err(StackError::RuntimeRejected(last_message(&result)))
                };
            }

            if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm {
                let service_ids = self
                    .swarm_service_ids(claim.platform_id, &claim.project_name)
                    .await?;
                let agent = self.agent_for(&target, cancellation).await?;
                for service_id in service_ids {
                    agent.delete_managed_swarm_service(
                        citadel_contracts::citadel::swarm::v1::DeleteManagedSwarmServiceRequest {
                            operation_id: Uuid::now_v7().to_string(),
                            service_id,
                        },
                        cancellation,
                    ).await.map_err(agent_error)?;
                }
                return Ok(());
            }

            let container_ids = self
                .compose_container_ids(claim.platform_id, &claim.project_name)
                .await?;
            if target.connector == citadel_platforms::ConnectorKind::Local {
                for id in container_ids {
                    self.docker
                        .delete_container(&id, false, true)
                        .await
                        .map_err(runtime_io)?;
                }
                let networks = citadel_platforms::NetworkInventoryPort::list_networks(
                    &self.docker,
                    cancellation,
                )
                .await
                .map_err(agent_error)?;
                self.delete_compose_networks(networks, &claim.project_name, |id| async move {
                    citadel_platforms::NetworkMutationPort::delete_network(
                        &self.docker,
                        &id,
                        cancellation,
                    )
                    .await
                })
                .await
            } else {
                let agent = self.agent_for(&target, cancellation).await?;
                for id in container_ids {
                    agent
                        .delete_container(&id, cancellation)
                        .await
                        .map_err(agent_error)?;
                }
                let networks = agent
                    .list_networks(cancellation)
                    .await
                    .map_err(agent_error)?;
                let agent = &agent;
                self.delete_compose_networks(networks, &claim.project_name, |id| async move {
                    agent.delete_network(&id, cancellation).await
                })
                .await
            }
        }
        .boxed()
    }

    fn prepare_state<'a>(
        &'a self,
        claim: &'a citadel_stacks::StackStateClaim,
        action: StackAction,
        operation: Uuid,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::PreparedStackState, StackError>> {
        Box::pin(async move {
            if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm {
                return Err(StackError::Validation(
                    "Container state actions are unavailable for Swarm Stacks.".into(),
                ));
            }
            let ids = crate::persistence::postgres::stacks::runtime_inventory::compose_state_container_ids(
                &self.pool, claim.platform_id, claim.stack_id, &claim.project_name,
            )
            .await?;
            if ids.is_empty() {
                return Err(StackError::NotFound);
            }
            let mut prepared = if matches!(
                action,
                StackAction::Start | StackAction::Restart | StackAction::Resume
            ) {
                self.check_existing(
                    claim.platform_id,
                    claim.stack_id,
                    claim.actor_id,
                    &ids,
                    operation,
                    &format!("{action:?}"),
                    cancel,
                )
                .await?
            } else {
                Default::default()
            };
            prepared.ids = ids;
            Ok(prepared)
        })
    }

    fn change_state<'a>(
        &'a self,
        platform_id: Uuid,
        prepared: &'a citadel_stacks::PreparedStackState,
        action: StackAction,
        deadline: tokio::time::Instant,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<String>, StackError>> {
        async move {
            let target = self.platform(platform_id).await?;
            let ids = &prepared.ids;
            if let Some(revision) = prepared.policy_revision {
                let current = crate::persistence::postgres::platforms::security::policy_revision(
                    &self.pool,
                    platform_id,
                )
                .await
                .map_err(storage)?;
                if current != revision {
                    return Err(StackError::RuntimeRejected(
                        "Platform protections changed. Retry the Stack action.".into(),
                    ));
                }
            }
            if target.connector == citadel_platforms::ConnectorKind::Local {
                use citadel_platforms::containers::{CONTAINER_IO_CONCURRENCY, ContainerAction};
                let action = match action {
                    StackAction::Start => ContainerAction::Start,
                    StackAction::Stop => ContainerAction::Stop,
                    StackAction::Pause => ContainerAction::Pause,
                    StackAction::Resume => ContainerAction::Unpause,
                    StackAction::Restart => ContainerAction::Restart,
                };
                let mut results = stream::iter(ids.clone())
                    .map(|id| async move {
                        let grant_deadline = prepared.grant_deadlines_ms.get(&id).copied()
                            .map(citadel_docker::client::ContainerGrantDeadline::from_unix_ms);
                        let _permit = self.local_calls.acquire().await.map_err(|_| {
                            citadel_platforms::RuntimeCapabilityError::new(
                                citadel_platforms::RuntimeErrorKind::Cancelled,
                                "The Stack operation was cancelled.",
                                false,
                            )
                        })?;
                        self.docker.change_container_state_with_stop_options(&id, action, grant_deadline, (None, None), Some(deadline))
                            .await.map_err(citadel_docker::client::runtime::normalize_docker_error)
                    })
                    .buffer_unordered(CONTAINER_IO_CONCURRENCY);
                let mut completed = 0;
                let mut rejected = None;
                let mut unconfirmed = None;
                loop {
                    use citadel_platforms::RuntimeErrorKind;
                    tokio::select! {
                        biased;
                        () = cancellation.cancelled() => return Err(StackError::Cancelled),
                        next = results.next() => match next {
                            Some(Err(error)) if matches!(error.kind, RuntimeErrorKind::Conflict | RuntimeErrorKind::InvalidRequest | RuntimeErrorKind::NotFound | RuntimeErrorKind::PermissionDenied) => {
                                rejected.get_or_insert(error.message);
                            }
                            Some(Err(error)) => { unconfirmed.get_or_insert(error.message); }
                            Some(Ok(())) => completed += 1,
                            None => break,
                        },
                    }
                }
                if let Some(message) = unconfirmed {
                    return Err(StackError::Runtime(format!(
                        "{completed} of {} container commands completed. {message}",
                        ids.len()
                    )));
                }
                if let Some(message) = rejected {
                    if completed == 0 {
                        return Err(StackError::RuntimeRejected(message));
                    }
                    return Err(StackError::PartialState(format!(
                        "{completed} of {} container commands completed. {message}",
                        ids.len()
                    )));
                }
            } else {
                let action = match action {
                    StackAction::Start => AgentContainerAction::Start,
                    StackAction::Stop => AgentContainerAction::Stop,
                    StackAction::Pause => AgentContainerAction::Pause,
                    StackAction::Resume => AgentContainerAction::Unpause,
                    StackAction::Restart => AgentContainerAction::Restart,
                };
                let agent = self.agent_for(&target, cancellation).await?;
                agent
                    .change_containers_state_before(
                        ids,
                        action,
                        ids.iter()
                            .filter_map(|id| {
                                prepared
                                    .grant_deadlines_ms
                                    .get(id)
                                    .map(|&end| (id.clone(), end))
                            })
                            .collect(),
                        cancellation,
                    )
                    .await
                    .map_err(|error| match error.kind {
                        citadel_platforms::RuntimeErrorKind::Conflict => StackError::RuntimeRejected(error.message),
                        citadel_platforms::RuntimeErrorKind::InvalidRequest => StackError::PartialState(error.message),
                        _ => agent_error(error),
                    })?;
            }
            Ok(ids.to_vec())
        }
        .boxed()
    }

    fn compose_snapshots<'a>(
        &'a self,
        platform: Uuid,
        projects: &'a std::collections::BTreeSet<String>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<Option<std::collections::BTreeMap<String, StackRuntimeSnapshot>>, StackError>,
    > {
        self.group_snapshot(platform, projects, cancel).boxed()
    }

    fn applied_containers<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::AppliedStackContainers, StackError>> {
        async move {
            let swarm = claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm;
            let namespace = if swarm {
                "com.docker.stack.namespace"
            } else {
                "com.docker.compose.project"
            };
            let label = format!("{namespace}={}", claim.project_name);
            let containers = self
                .containers_with_label(claim.platform_id, &label, cancellation)
                .await?;
            let stack = claim.stack_id.to_string();
            let release = claim.release_id.to_string();
            let mut observed = Vec::new();
            let mut applied = Vec::new();
            let mut service_mounts = std::collections::BTreeSet::new();
            let prefix = format!("{}_", claim.project_name);
            for c in containers {
                if c.id.is_empty() || c.labels.get(namespace) != Some(&claim.project_name) {
                    continue;
                }
                let service = if swarm {
                    c.labels
                        .get("com.docker.swarm.service.name")
                        .and_then(|n| n.strip_prefix(&prefix))
                } else {
                    c.labels
                        .get("com.docker.compose.service")
                        .map(String::as_str)
                };
                if c.labels.get("com.citadel.stack-id") == Some(&stack)
                    && c.labels.get("com.citadel.release-id") == Some(&release)
                    && service.is_some_and(|s| {
                        claim.service_names.is_empty() || claim.service_names.iter().any(|n| n == s)
                    })
                    && (!swarm || (c.is_swarm_task && c.state == "running"))
                {
                    if swarm && let Some(service) = service {
                        service_mounts.extend(
                            c.mounts
                                .as_ref()
                                .and_then(|v| v.as_array())
                                .into_iter()
                                .flatten()
                                .filter_map(|m| {
                                    citadel_docker::stacks::swarm_volume_mount(
                                        service,
                                        c.labels.get("com.docker.swarm.service.id"),
                                        c.labels.get("com.docker.swarm.node.id"),
                                        m,
                                    )
                                }),
                        );
                    }
                    applied.push(c.id.clone());
                }
                observed.push(c.id);
            }
            observed.sort_unstable();
            applied.sort_unstable();
            Ok(citadel_stacks::AppliedStackContainers {
                observed,
                applied,
                service_mounts: service_mounts.into_iter().collect(),
            })
        }
        .boxed()
    }

    fn runtime_snapshot<'a>(
        &'a self,
        platform_id: Uuid,
        project_name: &'a str,
        orchestration: StackOrchestrationMode,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackRuntimeSnapshot, StackError>> {
        async move {
            self.snapshot(platform_id, project_name, orchestration, cancellation)
                .await
        }
        .boxed()
    }

    fn reconcile<'a>(
        &'a self,
        platform_id: Uuid,
        stack_id: Uuid,
        actor: Uuid,
        operation: Uuid,
        drifts: &'a [StackDrift],
        policy: &'a StackDriftPolicy,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<StackReconciliationAction>, StackError>> {
        async move {
            let target = self.platform(platform_id).await?;
            let ids = drifts
                .iter()
                .filter_map(|drift| match drift {
                    StackDrift::ContainerStopped { container_id, .. }
                        if policy.auto_start_stopped_containers =>
                    {
                        Some(container_id.clone())
                    }
                    StackDrift::ContainerPaused { container_id, .. }
                        if policy.auto_resume_paused_containers =>
                    {
                        Some(container_id.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let mut prepared = self
                .check_existing(
                    platform_id,
                    stack_id,
                    actor,
                    &ids,
                    operation,
                    "Repair",
                    cancellation,
                )
                .await?;
            let mut findings: std::collections::BTreeMap<_, _> =
                std::mem::take(&mut prepared.findings)
                    .into_iter()
                    .map(|check| (check.docker_id, check.violations))
                    .collect();
            let mut actions = Vec::new();
            for drift in drifts {
                let selected = match drift {
                    StackDrift::ContainerStopped {
                        container_id,
                        service_name,
                    } if policy.auto_start_stopped_containers => Some((
                        container_id,
                        service_name,
                        StackReconciliationActionType::StartContainer,
                        StackAction::Start,
                    )),
                    StackDrift::ContainerPaused {
                        container_id,
                        service_name,
                    } if policy.auto_resume_paused_containers => Some((
                        container_id,
                        service_name,
                        StackReconciliationActionType::ResumeContainer,
                        StackAction::Resume,
                    )),
                    StackDrift::ExtraContainer {
                        container_id,
                        service_name,
                    } if policy.remove_extra_containers => {
                        let result = if target.connector == citadel_platforms::ConnectorKind::Local
                        {
                            self.docker
                                .delete_container(container_id, false, true)
                                .await
                                .map_err(runtime_io)
                        } else {
                            self.agent_for(&target, cancellation)
                                .await?
                                .delete_container(container_id, cancellation)
                                .await
                                .map_err(agent_error)
                        };
                        actions.push(reconciliation_action(
                            container_id,
                            service_name,
                            StackReconciliationActionType::RemoveContainer,
                            result,
                        ));
                        None
                    }
                    _ => None,
                };
                if let Some((container_id, service_name, action_type, state_action)) = selected {
                    prepared.ids.clear();
                    prepared.ids.push(container_id.clone());
                    let result = self
                        .change_state(
                            platform_id,
                            &prepared,
                            state_action,
                            tokio::time::Instant::now() + std::time::Duration::from_secs(120),
                            cancellation,
                        )
                        .await
                        .map(|_| ());
                    let mut action =
                        reconciliation_action(container_id, service_name, action_type, result);
                    action.policy_findings = findings.remove(container_id).unwrap_or_default();
                    actions.push(action);
                }
            }
            Ok(actions)
        }
        .boxed()
    }

    fn import_claim<'a>(
        &'a self,
        platform_id: Uuid,
        project_name: &'a str,
        import_kind: Option<StackImportKind>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackImportClaim, StackError>> {
        async move {
            let (platform_name, descriptor) =
                crate::persistence::postgres::stacks::runtime_inventory::import_platform(
                    &self.pool,
                    platform_id,
                )
                .await?;
            let swarm =
                descriptor.get("$type").and_then(serde_json::Value::as_str) == Some("DockerSwarm");
            let import_kind = import_kind.unwrap_or(if swarm {
                StackImportKind::SwarmStack
            } else {
                StackImportKind::ComposeProject
            });
            if import_kind == StackImportKind::SwarmStack && !swarm {
                return Err(StackError::Validation(
                    "Docker Stack import requires a Docker Swarm platform.".to_owned(),
                ));
            }
            let orphaned_owner_id;
            let mut ownership_fingerprint = String::new();
            let (service_names, container_ids, container_names, services) = if import_kind
                == StackImportKind::SwarmStack
            {
                let rows =
                    crate::persistence::postgres::stacks::runtime_inventory::import_services(
                        &self.pool,
                        platform_id,
                        project_name,
                    )
                    .await?;
                let mut owners = Vec::new();
                for row in &rows {
                    if row.stack_id.is_some()
                        || row.service_id.is_some()
                        || !matches!(row.ownership.as_str(), "DockerStackExternal" | "Unmanaged")
                    {
                        return Err(StackError::Conflict(
                            "A Service is already managed or has conflicting ownership.".into(),
                        ));
                    }
                    let labels = serde_json::from_value(row.labels.clone()).map_err(runtime_io)?;
                    owners.push(
                        crate::connectors::containers::ownership::owner(&labels)
                            .map_err(|message| StackError::Conflict(message.into()))?,
                    );
                    ownership_fingerprint
                        .push_str(&serde_json::to_string(&labels).map_err(runtime_io)?);
                }
                orphaned_owner_id = self.orphaned_stack_owner(&owners).await?;
                let prefix = format!("{project_name}_");
                let services = rows
                    .iter()
                    .map(|row| {
                        let docker_name: String = row.name.clone();
                        Ok(ComposeProjectRuntimeService {
                            name: docker_name
                                .strip_prefix(&prefix)
                                .unwrap_or(&docker_name)
                                .to_owned(),
                            image: Some(row.image.clone()),
                            container_count: usize::try_from(row.desired_tasks).unwrap_or_default(),
                            states: vec![
                                row.update_state.clone(),
                                format!("running:{}", row.running_tasks),
                            ],
                        })
                    })
                    .collect::<Result<Vec<_>, StackError>>()?;
                let names = services
                    .iter()
                    .map(|service| service.name.clone())
                    .collect::<Vec<_>>();
                (names, Vec::new(), Vec::new(), services)
            } else {
                let claim = self
                    .compose_import(platform_id, project_name, cancellation)
                    .await?;
                orphaned_owner_id = claim.orphaned_owner_id;
                ownership_fingerprint = claim.runtime_fingerprint;
                (
                    claim.service_names,
                    claim.container_ids,
                    claim.container_names,
                    claim.services,
                )
            };
            if service_names.is_empty() {
                return Err(StackError::NotFound);
            }
            let mut hash = Sha256::new();
            hash.update(platform_id.as_bytes());
            hash.update(project_name.as_bytes());
            hash.update(ownership_fingerprint.as_bytes());
            for service in &services {
                hash.update(service.name.as_bytes());
                hash.update([0]);
                hash.update(service.image.as_deref().unwrap_or_default().as_bytes());
                hash.update([0]);
                hash.update(service.container_count.to_le_bytes());
                for state in &service.states {
                    hash.update(state.as_bytes());
                    hash.update([0]);
                }
            }
            for id in &container_ids {
                hash.update(id.as_bytes());
                hash.update([0]);
            }
            for name in &container_names {
                hash.update(name.as_bytes());
                hash.update([0]);
            }
            let fingerprint = hash
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            Ok(StackImportClaim {
                orphaned_owner_id,
                platform_id,
                platform_name,
                project_name: project_name.to_owned(),
                import_kind,
                runtime_fingerprint: format!("sha256:{fingerprint}"),
                service_names,
                container_ids,
                container_names,
                services,
            })
        }
        .boxed()
    }
}

impl StackRuntimeRouter {
    async fn stack_registry(
        &self,
        registry_id: Option<Uuid>,
    ) -> Result<Option<AgentStackRegistry>, StackError> {
        let Some(registry_id) = registry_id else {
            return Ok(None);
        };
        let registry = crate::persistence::postgres::registries::pull_configuration::load(
            &self.pool,
            registry_id,
        )
        .await
        .map_err(storage)?
        .ok_or_else(|| StackError::Validation("The selected Registry was not found.".to_owned()))?;
        if registry.status.eq_ignore_ascii_case("Disabled") {
            return Err(StackError::Validation(
                "The selected Registry is disabled.".to_owned(),
            ));
        }
        let configuration = registry.configuration;
        let Some((username, password)) = registry_user_password(registry_id, &configuration)?
        else {
            return Ok(None);
        };
        Ok(Some(AgentStackRegistry {
            name: registry.name,
            host: registry.host,
            auth: zeroize::Zeroizing::new(
                base64::engine::general_purpose::STANDARD
                    .encode(zeroize::Zeroizing::new(format!("{username}:{password}")).as_bytes()),
            ),
        }))
    }
}

fn registry_user_password(
    id: Uuid,
    configuration: &Value,
) -> Result<Option<(&str, &str)>, StackError> {
    crate::connectors::registries::credentials::pull_credentials(id, configuration)
        .map_err(|message| StackError::Validation(message.into()))
}

fn validate_stack_execution(claim: &StackOperationClaim) -> Result<(), StackError> {
    let common = claim.spec.common();
    if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm
        && (common.destroy_before_deploy
            || common.pre_deploy.is_some()
            || common.post_deploy.is_some())
    {
        return Err(StackError::Validation(
            "Swarm Stack deploy does not support destroy-before-deploy or pre/post commands."
                .to_owned(),
        ));
    }
    Ok(())
}

fn compose_snapshot(
    containers: Vec<citadel_platforms::RuntimeContainerSummary>,
    project: &str,
) -> StackRuntimeSnapshot {
    let mut containers = containers
        .into_iter()
        .filter(|container| {
            container
                .labels
                .get("com.docker.compose.project")
                .is_some_and(|value| value == project)
                && !container.labels.contains_key("com.docker.swarm.task.id")
                && !container
                    .labels
                    .get("com.docker.compose.oneoff")
                    .is_some_and(|value| value.eq_ignore_ascii_case("true"))
        })
        .map(|container| StackRuntimeContainer {
            service_name: container
                .labels
                .get("com.docker.compose.service")
                .cloned()
                .unwrap_or_else(|| container.name.trim_start_matches('/').to_owned()),
            docker_container_id: container.id,
            state: container.state,
            health: container
                .status
                .to_ascii_lowercase()
                .contains("(unhealthy)")
                .then(|| "unhealthy".into()),
        })
        .collect::<Vec<_>>();
    containers.sort_by(|a, b| a.docker_container_id.cmp(&b.docker_container_id));
    StackRuntimeSnapshot {
        containers,
        services: vec![],
    }
}

fn last_message(result: &StackRuntimeResult) -> String {
    result
        .messages
        .iter()
        .rev()
        .find_map(|item| item.message.clone())
        .unwrap_or_else(|| "Docker rejected the Stack operation.".to_owned())
}
fn orchestration(value: &citadel_platforms::PlatformKind) -> StackOrchestrationMode {
    match value {
        citadel_platforms::PlatformKind::Docker => StackOrchestrationMode::DockerCompose,
        citadel_platforms::PlatformKind::DockerSwarm => StackOrchestrationMode::DockerSwarm,
    }
}

fn runtime_io(error: impl std::fmt::Display) -> StackError {
    StackError::Runtime(error.to_string())
}
fn storage(error: impl std::fmt::Display) -> StackError {
    StackError::Storage(error.to_string())
}
fn agent_error(error: impl std::fmt::Display) -> StackError {
    StackError::Runtime(error.to_string())
}
use crate::persistence::postgres::platforms::connection::PlatformConnection as PlatformTarget;

fn reconciliation_action(
    container_id: &str,
    service_name: &str,
    action: StackReconciliationActionType,
    result: Result<(), StackError>,
) -> StackReconciliationAction {
    StackReconciliationAction {
        container_id: container_id.to_owned(),
        service_name: service_name.to_owned(),
        action,
        policy_findings: Vec::new(),
        succeeded: result.is_ok(),
        error_message: result.err().map(|error| error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_stacks::StackCommand;

    #[test]
    fn swarm_stack_rejects_compose_only_execution_options() {
        let claim = StackOperationClaim {
            stack_id: Uuid::now_v7(),
            release_id: Uuid::now_v7(),
            platform_id: Uuid::now_v7(),
            name: "demo".to_owned(),
            project_name: "demo".to_owned(),
            platform_type: citadel_platforms::PlatformKind::DockerSwarm,
            spec: citadel_stacks::StackSpec::WebEditor {
                compose_file: "services: {}".to_owned(),
                update_behavior: citadel_stacks::StackUpdateBehavior::Disabled,
                common: citadel_stacks::StackSpecCommon {
                    destroy_before_deploy: false,
                    pre_deploy: Some(StackCommand {
                        commands: vec!["echo unsupported".to_owned()],
                        path: ".".to_owned(),
                    }),
                    ..Default::default()
                },
            },
            row_version: 1,
            actor_id: Uuid::nil(),
            operation: "Apply".to_owned(),
            service_names: Vec::new(),
        };

        assert!(matches!(
            validate_stack_execution(&claim),
            Err(StackError::Validation(message)) if message.contains("pre/post")
        ));
    }

    #[test]
    fn compose_snapshot_selects_project_services_and_current_state() {
        let container = |project: &str, service: &str, state: &str| {
            citadel_docker::client::projection::ContainerSummary {
                id: service.into(),
                names: vec!["/custom-container-name".into()],
                state: state.into(),
                labels: [
                    ("com.docker.compose.project".into(), project.into()),
                    ("com.docker.compose.service".into(), service.into()),
                ]
                .into(),
                ..Default::default()
            }
        };
        let mut oneoff = container("demo-app", "job", "running");
        oneoff
            .labels
            .insert("com.docker.compose.oneoff".into(), "True".into());
        let mut swarm_task = container("demo-app", "task", "running");
        swarm_task
            .labels
            .insert("com.docker.swarm.task.id".into(), "task-id".into());
        let snapshot = compose_snapshot(
            vec![
                container("demo-app", "agent", "running"),
                container("other", "other", "running"),
                container("demo-app", "web", "exited"),
                oneoff,
                swarm_task,
            ]
            .into_iter()
            .map(citadel_docker::client::runtime::map_container)
            .collect(),
            "demo-app",
        );
        assert_eq!(snapshot.containers.len(), 2);
        assert_eq!(snapshot.containers[1].service_name, "web");
        assert_eq!(snapshot.containers[1].state, "exited");
    }

    #[test]
    fn agent_compose_snapshot_preserves_services_and_stopped_containers() {
        use citadel_contracts::citadel::shared_models::v1::{ContainerMessage, ContainerStateType};
        use prost::Message;

        let containers = [
            ("demo-app", ContainerStateType::Running),
            ("demo-app-agent", ContainerStateType::Exited),
        ]
        .into_iter()
        .map(|(service, state)| {
            let wire = ContainerMessage {
                id: format!("{service}-id"),
                name: format!("/custom-{service}-name"),
                stack: Some("monitoring".into()),
                state: state as i32,
                labels: [
                    ("com.docker.compose.project".into(), "monitoring".into()),
                    ("com.docker.compose.service".into(), service.into()),
                ]
                .into(),
                ..Default::default()
            };
            let decoded = ContainerMessage::decode(wire.encode_to_vec().as_slice()).unwrap();
            crate::connectors::agent::client::map_container(decoded)
        })
        .collect();
        let snapshot = compose_snapshot(containers, "monitoring");
        assert_eq!(snapshot.containers.len(), 2);
        let agent = snapshot
            .containers
            .iter()
            .find(|c| c.service_name == "demo-app-agent")
            .unwrap();
        assert_eq!(agent.state, "exited");
        assert!(
            snapshot
                .containers
                .iter()
                .any(|c| c.service_name == "demo-app" && c.state == "running")
        );
    }

    #[test]
    fn stack_registry_credentials_follow_the_existing_registry_contract() {
        let configuration = serde_json::json!({
            "$type": "DockerHub",
            "UserName": "citadel",
            "PAT": "secret"
        });
        let credentials = registry_user_password(Uuid::nil(), &configuration)
            .unwrap()
            .unwrap();
        assert_eq!(credentials, ("citadel", "secret"));
        assert_eq!(
            registry_user_password(
                Uuid::nil(),
                &serde_json::json!({
                    "$type": "Custom",
                    "AuthEnabled": false,
                    "UserName": "ignored",
                    "Password": "ignored"
                })
            )
            .unwrap(),
            None
        );
    }
}
