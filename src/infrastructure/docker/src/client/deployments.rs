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
        create_only: bool,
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
        if create_only {
            return Ok(RuntimeDeploymentResult {
                docker_container_id: container_id,
                docker_image_id: image_id.to_owned(),
                state: RuntimeContainerState::Created,
                start_error: None,
            });
        }
        let start_result = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
            result = self.start_container(&container_id) => result,
        };
        // A lost response can follow a successful Start. Inspect the container
        // before reporting a rejection and never replay the mutation.
        let rejection = match start_result {
            // A gateway can supply its own JSON message without knowing
            // whether the daemon started the container.
            Err(DockerError::Api { status, message })
                if !matches!(status.as_u16(), 408 | 502..=504) =>
            {
                super::runtime::daemon_message(&message)
            }
            Err(_) => {
                tracing::warn!(%container_id, "Could not confirm Docker Start. Observing the container.");
                None
            }
            Ok(()) => None,
        };
        let (state, start_error) = self
            .wait_for_container(&container_id, rejection, cancellation)
            .await?;
        Ok(RuntimeDeploymentResult {
            docker_container_id: container_id,
            docker_image_id: image_id.to_owned(),
            state,
            start_error,
        })
    }

    async fn wait_for_container(
        &self,
        container_id: &str,
        rejection: Option<String>,
        cancellation: &CancellationToken,
    ) -> Result<(RuntimeContainerState, Option<String>), DeploymentError> {
        let deadline = Instant::now() + CONTAINER_START_TIMEOUT;
        loop {
            let inspect = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                result = self.inspect_container(container_id) => result,
            }
            .map_err(runtime)?;
            let state = &inspect.state;
            if let Some(observed) = observed_container_state(state) {
                if observed == RuntimeContainerState::Running {
                    return Ok((observed, None));
                }
                return Ok((observed, Some(start_failure(state, rejection))));
            }
            if state.status.eq_ignore_ascii_case("created") && !state.running && rejection.is_some()
            {
                return Ok((
                    RuntimeContainerState::Created,
                    Some(start_failure(state, rejection)),
                ));
            }
            if Instant::now() >= deadline {
                return Ok((RuntimeContainerState::Timeout, None));
            }
            tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                () = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }
}

fn start_failure(state: &super::projection::ContainerState, rejection: Option<String>) -> String {
    let detail = state.error.trim();
    let detail = if detail.is_empty() {
        rejection.as_deref().unwrap_or_default()
    } else {
        detail
    };
    if let Some((address, _)) = detail.rsplit_once(" failed: port is already allocated")
        && let Some((_, port)) = address.rsplit_once(':')
        && let Ok(port) = port.parse::<u16>()
    {
        return format!(
            "Host port {port} is already in use. Choose a free host port in Config → Networks → Ports, then redeploy."
        );
    }
    if let Some(message) = crate::diagnostics::workload_failure(detail) {
        return message.into();
    }
    if !detail.is_empty() {
        // Never send a partial diagnostic that might split a secret before Core masks it.
        return if detail.len() <= 4096 {
            detail.to_owned()
        } else {
            "Docker rejected the container start. Check the Docker daemon logs.".into()
        };
    }
    if state.oom_killed {
        return "The container ran out of memory. Check its memory limit.".into();
    }
    if state.running {
        return "The container failed its health check. Check the container logs.".into();
    }
    format!(
        "The container exited with code {}. Check the container logs.",
        state.exit_code
    )
}

pub fn observed_container_state(
    state: &crate::client::projection::ContainerState,
) -> Option<RuntimeContainerState> {
    if !state.running && (state.status.eq_ignore_ascii_case("exited") || state.dead) {
        return Some(RuntimeContainerState::Exited);
    }
    if !state.running
        && state.status.eq_ignore_ascii_case("created")
        && !state.error.trim().is_empty()
    {
        return Some(RuntimeContainerState::Created);
    }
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
    state.running.then_some(RuntimeContainerState::Running)
}

fn runtime(error: DockerError) -> DeploymentError {
    DeploymentError::Runtime(crate::diagnostics::explain_failure(error.to_string()))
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
    let (source, target, read_only) = citadel_deployments::DeploymentSpec::parse_volume(value)?;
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

pub fn with_configs(
    mut body: serde_json::Value,
    targets: impl IntoIterator<Item = (String, String)>,
) -> Result<serde_json::Value, DeploymentError> {
    let mounts = body["HostConfig"]["Mounts"]
        .as_array_mut()
        .ok_or_else(|| DeploymentError::Validation("Invalid Deployment mounts.".into()))?;
    for (name, target) in targets {
        if !valid_file_name(&name)
            || !target.starts_with('/')
            || target == "/"
            || mounts.iter().any(|m| {
                m["Target"]
                    .as_str()
                    .is_none_or(|path| citadel_primitives::config_file::overlaps(path, &target))
            })
        {
            return Err(DeploymentError::Validation(
                "Choose a separate absolute destination for each configuration file.".into(),
            ));
        }
        mounts.push(serde_json::json!({"Type":"volume","Source":name,"Target":target,"ReadOnly":true,"VolumeOptions":{"NoCopy":true,"Subpath":"content"}}));
    }
    Ok(body)
}

fn valid_file_name(name: &str) -> bool {
    name.strip_prefix("citadel-file-")
        .and_then(|v| v.split_once('-'))
        .is_some_and(|(owner, id)| {
            owner.len() == 32
                && id.len() == 32
                && owner
                    .bytes()
                    .chain(id.bytes())
                    .all(|b| b.is_ascii_hexdigit())
        })
}
impl DockerClient {
    pub async fn prepare_configs(
        &self,
        image: &str,
        files: std::collections::HashMap<String, String>,
        cancel: &CancellationToken,
    ) -> Result<(), DeploymentError> {
        if files.is_empty() {
            return Ok(());
        }
        if files.len() > 64
            || files.values().map(String::len).sum::<usize>() > 4 * 1024 * 1024
            || files.iter().any(|(name, data)| {
                !valid_file_name(name) || data.len() > 500 * 1024 || data.contains('\0')
            })
        {
            return Err(DeploymentError::Validation(
                "Invalid managed configuration file.".into(),
            ));
        }
        if !self
            .negotiated_version()
            .await
            .is_ok_and(|v| v >= super::ApiVersion::new(1, 45))
        {
            return Err(DeploymentError::Validation(
                "Managed files require Docker Engine API 1.45 or newer.".into(),
            ));
        }
        use crate::stacks::config_files::{PreparedVolumes, prepare_file};
        let mut prepared = PreparedVolumes::default();
        for (name, data) in files {
            if cancel.is_cancelled() {
                prepared.discard(self).await;
                return Err(DeploymentError::Cancelled);
            }
            if prepare_file(&mut prepared, self, image, &name, data.as_bytes(), cancel)
                .await
                .is_err()
            {
                prepared.discard(self).await;
                return Err(DeploymentError::Validation(
                    "Docker could not prepare the managed file. Check storage access and retry."
                        .into(),
                ));
            }
        }
        Ok(())
    }
}
