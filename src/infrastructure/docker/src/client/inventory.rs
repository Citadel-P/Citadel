use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use citadel_platforms::ContainerStatsPort;
use citadel_platforms::{
    RuntimeCapabilityError, RuntimeContainerStat, RuntimeImageSummary, RuntimeNetworkSummary,
    RuntimeSwarmConfig, RuntimeSwarmNode, RuntimeSwarmSecret, RuntimeSwarmService,
    RuntimeSwarmTask, RuntimeVolumeSummary,
};
use futures_util::{FutureExt, future::BoxFuture};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::DockerClient;
use super::projection::{
    ContainerStats, DockerNetwork, DockerVolume, ImageSummary, SwarmConfig, SwarmNode, SwarmSecret,
    SwarmService, SwarmTask,
};
use super::runtime::{cancelled_error, normalize_docker_error};

impl citadel_platforms::ImageInventoryPort for DockerClient {
    fn list_images<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeImageSummary>, RuntimeCapabilityError>> {
        async move {
            let values = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = self.list_image_models_with_usage() => result.map_err(normalize_docker_error)?,
            };
            values.into_iter().map(|value| {
                ImageSummary::try_from(value).map(map_image).map_err(normalize_docker_error)
            }).collect()
        }
        .boxed()
    }
}

impl citadel_platforms::NetworkInventoryPort for DockerClient {
    fn list_network_topology<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeNetworkSummary>, RuntimeCapabilityError>> {
        async move {
            let values = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = DockerClient::list_networks(self) => result.map_err(normalize_docker_error)?,
            };
            Ok(values.into_iter().map(map_network).collect())
        }.boxed()
    }

    fn list_networks<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeNetworkSummary>, RuntimeCapabilityError>> {
        async move {
            let (mut values, containers) = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = async {tokio::try_join!(DockerClient::list_networks(self),self.list_container_models(Some(true),None,None,None))} => result.map_err(normalize_docker_error)?,
            };
            super::populate_network_attachments(&mut values, &containers);
            let mut usage=std::collections::HashMap::<String,usize>::new();
            for container in containers {
                for (name,endpoint) in container.network_settings.into_iter().flat_map(|n|n.networks.unwrap_or_default()) {
                    let id=endpoint.network_id.filter(|id|!id.is_empty()).unwrap_or(name);
                    *usage.entry(id).or_default()+=1;
                }
            }
            Ok(values.into_iter().map(|v| {let mut network=map_network(v);network.container_count=network.container_count.max(usage.get(&network.id).or_else(||usage.get(&network.name)).copied().unwrap_or_default());network}).collect())
        }
        .boxed()
    }
}

impl citadel_platforms::NetworkObservationPort for DockerClient {
    fn inspect_network<'a>(
        &'a self,
        id: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeNetworkSummary, RuntimeCapabilityError>> {
        async move {
            let value = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = DockerClient::inspect_network(self, id) => result.map_err(normalize_docker_error)?,
            };
            Ok(map_network(value))
        }
        .boxed()
    }
}

impl citadel_platforms::VolumeInventoryPort for DockerClient {
    fn list_volume_names<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<String>, RuntimeCapabilityError>> {
        Box::pin(async move {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => Err(cancelled_error()),
                result = self.list_volume_names_filtered(None) => result.map_err(normalize_docker_error),
            }
        })
    }

    fn list_volumes<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeVolumeSummary>, RuntimeCapabilityError>> {
        async move {
            let values = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = DockerClient::list_volumes(self) => result.map_err(normalize_docker_error)?,
            };
            Ok(values.into_iter().map(map_volume).collect())
        }
        .boxed()
    }
}

impl citadel_platforms::VolumeObservationPort for DockerClient {
    fn observe_volume<'a>(
        &'a self,
        name: &'a str,
        observation: citadel_platforms::VolumeObservation,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeVolumeSummary, RuntimeCapabilityError>> {
        async move {
            if observation != citadel_platforms::VolumeObservation::Details {
                return tokio::select! {
                    biased;
                    () = cancellation.cancelled() => Err(cancelled_error()),
                    value = DockerClient::observe_volume(self,name,observation) => value.map(map_volume).map_err(normalize_docker_error),
                };
            }
            let (value, containers) = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = self.volume_details(name) => result.map_err(normalize_docker_error)?,
            };
            let mut volume = map_volume(value);
            volume.in_use |= !containers.is_empty();
            volume.containers = containers.into_iter().map(|c| {
                let networks = c.network_settings.as_ref().and_then(|n| n.networks.as_ref())
                    .into_iter().flatten().map(|(name, endpoint)| {
                        (name.clone(), endpoint.network_id.as_ref().filter(|id| !id.is_empty()).unwrap_or(name).clone())
                    }).collect::<BTreeMap<_, _>>();
                use citadel_docker_api::models::container_summary::State;
                let state = match c.state {
                    Some(State::Created) => "Created", Some(State::Running) => "Running",
                    Some(State::Paused) => "Paused", Some(State::Restarting) => "Restarting",
                    Some(State::Removing) => "Removing", Some(State::Dead) => "Dead",
                    Some(State::Exited) | None => "Exited",
                };
                Ok(serde_json::json!({
                    "id": c.id.unwrap_or_default(), "name": c.names.unwrap_or_default().into_iter().next().unwrap_or_default(),
                    "image": c.image.unwrap_or_default(), "imageId": c.image_id.unwrap_or_default(),
                    "state": state, "networks": networks,
                    "ports": crate::containers::ports::normalize(serde_json::to_value(c.ports).map_err(super::DockerError::from).map_err(normalize_docker_error)?),
                }))
            }).collect::<Result<Vec<_>, RuntimeCapabilityError>>()?;
            Ok(volume)
        }
        .boxed()
    }
}

impl citadel_platforms::SwarmInventoryPort for DockerClient {
    fn list_swarm_nodes<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeSwarmNode>, RuntimeCapabilityError>> {
        async move {
            let values = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = DockerClient::list_swarm_nodes(self) => result.map_err(normalize_docker_error)?,
            };
            Ok(values.into_iter().map(map_node).collect())
        }
        .boxed()
    }

    fn list_swarm_services<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeSwarmService>, RuntimeCapabilityError>> {
        async move {
            let values = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = DockerClient::list_swarm_services(self) => result.map_err(normalize_docker_error)?,
            };
            Ok(values.into_iter().map(map_service).collect())
        }
        .boxed()
    }

    fn list_swarm_tasks<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeSwarmTask>, RuntimeCapabilityError>> {
        async move {
            let values = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = DockerClient::list_swarm_tasks(self) => result.map_err(normalize_docker_error)?,
            };
            Ok(values.into_iter().map(map_task).collect())
        }
        .boxed()
    }

    fn list_swarm_configs<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeSwarmConfig>, RuntimeCapabilityError>> {
        async move {
            let values = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = DockerClient::list_swarm_configs(self) => result.map_err(normalize_docker_error)?,
            };
            Ok(values.into_iter().map(map_config).collect())
        }
        .boxed()
    }

    fn list_swarm_secrets<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeSwarmSecret>, RuntimeCapabilityError>> {
        async move {
            let values = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(cancelled_error()),
                result = DockerClient::list_swarm_secrets(self) => result.map_err(normalize_docker_error)?,
            };
            Ok(values.into_iter().map(map_secret).collect())
        }
        .boxed()
    }
}

impl DockerClient {
    pub async fn sample_container_stats(
        &self,
        id: &str,
        cancellation: &CancellationToken,
    ) -> Result<RuntimeContainerStat, RuntimeCapabilityError> {
        let value = self.read_sample(id, false, cancellation).await?;
        Ok(map_container_stat(id, value))
    }

    pub(super) async fn read_sample(
        &self,
        id: &str,
        one_shot: bool,
        cancellation: &CancellationToken,
    ) -> Result<ContainerStats, RuntimeCapabilityError> {
        tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(cancelled_error()),
            result = self.read_container_stats(id, one_shot) => result,
        }
        .map_err(|error| {
            let error = normalize_docker_error(error);
            if matches!(
                error.kind,
                citadel_platforms::RuntimeErrorKind::NotFound
                    | citadel_platforms::RuntimeErrorKind::Conflict
                    | citadel_platforms::RuntimeErrorKind::Cancelled
            ) {
                tracing::debug!(docker_container_id = id, error_kind = ?error.kind,
                    retryable = error.retryable, %error, "Container statistics sample skipped");
            } else {
                tracing::warn!(docker_container_id = id, error_kind = ?error.kind,
                    retryable = error.retryable, %error, "Container statistics sample failed");
            }
            error
        })
    }
}

impl ContainerStatsPort for DockerClient {
    fn sample_container_stats<'a>(
        &'a self,
        id: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeContainerStat, RuntimeCapabilityError>> {
        async move { DockerClient::sample_container_stats(self, id, cancellation).await }.boxed()
    }
}

pub(super) fn map_container_stat(id: &str, value: ContainerStats) -> RuntimeContainerStat {
    let usage = value
        .memory_stats
        .usage
        .or(value.memory_stats.privateworkingset)
        .unwrap_or_default();
    // Match Docker's working set: subtract inactive file cache only. Keep
    // that same excluded amount as Cache so the two components do not overlap.
    // Ignore inconsistent counters, following Docker's v1 then v2 fallback.
    let inactive_cache = value
        .memory_stats
        .stats
        .get("total_inactive_file")
        .filter(|&&cache| cache < usage)
        .or_else(|| {
            value
                .memory_stats
                .stats
                .get("inactive_file")
                .filter(|&&cache| cache < usage)
        })
        .copied();
    let memory_cache = inactive_cache.unwrap_or_default();
    // File LRU counters exclude tmpfs/shared memory. Do not subtract `file`,
    // which includes those allocations, or fabricate a split if counters disagree.
    let memory_active_cache = value
        .memory_stats
        .stats
        .get("total_active_file")
        .or_else(|| value.memory_stats.stats.get("active_file"))
        .filter(|&&active| inactive_cache.is_some() && active <= usage.saturating_sub(memory_cache))
        .map(|&active| active as f64);
    let cpu_delta = value
        .cpu_stats
        .cpu_usage
        .total_usage
        .saturating_sub(value.precpu_stats.cpu_usage.total_usage);
    let system_delta = value
        .cpu_stats
        .system_cpu_usage
        .saturating_sub(value.precpu_stats.system_cpu_usage);
    let cpu_count = if value.cpu_stats.online_cpus > 0 {
        value.cpu_stats.online_cpus as usize
    } else {
        value.cpu_stats.cpu_usage.percpu_usage.len().max(1)
    };
    let cpu_usage = if cpu_delta == 0 || system_delta == 0 {
        0.0
    } else {
        ((cpu_delta as f64 / system_delta as f64) * cpu_count as f64 * 10_000.0).round() / 100.0
    };
    let (rx_bytes, tx_bytes) = value.networks.values().fold((0_u64, 0_u64), |total, item| {
        (
            total.0.saturating_add(item.rx_bytes),
            total.1.saturating_add(item.tx_bytes),
        )
    });
    let block_bytes = value
        .blkio_stats
        .as_ref()
        .and_then(|stats| stats.io_service_bytes_recursive.as_ref())
        .map(|entries| {
            entries.iter().fold((0_u64, 0_u64), |(read, write), entry| {
                match (entry.op.as_deref(), entry.value) {
                    (Some("Read" | "read"), Some(bytes)) => (read.saturating_add(bytes), write),
                    (Some("Write" | "write"), Some(bytes)) => (read, write.saturating_add(bytes)),
                    _ => (read, write),
                }
            })
        });
    RuntimeContainerStat {
        docker_container_id: id.to_owned(),
        memory_active: usage.saturating_sub(memory_cache) as f64,
        memory_cache: memory_cache as f64,
        memory_active_cache,
        cpu_usage,
        memory_limit: value.memory_stats.limit as f64,
        rx_bytes: rx_bytes as f64,
        tx_bytes: tx_bytes as f64,
        block_read_bytes: block_bytes.map(|bytes| bytes.0 as f64),
        block_write_bytes: block_bytes.map(|bytes| bytes.1 as f64),
        created: Utc::now().timestamp(),
    }
}

fn map_image(value: ImageSummary) -> RuntimeImageSummary {
    RuntimeImageSummary {
        id: value.id,
        repo_tags: value.repo_tags,
        repo_digests: value.repo_digests,
        created: value.created,
        size: value.size,
        containers: value.containers,
    }
}

fn map_network(value: DockerNetwork) -> RuntimeNetworkSummary {
    RuntimeNetworkSummary {
        id: value.id,
        name: value.name,
        created: value.created,
        driver: value.driver,
        scope: value.scope,
        enable_ipv4: value.enable_ipv4,
        enable_ipv6: value.enable_ipv6,
        internal: value.internal,
        attachable: value.attachable,
        ingress: value.ingress,
        config_only: value.config_only,
        config_from: value
            .config_from
            .as_ref()
            .and_then(|item| string(item, &["Network"])),
        ipam: value.ipam,
        options: value.options.into_iter().collect(),
        labels: value.labels.into_iter().collect(),
        container_count: value.containers.len(),
        containers: value.containers.into_iter().collect(),
        peers: value.peers,
    }
}

pub fn map_volume(value: DockerVolume) -> RuntimeVolumeSummary {
    RuntimeVolumeSummary {
        is_system: value.is_system,
        content_access_allowed: value.content_access_allowed,
        name: value.name,
        in_use: value
            .usage_data
            .as_ref()
            .and_then(|usage| usage.get("RefCount"))
            .and_then(Value::as_i64)
            .is_some_and(|count| count > 0),
        scope: value.scope,
        driver: value.driver,
        mountpoint: value.mountpoint,
        created_at: value.created_at,
        cluster_volume: value.cluster_volume,
        usage_data: value.usage_data,
        status: value.status.into_iter().collect(),
        labels: value.labels.into_iter().collect(),
        options: value.options.into_iter().collect(),
        containers: Vec::new(),
    }
}

pub fn map_node(value: SwarmNode) -> RuntimeSwarmNode {
    RuntimeSwarmNode {
        id: value.id,
        version_index: bounded_i64(value.version.index),
        hostname: string_or_default(&value.description, &["Hostname"]),
        role: swarm_node_enum(string_or_default(&value.spec, &["Role"])),
        is_leader: boolean(&value.manager_status, &["Leader"]),
        reachability: swarm_node_enum(string_or_default(&value.manager_status, &["Reachability"])),
        status: swarm_node_enum(string_or_default(&value.status, &["State"])),
        status_message: string(&value.status, &["Message"]),
        availability: swarm_node_enum(string_or_default(&value.spec, &["Availability"])),
        engine_version: string_or_default(&value.description, &["Engine", "EngineVersion"]),
        operating_system: string_or_default(&value.description, &["Platform", "OS"]),
        architecture: string_or_default(&value.description, &["Platform", "Architecture"]),
        address: string_or_default(&value.status, &["Addr"]),
        labels: object_map(&value.spec, &["Labels"]),
        created_at: timestamp(&value.created_at),
        updated_at: timestamp(&value.updated_at),
    }
}

fn swarm_node_enum(value: String) -> String {
    if let Some(known) = [
        "Manager",
        "Worker",
        "Reachable",
        "Unreachable",
        "Unknown",
        "Ready",
        "Down",
        "Disconnected",
        "Active",
        "Pause",
        "Drain",
    ]
    .into_iter()
    .find(|known| known.eq_ignore_ascii_case(&value))
    {
        known.to_owned()
    } else {
        value
    }
}

fn resource_mounts(
    spec: &Value,
    kind: &str,
    id_key: &str,
) -> Vec<citadel_platforms::RuntimeSwarmResourceMount> {
    spec.pointer(&format!("/TaskTemplate/ContainerSpec/{kind}"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|reference| {
            Some(citadel_platforms::RuntimeSwarmResourceMount {
                resource_id: reference.get(id_key)?.as_str()?.to_owned(),
                target_name: reference.pointer("/File/Name")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

pub fn stack_service_filter(project: &str) -> String {
    serde_json::json!({"label":[format!("com.docker.stack.namespace={project}")]}).to_string()
}

pub fn map_service(value: SwarmService) -> RuntimeSwarmService {
    let mode = value
        .spec
        .get("Mode")
        .and_then(Value::as_object)
        .and_then(|mode| mode.keys().next())
        .cloned()
        .unwrap_or_default();
    RuntimeSwarmService {
        id: value.id,
        version_index: bounded_i64(value.version.index),
        name: string_or_default(&value.spec, &["Name"]),
        mode,
        image: string_or_default(&value.spec, &["TaskTemplate", "ContainerSpec", "Image"]),
        running_task_count: bounded_i32(unsigned(&value.service_status, &["RunningTasks"])),
        desired_task_count: bounded_i32(unsigned(&value.service_status, &["DesiredTasks"])),
        update_state: string_or_default(&value.update_status, &["State"]),
        update_message: string(&value.update_status, &["Message"]),
        ports: port_strings(&value.endpoint),
        network_ids: crate::swarm::inspection::service_network_ids(&value.spec, &value.endpoint),
        secret_ids: string_array(
            &value.spec,
            &["TaskTemplate", "ContainerSpec", "Secrets"],
            "SecretID",
        ),
        config_ids: string_array(
            &value.spec,
            &["TaskTemplate", "ContainerSpec", "Configs"],
            "ConfigID",
        ),
        secret_mounts: resource_mounts(&value.spec, "Secrets", "SecretID"),
        config_mounts: resource_mounts(&value.spec, "Configs", "ConfigID"),
        labels: object_map(&value.spec, &["Labels"]),
        stack_namespace: string(&value.spec, &["Labels", "com.docker.stack.namespace"]),
        ownership: Default::default(),
        ownership_diagnostic: None,
        swarm_service_id: None,
        stack_id: None,
        force_update: signed(&value.spec, &["TaskTemplate", "ForceUpdate"]),
        runtime_hash: crate::swarm::inspection::runtime_hash(&value.spec),
        legacy_runtime_hash: Some(crate::swarm::runtime_hash::legacy_hash(&value.spec)),
        created_at: timestamp(&value.created_at),
        updated_at: timestamp(&value.updated_at),
    }
    .normalize_ownership()
}

impl citadel_platforms::SwarmTaskRuntimePort for DockerClient {
    fn inspect_task<'a>(
        &'a self,
        id: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeSwarmTask, RuntimeCapabilityError>> {
        async move {
            tokio::select! {biased;
                ()=cancellation.cancelled()=>Err(cancelled_error()),
                result=self.inspect_swarm_task(id)=>result.map(map_task).map_err(normalize_docker_error),
            }
        }.boxed()
    }
}

fn map_task(value: SwarmTask) -> RuntimeSwarmTask {
    RuntimeSwarmTask {
        id: value.id,
        version_index: bounded_i64(value.version.index),
        name: value.name,
        service_id: value.service_id,
        slot: value.slot,
        node_id: value.node_id,
        desired_state: value.desired_state,
        state: string_or_default(&value.status, &["State"]),
        status_message: string(&value.status, &["Message"]),
        error: string(&value.status, &["Err"]).filter(|value| !value.is_empty()),
        image: string_or_default(&value.spec, &["ContainerSpec", "Image"]),
        ports: Vec::new(),
        container_id: string(&value.status, &["ContainerStatus", "ContainerID"])
            .filter(|value| !value.is_empty()),
        status_timestamp: string(&value.status, &["Timestamp"]).and_then(|value| timestamp(&value)),
        created_at: timestamp(&value.created_at),
        updated_at: timestamp(&value.updated_at),
    }
}

fn map_config(value: SwarmConfig) -> RuntimeSwarmConfig {
    RuntimeSwarmConfig {
        id: value.id,
        version_index: bounded_i64(value.version.index),
        name: string_or_default(&value.spec, &["Name"]),
        templating_driver: string(&value.spec, &["Templating", "Name"]),
        labels: object_map(&value.spec, &["Labels"]),
        created_at: timestamp(&value.created_at),
        updated_at: timestamp(&value.updated_at),
    }
}

fn map_secret(value: SwarmSecret) -> RuntimeSwarmSecret {
    RuntimeSwarmSecret {
        id: value.id,
        version_index: bounded_i64(value.version.index),
        name: string_or_default(&value.spec, &["Name"]),
        driver: string(&value.spec, &["Driver", "Name"]),
        labels: object_map(&value.spec, &["Labels"]),
        created_at: timestamp(&value.created_at),
        updated_at: timestamp(&value.updated_at),
    }
}

fn at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |current, key| current.get(key))
}

fn string(value: &Value, path: &[&str]) -> Option<String> {
    at(value, path).and_then(Value::as_str).map(str::to_owned)
}

fn string_or_default(value: &Value, path: &[&str]) -> String {
    string(value, path).unwrap_or_default()
}

fn boolean(value: &Value, path: &[&str]) -> bool {
    at(value, path).and_then(Value::as_bool).unwrap_or(false)
}

fn unsigned(value: &Value, path: &[&str]) -> u64 {
    at(value, path).and_then(Value::as_u64).unwrap_or_default()
}

fn signed(value: &Value, path: &[&str]) -> i64 {
    at(value, path).and_then(Value::as_i64).unwrap_or_default()
}

fn object_map(value: &Value, path: &[&str]) -> BTreeMap<String, String> {
    at(value, path)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_owned())))
        .collect()
}

fn string_array(value: &Value, path: &[&str], field: &str) -> Vec<String> {
    at(value, path)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| value.get(field).and_then(Value::as_str).map(str::to_owned))
        .collect()
}

fn port_strings(endpoint: &Value) -> Vec<String> {
    endpoint
        .get("Ports")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|port| {
            let target = port
                .get("TargetPort")
                .and_then(Value::as_u64)
                .unwrap_or_default();
            let published = port
                .get("PublishedPort")
                .and_then(Value::as_u64)
                .unwrap_or_default();
            let protocol = port
                .get("Protocol")
                .and_then(Value::as_str)
                .unwrap_or("tcp");
            if published == 0 {
                format!("{target}/{protocol}")
            } else {
                format!("{published}:{target}/{protocol}")
            }
        })
        .collect()
}

fn timestamp(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|value| value.with_timezone(&Utc))
}

fn bounded_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn bounded_i32(value: u64) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::projection::ObjectVersion;
    use crate::client::projection::SwarmService;
    use serde_json::json;

    #[test]
    fn maps_the_swarm_service_fields_used_by_the_projection() {
        let service = map_service(SwarmService {
            id: "service-1".to_owned(),
            version: ObjectVersion { index: 4 },
            spec: json!({
                "Name": "web",
                "Labels": { "com.docker.stack.namespace": "demo" },
                "TaskTemplate": {
                    "ContainerSpec": { "Image": "nginx:alpine" },
                    "Networks": [{ "Target": "network-1" }]
                },
                "Mode": { "Replicated": { "Replicas": 2 } }
            }),
            service_status: json!({ "RunningTasks": 2, "DesiredTasks": 2 }),
            ..Default::default()
        });

        assert_eq!(service.name, "web");
        assert_eq!(service.mode, "Replicated");
        assert_eq!(service.image, "nginx:alpine");
        assert_eq!(service.network_ids, ["network-1"]);
        assert_eq!(service.stack_namespace.as_deref(), Some("demo"));
    }

    #[test]
    fn stopped_service_networks_match_local_and_agent_without_changing_adoption() {
        for configured in [json!([]), json!([{ "Target": "overlay" }])] {
            let native = SwarmService {
                spec: json!({
                    "TaskTemplate": {"ContainerSpec": {"Image": "nginx"}, "Networks": configured},
                    "Mode": {"Replicated": {"Replicas": 0}}
                }),
                endpoint: json!({"VirtualIPs": [
                    {"NetworkID": "ingress", "Addr": "10.0.0.2/24"},
                    {"NetworkID": "ingress"}, {"NetworkID": ""}, {}
                ]}),
                ..Default::default()
            };
            let agent =
                crate::swarm::inspection::inspect_service_message(native.clone(), &[]).unwrap();
            let local = map_service(native);
            let expected = if configured.as_array().unwrap().is_empty() {
                vec!["ingress"]
            } else {
                vec!["ingress", "overlay"]
            };
            assert_eq!(local.network_ids, expected);
            assert_eq!(agent.network_ids, local.network_ids);
            assert_eq!(local.running_task_count, 0);
            assert_eq!(agent.running_task_count, 0);
            assert_eq!(agent.desired_task_count, 0);
            assert_eq!(
                agent.definition.unwrap().network_ids.len(),
                configured.as_array().unwrap().len()
            );
        }
        // DNS round-robin services may have configured networks and no virtual IPs.
        let service = SwarmService {
            spec: json!({"TaskTemplate": {"Networks": [{"Target": "overlay"}]}}),
            ..Default::default()
        };
        assert_eq!(map_service(service).network_ids, ["overlay"]);
    }

    #[test]
    fn maps_block_io_across_devices_without_counting_total_or_sync_entries() {
        let wire: citadel_docker_api::models::ContainerStatsResponse =
            serde_json::from_value(json!({
                "blkio_stats": {"io_service_bytes_recursive": [
                    {"major": 8, "minor": 0, "op": "Read", "value": 100},
                    {"major": 8, "minor": 1, "op": "Read", "value": 25},
                    {"major": 8, "minor": 0, "op": "Write", "value": 60},
                    {"op": "Total", "value": 185},
                    {"op": "Sync", "value": 185}
                ]}
            }))
            .unwrap();
        let stat = map_container_stat("io", wire.try_into().unwrap());
        assert_eq!(
            (stat.block_read_bytes, stat.block_write_bytes),
            (Some(125.), Some(60.))
        );
        for (value, expected) in [
            (json!({}), None),
            (json!({"blkio_stats": null}), None),
            (
                json!({"blkio_stats": {"io_service_bytes_recursive": null}}),
                None,
            ),
            (
                json!({"blkio_stats": {"io_service_bytes_recursive": []}}),
                Some(0.),
            ),
        ] {
            let wire: citadel_docker_api::models::ContainerStatsResponse =
                serde_json::from_value(value).unwrap();
            let stat = map_container_stat("io", wire.try_into().unwrap());
            assert_eq!(stat.block_read_bytes, expected);
            assert_eq!(stat.block_write_bytes, expected);
        }
    }

    #[test]
    fn maps_container_stats_with_only_inactive_file_cache_excluded_from_usage() {
        let value = ContainerStats {
            cpu_stats: super::super::projection::CpuStats {
                cpu_usage: super::super::projection::CpuUsage {
                    total_usage: 300,
                    percpu_usage: vec![1, 1],
                },
                system_cpu_usage: 1_000,
                online_cpus: 2,
            },
            precpu_stats: super::super::projection::CpuStats {
                cpu_usage: super::super::projection::CpuUsage {
                    total_usage: 200,
                    ..Default::default()
                },
                system_cpu_usage: 500,
                ..Default::default()
            },
            memory_stats: super::super::projection::MemoryStats {
                usage: Some(1_000),
                privateworkingset: None,
                stats: [("inactive_file".to_owned(), 250), ("file".to_owned(), 300)]
                    .into_iter()
                    .collect(),
                limit: 2_000,
            },
            networks: [(
                "eth0".to_owned(),
                super::super::projection::NetworkStats {
                    rx_bytes: 10,
                    tx_bytes: 20,
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };

        let stat = map_container_stat("container-1", value);
        assert_eq!(stat.memory_active, 750.0);
        assert_eq!(stat.memory_cache, 250.0);
        assert_eq!(stat.memory_active + stat.memory_cache, 1_000.0);
        assert_eq!(stat.cpu_usage, 40.0);
        assert_eq!(stat.rx_bytes, 10.0);
        assert_eq!(stat.tx_bytes, 20.0);
    }
    #[test]
    fn active_file_cache_is_optional_and_does_not_subtract_shared_memory() {
        for (counters, expected) in [
            (
                vec![
                    ("inactive_file", 200),
                    ("active_file", 300),
                    ("file", 700),
                    ("shmem", 200),
                ],
                Some(300.),
            ),
            (
                vec![("total_inactive_file", 200), ("total_active_file", 300)],
                Some(300.),
            ),
            (vec![("inactive_file", 200), ("active_file", 0)], Some(0.)),
            (vec![("inactive_file", 200), ("active_file", 900)], None),
            (vec![("inactive_file", 200)], None),
            (vec![("active_file", 300)], None),
            (vec![("inactive_file", 1200), ("active_file", 300)], None),
        ] {
            let mut value = ContainerStats::default();
            value.memory_stats.usage = Some(1000);
            value.memory_stats.stats = counters.into_iter().map(|(k, v)| (k.into(), v)).collect();
            let stat = map_container_stat("memory", value);
            assert_eq!(stat.memory_active_cache, expected);
            if let Some(cache) = expected {
                assert_eq!(stat.memory_active, 800.);
                assert_eq!(
                    stat.memory_active - cache + cache + stat.memory_cache,
                    1000.
                );
            }
        }
    }

    #[test]
    fn memory_breakdown_handles_cgroup_versions_missing_and_inconsistent_counters() {
        for (counters, expected_usage, expected_cache) in [
            // Active file cache remains in the working set.
            (vec![("file", 900), ("inactive_file", 800)], 200.0, 800.0),
            (
                vec![
                    ("total_cache", 400),
                    ("cache", 300),
                    ("total_inactive_file", 200),
                ],
                800.0,
                200.0,
            ),
            // Full cache is not a substitute for missing inactive cache.
            (vec![("cache", 300)], 1_000.0, 0.0),
            (vec![("file", 900)], 1_000.0, 0.0),
            (vec![("total_cache", 400)], 1_000.0, 0.0),
            // Explicit v1 zero takes precedence over v2.
            (
                vec![("total_inactive_file", 0), ("inactive_file", 300)],
                1_000.0,
                0.0,
            ),
            (
                vec![("total_inactive_file", 200), ("inactive_file", 300)],
                800.0,
                200.0,
            ),
            (vec![("inactive_file", 250)], 750.0, 250.0),
            (vec![], 1_000.0, 0.0),
            // Docker ignores equal/oversized counters instead of reporting zero usage.
            (vec![("inactive_file", 1_500)], 1_000.0, 0.0),
            (vec![("inactive_file", 1_000)], 1_000.0, 0.0),
            (vec![("total_inactive_file", 1_500)], 1_000.0, 0.0),
            (
                vec![("total_inactive_file", 1_000), ("inactive_file", 250)],
                750.0,
                250.0,
            ),
        ] {
            let mut value = ContainerStats::default();
            value.memory_stats.usage = Some(1_000);
            value.memory_stats.stats = counters
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect();
            let stat = map_container_stat("container", value);
            assert_eq!(stat.memory_active, expected_usage);
            assert_eq!(stat.memory_cache, expected_cache);
            assert_eq!(stat.memory_active + stat.memory_cache, 1_000.0);
        }
    }
}

impl DockerClient {
    pub async fn resource_event_observation(
        &self,
        kind: citadel_platforms::jobs::RuntimeEventKind,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<citadel_platforms::jobs::ResourceDelta>, RuntimeCapabilityError> {
        use citadel_platforms::jobs::{
            ResourceChange as C, ResourceDelta as D, RuntimeEventKind as K,
        };
        let delta = tokio::select! {
            biased; ()=cancel.cancelled()=>return Err(cancelled_error()),
            result=async { Ok::<_, super::DockerError>(match kind {
                K::Image(C::Tombstone)=>Some(D::Image{id:id.into(), value:None}),
                K::Network(C::Tombstone)=>Some(D::Network{id:id.into(), value:None}),
                K::Volume(C::Tombstone)=>Some(D::Volume{id:id.into(), value:None}),
                K::Image(C::Observe)=>Some(D::Image{id:id.into(),value:Some(map_image(self.image_event_model(id).await?.try_into()?))}),
                K::Network(C::Observe)=>Some(D::Network{id:id.into(),value:Some(map_network(self.inspect_network(id).await?))}),
                K::Volume(C::Observe)=>Some(D::Volume{id:id.into(),value:Some(map_volume(self.inspect_volume(id).await?))}),
                _=>None,
            }) }=>result.map_err(normalize_docker_error)?,
        };
        Ok(delta.filter(|delta| delta.valid_for(kind)))
    }
}

#[cfg(test)]
mod windows_memory_tests {
    #[test]
    fn absent_usage_falls_back_to_private_working_set_but_explicit_zero_does_not() {
        for (memory, expected) in [
            (serde_json::json!({"privateworkingset":512}), 512.0),
            (serde_json::json!({"usage":0,"privateworkingset":512}), 0.0),
        ] {
            let wire: citadel_docker_api::models::ContainerStatsResponse =
                serde_json::from_value(serde_json::json!({"memory_stats":memory})).unwrap();
            let value = wire.try_into().unwrap();
            assert_eq!(
                super::map_container_stat("windows", value).memory_active,
                expected
            );
        }
    }
}
