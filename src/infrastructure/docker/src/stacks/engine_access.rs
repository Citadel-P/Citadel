use super::{DockerEndpoint, LocalStackApply, StackError, StackOrchestrationMode};
use citadel_execution::{ProcessError, ProcessLimits, ProcessRequest};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
struct Project {
    services: BTreeMap<String, Service>,
    #[serde(default)]
    volumes: BTreeMap<String, Volume>,
}

#[derive(Deserialize)]
struct Service {
    #[serde(default)]
    use_api_socket: bool,
    #[serde(default)]
    volumes_from: Vec<String>,
    #[serde(default)]
    volumes: Vec<Mount>,
}

#[derive(Deserialize)]
struct Mount {
    #[serde(rename = "type")]
    kind: String,
    source: Option<String>,
    target: Option<String>,
    #[serde(default)]
    read_only: bool,
}

#[derive(Deserialize)]
struct Volume {
    driver: Option<String>,
    #[serde(default)]
    driver_opts: BTreeMap<String, String>,
    name: Option<String>,
    #[serde(default)]
    external: bool,
}

fn unreadable() -> StackError {
    StackError::Validation(
        "Could not verify engine socket access. Check that Docker can render the Stack configuration on this Platform.".into(),
    )
}

/// Docker list responses and Agent summaries describe the same attachment using different key casing.
pub fn swarm_volume_mount(
    service: &str,
    service_id: Option<&String>,
    node_id: Option<&String>,
    mount: &serde_json::Value,
) -> Option<citadel_platforms::security::SwarmVolumeMount> {
    let field = |docker: &str, agent: &str| mount.get(docker).or_else(|| mount.get(agent));
    if field("Type", "type")?.as_str()? != "volume" {
        return None;
    }
    Some(citadel_platforms::security::SwarmVolumeMount {
        service: service.to_owned(),
        service_id: service_id.filter(|id| !id.is_empty())?.clone(),
        node_id: node_id.filter(|id| !id.is_empty())?.clone(),
        volume: field("Name", "name")?.as_str()?.to_owned(),
        destination: field("Destination", "destination")?.as_str()?.to_owned(),
        writable: field("RW", "rw")?.as_bool()?,
    })
}

// Compare only the reserved namespace. Users can supply ordinary Docker labels.
fn ownership_labels_match(labels: &serde_json::Value, expected: &serde_json::Value) -> bool {
    if !expected
        .as_object()
        .into_iter()
        .flatten()
        .all(|(key, value)| labels.get(key) == Some(value))
    {
        return false;
    }
    labels
        .as_object()
        .into_iter()
        .flatten()
        .all(|(key, value)| {
            if key == "#extensions" {
                return !value
                    .as_str()
                    .is_some_and(|s| s.to_ascii_lowercase().contains("citadel."));
            }
            !citadel_stacks::is_reserved_compose_label(key) || expected.get(key).is_some()
        })
}

// The generated override is captured before hooks run. An include can add
// services that were absent when Core generated that override.
fn check_rendered_ownership(
    document: &serde_json::Value,
    ownership: &serde_json::Value,
    swarm: bool,
) -> Result<(), StackError> {
    let services = document["services"].as_object().ok_or_else(unreadable)?;
    let mut missing = Vec::new();
    for (name, service) in services {
        let expected = &ownership["services"][name]["labels"];
        if expected["com.citadel.managed"].as_str() != Some("true")
            || !expected["com.citadel.stack-id"].is_string()
            || !expected["com.citadel.release-id"].is_string()
            || !ownership_labels_match(&service["labels"], expected)
            || (swarm && !ownership_labels_match(&service["deploy"]["labels"], expected))
        {
            missing.push(name.as_str());
        }
    }
    if !missing.is_empty() {
        return Err(StackError::Validation(format!(
            "Cannot verify Stack ownership for services {}. Define each service in the configured Compose files and let Citadel set the ownership labels.",
            missing.join(", ")
        )));
    }
    for (name, network) in document["networks"].as_object().into_iter().flatten() {
        let expected = &ownership["networks"][name]["labels"];
        if (network["external"].as_bool() != Some(true) && expected.is_null())
            || !ownership_labels_match(&network["labels"], expected)
        {
            return Err(StackError::Validation(format!(
                "Cannot verify Stack ownership for network {name}. Define managed networks in the configured Compose files and let Citadel set their ownership labels."
            )));
        }
    }
    Ok(())
}

// Compose can replace a network and reconnect unchanged containers without
// their DNS aliases. Include each attached managed network in the service's
// configuration hash so Compose recreates the affected endpoints itself.
fn network_hash_override<'a>(
    document: &serde_json::Value,
    selected: impl Iterator<Item = &'a str>,
) -> Result<Option<Vec<u8>>, StackError> {
    let mut networks = BTreeMap::new();
    for (key, network) in document["networks"].as_object().into_iter().flatten() {
        if network["external"] == true {
            continue;
        }
        let mut definition = network.clone();
        definition.sort_all_objects();
        // The key ties per-service aliases and addresses to the physical network.
        // Swapping two definitions must change the hash even if the set is equal.
        let bytes = serde_json::to_vec(&(key, definition)).map_err(|_| unreadable())?;
        networks.insert(key, Sha256::digest(bytes));
    }

    let mut services = serde_json::Map::new();
    for name in selected {
        let Some(attached) = document["services"][name]["networks"].as_object() else {
            continue;
        };
        let mut hashes = attached
            .keys()
            .filter_map(|key| networks.get(key))
            .collect::<Vec<_>>();
        if hashes.is_empty() {
            continue;
        }
        hashes.sort_unstable();
        let mut hash = Sha256::new();
        for digest in hashes {
            hash.update(digest);
        }
        let value =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, hash.finalize());
        services.insert(
            name.to_owned(),
            serde_json::json!({"labels": {"com.citadel.networks-hash": value}}),
        );
    }
    if services.is_empty() {
        return Ok(None);
    }
    serde_json::to_vec(&serde_json::json!({"services": services}))
        .map(Some)
        .map_err(|_| unreadable())
}

pub(super) const BIND_ADMIN_REQUIRED: &str =
    "Host bind mounts require an administrator to execute this Stack.";

#[allow(clippy::too_many_arguments)]
pub(super) async fn check_rendered(
    runtime: &LocalStackApply,
    mode: StackOrchestrationMode,
    ownership: Option<&serde_json::Value>,
    registry: Option<(&str, Option<&str>)>,
    args: Vec<String>,
    directory: &Path,
    private_root: Option<&Path>,
    environment: &[String],
    cancellation: &CancellationToken,
) -> Result<(super::protections::Assessment, Option<Vec<u8>>), StackError> {
    // The resolved project and Compose errors may contain interpolated secrets.
    // Capture privately, with bounded output and without a progress subscriber.
    let output = render(
        &runtime.docker,
        args.clone(),
        directory,
        environment,
        cancellation,
    )
    .await
    .map_err(|error| match error {
        ProcessError::Cancelled => StackError::Cancelled,
        _ => unreadable(),
    })?;
    if !output.succeeded() || output.stdout_truncated {
        return Err(unreadable());
    }
    let document: serde_json::Value = match mode {
        StackOrchestrationMode::DockerCompose => {
            serde_json::from_slice(&output.stdout).map_err(|_| unreadable())?
        }
        StackOrchestrationMode::DockerSwarm => {
            serde_yaml_ng::from_slice(&output.stdout).map_err(|_| unreadable())?
        }
    };
    for (name, service) in document["services"].as_object().into_iter().flatten() {
        if let Some((host, namespace)) = registry {
            use citadel_platforms::image_reference::{
                matches_registry, reference_host, registry_host,
            };
            // Docker's CLI config covers the entire host. A build may fetch arbitrary
            // bases, so it cannot enforce a namespace restriction.
            if !service["build"].is_null() && namespace.is_some() {
                return Err(StackError::Validation(
                    "Use prebuilt images with a namespace-restricted Registry.".into(),
                ));
            }
            if let Some(image) = service["image"].as_str()
                && reference_host(image) == registry_host(host)
                && (!matches_registry(image, host, namespace)
                    || image.contains(['$', '%', '\\'])
                    || image.split('/').any(|p| matches!(p, "" | "." | "..")))
            {
                return Err(StackError::Validation(
                    "Rendered image exceeds the selected Registry namespace.".into(),
                ));
            }
        }
        let steps = &service["pre_start"];
        if !steps.is_null() && !steps.as_array().is_some_and(Vec::is_empty) {
            return Err(super::source_access::unsupported_init(name));
        }
    }
    if let Some(ownership) = ownership {
        check_rendered_ownership(
            &document,
            ownership,
            mode == StackOrchestrationMode::DockerSwarm,
        )?;
    }
    let mut project: Project =
        serde_json::from_value(document.clone()).map_err(|_| unreadable())?;
    if let Some(root) = private_root {
        // A variable may select an ordinary data directory. Never let it
        // select a staged file, its parent, or the private workspace itself.
        for mount in project
            .services
            .values()
            .flat_map(|service| &service.volumes)
        {
            let path = match mount.kind.as_str() {
                "bind" => Some(mount.source.as_deref().ok_or_else(unreadable)?),
                "volume" => mount
                    .source
                    .as_ref()
                    .and_then(|v| project.volumes.get(v))
                    .and_then(|v| v.driver_opts.get("device"))
                    .map(String::as_str),
                _ => None,
            };
            let Some(path) = path else { continue };
            let path = directory.join(path);
            if path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
                || root.starts_with(&path)
                || path.starts_with(root)
                    && tokio::fs::try_exists(path)
                        .await
                        .map_err(|_| unreadable())?
            {
                return Err(unreadable());
            }
        }
    }
    if !runtime.service_names.is_empty() {
        // Compose config includes depends_on services. A service-scoped up uses
        // --no-deps and only changes the explicitly requested services.
        let selected = runtime
            .service_names
            .iter()
            .collect::<std::collections::BTreeSet<_>>();
        if selected
            .iter()
            .any(|name| !project.services.contains_key(*name))
        {
            return Err(unreadable());
        }
        project.services.retain(|name, _| selected.contains(name));
    }
    let names = project.services.keys().cloned().collect::<Vec<_>>();
    if mode == StackOrchestrationMode::DockerCompose {
        for name in &names {
            check_file_targets(name, &document["services"][name])?;
        }
    }
    check_project(&project, runtime.client.endpoint())?;
    let mut referenced = BTreeMap::new();
    let mut previous_mounts = Vec::new();
    if let Some(previous) = &runtime.admission.stack_storage
        && (!previous.container_ids.is_empty() || !previous.service_mounts.is_empty())
    {
        let mut stateful_services = project
            .services
            .iter()
            .filter(|(_, service)| {
                service.volumes.iter().any(|mount| {
                    mount.kind == "volume"
                        && mount.source.as_ref().is_some_and(|key| {
                            project
                                .volumes
                                .get(key)
                                .is_some_and(|volume| !volume.external)
                        })
                })
            })
            .map(|(name, _)| name);
        if let Some(first_service) = stateful_services.next() {
            let swarm = mode == StackOrchestrationMode::DockerSwarm;
            let namespace = if swarm {
                "com.docker.stack.namespace"
            } else {
                "com.docker.compose.project"
            };
            let stack_id = previous.stack_id.to_string();
            let mut labels = vec![
                format!("{namespace}={}", runtime.project_name),
                format!("com.citadel.stack-id={stack_id}"),
            ];
            if stateful_services.next().is_none() {
                labels.push(if swarm {
                    format!(
                        "com.docker.swarm.service.name={}_{first_service}",
                        runtime.project_name
                    )
                } else {
                    format!("com.docker.compose.service={first_service}")
                });
            }
            let filters = serde_json::json!({"label": labels}).to_string();
            let containers = tokio::select! {
                () = cancellation.cancelled() => return Err(StackError::Cancelled),
                result = runtime.client.list_containers_filtered(!swarm, Some(&filters)) => result.map_err(|_| StackError::Validation("Could not verify the Stack's existing volume attachments.".into()))?,
            };
            let trusted: std::collections::BTreeSet<_> = previous.container_ids.iter().collect();
            let verified_mounts: std::collections::BTreeSet<_> =
                previous.service_mounts.iter().collect();
            let prefix = format!("{}_", runtime.project_name);
            for c in containers {
                if (swarm && c.state != "running")
                    || (!swarm && !trusted.contains(&c.id))
                    || c.labels.get(namespace) != Some(&runtime.project_name)
                    || c.labels.get("com.citadel.stack-id") != Some(&stack_id)
                {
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
                let Some(service) = service.filter(|s| project.services.contains_key(*s)) else {
                    continue;
                };
                for m in c
                    .mounts
                    .as_ref()
                    .and_then(|m| m.as_array())
                    .into_iter()
                    .flatten()
                    .filter(|m| m["Type"] == "volume")
                {
                    if let (Some(name), Some(target), Some(rw)) = (
                        m["Name"].as_str(),
                        m["Destination"].as_str(),
                        m["RW"].as_bool(),
                    ) {
                        if swarm
                            && !trusted.contains(&c.id)
                            && !swarm_volume_mount(
                                service,
                                c.labels.get("com.docker.swarm.service.id"),
                                c.labels.get("com.docker.swarm.node.id"),
                                m,
                            )
                            .is_some_and(|mount| verified_mounts.contains(&mount))
                        {
                            continue;
                        }
                        previous_mounts.push((
                            service.to_owned(),
                            name.to_owned(),
                            target.to_owned(),
                            rw,
                        ));
                    }
                }
            }
        }
    }
    let mut continued = BTreeMap::new();
    let mut bind_sources = std::collections::BTreeSet::new();
    let mut placements = Vec::new();
    for (name, service) in &project.services {
        let worker = (runtime.orchestration == StackOrchestrationMode::DockerSwarm)
            .then(|| {
                citadel_platforms::security::pinned_node(
                    &document["services"][name]["deploy"]["placement"]["constraints"],
                )
            })
            .flatten()
            .and_then(|node| {
                runtime
                    .admission
                    .worker_volumes
                    .iter()
                    .find(|e| e.node == node)
            });
        let binds = service
            .volumes
            .iter()
            .filter(|mount| mount.kind == "bind" || mount.kind == "npipe");
        bind_sources.extend(binds.map(|mount| mount.source.clone().unwrap_or_default()));
        if runtime.orchestration == StackOrchestrationMode::DockerSwarm
            && service.volumes.iter().any(|m| {
                (matches!(m.kind.as_str(), "bind" | "npipe")
                    || (m.kind == "volume" && worker.is_none()))
                    && m.source.is_some()
            })
        {
            placements.push(&document["services"][name]["deploy"]["placement"]["constraints"]);
        }
        let service_name = name;
        for mount in service
            .volumes
            .iter()
            .filter(|mount| mount.kind == "volume")
        {
            let Some(key) = &mount.source else { continue };
            let volume = project.volumes.get(key).ok_or_else(unreadable)?;
            let name = volume.name.clone().unwrap_or_else(|| {
                if volume.external {
                    key.clone()
                } else {
                    format!("{}_{}", runtime.project_name, key)
                }
            });
            if let Some(worker) = worker {
                if !worker.names.contains(&name)
                    || !runtime.admission.storage.allows(mount.read_only)
                {
                    return Err(StackError::Validation("Cannot verify access to this named volume on the selected Swarm worker. Check its backing store and Platform volume permissions.".into()));
                }
                continue;
            }
            let verified = !volume.external
                && name == format!("{}_{}", runtime.project_name, key)
                && previous_mounts.iter().any(|(s, n, t, rw)| {
                    s == service_name
                        && n == &name
                        && mount.target.as_ref() == Some(t)
                        && (*rw || mount.read_only)
                });
            let (required, read_only) = if verified {
                &mut continued
            } else {
                &mut referenced
            }
            .entry(name)
            .or_insert((false, true));
            *required |= volume.external;
            *read_only &= mount.read_only;
        }
    }
    if !bind_sources.is_empty() && !runtime.admission.storage.use_host_binds {
        return Err(StackError::Validation(BIND_ADMIN_REQUIRED.into()));
    }
    if !referenced.is_empty() || !continued.is_empty() || !bind_sources.is_empty() {
        let client = &runtime.client;
        let sources = bind_sources.into_iter().collect::<Vec<_>>();
        let verify = async {
            for constraints in placements {
                client.verify_swarm_storage_placement(constraints).await?;
            }
            client.verify_workload_binds(&sources).await?;
            if !continued.is_empty() {
                let access = citadel_platforms::security::WorkloadStorageAccess {
                    read_existing: true,
                    write_existing: true,
                    ..Default::default()
                };
                client
                    .verify_workload_volumes(&continued, access)
                    .await
                    .map_err(|error| error.message())?;
            }
            client
                .verify_workload_volumes(&referenced, runtime.admission.storage)
                .await
                .map_err(|error| error.message())
        };
        tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(StackError::Cancelled),
            verified = verify => verified.map_err(|reason| StackError::Validation(reason.into()))?,
        }
    }
    let mut admission = runtime.admission.clone();
    let daemon_info = if admission.policy.restrict_limits
        && admission.policy.mode != citadel_platforms::security::PolicyMode::Disabled
    {
        tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(StackError::Cancelled),
            result = runtime.client.info() => result.ok(),
        }
    } else {
        None
    };
    admission.support = daemon_info
        .as_ref()
        .map(|info| info.security.clone())
        .unwrap_or_default();
    let mut manager_is_only_node = None;
    let mut assessment = super::protections::Assessment::default();
    let findings = &mut assessment.findings;
    let mut external_networks = std::collections::BTreeMap::<_, Vec<String>>::new();
    for name in names {
        let service = &document["services"][&name];
        if mode == StackOrchestrationMode::DockerSwarm
            && let Some(info) = &daemon_info
        {
            let constraints = &service["deploy"]["placement"]["constraints"];
            let verified = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(StackError::Cancelled),
                result = runtime.client.verify_manager_placement(constraints, info, &mut manager_is_only_node) => result.is_ok(),
            };
            admission.support = if verified {
                info.security.clone()
            } else {
                Default::default()
            };
        }
        if !runtime.admission.storage.use_swarm_objects && uses_external_object(service, &document)
        {
            return Err(StackError::Validation(format!(
                "Service {name}: attaching an existing secret or config requires Execute on its Platform."
            )));
        }
        if runtime.admission.policy.mode != citadel_platforms::security::PolicyMode::Disabled
            && runtime
                .admission
                .policy
                .protections
                .contains(&citadel_platforms::security::Protection::HostNamespaces)
        {
            for (key, _) in service["networks"].as_object().into_iter().flatten() {
                let definition = &document["networks"][key];
                if definition["external"] == true {
                    external_networks
                        .entry(definition["name"].as_str().unwrap_or(key))
                        .or_default()
                        .push(name.clone());
                }
            }
        }
        let mut image_non_root = false;
        if admission.policy.mode != citadel_platforms::security::PolicyMode::Disabled
            && admission
                .policy
                .protections
                .contains(&citadel_platforms::security::Protection::NonRoot)
            && service["user"].as_str().is_none_or(str::is_empty)
            && service["platform"].is_null()
            && let Some(image) = service["image"]
                .as_str()
                .filter(|s| citadel_platforms::security::immutable_image(s))
        {
            // Multi-architecture images can have different users on different nodes.
            let placement = &service["deploy"]["placement"]["constraints"];
            if mode == StackOrchestrationMode::DockerCompose
                || runtime
                    .client
                    .verify_swarm_storage_placement(placement)
                    .await
                    .is_ok()
            {
                image_non_root = tokio::select! { ()=cancellation.cancelled()=>return Err(StackError::Cancelled),
                result=runtime.client.immutable_image_runs_non_root(image)=> result };
            }
        }
        let evaluated = super::protections::evaluate(
            &name,
            &document["services"][&name],
            &document["volumes"],
            &document["networks"],
            super::protections::PolicyEvaluation {
                admission: &admission,
                orchestration: mode,
                image_non_root,
            },
        );
        assessment.truncated |= evaluated.findings.len() > 64 - findings.len();
        findings.extend(evaluated.findings.into_iter().take(64 - findings.len()));
    }
    if !external_networks.is_empty() {
        let docker = &runtime.client;
        for (network, services) in external_networks {
            let observed = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(StackError::Cancelled),
                result = docker.inspect_network(network) => result.ok(),
            };
            let rule = match observed.as_ref().map(|network| network.driver.as_str()) {
                Some("host") => citadel_stacks::StackPolicyRule::HostNetworkDriver,
                None | Some("") => citadel_stacks::StackPolicyRule::UnknownNetworkDriver,
                _ => continue,
            };
            for service in services {
                let finding = (service, rule.clone());
                if findings.contains(&finding) {
                    continue;
                }
                if findings.len() < 64 {
                    findings.push(finding);
                } else {
                    assessment.truncated = true;
                }
            }
        }
    }
    let network_override = if ownership.is_some()
        && runtime.orchestration == StackOrchestrationMode::DockerCompose
        && mode == StackOrchestrationMode::DockerCompose
    {
        network_hash_override(&document, project.services.keys().map(String::as_str))?
    } else {
        None
    };
    Ok((assessment, network_override))
}

// Only configured networks whose external flag needs interpolation reach this
// render. Compose uses the same inputs and working directory as the final check.
pub(super) async fn resolve_network_labels(
    docker: &str,
    args: Vec<String>,
    directory: &Path,
    environment: &[String],
    cancellation: &CancellationToken,
    ownership: &mut serde_json::Value,
) -> Result<(), StackError> {
    let output = render(docker, args, directory, environment, cancellation)
        .await
        .map_err(|e| match e {
            ProcessError::Cancelled => StackError::Cancelled,
            _ => unreadable(),
        })?;
    if !output.succeeded() || output.stdout_truncated {
        return Err(unreadable());
    }
    let document: serde_json::Value =
        serde_yaml_ng::from_slice(&output.stdout).map_err(|_| unreadable())?;
    let conditional = ownership
        .as_object_mut()
        .and_then(|o| o.remove("x-citadel-conditional-networks"))
        .ok_or_else(unreadable)?;
    for (name, labels) in conditional.as_object().ok_or_else(unreadable)? {
        if let Some(network) = document["networks"].get(name)
            && network["external"] != true
        {
            ownership["networks"][name] = labels.clone();
        }
    }
    Ok(())
}

pub(super) async fn render(
    docker: &str,
    args: Vec<String>,
    directory: &Path,
    environment: &[String],
    cancellation: &CancellationToken,
) -> Result<citadel_execution::ProcessOutput, ProcessError> {
    let mut request = ProcessRequest::new(docker)
        .args(args)
        .current_dir(directory)
        .env("HOME", directory)
        .env("DOCKER_CONFIG", directory.join(".citadel/docker"))
        .limits(ProcessLimits {
            maximum_stdout_bytes: 16 * 1024 * 1024,
            ..ProcessLimits::default()
        });
    for entry in environment {
        if let Some((name, value)) = entry.split_once('=') {
            request = request.env(name, value);
        }
    }
    citadel_processes::run(request, cancellation).await
}

fn uses_external_object(service: &serde_json::Value, project: &serde_json::Value) -> bool {
    ["configs", "secrets"].iter().any(|kind| {
        service[*kind]
            .as_array()
            .into_iter()
            .flatten()
            .any(|attachment| {
                let source = attachment
                    .as_str()
                    .or_else(|| attachment["source"].as_str());
                source.is_none_or(|key| {
                    let definition = &project[*kind][key];
                    !definition.is_object()
                        || definition["external"] == true
                        || definition["external"].is_object()
                })
            })
    })
}

// Use the final Compose targets after document merging and interpolation.
// A managed volume exposes one regular file, never a directory.
fn check_file_targets(name: &str, service: &serde_json::Value) -> Result<(), StackError> {
    let volumes = service["volumes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    for (index, file) in volumes.iter().enumerate() {
        if file["type"] != "volume"
            || file["volume"]["subpath"] != "content"
            || !file["source"]
                .as_str()
                .is_some_and(|s| s.starts_with("citadel-file-"))
        {
            continue;
        }
        let target = Path::new(file["target"].as_str().ok_or_else(unreadable)?);
        if !target.is_absolute()
            || target.parent().is_none()
            || target
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err(StackError::Validation(format!(
                "Service {name}: choose an absolute, non-root destination without '..' for the managed configuration file."
            )));
        }
        let check = |path: &Path| {
            if path.starts_with(target)
                || path
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
            {
                return Err(StackError::Validation(format!(
                    "Service {name}: another mount is at or below a managed configuration file. Choose separate absolute destinations without '..'."
                )));
            }
            Ok(())
        };
        for (i, mount) in volumes.iter().enumerate() {
            if i != index {
                check(Path::new(mount["target"].as_str().ok_or_else(unreadable)?))?;
            }
        }
        for (key, root) in [("configs", "/"), ("secrets", "/run/secrets")] {
            for mount in service[key].as_array().into_iter().flatten() {
                let dest = mount["target"]
                    .as_str()
                    .or_else(|| mount["source"].as_str())
                    .ok_or_else(unreadable)?;
                check(&Path::new(root).join(dest))?;
            }
        }
        for tmpfs in service["tmpfs"].as_array().into_iter().flatten() {
            let mount = tmpfs.as_str().ok_or_else(unreadable)?;
            check(Path::new(
                mount.split_once(':').map_or(mount, |(path, _)| path),
            ))?;
        }
    }
    Ok(())
}

fn check_project(project: &Project, endpoint: &DockerEndpoint) -> Result<(), StackError> {
    for (name, service) in &project.services {
        let denial = |field: &str| {
            StackError::Validation(format!(
                "Stack service {name} grants engine control through {field}. Remove that setting before applying the Stack."
            ))
        };
        if service.use_api_socket {
            return Err(denial("use_api_socket"));
        }
        if !service.volumes_from.is_empty() {
            return Err(StackError::Validation(format!(
                "Service {name}: volumes_from inherits unverified mounts. Remove volumes_from and declare the required mounts under volumes."
            )));
        }
        for mount in &service.volumes {
            let path = match mount.kind.as_str() {
                "bind" | "npipe" => Some(mount.source.as_deref().ok_or_else(unreadable)?),
                "volume" => mount
                    .source
                    .as_ref()
                    .and_then(|v| project.volumes.get(v))
                    .and_then(|v| v.driver_opts.get("device"))
                    .map(String::as_str),
                "tmpfs" | "image" => None,
                _ => {
                    return Err(StackError::Validation(format!(
                        "Service {name}: volumes contains an unsupported mount type. Use a managed local volume or tmpfs."
                    )));
                }
            };
            if let Some(path) = path
                && exposes_socket(path, endpoint)?
            {
                return Err(denial("volumes"));
            }
            if mount.kind == "volume"
                && let Some(volume) = mount
                    .source
                    .as_ref()
                    .and_then(|key| project.volumes.get(key))
                && (volume
                    .driver
                    .as_deref()
                    .is_some_and(|driver| driver != "local")
                    || !volume.driver_opts.is_empty())
            {
                return Err(StackError::Validation(format!(
                    "Service {name}: volumes references a custom driver or driver options. Use a local volume without driver_opts."
                )));
            }
        }
    }
    Ok(())
}

pub fn exposes_socket(source: &str, endpoint: &DockerEndpoint) -> Result<bool, StackError> {
    let pipe = source.replace('\\', "/");
    if pipe.eq_ignore_ascii_case("//./pipe/docker_engine") {
        return Ok(true);
    }
    let path = Path::new(source);
    if path
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(unreadable());
    }
    if !path.is_absolute() {
        return Ok(false);
    }
    if matches!(endpoint, DockerEndpoint::Unix(socket) if socket.starts_with(path)) {
        return Ok(true);
    }
    for run in [Path::new("/run"), Path::new("/var/run")] {
        if ["docker.sock", "podman/podman.sock", "user"]
            .iter()
            .any(|suffix| run.join(suffix).starts_with(path))
        {
            return Ok(true);
        }
        if let Ok(relative) = path.strip_prefix(run.join("user")) {
            let mut components = relative.iter();
            if components
                .next()
                .and_then(|v| v.to_str())
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            {
                let remainder = components.as_path();
                if ["docker.sock", "podman/podman.sock"]
                    .iter()
                    .any(|s| Path::new(s).starts_with(remainder))
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn network_hash_tracks_only_selected_services_and_their_managed_networks() {
        let mut document = json!({
            "services": {
                "web": {"networks": {"default": null, "shared": null}},
                "worker": {"networks": {"jobs": null}},
                "proxy": {"networks": {"shared": null}},
                "local": {"network_mode": "host"}
            },
            "networks": {
                "default": {"name": "app_default", "labels": {"revision": "one"}},
                "jobs": {"name": "app_jobs"},
                "shared": {"name": "shared", "external": true}
            }
        });
        let render = |doc: &serde_json::Value| {
            network_hash_override(doc, ["web", "proxy", "local"].into_iter())
                .unwrap()
                .unwrap()
        };
        let initial = render(&document);
        let labels: serde_json::Value = serde_json::from_slice(&initial).unwrap();
        assert_eq!(labels["services"].as_object().unwrap().len(), 1);
        assert!(labels["services"]["web"]["labels"]["com.citadel.networks-hash"].is_string());
        document["networks"]["shared"]["name"] = json!("another");
        document["networks"]["jobs"]["internal"] = json!(true);
        document["networks"]["default"] =
            json!({"labels": {"revision": "one"}, "name": "app_default"});
        assert_eq!(render(&document), initial);
        document["networks"]["default"]["labels"]["revision"] = json!("two");
        assert_ne!(render(&document), initial);
        assert!(
            network_hash_override(&document, ["proxy", "local"].into_iter())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn swapping_network_names_updates_services_attached_to_both() {
        let mut document = json!({
            "services": {"app": {"networks": {
                "api": {"aliases": ["public"]}, "db": {"aliases": ["internal"]}
            }}},
            "networks": {"api": {"name": "one"}, "db": {"name": "two"}}
        });
        let render = |doc: &serde_json::Value| {
            network_hash_override(doc, std::iter::once("app"))
                .unwrap()
                .unwrap()
        };
        let before = render(&document);
        document["networks"] = json!({"api": {"name": "two"}, "db": {"name": "one"}});
        assert_ne!(before, render(&document));
    }

    #[test]
    fn rendered_services_preserve_generated_labels_and_allow_application_labels() {
        let ownership: serde_json::Value = serde_yaml_ng::from_str(
            &citadel_stacks::create_ownership_labels_override(
                &["services: {api: {image: example}}".into()],
                uuid::Uuid::now_v7(),
                uuid::Uuid::now_v7(),
                true,
                None,
            )
            .unwrap(),
        )
        .unwrap();
        let mut rendered = ownership.clone();
        rendered["services"]["api"]["labels"]["team"] = json!("engineering");
        check_rendered_ownership(&rendered, &ownership, true).unwrap();
        let mut network = rendered.clone();
        network["networks"]["default"]["labels"]["com.citadel.stack-id"] = json!("stale");
        assert!(check_rendered_ownership(&network, &ownership, true).is_err());
        rendered["networks"]["shared"] = json!({"external": true});
        check_rendered_ownership(&rendered, &ownership, true).unwrap();
        let mut undeclared = rendered.clone();
        undeclared["networks"]["private"] = json!({"driver": "bridge"});
        assert!(check_rendered_ownership(&undeclared, &ownership, true).is_err());
        for field in ["/services/api/labels", "/services/api/deploy/labels"] {
            for (key, value) in [
                ("com.citadel.service-hash", "stale"),
                ("x-citadel.managed", "false"),
            ] {
                let mut changed = rendered.clone();
                changed.pointer_mut(field).unwrap()[key] = json!(value);
                assert!(check_rendered_ownership(&changed, &ownership, true).is_err());
            }
        }
    }

    #[test]
    fn swarm_volume_evidence_identifies_the_attachment_across_task_replacement() {
        let service = "service-1".to_string();
        let node = "node-1".to_string();
        let docker = json!({"Type":"volume","Name":"project_data","Destination":"/data","RW":true});
        let agent = json!({"type":"volume","name":"project_data","destination":"/data","rw":true});
        let identity = |mount: &serde_json::Value| {
            swarm_volume_mount("worker", Some(&service), Some(&node), mount)
        };
        let verified = identity(&docker).unwrap();
        assert_eq!(identity(&agent), Some(verified.clone()));
        for (field, value) in [
            ("rw", json!(false)),
            ("name", json!("other")),
            ("destination", json!("/other")),
            ("rw", json!(null)),
        ] {
            let mut changed = agent.clone();
            changed[field] = value;
            assert_ne!(identity(&changed).as_ref(), Some(&verified));
        }
        let other = "other".to_string();
        let empty = String::new();
        assert!(swarm_volume_mount("worker", Some(&service), Some(&empty), &agent).is_none());
        for (s, n) in [
            (Some(&service), Some(&other)),
            (Some(&other), Some(&node)),
            (Some(&service), None),
        ] {
            assert_ne!(
                swarm_volume_mount("worker", s, n, &agent).as_ref(),
                Some(&verified)
            );
        }
    }

    #[test]
    fn checks_external_objects_attached_to_the_selected_service() {
        let project = json!({"secrets":{"shared":{"external":true}, "local":{"file":"./data"}}});
        for service in [
            json!({"secrets":["shared"]}),
            json!({"secrets":[{"source":"shared"}]}),
            json!({"configs":["unknown"]}),
        ] {
            assert!(uses_external_object(&service, &project));
        }
        assert!(!uses_external_object(
            &json!({"secrets":["local"]}),
            &project
        ));
        assert!(!uses_external_object(&json!({}), &project));
    }

    #[test]
    fn checks_mount_sources_and_ancestors_on_component_boundaries() {
        let endpoint = DockerEndpoint::Unix("/custom/engine.sock".into());
        for path in [
            "/",
            "/var",
            "/run",
            "/var/run/docker.sock",
            "/run/podman",
            "/run/user/1500",
            "/var/run/user/1500/podman/podman.sock",
            "/custom",
            r"\\.\pipe\docker_engine",
        ] {
            assert!(exposes_socket(path, &endpoint).unwrap(), "{path}");
        }
        for path in [
            "/var/lib/app",
            "/var/run/docker.sock.backup",
            "/custom/data",
            "/run/user/1500/app",
            "/run/user/example",
        ] {
            assert!(!exposes_socket(path, &endpoint).unwrap(), "{path}");
        }
    }

    #[test]
    fn single_managed_file_requires_an_absolute_non_root_rendered_target() {
        for target in [
            "",
            "/",
            "/.",
            "///./",
            "app.conf",
            "/app/../app.conf",
            "/app/app.conf",
        ] {
            let service = json!({"volumes":[{"type":"volume","source":"citadel-file-test",
                "target":target,"volume":{"subpath":"content"}}]});
            assert_eq!(
                check_file_targets("web", &service).is_ok(),
                target == "/app/app.conf",
                "{target:?}"
            );
        }
    }

    #[test]
    fn managed_mount_conflicts_are_per_service_and_component() {
        for (other, valid) in [
            ("/app/config", false),
            ("/app/config//child", false),
            ("/app", true),
            ("/app/config-cache", true),
        ] {
            let project = json!({"services":{
                "web":{"volumes":[{"type":"bind","source":"/data","target":other},
                    {"type":"volume","source":"citadel-file-test","target":"/app/config","volume":{"subpath":"content"}}]},
                "worker":{"volumes":[{"type":"tmpfs","target":"/app/config/child"}]}
            }});
            assert_eq!(
                check_file_targets("web", &project["services"]["web"]).is_ok(),
                valid,
                "{other}"
            );
            check_file_targets("worker", &project["services"]["worker"]).unwrap();
        }
    }

    #[test]
    fn checks_referenced_driver_devices_and_api_delegation() {
        let endpoint = DockerEndpoint::Unix("/run/docker.sock".into());
        let mut project = json!({
            "services":{"web":{"volumes":[{"type":"volume","source":"app-data","target":"/data"}]}},
            "volumes":{"app-data":{}, "runtime":{"driver_opts":{"o":"bind","device":"/run"}}}
        });
        let check = |p: &serde_json::Value| {
            check_project(&serde_json::from_value(p.clone()).unwrap(), &endpoint)
        };
        check(&project).unwrap();
        let mount_type = &mut project["services"]["web"]["volumes"][0]["type"];
        *mount_type = json!("cluster");
        assert!(
            check(&project)
                .unwrap_err()
                .to_string()
                .contains("mount type")
        );
        project["services"]["web"]["volumes"][0]["type"] = json!("volume");
        project["services"]["web"]["volumes"][0]["source"] = json!("runtime");
        assert!(
            check(&project)
                .unwrap_err()
                .to_string()
                .contains("web grants engine control through volumes")
        );
        project["services"]["web"] = json!({"use_api_socket":true});
        assert!(
            check(&project)
                .unwrap_err()
                .to_string()
                .contains("use_api_socket")
        );
    }
}
