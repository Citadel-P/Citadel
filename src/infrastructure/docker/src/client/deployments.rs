//! Local deployment execution, independent of persistence and transport routing.
use super::{DockerClient, DockerError};
use citadel_deployments::{DeploymentError, RuntimeContainerState, RuntimeDeploymentResult};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
const CONTAINER_START_TIMEOUT: Duration = Duration::from_secs(30);

/// Inputs are already in Docker units. The boundaries retain field presence
/// and resolve deployment ownership before constructing this configuration.
pub struct CreateConfig<'a> {
    pub run_as_uid: Option<u32>,
    pub read_only_root: bool,
    pub no_new_privileges: bool,
    pub private_cgroup_namespace: bool,
    pub image: &'a str,
    pub labels: std::collections::BTreeMap<String, String>,
    pub command: Option<&'a [String]>,
    pub environment: Option<&'a [String]>,
    pub ports: &'a [String],
    pub volumes: &'a [String],
    pub networks: &'a [String],
    pub memory: Option<i64>,
    pub nano_cpus: Option<i64>,
    pub restart: Option<&'a str>,
    pub stop_signal: Option<&'a str>,
    pub stop_timeout: Option<i32>,
}
impl CreateConfig<'_> {
    pub fn body(self) -> Result<serde_json::Value, DeploymentError> {
        use serde_json::{Map, json};
        if self.image.trim().is_empty() {
            return Err(DeploymentError::Validation("Image is required".into()));
        }
        let mut exposed = Map::new();
        let mut bindings = Map::new();
        for port in self.ports {
            let (key, host) = parse_port(port)?;
            exposed.insert(key.clone(), json!({}));
            if let Some(host) = host {
                bindings.insert(key, json!([{"HostPort":host.to_string()}]));
            }
        }
        let mounts = self
            .volumes
            .iter()
            .map(|v| parse_mount(v))
            .collect::<Result<Vec<_>, _>>()?;
        let endpoints = self
            .networks
            .iter()
            .map(|name| (name.clone(), json!({})))
            .collect::<Map<_, _>>();
        let mut body = json!({"Image":self.image,"Labels":self.labels,"Cmd":self.command,"Env":self.environment,
            "StopSignal":self.stop_signal,"StopTimeout":self.stop_timeout,"ExposedPorts":exposed,
            "HostConfig":{"PortBindings":bindings,"Mounts":mounts,"Memory":self.memory,
                "NanoCpus":self.nano_cpus,"RestartPolicy":self.restart.map(|v|json!({"Name":v}))},
            "NetworkingConfig":{"EndpointsConfig":endpoints}});
        if self.networks.iter().any(|name| name == "host") {
            if self.networks.len() != 1 {
                return Err(DeploymentError::Validation(
                    "Host networking must be the only network.".into(),
                ));
            }
            body["HostConfig"]["NetworkMode"] = json!("host");
        }
        if let Some(uid) = self.run_as_uid {
            body["User"] = json!(uid.to_string());
        }
        if self.read_only_root {
            body["HostConfig"]["ReadonlyRootfs"] = json!(true);
        }
        if self.private_cgroup_namespace {
            body["HostConfig"]["CgroupnsMode"] = json!("private");
        }
        if self.no_new_privileges {
            body["HostConfig"]["SecurityOpt"] = json!(["no-new-privileges:true"]);
        }
        Ok(body)
    }
}

impl DockerClient {
    pub async fn apply_container_config(
        &self,
        name: &str,
        image_id: &str,
        body: &serde_json::Value,
        cancellation: &CancellationToken,
    ) -> Result<RuntimeDeploymentResult, DeploymentError> {
        let container_id = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
            result = self.create_container(name, body) => result,
        }
        .map_err(runtime)?;
        if body["HostConfig"]["CgroupnsMode"] == "private" {
            let inspection = self.inspect_container_document(&container_id).await;
            if !inspection.is_ok_and(|doc| doc["HostConfig"]["CgroupnsMode"] == "private") {
                if let Err(error) = self.delete_container(&container_id, false, false).await {
                    tracing::warn!(%error, %container_id, "Could not remove unstarted Deployment container");
                }
                return Err(DeploymentError::Validation(
                    "Docker could not confirm a private cgroup namespace. The container was not started. Check that the target daemon supports private cgroup namespaces.".into()
                ));
            }
        }
        let start_result = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
            result = self.start_container(&container_id) => result,
        };
        if let Err(error) = start_result {
            // Docker may have accepted Start before the response failed. Inspect the
            // already-owned Container instead of retrying an ambiguous mutation.
            tracing::warn!(%error, %container_id, "Deployment container Start returned an error; observing its state");
        }
        let state = self.wait_for_container(&container_id, cancellation).await?;
        Ok(RuntimeDeploymentResult {
            docker_container_id: container_id,
            docker_image_id: image_id.to_owned(),
            state,
        })
    }

    async fn wait_for_container(
        &self,
        container_id: &str,
        cancellation: &CancellationToken,
    ) -> Result<RuntimeContainerState, DeploymentError> {
        let deadline = Instant::now() + CONTAINER_START_TIMEOUT;
        loop {
            let inspect = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                result = self.inspect_container(container_id) => result,
            }
            .map_err(runtime)?;
            if let Some(state) = observed_container_state(&inspect.state) {
                return Ok(state);
            }
            if Instant::now() >= deadline {
                return Ok(RuntimeContainerState::Timeout);
            }
            tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                () = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }
}

pub fn observed_container_state(
    state: &crate::client::projection::ContainerState,
) -> Option<RuntimeContainerState> {
    if let Some(health) = &state.health {
        if health.status.eq_ignore_ascii_case("starting") {
            return None;
        }
        return Some(if health.status.eq_ignore_ascii_case("healthy") {
            RuntimeContainerState::Running
        } else {
            RuntimeContainerState::Exited
        });
    }
    if state.running {
        return Some(RuntimeContainerState::Running);
    }
    (state.status.eq_ignore_ascii_case("exited") || state.dead)
        .then_some(RuntimeContainerState::Exited)
}

fn runtime(error: DockerError) -> DeploymentError {
    DeploymentError::Runtime(error.to_string())
}

use serde_json::{Value, json};
pub fn parse_port(value: &str) -> Result<(String, Option<u16>), DeploymentError> {
    let (port, protocol) = value.split_once('/').unwrap_or((value, "tcp"));
    if !matches!(protocol, "tcp" | "udp" | "sctp") {
        return Err(DeploymentError::Validation(format!(
            "Deployment port '{value}' uses an unsupported protocol."
        )));
    }
    let (host, container) = port
        .split_once(':')
        .map_or((None, port), |(host, container)| (Some(host), container));
    let container = container.parse::<u16>().map_err(|_| {
        DeploymentError::Validation(format!("Deployment port '{value}' is invalid."))
    })?;
    let host = host.map(str::parse::<u16>).transpose().map_err(|_| {
        DeploymentError::Validation(format!("Deployment port '{value}' is invalid."))
    })?;
    Ok((format!("{container}/{protocol}"), host))
}

pub fn parse_mount(value: &str) -> Result<Value, DeploymentError> {
    let parts = value.split(':').collect::<Vec<_>>();
    if parts.is_empty() || parts.len() > 3 || parts.iter().any(|part| part.is_empty()) {
        return Err(DeploymentError::Validation(format!(
            "Deployment volume '{value}' is invalid."
        )));
    }
    let (source, target, read_only) = match parts.as_slice() {
        [target] => (None, *target, false),
        [source, target] => (Some(*source), *target, false),
        [source, target, mode]
            if mode.eq_ignore_ascii_case("ro") || mode.eq_ignore_ascii_case("rw") =>
        {
            (Some(*source), *target, mode.eq_ignore_ascii_case("ro"))
        }
        _ => {
            return Err(DeploymentError::Validation(format!(
                "Deployment volume '{value}' is invalid."
            )));
        }
    };
    if !target.starts_with('/') {
        return Err(DeploymentError::Validation(format!(
            "Deployment volume target '{target}' must be an absolute container path."
        )));
    }
    let kind = source.map_or("volume", |source| {
        if source.starts_with('/') || source.starts_with("./") || source.starts_with("../") {
            "bind"
        } else {
            "volume"
        }
    });
    Ok(json!({
        "Type": kind,
        "Source": source,
        "Target": target,
        "ReadOnly": read_only,
    }))
}
