//! Admission for the effective Docker service spec, including retained fields on updates.
use crate::{client::DockerEndpoint, stacks::exposes_socket};
use citadel_platforms::security::{PolicyMode, Protection, WorkloadAdmission, numeric_non_root};
use serde_json::{Value, json};

#[derive(Debug, Default)]
pub struct AdmissionReport {
    pub violations: Vec<String>,
    pub notices: Vec<String>,
}

pub enum AdmissionError {
    PermissionDenied(&'static str),
    Policy(String),
}

impl From<&'static str> for AdmissionError {
    fn from(message: &'static str) -> Self {
        Self::Policy(message.to_owned())
    }
}

fn authorize_objects(spec: &Value, admission: &WorkloadAdmission) -> Result<(), AdmissionError> {
    if !admission.storage.use_swarm_objects
        && ["Secrets", "Configs"].iter().any(|key| {
            spec["TaskTemplate"]["ContainerSpec"][*key]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        })
    {
        return Err(AdmissionError::PermissionDenied(
            "Secrets and configs: attaching an existing Swarm object requires Execute on its Platform.",
        ));
    }
    Ok(())
}

pub fn admit(
    spec: &mut Value,
    admission: &WorkloadAdmission,
    endpoint: &DockerEndpoint,
) -> Result<AdmissionReport, String> {
    let policy = admission.effective_policy(None, chrono::Utc::now());
    let task = &mut spec["TaskTemplate"];
    let limits = &task["Resources"]["Limits"];
    let mut findings =
        policy.limit_bounds(limits["NanoCPUs"].as_i64(), limits["MemoryBytes"].as_i64());
    let host_network = task["Networks"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|network| network["Target"] == "host");
    let container = &mut task["ContainerSpec"];
    let mounts = container["Mounts"].as_array().into_iter().flatten();
    for mount in mounts.clone().filter(|mount| mount["Type"] == "bind") {
        if exposes_socket(
            mount["Source"]
                .as_str()
                .ok_or("Mounts: Docker did not report a source path for a bind mount. Specify its host source or use a named volume.")?,
            endpoint,
        )
        .map_err(|_| "Mounts: Citadel could not verify the bind source is isolated from the Docker socket. Use a verifiable host path or a named volume.")?
        {
            return Err("Volumes: a mount exposes the Docker control socket. Remove that mount before running the service.".into());
        }
    }
    if mounts
        .clone()
        .any(|mount| !matches!(mount["Type"].as_str(), Some("bind" | "volume" | "tmpfs")))
    {
        return Err("Mounts: this service uses an unsupported mount type. Use a managed volume, tmpfs or a permitted bind mount.".into());
    }
    if policy.mode == PolicyMode::Disabled {
        return Ok(AdmissionReport {
            violations: findings,
            notices: Vec::new(),
        });
    }
    template_findings(container, host_network, &policy, &mut findings);
    if policy.mode == PolicyMode::Enforced
        && let Some(message) = findings.first()
    {
        return Err(message.clone());
    }
    let mut notices = Vec::new();
    if policy.protections.contains(&Protection::NoNewPrivileges)
        && container["Privileges"]["NoNewPrivileges"] != true
    {
        if policy.mode == PolicyMode::Enforced {
            container["Privileges"]["NoNewPrivileges"] = json!(true);
        } else {
            notices.push(citadel_platforms::security::NO_NEW_PRIVILEGES_NOTICE.into());
        }
    }
    Ok(AdmissionReport {
        violations: findings,
        notices,
    })
}

pub(crate) fn template_findings(
    container: &Value,
    host_network: bool,
    policy: &citadel_platforms::security::WorkloadPolicy,
    findings: &mut Vec<String>,
) {
    let mounts = container["Mounts"].as_array().into_iter().flatten();
    let host_storage = mounts
        .clone()
        .any(|m| m["Type"] == "bind" || !m["VolumeOptions"]["DriverConfig"].is_null());
    let privileges = &container["Privileges"];
    for (rule, violated, description) in [
        (
            Protection::HostStorage,
            host_storage,
            "Mounts: replace bind mounts or explicit volume driver configurations with managed volumes or tmpfs.",
        ),
        (
            Protection::HostNamespaces,
            host_network,
            "Networks: this service shares the host network. Choose an isolated Docker network.",
        ),
        (
            Protection::HostNamespaces,
            container["Isolation"] == "process",
            "Isolation: the service requests process isolation. Remove the process isolation override.",
        ),
        (
            Protection::AdditionalCapabilities,
            container["CapabilityAdd"]
                .as_array()
                .is_some_and(|v| !v.is_empty()),
            "CapabilityAdd: remove extra Linux capabilities from the task configuration.",
        ),
        (
            Protection::NonRoot,
            container["User"]
                .as_str()
                .filter(|s| !s.is_empty())
                .is_some_and(|s| !numeric_non_root(s)),
            "User: Citadel could not verify a non-root task user. Set the task user to the numeric UID your service runs as. The UID must be greater than zero.",
        ),
        (
            Protection::ReadOnlyRoot,
            container["ReadOnly"] != true,
            "The task root filesystem is writable. Enable Read-only root filesystem for this service and mount writable storage where the application writes data.",
        ),
        (
            Protection::UnsafeSysctls,
            container["Sysctls"].as_object().is_some_and(|v| {
                v.keys().any(|k| {
                    host_network
                        || !matches!(
                            k.as_str(),
                            "net.ipv4.ip_unprivileged_port_start"
                                | "net.ipv4.ip_local_port_range"
                                | "net.ipv4.tcp_syncookies"
                        )
                })
            }),
            if host_network {
                "Sysctls: remove the sysctl settings or switch from host networking to an isolated network before using approved sysctls."
            } else {
                "Sysctls: use only net.ipv4.ip_unprivileged_port_start, net.ipv4.ip_local_port_range or net.ipv4.tcp_syncookies."
            },
        ),
    ] {
        if violated && policy.protections.contains(&rule) {
            findings.push(description.into());
        }
    }
    if policy
        .protections
        .contains(&Protection::ConfinementOverride)
    {
        for field in ["Seccomp", "AppArmor", "SELinuxContext"] {
            if !privileges[field].is_null() {
                findings.push(format!(
                    "Privileges.{field}: remove the override to use the default security profile."
                ));
            }
        }
    }
}

/// Verify the last covering grant is still valid for this immutable request.
pub fn check_dispatch_grants(
    spec: &Value,
    admission: &WorkloadAdmission,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), String> {
    let limits = &spec["TaskTemplate"]["Resources"]["Limits"];
    if admission
        .required_grant_deadline(
            None,
            limits["NanoCPUs"].as_i64(),
            limits["MemoryBytes"].as_i64(),
            &[],
        )
        .is_some_and(|end| end <= now)
    {
        return Err("The resource exception required by this Service expired before dispatch. Review the Platform limits and retry.".into());
    }
    Ok(())
}

pub async fn admit_target(
    spec: &mut Value,
    admission: &WorkloadAdmission,
    docker: &crate::client::DockerClient,
) -> Result<AdmissionReport, AdmissionError> {
    authorize_objects(spec, admission)?;
    verify_storage(spec, docker, admission.storage).await?;
    let mut findings = admit(spec, admission, docker.endpoint()).map_err(AdmissionError::Policy)?;
    let (target, _) = verify_target(spec, admission, docker)
        .await
        .map_err(AdmissionError::Policy)?;
    check_dispatch_grants(spec, admission, chrono::Utc::now()).map_err(AdmissionError::Policy)?;
    findings.notices.extend(target.notices);
    for reason in target.violations {
        if !findings.violations.contains(&reason) {
            findings.violations.push(reason);
        }
    }
    Ok(findings)
}

pub(crate) async fn verify_target(
    spec: &Value,
    admission: &WorkloadAdmission,
    docker: &crate::client::DockerClient,
) -> Result<(AdmissionReport, bool), String> {
    let policy = &admission.policy;
    let mut findings = Vec::new();
    let mut complete = true;
    if policy.mode == PolicyMode::Disabled {
        return Ok((AdmissionReport::default(), true));
    }
    let container = &spec["TaskTemplate"]["ContainerSpec"];
    if policy.protections.contains(&Protection::NonRoot)
        && container["User"].as_str().is_none_or(str::is_empty)
    {
        let image = container["Image"].as_str().unwrap_or_default();
        if !citadel_platforms::security::immutable_image(image)
            || docker
                .verify_swarm_storage_placement(&spec["TaskTemplate"]["Placement"]["Constraints"])
                .await
                .is_err()
            || !docker.immutable_image_runs_non_root(image).await
        {
            complete = false;
            findings.push("User: Citadel could not verify the image’s default user on the target nodes. Set the task user to the numeric, non-zero UID your service runs as.".into());
        }
    }
    let mut used_exception = false;
    if policy.restrict_limits {
        let constraints = &spec["TaskTemplate"]["Placement"]["Constraints"];
        let support = match docker.info().await {
            Ok(info)
                if docker
                    .verify_manager_placement(constraints, &info, &mut None)
                    .await
                    .is_ok() =>
            {
                info.security
            }
            _ => Default::default(),
        };
        let limits = &spec["TaskTemplate"]["Resources"]["Limits"];
        let cpu = limits["NanoCPUs"].as_i64();
        let memory = limits["MemoryBytes"].as_i64();
        let effective = admission.effective_policy(None, chrono::Utc::now());
        complete &= effective.max_nano_cpus.is_none() || support.cpu_cfs_quota == Some(true);
        complete &= effective.max_memory_bytes.is_none() || support.memory_limit == Some(true);
        findings.extend(effective.limit_violations(cpu, memory, &support));
        used_exception = effective.uses_raised_limit(policy, cpu, memory, &support);
    }
    if policy.protections.contains(&Protection::HostNamespaces) {
        for attachment in [&spec["TaskTemplate"]["Networks"], &spec["Networks"]]
            .into_iter()
            .filter_map(Value::as_array)
            .flatten()
        {
            let observed = if let Some(target) = attachment["Target"].as_str() {
                docker.inspect_network(target).await.ok()
            } else {
                None
            };
            complete &= observed
                .as_ref()
                .is_some_and(|network| !network.driver.is_empty());
            if let Some(reason) = citadel_platforms::security::network_isolation_finding(
                observed.as_ref().map(|network| network.driver.as_str()),
            ) {
                findings.push(reason.into());
                if policy.mode == PolicyMode::Enforced {
                    break;
                }
            }
        }
    }
    if policy.protections.contains(&Protection::NoNewPrivileges) {
        let version = docker.negotiated_version().await.ok();
        if version.is_none_or(|v| v < crate::client::ApiVersion::new(1, 44)) {
            complete = false;
            findings.push("Security options: the manager must support Docker API 1.44 or later for no-new-privileges.".into());
        } else {
            let nodes = docker.list_swarm_nodes().await.unwrap_or_default();
            if !workers_support_nnp(&nodes, &spec["TaskTemplate"]["Placement"]["Constraints"]) {
                complete = false;
                findings.push("Citadel could not verify support for no-new-privileges on every candidate node. Check that the nodes run Linux and Docker Engine 25 or later, or use a node.id placement constraint to select a verified node.".into());
            }
        }
    }
    if policy.mode == PolicyMode::Enforced
        && let Some(message) = findings.first()
    {
        return Err(message.clone());
    }
    let notices = used_exception
        .then(|| citadel_platforms::security::LIMIT_EXCEPTION_NOTICE.to_owned())
        .into_iter()
        .collect();
    findings.dedup();
    Ok((
        AdmissionReport {
            violations: findings,
            notices,
        },
        complete,
    ))
}

fn workers_support_nnp(
    nodes: &[crate::client::projection::SwarmNode],
    constraints: &Value,
) -> bool {
    let pinned = constraints
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|s| s.split_once("=="))
        .find_map(|(key, value)| (key.trim() == "node.id").then(|| value.trim()));
    let mut nodes = nodes
        .iter()
        .filter(|n| pinned.is_none_or(|id| id == n.id))
        .peekable();
    nodes.peek().is_some()
        && nodes.all(|node| {
            node.description["Platform"]["OS"] == "linux"
                && node.description["Engine"]["EngineVersion"]
                    .as_str()
                    .and_then(|v| v.split_once('.'))
                    .and_then(|(major, _)| major.parse::<u32>().ok())
                    .is_some_and(|major| major >= 25)
        })
}

/// Validate existing named storage at the daemon which will accept this spec.
async fn verify_storage(
    spec: &Value,
    docker: &crate::client::DockerClient,
    access: citadel_platforms::security::WorkloadStorageAccess,
) -> Result<(), AdmissionError> {
    let mut binds = Vec::new();
    let mut names = std::collections::BTreeMap::new();
    for mount in spec["TaskTemplate"]["ContainerSpec"]["Mounts"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if mount["Type"] == "bind" {
            binds.push(
                mount["Source"]
                    .as_str()
                    .ok_or("Mounts: Docker did not report the bind source. Specify the host source or use a named volume.")?
                    .to_owned(),
            );
        }
        if mount["Type"] == "volume" {
            let driver = &mount["VolumeOptions"]["DriverConfig"];
            if driver
                .get("Name")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty() && s != "local")
                || driver["Options"]
                    .as_object()
                    .is_some_and(|opts| !opts.is_empty())
            {
                return Err("Volumes: the mount specifies a custom driver or driver options. Use a local volume without driver options.".into());
            }
            if let Some(source) = mount["Source"].as_str().filter(|s| !s.is_empty()) {
                let (_, read_only) = names.entry(source.to_owned()).or_insert((false, true));
                *read_only &= mount["ReadOnly"] == true;
            }
        }
    }
    if !binds.is_empty() && !access.use_host_binds {
        return Err(AdmissionError::PermissionDenied(
            "Host bind mounts require an administrator to execute this Swarm service.",
        ));
    }
    if !binds.is_empty() || !names.is_empty() {
        docker
            .verify_swarm_storage_placement(&spec["TaskTemplate"]["Placement"]["Constraints"])
            .await?;
    }
    docker.verify_workload_binds(&binds).await?;
    docker
        .verify_workload_volumes(&names, access)
        .await
        .map_err(|error| match error {
            crate::client::WorkloadVolumeError::PermissionDenied => {
                AdmissionError::PermissionDenied(error.message())
            }
            crate::client::WorkloadVolumeError::Verification(message) => message.into(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dispatch_requires_live_coverage_for_the_admitted_limits() {
        use citadel_platforms::security::{ExceptionKind, LimitAllowance};
        let now = chrono::Utc::now();
        let later = now + chrono::Duration::minutes(1);
        let mut admission = WorkloadAdmission::default();
        admission.policy.restrict_limits = true;
        admission.policy.max_nano_cpus = Some(1_000_000_000);
        let grant = |end| LimitAllowance {
            metric: ExceptionKind::Cpu,
            maximum: Some(2_000_000_000),
            service: None,
            host_request: None,
            expires_at: Some(end),
        };
        let request = |cpu: i64| serde_json::json!({"TaskTemplate":{"Resources":{"Limits":{"NanoCPUs":cpu}}}});
        admission.allowances.push(grant(now));
        assert!(check_dispatch_grants(&request(2_000_000_000), &admission, now).is_err());
        assert!(check_dispatch_grants(&request(1_000_000_000), &admission, now).is_ok());
        admission.allowances.push(grant(later));
        assert!(check_dispatch_grants(&request(2_000_000_000), &admission, now).is_ok());
        assert!(check_dispatch_grants(&request(2_000_000_000), &admission, later).is_err());
    }

    #[test]
    fn process_isolation_reports_the_task_setting_without_blaming_networks() {
        let endpoint = DockerEndpoint::Unix("/unused.sock".into());
        let mut spec = json!({"TaskTemplate":{"ContainerSpec":{
            "Isolation":"process","Privileges":{"AppArmor":{"Profile":"private-profile"}}
        }}});
        let mut admission = WorkloadAdmission::default();
        let error = admit(&mut spec, &admission, &endpoint).unwrap_err();
        assert!(error.contains("process isolation"));
        admission.policy.mode = PolicyMode::Evaluate;
        let findings = admit(&mut spec, &admission, &endpoint)
            .unwrap()
            .violations
            .join(" ");
        assert!(findings.contains("Privileges.AppArmor"));
        assert!(!findings.contains("Networks") && !findings.contains("private-profile"));
    }

    #[test]
    fn worker_support_requires_verified_placement() {
        let node = |id: &str, os: &str, version: &str| crate::client::projection::SwarmNode {
            id: id.into(),
            description: json!({"Platform":{"OS":os},"Engine":{"EngineVersion":version}}),
            ..Default::default()
        };
        let nodes = [
            node("manager", "linux", "29.1.0"),
            node("old", "linux", "24.0.9"),
            node("windows", "windows", "29.1.0"),
        ];
        assert!(!workers_support_nnp(&nodes, &Value::Null));
        assert!(workers_support_nnp(&nodes, &json!(["node.id == manager"])));
        assert!(!workers_support_nnp(&nodes, &json!(["node.id==missing"])));
        assert!(!workers_support_nnp(&nodes, &json!(["node.id==windows"])));
    }
}
