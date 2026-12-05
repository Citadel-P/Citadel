use citadel_platforms::ContainerInventoryPort;
use citadel_platforms::{RuntimeCapabilityError, RuntimeErrorKind, containers::*};
use citadel_runtime::runtime_metrics::RuntimeWork;
use futures_util::{StreamExt, future::BoxFuture};
use sqlx::PgPool;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

use crate::connectors::agent::client::AgentClient;
use crate::connectors::agent::client::AgentContainerAction;
use crate::connectors::edge::EdgeRegistry;
use citadel_docker::client::DockerClient;

use super::platforms::runtime::PlatformAgentResolver;
use super::platforms::runtime::PlatformRuntimeRouter;
pub(crate) use super::platforms::runtime::Runtime;

#[derive(Clone)]
pub struct ContainerRuntimeRouter {
    pool: PgPool,
    runtime: PlatformRuntimeRouter,
    local_calls: Arc<tokio::sync::Semaphore>,
}

impl ContainerRuntimeRouter {
    pub fn new(
        pool: PgPool,
        docker: DockerClient,
        agent: Option<AgentClient>,
        edge: EdgeRegistry,
    ) -> Self {
        Self {
            runtime: PlatformRuntimeRouter::new(pool.clone(), docker, agent, edge),
            pool,
            local_calls: Arc::new(tokio::sync::Semaphore::new(CONTAINER_IO_CONCURRENCY)),
        }
    }

    pub fn with_agent_resolver(mut self, resolver: Arc<dyn PlatformAgentResolver>) -> Self {
        self.runtime = self.runtime.with_agent_resolver(resolver);
        self
    }

    pub fn runtime_router(&self) -> PlatformRuntimeRouter {
        self.runtime.clone()
    }

    pub fn into_service(
        self,
        tasks: std::sync::Arc<dyn citadel_platforms::containers::ContainerTaskSpawner>,
    ) -> ContainerMutationService {
        ContainerMutationService::new(
            std::sync::Arc::new(
                crate::persistence::postgres::platforms::containers::repository::PostgresContainerRepository::new(
                    self.pool.clone(),
                ),
            ),
            std::sync::Arc::new(self),
            tasks,
        )
    }

    pub(crate) async fn resolve(
        &self,
        target: &ContainerTarget,
        cancellation: &CancellationToken,
    ) -> Result<Runtime<'_>, RuntimeCapabilityError> {
        let _resolve = RuntimeWork::ContainerRuntimeResolve.start();
        self.runtime
            .resolve(
                target.platform_id,
                target.node_id.as_deref(),
                true,
                cancellation,
            )
            .await
    }
}

async fn change_local(
    docker: &DockerClient,
    permits: &tokio::sync::Semaphore,
    id: &str,
    action: ContainerAction,
    deadline_ms: Option<i64>,
) -> Result<(), RuntimeCapabilityError> {
    let deadline = deadline_ms.map(citadel_docker::client::ContainerGrantDeadline::from_unix_ms);
    let _permit = permits.acquire().await.map_err(|_| cancelled())?;
    docker
        .change_container_state_before(id, action, deadline)
        .await
        .map_err(citadel_docker::client::runtime::normalize_docker_error)
}

mod admission;
impl ContainerMutationRuntime for ContainerRuntimeRouter {
    fn mutate<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        target: &'a ContainerTarget,
        action: ContainerAction,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move {
            self.mutate_batch(
                actor,
                None,
                std::slice::from_ref(target),
                action,
                cancellation,
            )
            .await
            .map(|_| ())
            .map_err(|error| match error {
                ContainerBatchError::BeforeDispatch { reason, .. }
                | ContainerBatchError::Uncertain(reason) => reason,
            })
        })
    }
    fn mutate_batch<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        operation_id: Option<uuid::Uuid>,
        targets: &'a [ContainerTarget],
        action: ContainerAction,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<ContainerPolicyFindings>, ContainerBatchError>> {
        Box::pin(async move {
            let _mutation = RuntimeWork::ContainerMutation.start();
            RuntimeWork::ContainerMutation.units(targets.len() as u64);
            let (findings, deadlines) = if matches!(
                action,
                ContainerAction::Start | ContainerAction::Restart | ContainerAction::Unpause
            ) {
                self.check_admission(actor, operation_id, targets, action, cancellation)
                    .await?
            } else {
                Default::default()
            };
            let mut errors = Vec::new();
            for targets in groups(targets).values() {
                let result = tokio::select! { biased; ()=cancellation.cancelled()=>Err(cancelled()), result=self.resolve(targets[0], cancellation)=>result };
                let runtime = match result {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        errors.extend(targets.iter().map(|t| (t.id, copy_error(&error))));
                        continue;
                    }
                };
                let deadlines = &deadlines;
                if let Runtime::Local(runtime) = runtime {
                    // No tasks are spawned; the shared permit also bounds concurrent
                    // operations on this Local daemon, including verification.
                    let local_targets: Vec<_> = targets.iter().map(|t| (*t).clone()).collect();
                    let mut pending = futures_util::stream::iter(local_targets).map(|target| {
                        let id = target.id;
                        let deadline = deadlines.get(&id).copied();
                        async move {
                            let work = change_local(runtime, &self.local_calls, &target.docker_id, action, deadline);
                            let result = tokio::select! { biased; ()=cancellation.cancelled()=>Err(cancelled()), result=work=>result };
                            (id, result)
                        }
                    }).buffer_unordered(CONTAINER_IO_CONCURRENCY);
                    while let Some((id, result)) = pending.next().await {
                        if let Err(error) = result {
                            errors.push((id, error));
                        }
                    }
                } else {
                    let ids: Vec<_> = targets.iter().map(|t| t.docker_id.clone()).collect();
                    let grant_deadlines_ms = targets
                        .iter()
                        .filter_map(|t| deadlines.get(&t.id).map(|d| (t.docker_id.clone(), *d)))
                        .collect();
                    let result =
                        mutate_remote(&runtime, ids, action, grant_deadlines_ms, cancellation)
                            .await;
                    // Protocols return a batch acknowledgement, not per-ID outcomes.
                    // A failed acknowledgement is ambiguous for every member; verify all.
                    if let Err(error) = result {
                        errors.extend(targets.iter().map(|t| (t.id, copy_error(&error))));
                    }
                }
            }
            let unconfirmed = errors.len();
            container_batch_result(errors).map_err(|error| {
                if unconfirmed < targets.len() {
                    let accepted = targets.len() - unconfirmed;
                    tracing::warn!(accepted, unconfirmed, kind=?error.kind, "A container batch partially completed");
                    return ContainerBatchError::Uncertain(RuntimeCapabilityError::new(
                        RuntimeErrorKind::Conflict,
                        format!("The runtime acknowledged {accepted} of {} container commands. The remaining {unconfirmed} could not be confirmed.", targets.len()),
                        false,
                    ));
                }
                ContainerBatchError::Uncertain(error)
            })?;
            Ok(findings)
        })
    }
    fn observe<'a>(
        &'a self,
        target: &'a ContainerTarget,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<String>, RuntimeCapabilityError>> {
        Box::pin(async move {
            let mut results = self
                .observe_batch(std::slice::from_ref(target), cancellation)
                .await;
            if let Some((_, error)) = results.errors.pop() {
                Err(error)
            } else {
                Ok(results.observed.pop().expect("one target observed").state)
            }
        })
    }
    fn observe_batch<'a>(
        &'a self,
        targets: &'a [ContainerTarget],
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, ContainerObservations> {
        Box::pin(async move {
            let mut results = ContainerObservations::default();
            for targets in groups(targets).values() {
                let resolved = tokio::select! { biased; ()=cancellation.cancelled()=>Err(cancelled()), result=self.resolve(targets[0], cancellation)=>result };
                let runtime = match resolved {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        for target in targets {
                            results.push(target, Err(copy_error(&error)));
                        }
                        continue;
                    }
                };
                // Match the sequential completion verification budget. Mutations
                // retain their own bounded concurrency; each outcome is still inspected.
                let raw = futures_util::stream::iter(targets.iter().map(|t| (*t).clone()).collect::<Vec<_>>()).map(|target| {
                    let runtime = &runtime;
                    async move {
                        let _verification = RuntimeWork::ContainerVerification.start();
                        let work = async {
                            let _permit = if matches!(runtime, Runtime::Local(_)) { Some(self.local_calls.acquire().await.map_err(|_| cancelled())?) } else { None };
                            inspect(runtime, &target.docker_id, cancellation).await
                        };
                        let result = tokio::select! { biased; ()=cancellation.cancelled()=>Err(cancelled()), result=work=>result };
                        (target, result)
                    }
                }).buffer_unordered(1).collect::<Vec<_>>().await;
                // Legacy Edge errors lose Docker's 404. A successful list on the
                // exact same session proves absence, once per group, only on failure.
                let present = if raw.iter().any(|(_, result)| result.is_err()) {
                    if let Runtime::Edge(runtime) = &runtime {
                        runtime
                            .list_containers(cancellation)
                            .await
                            .ok()
                            .map(|values| {
                                values
                                    .into_iter()
                                    .map(|v| v.id)
                                    .collect::<std::collections::BTreeSet<_>>()
                            })
                    } else {
                        None
                    }
                } else {
                    None
                };
                for (target, observed) in raw {
                    let state = match observed {
                        Ok((id, state)) if id == target.docker_id && !state.is_empty() => {
                            Ok(Some(state))
                        }
                        Ok(_) => Err(RuntimeCapabilityError::new(
                            RuntimeErrorKind::Remote,
                            "Container inspection returned an invalid identity or state.",
                            false,
                        )),
                        Err(_)
                            if present
                                .as_ref()
                                .is_some_and(|ids| !ids.contains(&target.docker_id)) =>
                        {
                            Ok(None)
                        }
                        Err(error) if error.kind == RuntimeErrorKind::NotFound => Ok(None),
                        Err(error) => Err(error),
                    };
                    results.push(&target, state);
                }
            }
            results
        })
    }
}
fn groups(
    targets: &[ContainerTarget],
) -> std::collections::BTreeMap<(uuid::Uuid, Option<&str>), Vec<&ContainerTarget>> {
    let mut groups = std::collections::BTreeMap::new();
    for target in targets {
        groups
            .entry((target.platform_id, target.node_id.as_deref()))
            .or_insert_with(Vec::new)
            .push(target);
    }
    groups
}
fn copy_error(error: &RuntimeCapabilityError) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(error.kind, error.message.clone(), error.retryable)
}
async fn inspect(
    runtime: &Runtime<'_>,
    id: &str,
    cancellation: &CancellationToken,
) -> Result<(String, String), RuntimeCapabilityError> {
    match runtime {
        Runtime::Local(runtime) => runtime
            .inspect_container(id)
            .await
            .map(|c| (c.id, c.state.status))
            .map_err(citadel_docker::client::runtime::normalize_docker_error),
        Runtime::Agent(runtime) => runtime
            .inspect_container(id, cancellation)
            .await
            .and_then(agent_state),
        Runtime::Edge(runtime) => {
            use citadel_contracts::citadel::{
                containers::v1::InspectContainerRequest, edge::v1::EdgeCommandKind,
            };
            crate::connectors::agent::execution::unary(
                &runtime.session,
                EdgeCommandKind::ContainerInspect,
                InspectContainerRequest {
                    container_id: id.into(),
                    ..Default::default()
                },
                cancellation,
            )
            .await
            .and_then(agent_state)
        }
    }
}
async fn mutate_remote(
    runtime: &Runtime<'_>,
    ids: Vec<String>,
    action: ContainerAction,
    grant_deadlines_ms: std::collections::HashMap<String, i64>,
    cancellation: &CancellationToken,
) -> Result<(), RuntimeCapabilityError> {
    match runtime {
        Runtime::Local(_) => unreachable!(),
        Runtime::Agent(runtime) => match action {
            ContainerAction::Delete(options) => {
                runtime
                    .delete_containers_with_options(&ids, options, cancellation)
                    .await
            }
            _ => {
                runtime
                    .change_containers_state_before(
                        &ids,
                        agent_action(action),
                        grant_deadlines_ms,
                        cancellation,
                    )
                    .await
            }
        },
        Runtime::Edge(runtime) => {
            use citadel_contracts::citadel::{
                containers::v1::{ContainerIds, DeleteContainerRequest},
                edge::v1::EdgeCommandKind as Kind,
            };
            if let ContainerAction::Delete(options) = action {
                crate::connectors::agent::execution::unary::<_, ()>(
                    &runtime.session,
                    Kind::ContainerDelete,
                    DeleteContainerRequest {
                        ids,
                        v: Some(options.v),
                        force: Some(options.force),
                        link: Some(options.link),
                    },
                    cancellation,
                )
                .await
            } else {
                let kind = match action {
                    ContainerAction::Start => Kind::ContainerStart,
                    ContainerAction::Stop => Kind::ContainerStop,
                    ContainerAction::Restart => Kind::ContainerRestart,
                    ContainerAction::Pause => Kind::ContainerPause,
                    ContainerAction::Unpause => Kind::ContainerUnpause,
                    ContainerAction::Delete(_) => unreachable!(),
                };
                crate::connectors::agent::execution::unary::<_, ()>(
                    &runtime.session,
                    kind,
                    ContainerIds {
                        ids,
                        grant_deadlines_ms,
                    },
                    cancellation,
                )
                .await
            }
        }
    }
}

fn agent_action(action: ContainerAction) -> AgentContainerAction {
    match action {
        ContainerAction::Start => AgentContainerAction::Start,
        ContainerAction::Stop => AgentContainerAction::Stop,
        ContainerAction::Restart => AgentContainerAction::Restart,
        ContainerAction::Pause => AgentContainerAction::Pause,
        ContainerAction::Unpause => AgentContainerAction::Unpause,
        ContainerAction::Delete(_) => unreachable!(),
    }
}

fn agent_state(
    response: citadel_contracts::citadel::shared_models::v1::InspectContainerResponse,
) -> Result<(String, String), RuntimeCapabilityError> {
    use citadel_contracts::citadel::shared_models::v1::ContainerStateType;
    let state = response.state.ok_or_else(|| {
        RuntimeCapabilityError::new(
            RuntimeErrorKind::Remote,
            "Container inspection did not include its state.",
            false,
        )
    })?;
    let state = ContainerStateType::try_from(state.status).map_err(|_| {
        RuntimeCapabilityError::new(
            RuntimeErrorKind::Remote,
            "Container inspection returned an invalid state.",
            false,
        )
    })?;
    Ok((response.id, state.as_str_name().to_owned()))
}
fn cancelled() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Cancelled,
        "Container operation cancelled.",
        false,
    )
}

#[cfg(all(test, unix))]
mod deadline_tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn local_restart_cannot_outlive_a_grant_in_the_execution_queue() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("docker.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let daemon = tokio::spawn(async move {
            let (mut connection, _) = listener.accept().await.unwrap();
            let mut input = [0; 2048];
            let length = connection.read(&mut input).await.unwrap();
            assert!(input[..length].starts_with(b"GET /version "));
            let body = r#"{"ApiVersion":"1.49","MinAPIVersion":"1.41"}"#;
            connection
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        let docker = DockerClient::new(path, Duration::from_secs(2)).unwrap();
        let permits = tokio::sync::Semaphore::new(1);
        let held = permits.acquire().await.unwrap();
        tokio::time::pause();
        let work = change_local(
            &docker,
            &permits,
            "target",
            ContainerAction::Restart,
            Some(chrono::Utc::now().timestamp_millis() + 60000),
        );
        tokio::pin!(work);
        assert!(futures_util::poll!(&mut work).is_pending());
        tokio::time::advance(Duration::from_secs(61)).await;
        tokio::time::resume();
        drop(held);
        let error = work.await.unwrap_err();
        assert!(error.message.contains("expired"), "{error:?}");
        daemon.await.unwrap();
    }
}
