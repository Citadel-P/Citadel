use std::time::Duration;

use async_stream::stream;
use citadel_platforms::{RuntimeCapabilityError, RuntimeErrorKind, RuntimeStatsStream};
use citadel_platforms::{
    RuntimeContainerSummary, RuntimePlatformInfo, RuntimeSwarmInfo, RuntimeSwarmPeer,
};
use futures_util::{FutureExt, StreamExt, future::BoxFuture};
use reqwest::StatusCode;
use tokio_util::sync::CancellationToken;

use super::projection::ContainerSummary;
use super::{DockerClient, DockerError};

impl citadel_platforms::PlatformHealthPort for DockerClient {
    fn probe<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => Err(cancelled_error()),
                result = self.ping() => result.map_err(normalize_docker_error),
            }
        })
    }
}

impl citadel_platforms::PlatformInfoPort for DockerClient {
    fn refresh_host_updates<'a>(
        &'a self,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), citadel_platforms::RuntimeCapabilityError>> {
        Box::pin(async move {
            if self.request_host_update_check().await {
                Ok(())
            } else {
                Err(citadel_platforms::RuntimeCapabilityError::new(
                    citadel_platforms::RuntimeErrorKind::Unavailable,
                    citadel_platforms::host_updates::HOST_MONITOR_UNAVAILABLE,
                    false,
                ))
            }
        })
    }

    fn get_info<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimePlatformInfo, RuntimeCapabilityError>> {
        Box::pin(async move {
            self.get_info_with_details(cancellation)
                .await
                .map(|(info, _)| info)
        })
    }
}

impl DockerClient {
    pub async fn get_info_with_details(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<(RuntimePlatformInfo, super::projection::DockerInfo), RuntimeCapabilityError> {
        let value = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(cancelled_error()),
            value = async {
                let info = self.info().await?;
                let version = self.version().await?;
                let negotiated = self.negotiated_version().await?;
                Ok::<_, DockerError>((version, negotiated, info))
            } => value.map_err(normalize_docker_error)?,
        };
        let (version, negotiated, info) = value;
        let details = info.clone();
        let swarm = info.swarm.map(|swarm| RuntimeSwarmInfo {
            node_id: swarm.node_id,
            node_addr: swarm.node_addr,
            local_node_state: swarm.local_node_state,
            control_available: swarm.control_available,
            error: (!swarm.error.trim().is_empty()).then_some(swarm.error),
            remote_managers: swarm
                .remote_managers
                .into_iter()
                .map(|manager| RuntimeSwarmPeer {
                    node_id: manager.node_id,
                    address: manager.address,
                })
                .collect(),
            nodes: swarm.nodes,
            managers: swarm.managers,
            cluster_id: swarm
                .cluster
                .as_ref()
                .map(|cluster| cluster.id.trim().to_owned())
                .filter(|value| !value.is_empty()),
            cluster_created_at: swarm.cluster.and_then(|cluster| {
                chrono::DateTime::parse_from_rfc3339(&cluster.created_at)
                    .ok()
                    .map(|value| value.with_timezone(&chrono::Utc))
            }),
        });
        Ok((
            RuntimePlatformInfo {
                security: info.security,
                host_updates: self.host_update_snapshot().await,
                daemon_id: info.id,
                server_version: version.version,
                operating_system: info.operating_system,
                os_type: info.os_type,
                architecture: info.architecture,
                cpu_count: i64::from(info.cpu_count),
                memory_total: bounded_i64(info.memory_total),
                container_count: bounded_i64(info.containers),
                containers_running: bounded_i64(info.containers_running),
                containers_paused: bounded_i64(info.containers_paused),
                containers_stopped: bounded_i64(info.containers_stopped),
                api_version: negotiated.to_string(),
                minimum_api_version: version.min_api_version,
                agent_version: None,
                swarm,
            },
            details,
        ))
    }
}

impl citadel_platforms::ContainerInventoryPort for DockerClient {
    fn observe_containers<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeContainerSummary>, RuntimeCapabilityError>> {
        Box::pin(async move {
            let containers =
                citadel_platforms::ContainerInventoryPort::list_containers(self, cancellation)
                    .await?;
            let mut containers = futures_util::stream::iter(containers.into_iter().map(
                |mut container| async move {
                    let document = tokio::select! {
                        biased; () = cancellation.cancelled() => return Err(cancelled_error()),
                        result = self.inspect_container_health(&container.id) => result.ok()
                            .filter(|doc| doc.id.as_deref() == Some(container.id.as_str())),
                    };
                    if let Some(doc) = document {
                        container.state = doc.state;
                        container.health = Some(doc.health);
                    }
                    Ok(container)
                },
            ))
            .buffer_unordered(8)
            .collect::<Vec<Result<_, RuntimeCapabilityError>>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
            containers.sort_unstable_by(|a, b| a.id.cmp(&b.id));
            Ok(containers)
        })
    }
    fn list_containers<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeContainerSummary>, RuntimeCapabilityError>> {
        async move {
            let containers = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = self.list_containers(true) => result.map_err(normalize_docker_error)?,
            };
            let mut containers = containers
                .into_iter()
                .map(map_container)
                .collect::<Vec<_>>();
            containers.sort_unstable_by(|left, right| left.id.cmp(&right.id));
            Ok(containers)
        }
        .boxed()
    }
}

impl citadel_platforms::PlatformStatsPort for DockerClient {
    fn stream_stats<'a>(
        &'a self,
        fetch_interval: Duration,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeStatsStream, RuntimeCapabilityError>> {
        async move {
            if fetch_interval.is_zero() {
                return Err(RuntimeCapabilityError::new(
                    RuntimeErrorKind::InvalidRequest,
                    "the local stats interval must be greater than zero",
                    false,
                ));
            }
            let client = self.clone();
            let cancellation = cancellation.clone();
            Ok(Box::pin(stream! {
                let mut interval = tokio::time::interval(fetch_interval);
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        biased;
                        () = cancellation.cancelled() => break,
                        _ = interval.tick() => {}
                    }
                    let result = tokio::select! {
                        biased;
                        () = cancellation.cancelled() => break,
                        result = client.info() => result,
                    };
                    match result {
                        Ok(info) => {
                            let sample = tokio::select! {
                                () = cancellation.cancelled() => break,
                                sample = client.platform_stats_from_info(info) => sample,
                            };
                            yield sample;
                        },
                        Err(error) => {
                            yield Err(normalize_docker_error(error));
                            break;
                        }
                    }
                }
            }) as RuntimeStatsStream)
        }
        .boxed()
    }
}

pub fn map_container(container: ContainerSummary) -> RuntimeContainerSummary {
    let is_swarm_task = container.labels.contains_key("com.docker.swarm.task.id");
    let stack = container
        .labels
        .get("com.docker.compose.project")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .or_else(|| {
            is_swarm_task
                .then(|| container.labels.get("com.docker.stack.namespace"))
                .flatten()
                .filter(|value| !value.trim().is_empty())
                .cloned()
        });
    let is_system = container
        .labels
        .get("com.citadel.system")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));
    let system_role = is_system
        .then(|| container.labels.get("com.citadel.system-role"))
        .flatten()
        .cloned();
    let has_citadel_ownership_labels = container.labels.keys().any(|key| {
        key.get(..12)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("com.citadel."))
            || key
                .get(..10)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("x-citadel."))
    });
    RuntimeContainerSummary {
        health: None,
        mounts: container.mounts,
        network_ids: container.network_ids,
        stack,
        is_system,
        system_role,
        has_citadel_ownership_labels,
        is_swarm_task,
        id: container.id,
        name: container
            .names
            .first()
            .map_or_else(String::new, |name| name.trim_start_matches('/').to_owned()),
        image: container.image,
        image_id: container.image_id,
        created: container.created,
        state: container.state.to_ascii_lowercase(),
        status: container.status,
        labels: container.labels.into_iter().collect(),
        ports: crate::containers::ports::normalize(container.ports),
    }
}

fn bounded_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(super) fn cancelled_error() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(RuntimeErrorKind::Cancelled, "Docker call cancelled", false)
}

pub fn normalize_docker_error(error: DockerError) -> RuntimeCapabilityError {
    normalize_error_ref(&error)
}

pub(super) fn daemon_message(body: &str) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(body).ok()?;
    value["message"]
        .as_str()
        .filter(|message| !message.trim().is_empty())
        .map(str::to_owned)
}

fn normalize_error_ref(error: &DockerError) -> RuntimeCapabilityError {
    let (kind, retryable) = match error {
        DockerError::Shared(shared) => return normalize_error_ref(shared),
        DockerError::Transport(transport) if transport.is_timeout() => {
            (RuntimeErrorKind::Timeout, true)
        }
        DockerError::Transport(transport) if transport.is_connect() => {
            (RuntimeErrorKind::Unavailable, true)
        }
        DockerError::Api { status, .. } if *status == StatusCode::NOT_FOUND => {
            (RuntimeErrorKind::NotFound, false)
        }
        DockerError::Api { status, .. } if *status == StatusCode::CONFLICT => {
            (RuntimeErrorKind::Conflict, false)
        }
        DockerError::Api { status, .. } if *status == StatusCode::UNAUTHORIZED => {
            (RuntimeErrorKind::Authentication, false)
        }
        DockerError::Api { status, .. } if *status == StatusCode::FORBIDDEN => {
            (RuntimeErrorKind::PermissionDenied, false)
        }
        DockerError::Api { status, .. } if matches!(status.as_u16(), 413 | 429) => {
            (RuntimeErrorKind::ResourceExhausted, false)
        }
        DockerError::Api { status, .. } if status.is_client_error() => {
            (RuntimeErrorKind::InvalidRequest, false)
        }
        DockerError::Api { status, .. } if status.is_server_error() => {
            (RuntimeErrorKind::Unavailable, true)
        }
        DockerError::UnsupportedPlatform
        | DockerError::InvalidEndpoint(_)
        | DockerError::InvalidVersion(_)
        | DockerError::IncompatibleVersion { .. }
        | DockerError::InvalidPing(_)
        | DockerError::InvalidIdentifier => (RuntimeErrorKind::InvalidRequest, false),
        DockerError::ResponseTooLarge { .. } | DockerError::StreamItemTooLarge { .. } => {
            (RuntimeErrorKind::ResourceExhausted, false)
        }
        DockerError::Transport(_) | DockerError::ProtocolIo(_) | DockerError::InvalidJson(_) => {
            (RuntimeErrorKind::Remote, false)
        }
        DockerError::Api { .. } => (RuntimeErrorKind::Remote, false),
    };
    let message = match error {
        DockerError::Transport(error) if error.is_timeout() => "Docker request timed out".into(),
        DockerError::Api { message, .. } => {
            daemon_message(message).unwrap_or_else(|| "Docker rejected the operation".into())
        }
        other => other.to_string(),
    };
    RuntimeCapabilityError::new(kind, message, retryable)
}

impl DockerClient {
    pub(super) async fn read_host_disk(
        &self,
        docker_root: &str,
    ) -> Option<citadel_platforms::HostDiskUsage> {
        let _iteration = citadel_runtime::runtime_metrics::RuntimeWork::HostDisk.start();
        let provider = self.host_disk.clone();
        let docker_root = docker_root.to_owned();
        tokio::task::spawn_blocking(move || provider.read(&docker_root))
            .await
            .ok()
            .flatten()
    }

    pub async fn host_disk_usage(&self) -> Option<citadel_platforms::HostDiskUsage> {
        let info = self.info().await.ok()?;
        self.read_host_disk(&info.docker_root_dir).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn maps_docker_failures_without_retrying_client_errors() {
        let not_found = normalize_docker_error(DockerError::Api {
            status: StatusCode::NOT_FOUND,
            message: "missing".to_owned(),
        });
        assert_eq!(not_found.kind, RuntimeErrorKind::NotFound);
        assert!(!not_found.retryable);

        let unavailable = normalize_docker_error(DockerError::Api {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: "offline".to_owned(),
        });
        assert_eq!(unavailable.kind, RuntimeErrorKind::Unavailable);
        assert!(unavailable.retryable);
    }

    #[test]
    fn container_mapping_matches_citadel_ownership_and_swarm_grouping_rules() {
        let container = map_container(ContainerSummary {
            id: "container-1".to_owned(),
            names: vec!["/web.1.task".to_owned()],
            state: "RUNNING".to_owned(),
            ports: serde_json::json!([{"PrivatePort": 80, "PublicPort": 8080, "Type": "tcp", "IP": "0.0.0.0"}]),
            labels: HashMap::from([
                ("com.docker.swarm.task.id".to_owned(), "task-1".to_owned()),
                ("com.docker.stack.namespace".to_owned(), "demo".to_owned()),
                ("com.citadel.system".to_owned(), "TRUE".to_owned()),
                (
                    "com.citadel.system-role".to_owned(),
                    "node-agent".to_owned(),
                ),
            ]),
            ..Default::default()
        });

        assert_eq!(container.name, "web.1.task");
        assert_eq!(container.state, "running");
        assert_eq!(
            container.ports,
            serde_json::json!({"80/tcp": [{"hostIP": "0.0.0.0", "hostPort": "8080"}]})
        );
        assert_eq!(container.stack.as_deref(), Some("demo"));
        assert!(container.is_swarm_task);
        assert!(container.is_system);
        assert_eq!(container.system_role.as_deref(), Some("node-agent"));
        assert!(container.has_citadel_ownership_labels);
    }

    #[test]
    fn inventory_mounts_preserve_empty_and_unobserved_states() {
        for mounts in [
            None,
            Some(serde_json::json!([])),
            Some(
                serde_json::json!([{"Type":"volume","Name":"data"},{"Type":"bind","Source":"/srv/app"}]),
            ),
        ] {
            let container = map_container(ContainerSummary {
                mounts: mounts.clone(),
                ..Default::default()
            });
            assert_eq!(container.mounts, mounts);
        }
    }

    #[test]
    fn legacy_ownership_labels_remain_visible_during_migration() {
        let container = map_container(ContainerSummary {
            labels: HashMap::from([("X-Citadel.Owner".to_owned(), "legacy".to_owned())]),
            ..Default::default()
        });

        assert!(container.has_citadel_ownership_labels);
    }
}

/// Compatibility fallback for an event summary with no image identity.
pub fn container_observation(
    mut document: serde_json::Value,
) -> Result<RuntimeContainerSummary, serde_json::Error> {
    let health = super::container_health::observation(&document);
    let ports = document
        .pointer_mut("/NetworkSettings/Ports")
        .map(serde_json::Value::take)
        .unwrap_or_default();
    let mounts = document.get_mut("Mounts").map(serde_json::Value::take);
    let inspected: super::projection::ContainerInspect = serde_json::from_value(document)?;
    let mut observation = map_container(ContainerSummary {
        network_ids: Vec::new(),
        mounts,
        id: inspected.id,
        names: vec![inspected.name],
        image_id: if inspected.image.is_empty() {
            inspected.config.image.clone()
        } else {
            inspected.image
        },
        image: inspected.config.image,
        created: chrono::DateTime::parse_from_rfc3339(&inspected.created)
            .map_or(0, |time| time.timestamp()),
        labels: inspected.config.labels,
        state: inspected.state.status,
        status: String::new(),
        ports,
    });
    observation.health = Some(health);
    Ok(observation)
}

/// Count the containers exposed by
/// ContainerList; Docker Desktop /info totals can disagree with this visible list.
#[derive(Clone, Copy, Default)]
pub(super) struct ContainerCounts {
    pub(super) total: i64,
    pub(super) running: i64,
    pub(super) paused: i64,
    pub(super) stopped: i64,
}
impl ContainerCounts {
    pub(super) fn from_list(containers: &[ContainerSummary]) -> Self {
        let mut counts = Self {
            total: i64::try_from(containers.len()).unwrap_or(i64::MAX),
            ..Self::default()
        };
        for container in containers {
            match container.state.as_str() {
                "running" => counts.running += 1,
                "paused" => counts.paused += 1,
                "exited" => counts.stopped += 1,
                _ => {}
            }
        }
        counts
    }
}
