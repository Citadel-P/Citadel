//! Preflight an existing immutable container on the daemon that owns its mounts.
use crate::client::DockerClient;
use citadel_contracts::citadel::containers::v1::ContainerAdmissionDecision;
use citadel_platforms::{
    RuntimeCapabilityError, RuntimeErrorKind,
    security::{PolicyMode, Protection, WorkloadAdmission, numeric_non_root},
};
use citadel_primitives::ResourceType;
use serde_json::Value;

fn denied(message: &str) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(RuntimeErrorKind::Conflict, message, false)
}
pub(crate) fn quota_nanos(quota: Option<i64>, period: Option<i64>) -> Option<i64> {
    let quota = quota.filter(|q| *q > 0)?;
    let period = match period {
        None | Some(0) => 100_000,
        Some(p) if p > 0 => p,
        _ => return None,
    };
    i64::try_from((i128::from(quota) * 1_000_000_000 + i128::from(period) - 1) / i128::from(period))
        .ok()
}
impl DockerClient {
    pub async fn check_existing_container(
        &self,
        id: &str,
        admission: &WorkloadAdmission,
    ) -> Result<Vec<String>, RuntimeCapabilityError> {
        self.check_container_in_operation(id, admission, &crate::client::OperationMounts::default())
            .await
            .and_then(|decision| match decision.denial {
                Some(reason) => Err(denied(&reason)),
                None => Ok(decision.findings),
            })
    }

    pub async fn check_container_admission_batch(
        &self,
        targets: &[(String, WorkloadAdmission)],
    ) -> Result<Vec<ContainerAdmissionDecision>, RuntimeCapabilityError> {
        if targets.is_empty() || targets.len() > citadel_platforms::containers::MAX_CONTAINER_BATCH
        {
            return Err(denied("Invalid container admission batch size."));
        }
        let generation = self.daemon_generation();
        let snapshot = crate::client::OperationMounts::default();
        let mut decisions = Vec::with_capacity(targets.len());
        for (id, policy) in targets {
            let result = self
                .check_container_in_operation(id, policy, &snapshot)
                .await;
            let decision = match result {
                Ok(decision) => decision,
                Err(error)
                    if matches!(
                        error.kind,
                        RuntimeErrorKind::Conflict
                            | RuntimeErrorKind::InvalidRequest
                            | RuntimeErrorKind::PermissionDenied
                    ) =>
                {
                    ContainerAdmissionDecision {
                        id: id.clone(),
                        denial: Some(error.message),
                        authorization_denied: error.kind == RuntimeErrorKind::PermissionDenied,
                        ..Default::default()
                    }
                }
                Err(error) => return Err(error),
            };
            decisions.push(decision);
        }
        if generation != self.daemon_generation() {
            return Err(denied(
                "Docker changed during admission. Retry the operation.",
            ));
        }
        Ok(decisions)
    }
    async fn check_container_in_operation(
        &self,
        id: &str,
        admission: &WorkloadAdmission,
        snapshot: &crate::client::OperationMounts,
    ) -> Result<ContainerAdmissionDecision, RuntimeCapabilityError> {
        let doc = self.inspect_container_document(id).await.map_err(|error| {
            let error = crate::client::runtime::normalize_docker_error(error);
            RuntimeCapabilityError::new(
                error.kind,
                "Docker could not inspect the container to verify Platform protections.",
                error.retryable,
            )
        })?;
        if doc["Id"].as_str() != Some(id) {
            return Err(denied(
                "Could not verify Platform protections for this container on its owning daemon.",
            ));
        }
        self.admit_existing_container(&doc, admission, snapshot)
            .await
    }

    async fn admit_existing_container(
        &self,
        doc: &Value,
        admission: &WorkloadAdmission,
        snapshot: &crate::client::OperationMounts,
    ) -> Result<ContainerAdmissionDecision, RuntimeCapabilityError> {
        let mounts = doc["Mounts"]
            .as_array()
            .ok_or_else(|| denied("Docker did not report this container's mounts. Check the container on its owning daemon before retrying."))?;
        let mut binds = Vec::new();
        let mut volumes = std::collections::BTreeMap::new();
        for mount in mounts {
            match mount["Type"].as_str() {
                Some("bind") => {
                    let path = mount["Source"]
                        .as_str()
                        .ok_or_else(|| denied("Mounts: Docker did not report the bind source. Recreate the container with an explicit source or a named volume."))?;
                    binds.push(path.to_owned());
                    if crate::stacks::exposes_socket(path, self.endpoint())
                        .map_err(|_| denied("Mounts: Citadel could not verify the bind source. Use a verifiable host path or a named volume."))?
                    {
                        return Err(denied(
                            "Mounts: this container exposes the Docker control socket. Recreate it without that mount.",
                        ));
                    }
                }
                Some("volume") => {
                    if !admission.storage.allows(mount["RW"] == false) {
                        return Err(RuntimeCapabilityError::new(
                            RuntimeErrorKind::PermissionDenied,
                            crate::client::WorkloadVolumeError::PermissionDenied.message(),
                            false,
                        ));
                    }
                    let name = mount["Name"]
                        .as_str()
                        .ok_or_else(|| denied("Mounts: Docker did not report the mounted volume name. Check the volume attachment on the owning daemon."))?;
                    let (_, read_only) = volumes.entry(name.to_owned()).or_insert((true, true));
                    *read_only &= mount["RW"] == false;
                }
                Some("tmpfs") => {}
                _ => {
                    return Err(denied(
                        "Mounts: Docker did not report a supported mount type. Recreate the container with permitted bind, volume or tmpfs mounts.",
                    ));
                }
            }
        }
        if !binds.is_empty() && !admission.storage.use_host_binds {
            return Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::PermissionDenied,
                "Host bind mounts require an administrator to start this container.",
                false,
            ));
        }
        self.verify_volumes_in_operation(&volumes, admission.storage, snapshot)
            .await
            .map_err(|error| match error {
                crate::client::WorkloadVolumeError::PermissionDenied => {
                    RuntimeCapabilityError::new(
                        RuntimeErrorKind::PermissionDenied,
                        error.message(),
                        false,
                    )
                }
                crate::client::WorkloadVolumeError::Verification(message) => denied(message),
            })?;
        self.verify_binds_in_operation(&binds, snapshot)
            .await
            .map_err(denied)?;
        let service = doc["Config"]["Labels"]["com.docker.compose.service"].as_str();
        let policy = admission.effective_policy(service, chrono::Utc::now());
        let mut decision = ContainerAdmissionDecision {
            id: doc["Id"].as_str().unwrap_or_default().into(),
            ..Default::default()
        };
        if policy.mode == PolicyMode::Disabled {
            return Ok(decision);
        }
        let h = &doc["HostConfig"];
        if !h.is_object() {
            return Err(denied(
                "Docker did not report HostConfig. Verify that the owning daemon can inspect the container before retrying.",
            ));
        }
        let support = if policy.restrict_limits {
            self.info().await.map(|i| i.security).unwrap_or_default()
        } else {
            Default::default()
        };
        let cpu = h["NanoCpus"]
            .as_i64()
            .filter(|v| *v > 0)
            .or_else(|| quota_nanos(h["CpuQuota"].as_i64(), h["CpuPeriod"].as_i64()));
        let memory = h["Memory"].as_i64();
        decision.grant_deadline_ms = admission
            .required_grant_deadline(service, cpu, memory, &[])
            .map(|time| time.timestamp_millis());
        let findings = container_findings(
            doc,
            !binds.is_empty(),
            &policy,
            admission.workload_kind,
            &support,
            cpu,
            memory,
        );
        if policy.mode == PolicyMode::Enforced && !findings.is_empty() {
            decision.denial = Some(format!(
                "Blocked by platform protections. {}",
                findings.join(" ")
            ));
        }
        decision.findings = findings;
        Ok(decision)
    }
}

pub(crate) fn container_findings(
    doc: &Value,
    has_binds: bool,
    policy: &citadel_platforms::security::WorkloadPolicy,
    owner: Option<ResourceType>,
    support: &citadel_platforms::DockerSecurityObservation,
    cpu: Option<i64>,
    memory: Option<i64>,
) -> Vec<String> {
    let h = &doc["HostConfig"];
    let mut findings = policy.limit_violations(cpu, memory, support);
    let mut shared_namespace = false;
    let deployment = owner == Some(ResourceType::Deployment);
    for (key, namespace, remedy) in [
        (
            "NetworkMode",
            "network",
            if deployment {
                "Select an isolated Docker network under Config → Networks, save, then select Redeploy."
            } else {
                "Recreate the container on an isolated Docker network."
            },
        ),
        (
            "PidMode",
            "PID",
            "Remove the shared PID mode when recreating the container.",
        ),
        ("IpcMode", "IPC", "Recreate the container with private IPC."),
        (
            "UTSMode",
            "UTS (hostname)",
            "Remove the shared UTS mode when recreating the container.",
        ),
        (
            "UsernsMode",
            "user",
            "Remove the host user namespace override when recreating the container.",
        ),
        (
            "CgroupnsMode",
            "cgroup",
            match owner {
                Some(ResourceType::Deployment) if policy.mode == PolicyMode::Enforced => {
                    "Select Redeploy to isolate it."
                }
                Some(ResourceType::Deployment) => {
                    "Select Private under Config → Security, then redeploy."
                }
                Some(ResourceType::Stack) => {
                    "For a Standalone Stack, set cgroup: private on the service and redeploy."
                }
                _ => "Recreate the container with a private cgroup namespace.",
            },
        ),
    ] {
        let mode = h[key].as_str().unwrap_or_default();
        let owner = match mode {
            "host" => "the host",
            joined if joined.starts_with("container:") => "another container",
            _ => continue,
        };
        shared_namespace = true;
        if policy.protections.contains(&Protection::HostNamespaces) {
            let mut finding =
                format!("This container shares its {namespace} namespace with {owner}.");
            if !remedy.is_empty() {
                finding.push(' ');
                finding.push_str(remedy);
            }
            findings.push(finding);
        }
    }
    let has_entries = |v: &Value| v.as_array().is_some_and(|a| !a.is_empty());
    let opts = h["SecurityOpt"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let nnp = |v: &str| {
        matches!(
            v,
            "no-new-privileges" | "no-new-privileges=true" | "no-new-privileges:true"
        )
    };
    for (rule, violated, message) in [
        (
            Protection::Privileged,
            h["Privileged"] == true,
            if deployment {
                "This container runs in privileged mode. Review its saved configuration and select Redeploy."
            } else {
                "This container runs in privileged mode. Recreate it as an unprivileged container."
            },
        ),
        (
            Protection::HostStorage,
            has_binds,
            "Replace host bind mounts with managed volumes or tmpfs.",
        ),
        (
            Protection::HostStorage,
            has_entries(&h["VolumesFrom"]),
            "Remove inherited mounts (VolumesFrom) and attach the required managed volumes directly.",
        ),
        (
            Protection::HostDevices,
            has_entries(&h["Devices"]),
            "Remove host device mappings (Devices) from the container configuration.",
        ),
        (
            Protection::HostDevices,
            has_entries(&h["DeviceRequests"]),
            "Remove the container's device requests (DeviceRequests).",
        ),
        (
            Protection::HostDevices,
            has_entries(&h["DeviceCgroupRules"]),
            "Remove the container's device access rules (DeviceCgroupRules).",
        ),
        (
            Protection::AdditionalCapabilities,
            has_entries(&h["CapAdd"]),
            "Remove added Linux capabilities (CapAdd) from the container configuration.",
        ),
        (
            Protection::ConfinementOverride,
            opts.clone().any(|v| !nnp(v)),
            "Remove security options (SecurityOpt) other than no-new-privileges.",
        ),
        (
            Protection::ConfinementOverride,
            h["Runtime"]
                .as_str()
                .is_some_and(|v| !v.is_empty() && v != "runc"),
            "Use the standard runc container runtime (Runtime).",
        ),
        (
            Protection::NoNewPrivileges,
            !opts.clone().any(nnp),
            match owner {
                Some(ResourceType::Deployment) if policy.mode == PolicyMode::Enforced => {
                    "No-new-privileges is off. Select Redeploy to enable it."
                }
                Some(ResourceType::Deployment) => {
                    "No-new-privileges is off. Enable Prevent privilege escalation under Config → Security, then redeploy."
                }
                Some(ResourceType::Stack) => {
                    "No-new-privileges is off. For a Standalone Stack, add no-new-privileges to the service’s security_opt list and redeploy."
                }
                _ => {
                    "No-new-privileges is off. Recreate the container with no-new-privileges enabled."
                }
            },
        ),
        (
            Protection::NonRoot,
            !doc["Config"]["User"].as_str().is_some_and(numeric_non_root),
            if deployment {
                "Citadel could not verify a non-root user. Set Runtime user ID to a positive UID under Config → Lifecycle, save, then select Redeploy."
            } else {
                "Citadel could not verify a non-root user for this container. Use the application's numeric user ID (greater than zero)."
            },
        ),
        (
            Protection::ReadOnlyRoot,
            h["ReadonlyRootfs"] != true,
            if deployment {
                "The root filesystem is writable. Enable Read-only root filesystem under Config → Lifecycle and attach writable volumes for application data, then redeploy."
            } else {
                "The root filesystem is writable. Recreate the container with a read-only root and writable volumes for application data."
            },
        ),
        (
            Protection::UnsafeSysctls,
            h["Sysctls"].as_object().is_some_and(|s| {
                s.keys().any(|k| {
                    shared_namespace
                        || !matches!(
                            k.as_str(),
                            "net.ipv4.ip_unprivileged_port_start"
                                | "net.ipv4.ip_local_port_range"
                                | "net.ipv4.tcp_syncookies"
                        )
                })
            }),
            if shared_namespace {
                "Sysctls: remove the sysctl settings or recreate the container with isolated namespaces before using approved network sysctls."
            } else {
                "Sysctls: use only net.ipv4.ip_unprivileged_port_start, net.ipv4.ip_local_port_range or net.ipv4.tcp_syncookies."
            },
        ),
    ] {
        if violated && policy.protections.contains(&rule) {
            findings.push(message.into());
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn quota_period_is_compared_in_nanocpus_without_rounding_down() {
        assert_eq!(quota_nanos(Some(25_000), Some(100_000)), Some(250_000_000));
        assert_eq!(quota_nanos(Some(25_000), None), Some(250_000_000));
        assert_eq!(quota_nanos(Some(1), Some(3)), Some(333_333_334));
        assert_eq!(quota_nanos(Some(-1), None), None);
    }

    #[test]
    fn remediation_follows_citadel_ownership_even_with_old_or_missing_compose_labels() {
        let cases = [
            (
                Some(ResourceType::Deployment),
                "Config → Security",
                "Select Redeploy",
            ),
            (
                Some(ResourceType::Stack),
                "Standalone Stack",
                "Standalone Stack",
            ),
            (None, "Recreate the container", "Recreate the container"),
        ];
        for (owner, evaluated, enforced) in cases {
            for labels in [
                json!({}),
                json!({"com.docker.compose.service":"old-service"}),
            ] {
                let doc = json!({"Config":{"Labels":labels}, "HostConfig":{"CgroupnsMode":"host"}});
                for (mode, expected) in [
                    (PolicyMode::Evaluate, evaluated),
                    (PolicyMode::Enforced, enforced),
                ] {
                    let policy = citadel_platforms::security::WorkloadPolicy {
                        mode,
                        ..Default::default()
                    };
                    let findings = container_findings(
                        &doc,
                        false,
                        &policy,
                        owner,
                        &Default::default(),
                        None,
                        None,
                    );
                    assert_eq!(findings.len(), 2);
                    assert!(
                        findings.iter().all(|message| message.contains(expected)),
                        "{findings:?}"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn adopted_container_reports_each_conflict_and_keeps_join_targets_private() {
        let client = DockerClient::new("/unused.sock", Duration::from_secs(1)).unwrap();
        let mut admission = WorkloadAdmission {
            workload_kind: Some(ResourceType::Deployment),
            ..Default::default()
        };
        let mut doc = json!({
            "Mounts": [],
            "HostConfig": {"NetworkMode": "bridge", "IpcMode": "private", "CgroupnsMode": "host"}
        });

        let decision = client
            .admit_existing_container(&doc, &admission, &crate::client::OperationMounts::default())
            .await
            .unwrap();
        let reason = decision.denial.unwrap();
        assert!(!decision.authorization_denied);
        assert_eq!(decision.findings.len(), 2);
        assert!(reason.contains("cgroup namespace with the host. Select Redeploy to isolate it."));
        assert!(reason.contains("No-new-privileges is off. Select Redeploy to enable it."));
        assert!(!reason.contains("network namespace"));

        admission.policy.mode = PolicyMode::Evaluate;
        doc["HostConfig"]["PidMode"] = json!("container:private-target");
        let findings = client
            .admit_existing_container(&doc, &admission, &crate::client::OperationMounts::default())
            .await
            .unwrap()
            .findings;
        assert_eq!(findings.len(), 3);
        assert!(
            findings
                .iter()
                .any(|f| f.contains("PID namespace with another container."))
        );
        assert!(findings.iter().all(|f| !f.contains("private-target")));

        admission.policy.mode = PolicyMode::Enforced;
        doc["HostConfig"] = json!({"NetworkMode":"bridge", "CgroupnsMode":"private", "SecurityOpt":["no-new-privileges:true"]});
        assert!(
            client
                .admit_existing_container(
                    &doc,
                    &admission,
                    &crate::client::OperationMounts::default()
                )
                .await
                .unwrap()
                .findings
                .is_empty()
        );
    }
    #[tokio::test]
    async fn missing_named_volume_permission_is_an_authorization_denial() {
        let client = DockerClient::new("/unused.sock", Duration::from_secs(1)).unwrap();
        let doc = json!({"Mounts": [{"Type":"volume","Name":"test-data","RW":true}]});
        let error = client
            .admit_existing_container(
                &doc,
                &WorkloadAdmission::default(),
                &crate::client::OperationMounts::default(),
            )
            .await
            .unwrap_err();
        assert_eq!(error.kind, RuntimeErrorKind::PermissionDenied);
    }

    #[tokio::test]
    async fn denying_host_mount_access_does_not_evaluate_the_workload_policy() {
        let client = DockerClient::new("/unused.sock", Duration::from_secs(1)).unwrap();
        let doc = json!({
            "Mounts": [{"Type":"bind","Source":"/srv/example","Destination":"/config","RW":false}],
            "HostConfig": {"NetworkMode":"bridge"}
        });
        for mode in [PolicyMode::Disabled, PolicyMode::Evaluate] {
            let mut admission = WorkloadAdmission::default();
            admission.policy.mode = mode;
            let error = client
                .admit_existing_container(
                    &doc,
                    &admission,
                    &crate::client::OperationMounts::default(),
                )
                .await
                .unwrap_err();
            assert_eq!(error.kind, RuntimeErrorKind::PermissionDenied);
        }
    }
}
