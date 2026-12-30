use citadel_contracts::citadel::swarm::v1::{
    CreateManagedSwarmServiceRequest, DeleteManagedSwarmServiceRequest,
    SwarmConfigReferenceSpecMessage, SwarmHealthCheckSpecMessage, SwarmMountSpecMessage,
    SwarmPortSpecMessage, SwarmResourceSpecMessage, SwarmRestartPolicySpecMessage,
    SwarmSecretReferenceSpecMessage, SwarmServiceMessage, SwarmServiceMutationSpecMessage,
    SwarmUpdatePolicySpecMessage, UpdateManagedSwarmServiceRequest,
};
use citadel_docker::diagnostics::explain_failure;
use citadel_platforms::PlatformInfoPort;

use citadel_swarm_services::{
    MountKind, PortPublishMode, RuntimeServiceResult, SchedulingMode, ServiceOperationClaim,
    ServiceOperationKind, SwarmServiceError, SwarmServiceRuntime, SwarmServiceSpec,
};

use futures_util::future::BoxFuture;

use serde_json::{Map, Value, json};

use sqlx::PgPool;

use tokio_util::sync::CancellationToken;

use uuid::Uuid;

use crate::connectors::agent::client::AgentClient;

use citadel_docker::client::DockerClient;
use citadel_docker::client::DockerError;

const MANAGED_LABEL: &str = "com.citadel.managed";

mod config_files;
mod updates;

const SERVICE_LABEL: &str = "com.citadel.service-id";

const OPERATION_LABEL: &str = "com.citadel.operation-id";

#[derive(Clone)]
pub struct SwarmServiceRuntimeRouter {
    pool: PgPool,
    docker: DockerClient,
    runtime: super::platforms::runtime::PlatformRuntimeRouter,
    credentials: Option<std::sync::Arc<citadel_credentials::CredentialService>>,
    image_cache: std::sync::Arc<crate::connectors::registries::digest_cache::ImageDigestCache>,
}

impl SwarmServiceRuntimeRouter {
    pub async fn inspect_service(
        &self,
        platform: Uuid,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<SwarmServiceMessage, SwarmServiceError> {
        let work = async {
            let (cluster_id, routing) =
                crate::persistence::postgres::platforms::connection::swarm_identity(
                    &self.pool, platform,
                )
                .await?;
            let check = |info: &citadel_platforms::RuntimePlatformInfo| {
                if citadel_platforms::swarm_mutations::manager_matches(
                    info,
                    cluster_id.as_deref(),
                    &routing,
                ) {
                    Ok(())
                } else {
                    Err(SwarmServiceError::Conflict(
                        "The connected Docker manager no longer belongs to this Swarm platform."
                            .into(),
                    ))
                }
            };
            if self.connector(platform).await? == citadel_platforms::ConnectorKind::Local {
                check(
                    &self
                        .docker
                        .get_info(cancel)
                        .await
                        .map_err(inspection_error)?,
                )?;
                crate::connectors::swarm::inventory::SwarmInventoryClient::Local(&self.docker)
                    .inspect_service(id, cancel)
                    .await
                    .map_err(inspection_error)
            } else {
                let agent = self.agent_for(platform, cancel).await?;
                let info = match &agent {
                    crate::connectors::agent::execution::AgentExecutionClient::Direct(client) => {
                        client.get_info(cancel).await
                    }
                    crate::connectors::agent::execution::AgentExecutionClient::Edge(session) => {
                        crate::connectors::edge::EdgeRuntime {
                            session: session.clone(),
                        }
                        .get_info(cancel)
                        .await
                    }
                }
                .map_err(inspection_error)?;
                check(&info)?;
                agent
                    .inspect_managed_swarm_service(id, cancel)
                    .await
                    .map_err(inspection_error)
            }
        };
        tokio::select! { biased;
            () = cancel.cancelled() => Err(SwarmServiceError::Cancelled),
            result = tokio::time::timeout(std::time::Duration::from_secs(30),work) =>
                result.unwrap_or_else(|_| Err(SwarmServiceError::Runtime("Service inspection timed out.".into()))),
        }
    }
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
            credentials: None,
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

    pub fn with_credentials(
        mut self,
        credentials: std::sync::Arc<citadel_credentials::CredentialService>,
    ) -> Self {
        self.credentials = Some(credentials);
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

    async fn agent_for(
        &self,
        platform_id: Uuid,
        cancellation: &CancellationToken,
    ) -> Result<crate::connectors::agent::execution::AgentExecutionClient, SwarmServiceError> {
        self.runtime
            .execution_agent(platform_id, cancellation)
            .await
            .map_err(|error| {
                if error.kind == citadel_platforms::RuntimeErrorKind::Cancelled {
                    SwarmServiceError::Cancelled
                } else {
                    SwarmServiceError::Runtime(error.message)
                }
            })
    }

    async fn connector(
        &self,
        platform_id: Uuid,
    ) -> Result<citadel_platforms::ConnectorKind, SwarmServiceError> {
        let target =
            crate::persistence::postgres::platforms::connection::load(&self.pool, platform_id)
                .await
                .map_err(storage)?
                .ok_or(SwarmServiceError::NotFound)?;
        if target.status != citadel_primitives::PlatformStatus::Online {
            return Err(SwarmServiceError::Conflict(
                "The Docker Swarm manager is not available.".to_owned(),
            ));
        }
        Ok(target.connector)
    }

    async fn record_target(
        &self,
        claim: &ServiceOperationClaim,
        spec: &Value,
    ) -> Result<String, SwarmServiceError> {
        let hash = citadel_docker::swarm::inspection::runtime_hash(spec);
        crate::persistence::postgres::swarm_services::runtime_observation::record_target(
            &self.pool,
            claim,
            &hash,
            spec.pointer("/TaskTemplate/ForceUpdate")
                .and_then(Value::as_i64),
        )
        .await?;
        Ok(hash)
    }

    async fn admission(
        &self,
        claim: &ServiceOperationClaim,
    ) -> Result<(i64, citadel_platforms::security::WorkloadAdmission), SwarmServiceError> {
        crate::persistence::postgres::platforms::security::execution_admission(
            &self.pool,
            claim.platform_id,
            citadel_primitives::ResourceType::SwarmService,
            claim.id,
            claim.actor_id,
        )
        .await
        .map_err(storage)
    }

    async fn record_admission(
        &self,
        claim: &ServiceOperationClaim,
        revision: i64,
        started: chrono::DateTime<chrono::Utc>,
        mode: citadel_platforms::security::PolicyMode,
        result: Result<&citadel_docker::swarm::protections::AdmissionReport, &String>,
    ) -> Result<(), SwarmServiceError> {
        if let Ok(report) = result {
            let messages: Vec<_> = report
                .violations
                .iter()
                .chain(&report.notices)
                .map(String::as_str)
                .collect();
            if !messages.is_empty() {
                crate::persistence::postgres::swarm_services::runtime_observation::save_admission(
                    &self.pool, claim, &messages,
                )
                .await?;
            }
        }
        let violations = match result {
            Ok(report) => report.violations.as_slice(),
            Err(reason) => std::slice::from_ref(reason),
        };
        self.record_assessment(claim, revision, started, mode, violations)
            .await
            .map_err(storage)
    }

    async fn record_assessment(
        &self,
        claim: &ServiceOperationClaim,
        revision: i64,
        started: chrono::DateTime<chrono::Utc>,
        mode: citadel_platforms::security::PolicyMode,
        violations: &[String],
    ) -> Result<(), citadel_platforms::security::PolicyError> {
        if mode == citadel_platforms::security::PolicyMode::Disabled {
            return Ok(());
        }
        crate::persistence::postgres::platforms::security::record_workload_check(
            &self.pool,
            claim.platform_id,
            citadel_primitives::ResourceType::SwarmService,
            claim.id,
            revision,
            started,
            (violations, None, None),
        )
        .await
    }

    async fn apply_image(
        &self,
        claim: &ServiceOperationClaim,
    ) -> Result<(String, Option<zeroize::Zeroizing<String>>), SwarmServiceError> {
        use crate::connectors::registries::credentials;
        use citadel_swarm_services::SwarmServiceImageInfo;
        let invalid =
            || SwarmServiceError::Validation("Service image or Registry is unavailable.".into());
        let image = claim.spec.image.source_reference().ok_or_else(invalid)?;
        let id = match &claim.spec.image {
            SwarmServiceImageInfo::External { registry_id, .. } => *registry_id,
            SwarmServiceImageInfo::Build {
                resolved_build_run_id: Some(run),
                build_project_id,
                ..
            } => {
                crate::persistence::postgres::deployments::runtime_images::build_image(
                    &self.pool,
                    *build_project_id,
                    Some(*run),
                )
                .await
                .map_err(|_| invalid())?
                .0
            }
            _ => return Err(invalid()),
        };
        let registry =
            crate::persistence::postgres::registries::pull_configuration::load(&self.pool, id)
                .await
                .map_err(storage)?
                .ok_or_else(invalid)?;
        if claim.registry_association != Some((id, registry.association_version)) {
            return Err(invalid());
        }
        let image = credentials::qualify(&registry, image).map_err(|_| invalid())?;
        let auth = credentials::registry_auth(&registry, self.credentials.as_deref(), &image)
            .await
            .map_err(|_| invalid())?;
        Ok((image, auth))
    }

    async fn mutate_local(
        &self,
        submitted: &mut bool,
        claim: &ServiceOperationClaim,
        kind: ServiceOperationKind,
        force_increment: i64,
        cancellation: &CancellationToken,
    ) -> Result<RuntimeServiceResult, SwarmServiceError> {
        let existing=match &claim.docker_service_id {
            Some(id)=>Some(tokio::select!{biased;()=cancellation.cancelled()=>return Err(SwarmServiceError::Cancelled),result=self.docker.inspect_swarm_service(id)=>result}.map_err(runtime)?),
            None=>None,
        };
        let mut registry_auth = None;
        let mut spec = if kind == ServiceOperationKind::Apply {
            let (reference, auth) = self.apply_image(claim).await?;
            registry_auth = auth;
            let image = reference.as_str();
            docker_spec(
                &claim.spec,
                &claim.docker_name,
                claim.id,
                claim.operation_id,
                image,
                force_increment,
                existing.as_ref().map(|value| &value.spec),
            )
        } else {
            let live = existing
                .as_ref()
                .ok_or_else(|| SwarmServiceError::Validation("Apply the Service first.".into()))?;
            citadel_docker::swarm::service_update::update_live(
                live.spec.clone(),
                &claim.id.to_string(),
                &claim.operation_id.to_string(),
                if kind == ServiceOperationKind::Scale {
                    Some(claim.spec.replicas.ok_or_else(|| {
                        SwarmServiceError::Validation("Replica count required.".into())
                    })?)
                } else {
                    None
                },
            )
            .map_err(|message| SwarmServiceError::Validation(message.into()))?
        };
        let started = chrono::Utc::now();
        let (revision, admission) = self.admission(claim).await?;
        use citadel_docker::swarm::protections::AdmissionError;
        let result = tokio::select! { biased; () = cancellation.cancelled() => return Err(SwarmServiceError::Cancelled),
        result = citadel_docker::swarm::protections::admit_target(&mut spec, &admission, &self.docker) => result };
        let result = match result {
            Ok(report) => Ok(report),
            Err(AdmissionError::Policy(reason)) => Err(reason),
            Err(AdmissionError::PermissionDenied(reason)) => {
                return Err(SwarmServiceError::RuntimeRejected(reason.into()));
            }
        };
        self.record_admission(
            claim,
            revision,
            started,
            admission.policy.mode,
            result.as_ref(),
        )
        .await?;
        let report = result.map_err(SwarmServiceError::Validation)?;
        let mut findings = report.notices.clone();
        let violations = report.violations;
        findings.extend(violations.iter().cloned());
        let target_hash = self.record_target(claim, &spec).await?;
        *submitted = true;
        let response = if let Some(existing) = &existing {
            tokio::select!{biased;()=cancellation.cancelled()=>return Err(SwarmServiceError::Cancelled),result=self.docker.update_swarm_service_authenticated(&existing.id,i64::try_from(existing.version.index).unwrap_or(i64::MAX),&spec,registry_auth.as_deref().map(String::as_str))=>result}.map_err(runtime)?
        } else {
            tokio::select!{biased;()=cancellation.cancelled()=>return Err(SwarmServiceError::Cancelled),result=self.docker.create_swarm_service_authenticated(&spec,registry_auth.as_deref().map(String::as_str))=>result}.map_err(runtime)?
        };
        // Drop the request body, which can contain resolved secret values, before observation.
        spec = Value::Null;
        drop(spec);
        let service_id = response
            .get("ID")
            .or_else(|| response.get("Id"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| claim.docker_service_id.clone())
            .ok_or_else(|| {
                SwarmServiceError::Runtime(
                    "Docker did not return an ID for the Service mutation.".to_owned(),
                )
            })?;
        findings.extend(
            response
                .get("Warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
        let observed=tokio::select!{biased;()=cancellation.cancelled()=>return Err(SwarmServiceError::Cancelled),result=self.docker.inspect_swarm_service(&service_id)=>result}.map_err(runtime)?;
        let mut result = observed_result(observed, findings, true);
        result.policy_violations = violations;
        result.admission_notices = report.notices;
        result.rollout_complete &= result.runtime_hash == target_hash;
        Ok(result)
    }

    async fn mutate_agent(
        &self,
        submitted: &mut bool,
        claim: &ServiceOperationClaim,
        kind: ServiceOperationKind,
        cancellation: &CancellationToken,
    ) -> Result<RuntimeServiceResult, SwarmServiceError> {
        let agent = self.agent_for(claim.platform_id, cancellation).await?;
        if kind != ServiceOperationKind::Apply && claim.docker_service_id.is_none() {
            return Err(SwarmServiceError::Validation(
                "Apply the Service first.".into(),
            ));
        }
        let started = chrono::Utc::now();
        let (revision, admission) = self.admission(claim).await?;
        let mut labels = std::collections::HashMap::from([
            (MANAGED_LABEL.to_owned(), "true".to_owned()),
            (SERVICE_LABEL.to_owned(), claim.id.to_string()),
            (OPERATION_LABEL.to_owned(), claim.operation_id.to_string()),
        ]);
        let mut registry_auth = None;
        let spec = if kind == ServiceOperationKind::Apply {
            let (reference, auth) = self.apply_image(claim).await?;
            registry_auth = auth;
            let image = reference.as_str();
            labels.extend(claim.spec.labels.clone());
            Some(proto_spec(&claim.spec, image, 0))
        } else {
            None
        };
        let workload_admission_json = serde_json::to_string(&admission).map_err(storage)?;
        let dispatch = |prepared, auth: String| async {
            if let Some(service_id) = &claim.docker_service_id {
                agent
                    .prepare_or_update_swarm_service(
                        UpdateManagedSwarmServiceRequest {
                            workload_admission_json: workload_admission_json.clone(),
                            prepared,
                            operation_id: claim.operation_id.to_string(),
                            service_id: service_id.clone(),
                            version_index: claim
                                .docker_version_index
                                .and_then(|value| u64::try_from(value).ok())
                                .unwrap_or_default(),
                            spec: spec.clone(),
                            scale_replicas: if kind == ServiceOperationKind::Scale {
                                claim.spec.replicas
                            } else {
                                None
                            },
                            force_update: kind == ServiceOperationKind::ForceUpdate,
                            labels: labels.clone(),
                            registry_auth: auth,
                        },
                        cancellation,
                    )
                    .await
            } else {
                agent
                    .prepare_or_create_swarm_service(
                        CreateManagedSwarmServiceRequest {
                            workload_admission_json: workload_admission_json.clone(),
                            prepared,
                            operation_id: claim.operation_id.to_string(),
                            docker_name: claim.docker_name.clone(),
                            spec: spec.clone(),
                            labels: labels.clone(),
                            registry_auth: auth,
                        },
                        cancellation,
                    )
                    .await
            }
            .map_err(agent_runtime)
        };
        // A failed prepare cannot have submitted a Docker mutation.
        let checked = dispatch(None, String::new())
            .await
            .map_err(|error| SwarmServiceError::RuntimeRejected(error.to_string()))?;
        if let Some(reason) = checked.authorization_denial {
            return Err(SwarmServiceError::RuntimeRejected(reason));
        }
        if let Some(reason) = checked.policy_denial {
            self.record_admission(
                claim,
                revision,
                started,
                admission.policy.mode,
                Err(&reason),
            )
            .await?;
            return Err(SwarmServiceError::Validation(reason));
        }
        let prepared = checked.prepared.ok_or_else(|| {
            SwarmServiceError::RuntimeRejected(
                "The Agent did not report its admission decision.".into(),
            )
        })?;
        let mut report = citadel_docker::swarm::protections::AdmissionReport {
            violations: prepared.findings.clone(),
            notices: prepared.notices.clone(),
        };
        self.record_admission(claim, revision, started, admission.policy.mode, Ok(&report))
            .await?;
        let target_hash = prepared.target_hash.clone();
        crate::persistence::postgres::swarm_services::runtime_observation::record_target(
            &self.pool,
            claim,
            &target_hash,
            prepared.force_update,
        )
        .await?;
        let dispatch_started = chrono::Utc::now();
        *submitted = true;
        let response = dispatch(
            Some(prepared),
            registry_auth.as_deref().cloned().unwrap_or_default(),
        )
        .await?;
        if response.authorization_denial.is_some() || response.policy_denial.is_some() {
            *submitted = false;
        }
        if let Some(reason) = response.authorization_denial {
            return Err(SwarmServiceError::RuntimeRejected(reason));
        }
        if let Some(findings) = response
            .policy_denial
            .as_ref()
            .map(std::slice::from_ref)
            .or_else(|| {
                response
                    .prepared
                    .as_ref()
                    .map(|latest| latest.findings.as_slice())
            })
        {
            // A newer check or policy revision owns the shared assessment. The execution
            // result still owns the outcome and warnings of this operation.
            match self
                .record_assessment(
                    claim,
                    revision,
                    dispatch_started,
                    admission.policy.mode,
                    findings,
                )
                .await
            {
                Ok(()) | Err(citadel_platforms::security::PolicyError::Conflict) => {}
                Err(error) => {
                    tracing::warn!(platform_id=%claim.platform_id, service_id=%claim.id, %error, "Could not record post-dispatch Swarm Service assessment");
                }
            }
        }
        if let Some(reason) = response.policy_denial {
            return Err(SwarmServiceError::RuntimeRejected(reason));
        }
        if let Some(latest) = response.prepared {
            let count = report.violations.len() + report.notices.len();
            for finding in latest.findings {
                if !report.violations.contains(&finding) {
                    report.violations.push(finding);
                }
            }
            for notice in latest.notices {
                if !report.notices.contains(&notice) {
                    report.notices.push(notice);
                }
            }
            if report.violations.len() + report.notices.len() != count {
                let messages = report
                    .violations
                    .iter()
                    .chain(&report.notices)
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                crate::persistence::postgres::swarm_services::runtime_observation::save_admission(
                    &self.pool, claim, &messages,
                )
                .await
                .map_err(|error| SwarmServiceError::Runtime(error.to_string()))?;
            }
        }
        let mut warnings = report.notices.clone();
        warnings.extend(report.violations.iter().cloned());
        warnings.extend(response.warnings);
        let observed = agent
            .inspect_managed_swarm_service(&response.service_id, cancellation)
            .await
            .map_err(agent_runtime)?;
        let mut observed = observed_agent_result(observed, target_hash, warnings, true);
        observed.policy_violations = report.violations;
        observed.admission_notices = report.notices;
        Ok(observed)
    }
}

impl SwarmServiceRuntime for SwarmServiceRuntimeRouter {
    fn apply<'a>(
        &'a self,
        claim: &'a ServiceOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeServiceResult, SwarmServiceError>> {
        Box::pin(async move {
            crate::connectors::routing::resource_copies::verify_destination(
                &self.pool,
                &self.runtime,
                claim.id,
                claim.platform_id,
                citadel_resource_copies::planning::pinned_node(&claim.spec),
                cancellation,
            )
            .await
            .map_err(SwarmServiceError::Runtime)?;
            self.apply_with_configs(claim, cancellation).await
        })
    }
    fn scale<'a>(
        &'a self,
        claim: &'a ServiceOperationClaim,
        _replicas: i32,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeServiceResult, SwarmServiceError>> {
        Box::pin(async move {
            crate::connectors::routing::resource_copies::verify_destination(
                &self.pool,
                &self.runtime,
                claim.id,
                claim.platform_id,
                citadel_resource_copies::planning::pinned_node(&claim.spec),
                cancellation,
            )
            .await
            .map_err(SwarmServiceError::Runtime)?;
            match self.connector(claim.platform_id).await? {
                citadel_platforms::ConnectorKind::Local => {
                    self.mutate_local(
                        &mut false,
                        claim,
                        ServiceOperationKind::Scale,
                        0,
                        cancellation,
                    )
                    .await
                }
                citadel_platforms::ConnectorKind::Agent
                | citadel_platforms::ConnectorKind::EdgeAgent => {
                    self.mutate_agent(&mut false, claim, ServiceOperationKind::Scale, cancellation)
                        .await
                }
            }
        })
    }
    fn force_update<'a>(
        &'a self,
        claim: &'a ServiceOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeServiceResult, SwarmServiceError>> {
        Box::pin(async move {
            crate::connectors::routing::resource_copies::verify_destination(
                &self.pool,
                &self.runtime,
                claim.id,
                claim.platform_id,
                citadel_resource_copies::planning::pinned_node(&claim.spec),
                cancellation,
            )
            .await
            .map_err(SwarmServiceError::Runtime)?;
            match self.connector(claim.platform_id).await? {
                citadel_platforms::ConnectorKind::Local => {
                    self.mutate_local(
                        &mut false,
                        claim,
                        ServiceOperationKind::ForceUpdate,
                        1,
                        cancellation,
                    )
                    .await
                }
                citadel_platforms::ConnectorKind::Agent
                | citadel_platforms::ConnectorKind::EdgeAgent => {
                    self.mutate_agent(
                        &mut false,
                        claim,
                        ServiceOperationKind::ForceUpdate,
                        cancellation,
                    )
                    .await
                }
            }
        })
    }
    fn delete<'a>(
        &'a self,
        platform_id: Uuid,
        docker_service_id: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>> {
        Box::pin(async move {
            match self.connector(platform_id).await? {
                citadel_platforms::ConnectorKind::Local => {
                    let result = tokio::select! {biased;()=cancellation.cancelled()=>return Err(SwarmServiceError::Cancelled),result=self.docker.delete_swarm_service(docker_service_id)=>result};
                    match result {
                        Ok(()) => Ok(()),
                        Err(DockerError::Api { status, .. }) if status.as_u16() == 404 => Ok(()),
                        Err(error) => Err(runtime(error)),
                    }
                }
                citadel_platforms::ConnectorKind::Agent
                | citadel_platforms::ConnectorKind::EdgeAgent => {
                    let agent = self.agent_for(platform_id, cancellation).await?;
                    agent
                        .delete_managed_swarm_service(
                            DeleteManagedSwarmServiceRequest {
                                operation_id: Uuid::now_v7().to_string(),
                                service_id: docker_service_id.to_owned(),
                            },
                            cancellation,
                        )
                        .await
                        .map_err(agent_runtime)
                }
            }
        })
    }
    fn observe<'a>(
        &'a self,
        claim: &'a ServiceOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<RuntimeServiceResult>, SwarmServiceError>> {
        Box::pin(async move {
            let Some(id) = &claim.docker_service_id else {
                return Ok(None);
            };
            let observed = self
                .inspect_service(claim.platform_id, id, cancellation)
                .await?;
            let expected: Option<(Option<String>, Option<i64>, Option<i64>)> =
                crate::persistence::postgres::swarm_services::runtime_observation::expected(
                    &self.pool,
                    claim.id,
                    claim.operation_id,
                )
                .await?;
            let Some((Some(hash), base, force)) = expected else {
                return Ok(None);
            };
            let accepted = observed
                .labels
                .get(OPERATION_LABEL)
                .and_then(|id| Uuid::parse_str(id).ok())
                == Some(claim.operation_id)
                && base.is_none_or(|base| observed.version_index > base as u64)
                && force.is_none_or(|force| observed.force_update >= force);
            if !accepted || hash != observed.runtime_hash {
                return Ok(None);
            }
            Ok(Some(observed_agent_result(observed, hash, vec![], true)))
        })
    }
}

fn docker_spec(
    spec: &SwarmServiceSpec,
    docker_name: &str,
    service_id: Uuid,
    operation_id: Uuid,
    image: &str,
    force_increment: i64,
    current: Option<&Value>,
) -> Value {
    let mut labels = spec.labels.clone();
    labels.insert(MANAGED_LABEL.to_owned(), "true".to_owned());
    labels.insert(SERVICE_LABEL.to_owned(), service_id.to_string());
    labels.insert(OPERATION_LABEL.to_owned(), operation_id.to_string());
    let current_force = current
        .and_then(|value| value.pointer("/TaskTemplate/ForceUpdate"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let container = json!({"Image":image,"Command":spec.command,"Args":spec.arguments,"Env":spec.environment,"User":spec.user,"ReadOnly":spec.read_only_root,"Dir":spec.working_directory,"StopGracePeriod":spec.stop_grace_period_nanoseconds,
        "Healthcheck":spec.health_check.as_ref().map(|value|json!({"Test":value.test,"Interval":value.interval_nanoseconds,"Timeout":value.timeout_nanoseconds,"Retries":value.retries,"StartPeriod":value.start_period_nanoseconds})),
        "Mounts":spec.mounts.iter().map(|value|json!({"Type":match value.kind{MountKind::Bind=>"bind",MountKind::Tmpfs=>"tmpfs",MountKind::Volume=>"volume"},"Source":value.source,"Target":value.target,"ReadOnly":value.read_only})).collect::<Vec<_>>(),
        "Secrets":spec.secrets.iter().map(|value|json!({"SecretID":value.secret_id,"SecretName":value.secret_name,"File":{"Name":value.target_name,"UID":"0","GID":"0","Mode":292}})).collect::<Vec<_>>(),
        "Configs":spec.configs.iter().map(|value|json!({"ConfigID":value.config_id,"ConfigName":value.config_name,"File":{"Name":value.target_name,"UID":"0","GID":"0","Mode":292}})).collect::<Vec<_>>()});
    let resources=spec.resources.as_ref().map(|value|json!({"Limits":{"NanoCPUs":value.limit_nano_cpus,"MemoryBytes":value.limit_memory_bytes},"Reservations":{"NanoCPUs":value.reservation_nano_cpus,"MemoryBytes":value.reservation_memory_bytes}}));
    let restart=spec.restart_policy.as_ref().map(|value|json!({"Condition":match value.condition{citadel_swarm_services::RestartCondition::None=>"none",citadel_swarm_services::RestartCondition::OnFailure=>"on-failure",citadel_swarm_services::RestartCondition::Any=>"any"},"Delay":value.delay_nanoseconds,"MaxAttempts":value.maximum_attempts,"Window":value.window_nanoseconds}));
    let mut task = json!({"ContainerSpec":container,"ForceUpdate":current_force+force_increment,"Networks":spec.network_ids.iter().map(|id|json!({"Target":id})).collect::<Vec<_>>(),"Resources":resources,"Placement":(!spec.placement_constraints.is_empty()).then(||json!({"Constraints":spec.placement_constraints})),"RestartPolicy":restart});
    // As on the Agent, only the protection marker belongs to Citadel here.
    if let Some(labels) = current.and_then(|s| s.pointer("/TaskTemplate/ContainerSpec/Labels"))
        && labels.is_object()
    {
        task["ContainerSpec"]["Labels"] = labels.clone();
    }
    let mode = match spec.scheduling_mode {
        SchedulingMode::Global => json!({"Global":{}}),
        SchedulingMode::Replicated => json!({"Replicated":{"Replicas":spec.replicas}}),
    };
    let update=spec.update_policy.as_ref().map(|value|json!({"Parallelism":value.parallelism,"Delay":value.delay_nanoseconds,"Order":match value.order{citadel_swarm_services::UpdateOrder::StartFirst=>"start-first",_=>"stop-first"},"FailureAction":match value.failure_action{citadel_swarm_services::UpdateFailureAction::Continue=>"continue",citadel_swarm_services::UpdateFailureAction::Rollback=>"rollback",_=>"pause"}}));
    let endpoint = json!({"Mode":"vip","Ports":spec.ports.iter().map(|value|json!({"TargetPort":value.target_port,"PublishedPort":value.published_port,"Protocol":value.protocol.to_ascii_lowercase(),"PublishMode":match value.publish_mode{PortPublishMode::Host=>"host",PortPublishMode::Ingress=>"ingress"}})).collect::<Vec<_>>()});
    let mut result = Map::new();
    result.insert("Name".to_owned(), json!(docker_name));
    result.insert("Labels".to_owned(), json!(labels));
    result.insert("TaskTemplate".to_owned(), task);
    result.insert("Mode".to_owned(), mode);
    result.insert("UpdateConfig".to_owned(), json!(update));
    result.insert("EndpointSpec".to_owned(), endpoint);
    if let Some(value) = current.and_then(|value| value.get("RollbackConfig")) {
        result.insert("RollbackConfig".to_owned(), value.clone());
    }
    citadel_docker::swarm::service_update::sync_task_protection(Value::Object(result))
}

fn proto_spec(
    spec: &SwarmServiceSpec,
    image: &str,
    force_update: i32,
) -> SwarmServiceMutationSpecMessage {
    SwarmServiceMutationSpecMessage {
        image: image.to_owned(),
        scheduling_mode: match spec.scheduling_mode {
            SchedulingMode::Replicated => "Replicated",
            SchedulingMode::Global => "Global",
        }
        .to_owned(),
        replicas: spec.replicas,
        command: spec.command.clone(),
        arguments: spec.arguments.clone(),
        environment: spec.environment.clone(),
        user: spec.user.clone().unwrap_or_default(),
        read_only_root: spec.read_only_root,
        working_directory: spec.working_directory.clone().unwrap_or_default(),
        health_check: spec
            .health_check
            .as_ref()
            .map(|value| SwarmHealthCheckSpecMessage {
                test: value.test.clone(),
                interval_nanoseconds: value.interval_nanoseconds,
                timeout_nanoseconds: value.timeout_nanoseconds,
                retries: value.retries,
                start_period_nanoseconds: value.start_period_nanoseconds,
            }),
        stop_grace_period_nanoseconds: spec.stop_grace_period_nanoseconds,
        ports: spec
            .ports
            .iter()
            .map(|value| SwarmPortSpecMessage {
                target_port: value.target_port,
                published_port: value.published_port,
                protocol: value.protocol.clone(),
                publish_mode: match value.publish_mode {
                    PortPublishMode::Ingress => "Ingress",
                    PortPublishMode::Host => "Host",
                }
                .to_owned(),
            })
            .collect(),
        network_ids: spec.network_ids.clone(),
        mounts: spec
            .mounts
            .iter()
            .map(|value| SwarmMountSpecMessage {
                kind: match value.kind {
                    MountKind::Volume => "Volume",
                    MountKind::Bind => "Bind",
                    MountKind::Tmpfs => "Tmpfs",
                }
                .to_owned(),
                source: value.source.clone(),
                target: value.target.clone(),
                read_only: value.read_only,
            })
            .collect(),
        secrets: spec
            .secrets
            .iter()
            .map(|value| SwarmSecretReferenceSpecMessage {
                id: value.secret_id.clone(),
                name: value.secret_name.clone(),
                target_name: value.target_name.clone(),
            })
            .collect(),
        configs: spec
            .configs
            .iter()
            .map(|value| SwarmConfigReferenceSpecMessage {
                id: value.config_id.clone(),
                name: value.config_name.clone(),
                target_name: value.target_name.clone(),
            })
            .collect(),
        resources: spec
            .resources
            .as_ref()
            .map(|value| SwarmResourceSpecMessage {
                limit_nano_cpus: value.limit_nano_cpus,
                limit_memory_bytes: value.limit_memory_bytes,
                reservation_nano_cpus: value.reservation_nano_cpus,
                reservation_memory_bytes: value.reservation_memory_bytes,
            }),
        placement_constraints: spec.placement_constraints.clone(),
        restart_policy: spec
            .restart_policy
            .as_ref()
            .map(|value| SwarmRestartPolicySpecMessage {
                condition: format!("{:?}", value.condition),
                delay_nanoseconds: value.delay_nanoseconds,
                maximum_attempts: value.maximum_attempts,
                window_nanoseconds: value.window_nanoseconds,
            }),
        update_policy: spec
            .update_policy
            .as_ref()
            .map(|value| SwarmUpdatePolicySpecMessage {
                parallelism: value.parallelism,
                delay_nanoseconds: value.delay_nanoseconds,
                order: format!("{:?}", value.order),
                failure_action: format!("{:?}", value.failure_action),
            }),
        force_update,
    }
}

fn observed_result(
    service: citadel_docker::client::projection::SwarmService,
    warnings: Vec<String>,
    accepted: bool,
) -> RuntimeServiceResult {
    let update_state = service
        .update_status
        .get("State")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let rollout_error = matches!(
        update_state.to_ascii_lowercase().as_str(),
        "paused" | "rollback_paused" | "rollback_completed"
    )
    .then(|| {
        service
            .update_status
            .get("Message")
            .filter(|_| !citadel_docker::swarm::inspection::protected_service(&service.spec))
            .and_then(Value::as_str)
            .unwrap_or("Docker paused the Service rollout.")
            .to_owned()
    });
    let desired = service
        .service_status
        .get("DesiredTasks")
        .and_then(Value::as_i64)
        .or_else(|| {
            service
                .spec
                .pointer("/Mode/Replicated/Replicas")
                .and_then(Value::as_i64)
        })
        .unwrap_or(0);
    let running = service
        .service_status
        .get("RunningTasks")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    RuntimeServiceResult {
        policy_violations: Vec::new(),
        admission_notices: Vec::new(),
        docker_service_id: service.id,
        version_index: i64::try_from(service.version.index).unwrap_or(i64::MAX),
        accepted,
        rollout_complete: rollout_error.is_none()
            && citadel_platforms::jobs::rollout_complete_state(update_state)
            && running >= desired,
        rollout_error: rollout_error.map(explain_failure),
        runtime_hash: citadel_docker::swarm::inspection::runtime_hash(&service.spec),
        applied_digest: service
            .spec
            .pointer("/TaskTemplate/ContainerSpec/Image")
            .and_then(Value::as_str)
            .and_then(extract_digest),
        warnings,
    }
}

fn observed_agent_result(
    service: SwarmServiceMessage,
    runtime_hash: String,
    warnings: Vec<String>,
    accepted: bool,
) -> RuntimeServiceResult {
    let rollout_error = matches!(
        service.update_state.to_ascii_lowercase().as_str(),
        "paused" | "rollback_paused" | "rollback_completed"
    )
    .then(|| {
        if service.update_message.is_empty()
            || service
                .labels
                .contains_key(citadel_primitives::SOPS_ENV_LABEL)
        {
            "Docker paused the Service rollout.".to_owned()
        } else {
            service.update_message
        }
    });
    RuntimeServiceResult {
        policy_violations: Vec::new(),
        admission_notices: Vec::new(),
        docker_service_id: service.id,
        version_index: i64::try_from(service.version_index).unwrap_or(i64::MAX),
        accepted,
        rollout_complete: rollout_error.is_none()
            && citadel_platforms::jobs::rollout_complete_state(&service.update_state)
            && service.running_task_count >= service.desired_task_count
            && !runtime_hash.is_empty()
            && service.runtime_hash == runtime_hash,
        rollout_error: rollout_error.map(explain_failure),
        runtime_hash: service.runtime_hash,
        applied_digest: extract_digest(&service.image),
        warnings,
    }
}

fn extract_digest(value: &str) -> Option<String> {
    value
        .split_once('@')
        .map(|(_, digest)| digest.to_owned())
        .filter(|value| value.starts_with("sha256:"))
}

fn inspection_error(error: citadel_platforms::RuntimeCapabilityError) -> SwarmServiceError {
    use citadel_platforms::RuntimeErrorKind;
    match error.kind {
        RuntimeErrorKind::NotFound => SwarmServiceError::NotFound,
        RuntimeErrorKind::Conflict => SwarmServiceError::Conflict(error.message),
        RuntimeErrorKind::InvalidRequest => SwarmServiceError::Validation(error.message),
        RuntimeErrorKind::PermissionDenied => SwarmServiceError::Forbidden,
        RuntimeErrorKind::Cancelled => SwarmServiceError::Cancelled,
        _ => SwarmServiceError::Runtime(error.message),
    }
}

fn agent_runtime(error: citadel_platforms::RuntimeCapabilityError) -> SwarmServiceError {
    if matches!(
        error.kind,
        citadel_platforms::RuntimeErrorKind::InvalidRequest
            | citadel_platforms::RuntimeErrorKind::Conflict
            | citadel_platforms::RuntimeErrorKind::Authentication
            | citadel_platforms::RuntimeErrorKind::PermissionDenied
    ) {
        SwarmServiceError::RuntimeRejected(explain_failure(error.to_string()))
    } else {
        SwarmServiceError::Runtime(explain_failure(error.to_string()))
    }
}

fn runtime(error: DockerError) -> SwarmServiceError {
    match error {
        DockerError::Api { status, message } if status.is_client_error() => {
            SwarmServiceError::RuntimeRejected(explain_failure(format!(
                "Docker returned HTTP {status}: {message}"
            )))
        }
        error => SwarmServiceError::Runtime(explain_failure(error.to_string())),
    }
}

fn storage(error: impl std::fmt::Display) -> SwarmServiceError {
    SwarmServiceError::Storage(error.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use citadel_swarm_services::{
        RestartCondition, SwarmServiceConfigReference, SwarmServiceImageInfo,
        SwarmServiceRestartPolicy, SwarmServiceSecretReference, UpdateBehavior,
    };

    use super::*;

    #[test]
    fn port_conflicts_preserve_rejection_and_paused_rollout_semantics() {
        let detail =
            "port '8085' is already in use by service 'private-service' as an ingress port";
        let local = runtime(DockerError::Api {
            status: reqwest::StatusCode::BAD_REQUEST,
            message: detail.into(),
        });
        let agent = agent_runtime(citadel_platforms::RuntimeCapabilityError::new(
            citadel_platforms::RuntimeErrorKind::Conflict,
            detail,
            false,
        ));
        let expected = citadel_docker::diagnostics::workload_failure(detail).unwrap();
        for error in [local, agent] {
            assert!(
                matches!(error, SwarmServiceError::RuntimeRejected(reason) if reason == expected)
            );
        }
        let local = observed_result(
            citadel_docker::client::projection::SwarmService {
                update_status: json!({"State":"paused", "Message":detail}),
                ..Default::default()
            },
            vec![],
            true,
        );
        let agent = observed_agent_result(
            SwarmServiceMessage {
                update_state: "paused".into(),
                update_message: detail.into(),
                ..Default::default()
            },
            String::new(),
            vec![],
            true,
        );
        for result in [local, agent] {
            assert!(result.accepted && !result.rollout_complete);
            assert_eq!(result.rollout_error.as_deref(), Some(expected));
        }
    }

    #[test]
    fn local_apply_only_changes_the_task_protection_label() {
        use citadel_primitives::SOPS_ENV_LABEL;
        let mut current = json!({"TaskTemplate":{"ContainerSpec":{"Labels":{"keep":"yes"}}}});
        for protected in [true, false] {
            let mut spec = minimal_spec();
            if protected {
                spec.labels.insert(SOPS_ENV_LABEL.into(), "true".into());
            }
            current = docker_spec(
                &spec,
                "fixture",
                Uuid::now_v7(),
                Uuid::now_v7(),
                "app",
                0,
                Some(&current),
            );
            let labels = &current["TaskTemplate"]["ContainerSpec"]["Labels"];
            assert_eq!(labels["keep"], "yes");
            assert_eq!(labels.get(SOPS_ENV_LABEL).is_some(), protected);
        }
    }

    #[test]
    fn docker_spec_uses_valid_file_defaults_and_restart_condition() {
        let mut spec = minimal_spec();
        spec.read_only_root = true;
        spec.labels.insert(
            citadel_primitives::SOPS_ENV_LABEL.to_owned(),
            "true".to_owned(),
        );
        spec.secrets.push(SwarmServiceSecretReference {
            secret_id: "secret-id".to_owned(),
            secret_name: "secret".to_owned(),
            target_name: "secret.txt".to_owned(),
        });
        spec.configs.push(SwarmServiceConfigReference {
            config_id: "config-id".to_owned(),
            config_name: "config".to_owned(),
            target_name: "config.txt".to_owned(),
        });
        spec.restart_policy = Some(SwarmServiceRestartPolicy {
            condition: RestartCondition::OnFailure,
            delay_nanoseconds: None,
            maximum_attempts: None,
            window_nanoseconds: None,
        });

        let payload = docker_spec(
            &spec,
            "fixture",
            Uuid::now_v7(),
            Uuid::now_v7(),
            "redis:7-alpine",
            0,
            None,
        );

        assert_eq!(
            payload["TaskTemplate"]["ContainerSpec"]["Labels"][citadel_primitives::SOPS_ENV_LABEL],
            "true"
        );
        assert_eq!(
            payload.pointer("/TaskTemplate/ContainerSpec/ReadOnly"),
            Some(&json!(true))
        );
        assert_eq!(
            payload.pointer("/TaskTemplate/RestartPolicy/Condition"),
            Some(&json!("on-failure"))
        );
        for path in [
            "/TaskTemplate/ContainerSpec/Secrets/0/File",
            "/TaskTemplate/ContainerSpec/Configs/0/File",
        ] {
            assert_eq!(payload.pointer(&format!("{path}/UID")), Some(&json!("0")));
            assert_eq!(payload.pointer(&format!("{path}/GID")), Some(&json!("0")));
            assert_eq!(payload.pointer(&format!("{path}/Mode")), Some(&json!(292)));
        }
    }

    fn minimal_spec() -> SwarmServiceSpec {
        SwarmServiceSpec {
            image: SwarmServiceImageInfo::External {
                registry_id: Uuid::now_v7(),
                image_tag: "redis:7-alpine".to_owned(),
                resolved_digest: None,
            },
            update_behavior: UpdateBehavior::Disabled,
            scheduling_mode: SchedulingMode::Replicated,
            replicas: Some(1),
            command: Vec::new(),
            arguments: Vec::new(),
            config_files: None,
            sops: None,
            environment_import: Vec::new(),
            environment: Vec::new(),
            labels: BTreeMap::new(),
            user: None,
            read_only_root: false,
            working_directory: None,
            health_check: None,
            stop_grace_period_nanoseconds: None,
            ports: Vec::new(),
            network_ids: Vec::new(),
            mounts: Vec::new(),
            secrets: Vec::new(),
            configs: Vec::new(),
            resources: None,
            placement_constraints: Vec::new(),
            restart_policy: None,
            update_policy: None,
            webhook: None,
        }
    }
}
