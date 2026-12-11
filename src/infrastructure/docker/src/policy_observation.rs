//! Read-only checks on the owning daemon. Return policy evidence, never the inspect document.
use crate::{
    client::DockerClient,
    containers::admission::{container_findings, quota_nanos},
    swarm::protections::{template_findings, verify_target},
};
use citadel_contracts::citadel::shared_models::v1::{
    WorkloadObservation, WorkloadObservationRequest,
};
use citadel_platforms::{
    RuntimeCapabilityError, RuntimeErrorKind,
    security::{PolicyMode, Protection, WorkloadAdmission, WorkloadPolicy},
};
use serde_json::Value;

fn fingerprint(values: &[&Value]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(serde_json::to_vec(values).expect("serializable Docker fields"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn unverified() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Conflict,
        "Could not verify the workload on its owning daemon.",
        false,
    )
}

fn inspection_error(error: crate::client::DockerError) -> RuntimeCapabilityError {
    let error = crate::client::runtime::normalize_docker_error(error);
    RuntimeCapabilityError::new(
        error.kind,
        "Docker could not inspect the workload.",
        error.retryable,
    )
}

fn policy(request: &WorkloadObservationRequest) -> Result<WorkloadPolicy, RuntimeCapabilityError> {
    if request.id.is_empty() || request.id.len() > 128 || request.policy_json.len() > 4096 {
        return Err(unverified());
    }
    let policy: WorkloadPolicy =
        serde_json::from_str(&request.policy_json).map_err(|_| unverified())?;
    if policy.mode == PolicyMode::Disabled || policy.validate().is_err() {
        return Err(unverified());
    }
    Ok(policy)
}

impl DockerClient {
    async fn observed_mounts(
        &self,
        mounts: &[Value],
        template: Option<&Value>,
        findings: &mut Vec<String>,
    ) -> bool {
        let mut complete = true;
        if let Some(constraints) = template
            && mounts.iter().any(|m| {
                m["Type"] == "bind"
                    || (m["Type"] == "volume"
                        && m["Source"].as_str().is_some_and(|s| !s.is_empty()))
            })
            && self
                .verify_swarm_storage_placement(constraints)
                .await
                .is_err()
        {
            return false;
        }
        for mount in mounts {
            match mount["Type"].as_str() {
                Some("bind") => match mount["Source"]
                    .as_str()
                    .and_then(|path| crate::stacks::exposes_socket(path, self.endpoint()).ok())
                {
                    Some(true) => {
                        findings.push("Remove the mount exposing the Docker control socket.".into())
                    }
                    None => complete = false,
                    _ => {}
                },
                Some("tmpfs") => {}
                Some("volume") => {
                    if template.is_some() && (mount["Source"].is_null() || mount["Source"] == "") {
                        // Anonymous volumes are created per task. Only the template driver
                        // is observable, including when there are no running replicas.
                        let driver = &mount["VolumeOptions"]["DriverConfig"];
                        complete &= (mount["VolumeOptions"].is_null()
                            || mount["VolumeOptions"].is_object())
                            && (driver.is_null() || driver.is_object())
                            && (driver["Name"].is_null()
                                || matches!(driver["Name"].as_str(), Some("" | "local")))
                            && (driver["Options"].is_null()
                                || driver["Options"]
                                    .as_object()
                                    .is_some_and(|opts| opts.is_empty()));
                        continue;
                    }
                    let key = if template.is_some() { "Source" } else { "Name" };
                    let Some(name) = mount[key].as_str() else {
                        complete = false;
                        continue;
                    };
                    match self.inspect_volume(name).await {
                        Ok(volume)
                            if volume.name == name
                                && volume.driver == "local"
                                && volume.options.is_empty() =>
                        {
                            ()
                        }
                        _ => complete = false,
                    }
                }
                _ => complete = false,
            }
        }
        complete
    }

    pub async fn observe_container_policy(
        &self,
        request: &WorkloadObservationRequest,
    ) -> Result<WorkloadObservation, RuntimeCapabilityError> {
        let policy = policy(request)?;
        let generation = self.daemon_generation();
        let observed_at_ms = chrono::Utc::now().timestamp_millis();
        let doc = self
            .inspect_container_document(&request.id)
            .await
            .map_err(inspection_error)?;
        let labels = &doc["Config"]["Labels"];
        if doc["Id"].as_str() != Some(&request.id)
            || request
                .project
                .as_deref()
                .is_some_and(|p| labels["com.docker.compose.project"] != p)
            || request
                .compose_service
                .as_deref()
                .is_some_and(|s| labels["com.docker.compose.service"] != s)
        {
            return Err(unverified());
        }
        let h = &doc["HostConfig"];
        let mounts = doc["Mounts"].as_array().ok_or_else(unverified)?;
        if !h.is_object() || !doc["Config"].is_object() {
            return Err(unverified());
        }
        let info = self.info().await.map_err(inspection_error)?;
        let support = &info.security;
        let cpu = h["NanoCpus"]
            .as_i64()
            .filter(|v| *v > 0)
            .or_else(|| quota_nanos(h["CpuQuota"].as_i64(), h["CpuPeriod"].as_i64()));
        let mut findings = container_findings(
            &doc,
            mounts.iter().any(|m| m["Type"] == "bind"),
            &policy,
            // Core supplies a project for Stack members. Other container scans target Deployments.
            Some(if request.project.is_some() {
                citadel_primitives::ResourceType::Stack
            } else {
                citadel_primitives::ResourceType::Deployment
            }),
            support,
            cpu,
            h["Memory"].as_i64(),
        );
        let mut complete = self.observed_mounts(mounts, None, &mut findings).await;
        complete &= container_evidence(&doc, &policy);
        if policy.restrict_limits {
            complete &= policy.max_nano_cpus.is_none() || support.cpu_cfs_quota == Some(true);
            complete &= policy.max_memory_bytes.is_none() || support.memory_limit == Some(true);
        }
        if generation != self.daemon_generation() {
            return Err(unverified());
        }
        findings.sort();
        findings.dedup();
        Ok(WorkloadObservation {
            host_deviations: host_deviations(
                &policy,
                h["NetworkMode"] == "host",
                mounts,
                h["Devices"].as_array().is_some_and(|v| !v.is_empty()),
            ),
            fingerprint: fingerprint(&[h, &doc["Config"]["User"], &doc["Mounts"]]),
            id: request.id.clone(),
            service_version: None,
            findings,
            complete,
            observed_at_ms,
            daemon_generation: generation,
            daemon_id: info.id,
            node_id: info.swarm.map(|swarm| swarm.node_id).unwrap_or_default(),
        })
    }

    pub async fn observe_service_policy(
        &self,
        request: &WorkloadObservationRequest,
    ) -> Result<WorkloadObservation, RuntimeCapabilityError> {
        let mut policy = policy(request)?;
        let generation = self.daemon_generation();
        let observed_at_ms = chrono::Utc::now().timestamp_millis();
        let service = self
            .inspect_service_document(&request.id)
            .await
            .map_err(inspection_error)?;
        let info = self.info().await.map_err(inspection_error)?;
        let version = service["Version"]["Index"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or_else(unverified)?;
        let spec = &service["Spec"];
        let task = &spec["TaskTemplate"];
        let container = &task["ContainerSpec"];
        if service["ID"] != request.id
            || !service_evidence(task)
            || !(spec["Networks"].is_null() || spec["Networks"].is_array())
            || request
                .project
                .as_deref()
                .is_some_and(|p| spec["Labels"]["com.docker.stack.namespace"] != p)
        {
            return Err(unverified());
        }
        if let (Some(p), Some(s)) = (&request.project, &request.compose_service)
            && spec["Name"] != format!("{p}_{s}")
        {
            return Err(unverified());
        }
        let host = task["Networks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|n| n["Target"] == "host");
        let mut findings = Vec::new();
        template_findings(container, host, &policy, &mut findings);
        let mut complete = self
            .observed_mounts(
                container["Mounts"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                Some(&task["Placement"]["Constraints"]),
                &mut findings,
            )
            .await;
        if policy.protections.contains(&Protection::NoNewPrivileges)
            && container["Privileges"]["NoNewPrivileges"] != true
        {
            if request.project.is_some() {
                findings.extend(citadel_stacks::StackPolicyRule::SwarmNoNewPrivileges.remedy());
            } else {
                let message = if policy.mode == PolicyMode::Enforced {
                    "No-new-privileges is off. Select Apply to enable it on supported nodes."
                } else {
                    "No-new-privileges is off in the Service template."
                };
                findings.push(message.into());
            }
        }
        // Target verification collects every rule without enforcing during observation.
        policy.mode = PolicyMode::Evaluate;
        let admission = WorkloadAdmission {
            policy,
            ..Default::default()
        };
        let (target, supported) = verify_target(spec, &admission, self)
            .await
            .map_err(|_| unverified())?;
        complete &= supported;
        let host_driver = citadel_platforms::security::network_isolation_finding(Some("host"))
            .is_some_and(|reason| target.violations.iter().any(|r| r == reason));
        let host_deviations = host_deviations(
            &admission.policy,
            host || host_driver,
            container["Mounts"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
            false,
        );
        findings.extend(target.violations);
        if generation != self.daemon_generation() {
            return Err(unverified());
        }
        findings.sort();
        findings.dedup();
        Ok(WorkloadObservation {
            id: request.id.clone(),
            service_version: Some(version),
            host_deviations,
            fingerprint: fingerprint(&[
                &service["Version"]["Index"],
                &container["Privileges"],
                &task["Resources"],
            ]),
            findings,
            complete,
            observed_at_ms,
            daemon_generation: generation,
            daemon_id: info.id,
            node_id: info.swarm.map(|swarm| swarm.node_id).unwrap_or_default(),
        })
    }
}

fn host_deviations(
    policy: &WorkloadPolicy,
    host_network: bool,
    mounts: &[Value],
    devices: bool,
) -> Vec<String> {
    [
        (Protection::HostNamespaces, host_network, "HostNetwork"),
        (
            Protection::HostStorage,
            mounts.iter().any(|m| m["Type"] == "bind"),
            "HostPath",
        ),
        (Protection::HostDevices, devices, "HostDevice"),
    ]
    .into_iter()
    .filter(|(rule, present, _)| *present && policy.protections.contains(rule))
    .map(|(_, _, metric)| metric.to_owned())
    .collect()
}

fn service_evidence(task: &Value) -> bool {
    let c = &task["ContainerSpec"];
    let valid = |v: &Value, check: fn(&Value) -> bool| v.is_null() || check(v);
    c["Image"].as_str().is_some_and(|image| !image.is_empty())
        && valid(&c["Mounts"], Value::is_array)
        && valid(&c["CapabilityAdd"], Value::is_array)
        && valid(&c["Sysctls"], Value::is_object)
        && valid(&c["Privileges"], Value::is_object)
        && valid(&c["ReadOnly"], Value::is_boolean)
        && valid(&c["User"], Value::is_string)
        && valid(&c["Isolation"], Value::is_string)
        && valid(&task["Networks"], Value::is_array)
        && valid(&task["Resources"], Value::is_object)
        && valid(&task["Resources"]["Limits"], Value::is_object)
        && valid(&task["Resources"]["Limits"]["NanoCPUs"], Value::is_i64)
        && valid(&task["Resources"]["Limits"]["MemoryBytes"], Value::is_i64)
}

// Optional fields omitted by the native Docker API (such as an empty Sysctls map)
// have defined defaults. A missing required HostConfig field cannot attest compliance.
fn container_evidence(doc: &Value, policy: &WorkloadPolicy) -> bool {
    use Protection::*;
    let h = &doc["HostConfig"];
    let enabled = |rule| policy.protections.contains(&rule);
    let list = |key: &str| h.get(key).is_some_and(|v| v.is_null() || v.is_array());
    let namespaces = [
        "NetworkMode",
        "PidMode",
        "IpcMode",
        "UTSMode",
        "UsernsMode",
        "CgroupnsMode",
    ];
    (!enabled(Privileged) || h["Privileged"].is_boolean())
        && (!enabled(HostNamespaces) && !(enabled(UnsafeSysctls) && h["Sysctls"].is_object())
            || namespaces.iter().all(|key| h[*key].is_string()))
        && (!enabled(HostStorage) || list("VolumesFrom"))
        && (!enabled(HostDevices)
            || ["Devices", "DeviceRequests", "DeviceCgroupRules"]
                .iter()
                .all(|key| list(key)))
        && (!enabled(AdditionalCapabilities) || list("CapAdd"))
        && (!enabled(ConfinementOverride) || h["Runtime"].is_string())
        && (!(enabled(ConfinementOverride) || enabled(NoNewPrivileges))
            || list("SecurityOpt")
                && h["SecurityOpt"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .all(Value::is_string))
        && (!enabled(NonRoot) || doc["Config"]["User"].is_string())
        && (!enabled(ReadOnlyRoot) || h["ReadonlyRootfs"].is_boolean())
        && (!enabled(UnsafeSysctls) || h["Sysctls"].is_null() || h["Sysctls"].is_object())
        && (!policy.restrict_limits
            || ((policy.max_memory_bytes.is_none() || h["Memory"].is_i64())
                && (policy.max_nano_cpus.is_none()
                    || ["NanoCpus", "CpuQuota", "CpuPeriod"]
                        .iter()
                        .all(|key| h[*key].is_i64()))))
}
