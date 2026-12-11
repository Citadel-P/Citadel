//! Workload admission settings owned by a logical Platform.
use super::LimitAllowance;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyMode {
    #[default]
    Enforced,
    Evaluate,
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Protection {
    Privileged,
    EngineControlMount,
    HostNamespaces,
    HostDevices,
    HostStorage,
    AdditionalCapabilities,
    ConfinementOverride,
    NoNewPrivileges,
    NonRoot,
    ReadOnlyRoot,
    UnsafeSysctls,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WorkloadPolicy {
    pub mode: PolicyMode,
    pub protections: BTreeSet<Protection>,
    pub restrict_limits: bool,
    pub max_nano_cpus: Option<i64>,
    pub max_memory_bytes: Option<i64>,
}

impl Default for WorkloadPolicy {
    fn default() -> Self {
        use Protection::*;
        Self {
            mode: PolicyMode::Enforced,
            protections: [
                Privileged,
                EngineControlMount,
                HostNamespaces,
                HostDevices,
                HostStorage,
                AdditionalCapabilities,
                ConfinementOverride,
                NoNewPrivileges,
                UnsafeSysctls,
            ]
            .into(),
            restrict_limits: false,
            max_nano_cpus: None,
            max_memory_bytes: None,
        }
    }
}

/// Docker's smallest container CPU and memory limits.
pub const MIN_NANO_CPUS: i64 = 10_000_000;
pub const MIN_MEMORY_BYTES: i64 = 6 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default)]
pub struct HostCapacity {
    pub nano_cpus: Option<i64>,
    pub memory_bytes: Option<i64>,
}

impl WorkloadPolicy {
    pub fn validate_ceilings(
        &self,
        previous: &Self,
        capacity: HostCapacity,
    ) -> Result<(), &'static str> {
        if !self.restrict_limits {
            return Ok(());
        }
        let saved = |value: Option<i64>| value.filter(|_| previous.restrict_limits);
        if let Some(cpu) = self
            .max_nano_cpus
            .filter(|cpu| Some(*cpu) != saved(previous.max_nano_cpus))
        {
            if cpu < MIN_NANO_CPUS {
                return Err("The CPU ceiling must be at least 0.01 cores.");
            }
            if capacity.nano_cpus.is_some_and(|host| cpu > host) {
                return Err("The CPU ceiling cannot exceed the host's CPU count.");
            }
        }
        if let Some(memory) = self
            .max_memory_bytes
            .filter(|memory| Some(*memory) != saved(previous.max_memory_bytes))
        {
            if memory < MIN_MEMORY_BYTES {
                return Err("The memory ceiling must be at least 6 MiB.");
            }
            if capacity.memory_bytes.is_some_and(|host| memory > host) {
                return Err("The memory ceiling cannot exceed the host's memory.");
            }
        }
        Ok(())
    }
}

pub const LIMIT_EXCEPTION_NOTICE: &str = "An approved workload exception was used.";
pub const NO_NEW_PRIVILEGES_NOTICE: &str = "Citadel will leave no-new-privileges unchanged.";

/// Admission notices are informational; every other admission message is a warning.
#[must_use]
pub fn is_admission_notice(message: &str) -> bool {
    matches!(
        message,
        LIMIT_EXCEPTION_NOTICE | NO_NEW_PRIVILEGES_NOTICE
        // Saved Swarm operations may still carry the previous notice.
        | "Security options: no-new-privileges would be applied in Enforced mode."
    )
}

/// Explain a failed isolation check without including the network name or daemon error.
pub fn network_isolation_finding(driver: Option<&str>) -> Option<&'static str> {
    match driver {
        Some("host") => {
            Some("Networks: this network uses the host driver. Choose an isolated Docker network.")
        }
        None | Some("") => Some(
            "Networks: Docker did not confirm the network driver. Check that the network exists on the target and uses an isolated driver.",
        ),
        _ => None,
    }
}

impl WorkloadPolicy {
    pub fn for_new_platform(swarm: bool) -> Self {
        let mut policy = Self {
            mode: PolicyMode::Evaluate,
            ..Self::default()
        };
        // One cluster-wide policy also applies to the Docker stack deploy CLI.
        if swarm {
            policy.protections.remove(&Protection::NoNewPrivileges);
        }
        policy
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.max_nano_cpus.is_some_and(|v| v <= 0)
            || self.max_memory_bytes.is_some_and(|v| v <= 0)
        {
            return Err("CPU and memory ceilings must be positive.");
        }
        if self.restrict_limits && self.max_nano_cpus.is_none() && self.max_memory_bytes.is_none() {
            return Err("Set a CPU or memory ceiling before restricting resource limits.");
        }
        Ok(())
    }

    /// Called after checking the effective policy. Record use only when the actual
    /// value needed the higher allowance and the runtime supports the limit.
    pub fn uses_raised_limit(
        &self,
        base: &Self,
        cpu: Option<i64>,
        memory: Option<i64>,
        support: &crate::DockerSecurityObservation,
    ) -> bool {
        self.mode == PolicyMode::Enforced && self.restrict_limits && [
            (base.max_nano_cpus, self.max_nano_cpus, cpu, support.cpu_cfs_quota),
            (base.max_memory_bytes, self.max_memory_bytes, memory, support.memory_limit),
        ].into_iter().any(|(base, effective, actual, supported)| {
            matches!((base, effective, actual), (Some(base), Some(max), Some(value)) if supported == Some(true) && base < value && value <= max)
        })
    }

    /// Check only enabled ceilings, against the effective per-container hard limits.
    pub fn limit_violations(
        &self,
        cpu: Option<i64>,
        memory: Option<i64>,
        support: &crate::DockerSecurityObservation,
    ) -> Vec<String> {
        self.limit_checks(cpu, memory, Some(support))
    }

    pub fn limit_bounds(&self, cpu: Option<i64>, memory: Option<i64>) -> Vec<String> {
        self.limit_checks(cpu, memory, None)
    }

    fn limit_checks(
        &self,
        cpu: Option<i64>,
        memory: Option<i64>,
        support: Option<&crate::DockerSecurityObservation>,
    ) -> Vec<String> {
        let mut findings = Vec::new();
        if self.mode == PolicyMode::Disabled || !self.restrict_limits {
            return findings;
        }
        for (resource, maximum, actual, supported, format_limit) in [
            (
                "CPU",
                self.max_nano_cpus,
                cpu,
                support.and_then(|s| s.cpu_cfs_quota),
                cpu_limit as fn(i64) -> String,
            ),
            (
                "memory",
                self.max_memory_bytes,
                memory,
                support.and_then(|s| s.memory_limit),
                memory_limit,
            ),
        ] {
            let Some(maximum) = maximum else { continue };
            if let Some(reason) = hard_limit_finding(
                resource,
                maximum,
                actual,
                supported,
                support.is_some(),
                format_limit,
            ) {
                findings.push(reason);
            }
        }
        findings
    }
}

pub fn cpu_limit_finding(
    maximum: i64,
    actual: Option<i64>,
    supported: Option<bool>,
) -> Option<String> {
    hard_limit_finding("CPU", maximum, actual, supported, true, cpu_limit)
}

pub fn memory_limit_finding(
    maximum: i64,
    actual: Option<i64>,
    supported: Option<bool>,
) -> Option<String> {
    hard_limit_finding("memory", maximum, actual, supported, true, memory_limit)
}

fn hard_limit_finding(
    resource: &str,
    maximum: i64,
    actual: Option<i64>,
    supported: Option<bool>,
    check_support: bool,
    format_limit: fn(i64) -> String,
) -> Option<String> {
    Some(match (supported, actual) {
        (Some(false), _) => format!(
            "The target reports that it cannot enforce a {resource} limit. Select a target that supports this limit."
        ),
        (None, _) if check_support => format!(
            "Citadel could not verify {resource} limit support on the target. Check the target daemon and workload placement."
        ),
        (_, Some(value)) if value > maximum => format!(
            "The {resource} hard limit is {}. Reduce it to {} or less.",
            format_limit(value),
            format_limit(maximum)
        ),
        (_, Some(value)) if value > 0 => return None,
        _ => format!(
            "The workload has no positive {resource} hard limit. Set one at or below {}.",
            format_limit(maximum)
        ),
    })
}

pub fn cpu_limit(nanos: i64) -> String {
    let fraction = format!("{:09}", nanos % 1_000_000_000);
    let whole = nanos / 1_000_000_000;
    match fraction.trim_end_matches('0') {
        "" => format!("{whole} CPU"),
        part => format!("{whole}.{part} CPU"),
    }
}

pub fn memory_limit(bytes: i64) -> String {
    if bytes % 1_048_576 == 0 {
        format!("{} MiB", bytes / 1_048_576)
    } else {
        format!("{bytes} bytes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limit_findings_distinguish_missing_excessive_and_unverified_limits() {
        let policy = WorkloadPolicy {
            restrict_limits: true,
            max_nano_cpus: Some(500_000_000),
            max_memory_bytes: Some(64 << 20),
            ..Default::default()
        };
        let mut support = crate::DockerSecurityObservation {
            cpu_cfs_quota: Some(true),
            memory_limit: Some(true),
            ..Default::default()
        };
        let findings = policy.limit_violations(None, Some(128 << 20), &support);
        assert!(
            findings[0].contains("no positive CPU hard limit") && findings[0].contains("0.5 CPU")
        );
        assert!(findings[1].contains("128 MiB") && findings[1].contains("64 MiB"));
        support.cpu_cfs_quota = None;
        support.memory_limit = Some(false);
        let findings = policy.limit_violations(None, None, &support);
        assert!(findings[0].contains("could not verify CPU"));
        assert!(findings[1].contains("cannot enforce a memory limit"));
    }

    #[test]
    fn network_messages_distinguish_host_from_missing_driver_evidence() {
        for driver in [None, Some("")] {
            assert!(
                network_isolation_finding(driver)
                    .unwrap()
                    .contains("did not confirm")
            );
        }
        assert!(
            network_isolation_finding(Some("host"))
                .unwrap()
                .contains("host driver")
        );
        assert_eq!(network_isolation_finding(Some("bridge")), None);
    }

    #[test]
    fn rollout_and_independent_ceilings() {
        let mut policy = WorkloadPolicy {
            mode: PolicyMode::Evaluate,
            ..Default::default()
        };
        assert!(serde_json::from_str::<WorkloadPolicy>(r#"{"mode":"Evaluate"}"#).is_err());
        assert_eq!(policy.mode, PolicyMode::Evaluate);
        assert_eq!(WorkloadPolicy::default().mode, PolicyMode::Enforced);
        assert!(!policy.restrict_limits);
        policy.restrict_limits = true;
        assert!(policy.validate().is_err());
        let support = crate::DockerSecurityObservation {
            memory_limit: Some(true),
            ..Default::default()
        };
        policy.max_memory_bytes = Some(1024);
        for limit in [None, Some(0), Some(-1), Some(1025)] {
            assert_eq!(policy.limit_violations(None, limit, &support).len(), 1);
        }
        for limit in [512, 1024] {
            assert!(
                policy
                    .limit_violations(None, Some(limit), &support)
                    .is_empty()
            );
        }
        assert_eq!(
            policy
                .limit_violations(None, Some(512), &Default::default())
                .len(),
            1
        );
        policy.mode = PolicyMode::Disabled;
        assert!(policy.limit_violations(None, None, &support).is_empty());
    }

    #[test]
    fn written_ceilings_respect_docker_minimums_and_standalone_capacity() {
        let mib = 1024 * 1024;
        let host = HostCapacity {
            nano_cpus: Some(2_000_000_000),
            memory_bytes: Some(8192 * mib),
        };
        let saved = WorkloadPolicy::default();
        let with = |cpu: Option<i64>, memory: Option<i64>| WorkloadPolicy {
            restrict_limits: true,
            max_nano_cpus: cpu,
            max_memory_bytes: memory,
            ..Default::default()
        };
        for invalid in [
            with(Some(MIN_NANO_CPUS - 1), None),
            with(None, Some(MIN_MEMORY_BYTES - 1)),
            with(Some(2_000_000_001), None),
            with(None, Some(8192 * mib + 1)),
        ] {
            assert!(invalid.validate_ceilings(&saved, host).is_err());
        }
        for valid in [
            with(Some(MIN_NANO_CPUS), Some(MIN_MEMORY_BYTES)),
            with(Some(2_000_000_000), Some(8192 * mib)),
        ] {
            assert!(valid.validate_ceilings(&saved, host).is_ok());
        }
        assert!(
            with(Some(3_000_000_000), None)
                .validate_ceilings(&saved, HostCapacity::default())
                .is_ok()
        );

        let out_of_range = with(None, Some(mib));
        let disabled = WorkloadPolicy {
            mode: PolicyMode::Disabled,
            ..out_of_range.clone()
        };
        assert!(disabled.validate_ceilings(&out_of_range, host).is_ok());
        let unrestricted = WorkloadPolicy {
            restrict_limits: false,
            ..out_of_range.clone()
        };
        assert!(unrestricted.validate_ceilings(&out_of_range, host).is_ok());
        assert!(out_of_range.validate_ceilings(&unrestricted, host).is_err());
    }
}

#[derive(Clone, Debug)]
pub struct StoredPolicy {
    pub policy: WorkloadPolicy,
    pub revision: i64,
    pub changed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub changed_by: Option<uuid::Uuid>,
}

#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    #[error("Platform not found.")]
    NotFound,
    #[error("The Platform protections changed. Review the current policy and try again.")]
    Conflict,
    #[error("A workload operation is in progress. Retry the security change when it finishes.")]
    ApplyingWorkload,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("Platform security storage failed: {0}")]
    Storage(String),
}

/// Snapshot sent with a signed execution request. Contains no workload data.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WorkloadAdmission {
    /// Citadel inventory owner used to choose actionable container findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload_kind: Option<citadel_primitives::ResourceType>,
    /// Immutable container identities recorded after successful applies on this host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_storage: Option<StackStorageContinuity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worker_volumes: Vec<WorkerVolumes>,
    pub policy: WorkloadPolicy,
    pub support: crate::DockerSecurityObservation,
    #[serde(default)]
    pub allowances: Vec<LimitAllowance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_key: Option<uuid::Uuid>,
    pub storage: WorkloadStorageAccess,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct StackStorageContinuity {
    pub stack_id: uuid::Uuid,
    pub container_ids: Vec<String>,
    #[serde(default)]
    pub service_mounts: Vec<SwarmVolumeMount>,
}

/// An attachment observed on a running task of an acknowledged Stack release.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SwarmVolumeMount {
    pub service: String,
    pub service_id: String,
    pub node_id: String,
    pub volume: String,
    pub destination: String,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WorkerVolumes {
    pub node: String,
    pub names: std::collections::BTreeSet<String>,
    pub checked_at: chrono::DateTime<chrono::Utc>,
}

pub fn pinned_node(constraints: &serde_json::Value) -> Option<&str> {
    let mut node = None;
    for constraint in constraints.as_array()? {
        if let Some((key, value)) = constraint.as_str()?.split_once("==")
            && key.trim() == "node.id"
        {
            let value = value.trim();
            if value.is_empty()
                || !value.bytes().all(|b| b.is_ascii_alphanumeric())
                || node.is_some_and(|other| other != value)
            {
                return None;
            }
            node = Some(value);
        }
    }
    node
}

/// Computed by Core for the initiating actor and this Platform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WorkloadStorageAccess {
    pub use_host_binds: bool,
    pub use_swarm_objects: bool,
    pub read_existing: bool,
    pub write_existing: bool,
}
impl WorkloadStorageAccess {
    pub fn allows(self, read_only: bool) -> bool {
        if read_only {
            self.read_existing
        } else {
            self.write_existing
        }
    }
}

/// A tag can move between inspection and creation. Use image defaults only for immutable targets.
pub fn immutable_image(image: &str) -> bool {
    image
        .rsplit_once('@')
        .map_or(image, |(_, digest)| digest)
        .strip_prefix("sha256:")
        .is_some_and(|digest| digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()))
}

pub fn numeric_non_root(user: &str) -> bool {
    user.split(':')
        .next()
        .and_then(|u| u.parse::<u32>().ok())
        .is_some_and(|uid| uid != 0)
}
