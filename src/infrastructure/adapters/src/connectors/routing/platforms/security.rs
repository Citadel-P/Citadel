use super::runtime::{PlatformRuntimeRouter, Runtime};
use crate::connectors::{
    agent::execution::{AgentExecutionClient, unary},
    containers::ownership::{Owner, owner},
};
use citadel_contracts::citadel::{
    edge::v1::EdgeCommandKind,
    shared_models::v1::{WorkloadObservation, WorkloadObservationRequest},
};
use citadel_platforms::{
    RuntimeCapabilityError, RuntimeErrorKind,
    security::{WorkloadPolicy, scan::*},
};
use futures_util::future::BoxFuture;
use std::collections::BTreeSet;
use tokio_util::sync::CancellationToken;

fn unverified() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Conflict,
        "Could not verify the deployed workload membership.",
        false,
    )
}

impl WorkloadObserver for PlatformRuntimeRouter {
    fn verify_members<'a>(
        &'a self,
        w: &'a ScanClaim,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move {
            let project = w.project.as_deref().ok_or_else(unverified)?;
            let evidence =
                crate::persistence::postgres::stacks::runtime_inventory::project_evidence(
                    &self.pool, w.id, w.platform, project,
                )
                .await
                .map_err(|_| unverified())?;
            let runtime = self.resolve(w.platform, None, true, cancel).await?;
            let mut ids = BTreeSet::new();
            if w.template {
                use citadel_contracts::citadel::swarm::v1::{
                    ListSwarmServicesRequest, ListSwarmServicesResponse,
                };
                use citadel_docker::client::inventory::{map_service, stack_service_filter};
                let request = ListSwarmServicesRequest {
                    max_items: 500,
                    stack_namespace: Some(project.to_owned()),
                };
                let remote = !matches!(runtime, Runtime::Local(_));
                let services = match runtime {
                    Runtime::Local(docker) => docker
                        .list_swarm_services_filtered(Some(&stack_service_filter(project)))
                        .await
                        .map_err(citadel_docker::client::runtime::normalize_docker_error)?
                        .into_iter()
                        .map(map_service)
                        .collect(),
                    Runtime::Agent(agent) => agent.list_service_summaries(request, cancel).await?,
                    Runtime::Edge(edge) => {
                        let response: ListSwarmServicesResponse = unary(
                            &edge.session,
                            EdgeCommandKind::SwarmServiceList,
                            request,
                            cancel,
                        )
                        .await?;
                        response
                            .services
                            .into_iter()
                            .map(crate::connectors::agent::client::map_swarm_service)
                            .collect()
                    }
                };
                if remote && services.len() >= 500 {
                    return Err(unverified());
                }
                for service in services
                    .into_iter()
                    .map(|s| s.normalize_ownership())
                    .filter(|s| s.stack_namespace.as_deref() == Some(project))
                {
                    use citadel_swarm_services::SwarmServiceOwnership::{
                        CitadelStack, DockerStackExternal,
                    };
                    let owned = service.ownership == CitadelStack && service.stack_id == Some(w.id);
                    let imported = matches!(service.ownership, CitadelStack | DockerStackExternal)
                        && evidence.services.contains(&service.id)
                        && owner(&service.labels)
                            .is_ok_and(|o| o == evidence.former_owner.map(Owner::Stack));
                    if !owned && !imported {
                        return Err(unverified());
                    }
                    ids.insert(service.id);
                }
            } else {
                let label = format!("com.docker.compose.project={project}");
                let containers = match runtime {
                    Runtime::Local(docker) => docker
                        .list_containers_filtered(
                            true,
                            Some(&serde_json::json!({"label":[label]}).to_string()),
                        )
                        .await
                        .map_err(citadel_docker::client::runtime::normalize_docker_error)?
                        .into_iter()
                        .map(citadel_docker::client::runtime::map_container)
                        .collect(),
                    Runtime::Agent(agent) => {
                        AgentExecutionClient::Direct(std::sync::Arc::new(agent))
                            .list_containers_by_label(&label, cancel)
                            .await?
                    }
                    Runtime::Edge(edge) => {
                        AgentExecutionClient::Edge(edge.session)
                            .list_containers_by_label(&label, cancel)
                            .await?
                    }
                };
                for c in containers {
                    let actual = owner(&c.labels).map_err(|_| unverified())?;
                    if c.is_system
                        || c.is_swarm_task
                        || (actual != Some(Owner::Stack(w.id))
                            && !(evidence.containers.contains(&c.id)
                                && actual == evidence.former_owner.map(Owner::Stack)))
                    {
                        return Err(unverified());
                    }
                    ids.insert(c.id);
                }
            }
            if ids != w.targets.iter().map(|t| t.id.clone()).collect() {
                return Err(unverified());
            }
            Ok(())
        })
    }
    fn observe<'a>(
        &'a self,
        w: &'a ScanClaim,
        t: &'a ScanTarget,
        policy: WorkloadPolicy,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Observation, RuntimeCapabilityError>> {
        Box::pin(async move {
            let request = WorkloadObservationRequest {
                id: t.id.clone(),
                project: w.project.clone(),
                compose_service: t.service.clone(),
                policy_json: serde_json::to_string(&policy).map_err(|_| unverified())?,
            };
            let runtime = self
                .resolve(w.platform, t.node.as_deref(), true, cancel)
                .await?;
            let session = if let Runtime::Edge(edge) = &runtime {
                Some(edge.session.id)
            } else {
                None
            };
            let result: WorkloadObservation = match runtime {
                Runtime::Local(docker) => {
                    if w.template {
                        docker.observe_service_policy(&request).await?
                    } else {
                        docker.observe_container_policy(&request).await?
                    }
                }
                Runtime::Agent(agent) => agent.observe_policy(request, w.template, cancel).await?,
                Runtime::Edge(edge) => {
                    let r = unary(
                        &edge.session,
                        if w.template {
                            EdgeCommandKind::SwarmObservePolicy
                        } else {
                            EdgeCommandKind::ContainerObservePolicy
                        },
                        request,
                        cancel,
                    )
                    .await?;
                    if edge.session.is_closed() {
                        return Err(unverified());
                    }
                    r
                }
            };
            let right_daemon = match t.node.as_deref() {
                Some(node) => node == result.node_id && !result.daemon_id.is_empty(),
                None => w
                    .daemon
                    .as_deref()
                    .is_some_and(|id| !id.is_empty() && id == result.daemon_id),
            };
            if !right_daemon
                || result.fingerprint.len() != 64
                || !result.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
                || result.id != t.id
                || result.service_version.and_then(|v| i64::try_from(v).ok()) != t.version
                || result.host_deviations.len() > 3
                || result
                    .host_deviations
                    .iter()
                    .any(|m| !matches!(m.as_str(), "HostNetwork" | "HostDevice" | "HostPath"))
                || result.findings.len() > 64
                || result.findings.iter().any(|r| r.len() > 1024)
            {
                return Err(unverified());
            }
            let at = chrono::DateTime::from_timestamp_millis(result.observed_at_ms)
                .ok_or_else(unverified)?;
            if at > chrono::Utc::now() + chrono::Duration::seconds(5)
                || at < chrono::Utc::now() - chrono::Duration::minutes(1)
            {
                return Err(unverified());
            }
            Ok(Observation {
                at,
                host_deviations: result.host_deviations,
                context: format!(
                    "{}:{}:{}",
                    result.daemon_id,
                    result.daemon_generation,
                    session.map(|s| s.to_string()).unwrap_or_default()
                ),
                fingerprint: result.fingerprint,
                complete: result.complete,
                reasons: result.findings,
            })
        })
    }
}
