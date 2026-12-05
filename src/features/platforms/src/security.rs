//! Workload admission settings owned by a logical Platform.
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

pub const LIMIT_EXCEPTION_NOTICE: &str = "An approved workload exception was used.";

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
        let mut policy = Self::default();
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
            let reason = match (supported, actual) {
                (Some(false), _) => format!(
                    "The target reports that it cannot enforce a {resource} limit. Select a target that supports this limit."
                ),
                (None, _) if support.is_some() => format!(
                    "Citadel could not verify {resource} limit support on the target. Check the target daemon and workload placement."
                ),
                (_, Some(value)) if value > maximum => format!(
                    "The {resource} hard limit is {}. Reduce it to {} or less.",
                    format_limit(value),
                    format_limit(maximum)
                ),
                (_, Some(value)) if value > 0 => continue,
                _ => format!(
                    "The workload has no positive {resource} hard limit. Set one at or below {}.",
                    format_limit(maximum)
                ),
            };
            findings.push(reason);
        }
        findings
    }
}

fn cpu_limit(nanos: i64) -> String {
    let fraction = format!("{:09}", nanos % 1_000_000_000);
    let whole = nanos / 1_000_000_000;
    match fraction.trim_end_matches('0') {
        "" => format!("{whole} CPU"),
        part => format!("{whole}.{part} CPU"),
    }
}

fn memory_limit(bytes: i64) -> String {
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

#[derive(Clone, Debug)]
pub struct WorkloadFinding {
    pub resource_id: uuid::Uuid,
    pub resource_type: citadel_primitives::ResourceType,
    pub name: String,
    pub revision: i64,
    pub mixed_revisions: bool,
    pub evaluated_at: chrono::DateTime<chrono::Utc>,
    pub reasons: Vec<String>,
}

pub mod exceptions;
mod host_access;
pub use exceptions::{
    ExceptionChange, LimitAllowance, LimitException, LimitMetric, WorkloadTarget,
};
pub use host_access::{HostRequest, bind_access};

pub struct WorkloadFindings {
    pub items: Vec<WorkloadFinding>,
    pub unevaluated: i64,
}

pub struct WorkloadExceptionSummary {
    pub id: uuid::Uuid,
    pub kind: citadel_primitives::ResourceType,
    pub name: String,
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub trait PlatformSecurityRepository: Send + Sync {
    fn exception_workloads(
        &self,
        platform: uuid::Uuid,
        actor: citadel_primitives::ActorId,
        administrator: bool,
    ) -> futures_util::future::BoxFuture<'_, Result<Vec<WorkloadExceptionSummary>, PolicyError>>;

    fn host_requests(
        &self,
        target: WorkloadTarget,
    ) -> futures_util::future::BoxFuture<'_, Result<Vec<HostRequest>, PolicyError>>;
    fn limit_exceptions(
        &self,
        target: WorkloadTarget,
        actor: uuid::Uuid,
        manage: bool,
    ) -> futures_util::future::BoxFuture<'_, Result<Vec<LimitException>, PolicyError>>;
    fn change_exception(
        &self,
        target: WorkloadTarget,
        actor: uuid::Uuid,
        revision: i64,
        change: ExceptionChange,
    ) -> futures_util::future::BoxFuture<'_, Result<(), PolicyError>>;

    fn host_updates<'a>(
        &'a self,
        platform: uuid::Uuid,
        node: Option<&'a str>,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Option<crate::host_updates::HostUpdates>, PolicyError>,
    >;

    fn findings(
        &self,
        platform: uuid::Uuid,
        actor: citadel_primitives::ActorId,
        administrator: bool,
    ) -> futures_util::future::BoxFuture<'_, Result<WorkloadFindings, PolicyError>>;

    fn read_policy(
        &self,
        platform: uuid::Uuid,
    ) -> futures_util::future::BoxFuture<'_, Result<StoredPolicy, PolicyError>>;
    /// Return the policy only if the saved workload belongs to this Platform.
    fn workload_policy(
        &self,
        platform: uuid::Uuid,
        resource_type: citadel_primitives::ResourceType,
        resource_id: uuid::Uuid,
    ) -> futures_util::future::BoxFuture<'_, Result<StoredPolicy, PolicyError>>;
    fn replace_policy(
        &self,
        platform: uuid::Uuid,
        revision: i64,
        actor: uuid::Uuid,
        policy: WorkloadPolicy,
    ) -> futures_util::future::BoxFuture<'_, Result<StoredPolicy, PolicyError>>;
}

/// Snapshot sent with a signed execution request. Contains no workload data.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WorkloadAdmission {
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
