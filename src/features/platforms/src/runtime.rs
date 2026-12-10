use std::collections::BTreeMap;

use std::pin::Pin;

use chrono::{DateTime, Utc};

use citadel_primitives::ActorId;

use futures_util::future::BoxFuture;

use futures_util::stream::Stream;

use serde::Serialize;

use tokio_util::sync::CancellationToken;

use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSummary {
    pub id: Uuid,
    pub name: String,
    pub address: String,
    pub status: citadel_primitives::PlatformStatus,
    pub connector_type: crate::ConnectorKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePlatformInfo {
    pub daemon_id: String,
    pub server_version: String,
    pub operating_system: String,
    pub os_type: String,
    pub architecture: String,
    pub cpu_count: i64,
    pub memory_total: i64,
    pub container_count: i64,
    pub containers_running: i64,
    pub containers_paused: i64,
    pub containers_stopped: i64,
    pub api_version: String,
    pub minimum_api_version: String,
    pub security: DockerSecurityObservation,
    pub host_updates: Option<crate::host_updates::HostUpdates>,
    pub agent_version: Option<String>,
    pub swarm: Option<RuntimeSwarmInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockerSecurityObservation {
    pub kernel_version: Option<String>,
    pub cgroup_version: Option<String>,
    pub cgroup_driver: Option<String>,
    pub cpu_cfs_quota: Option<bool>,
    pub memory_limit: Option<bool>,
    pub security_options: Option<Vec<String>>,
    pub authorization_plugins: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSwarmInfo {
    pub node_id: String,
    pub node_addr: String,
    pub local_node_state: String,
    pub control_available: bool,
    pub error: Option<String>,
    pub remote_managers: Vec<RuntimeSwarmPeer>,
    pub nodes: i64,
    pub managers: i64,
    pub cluster_id: Option<String>,
    pub cluster_created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSwarmPeer {
    pub node_id: String,
    pub address: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeContainerSummary {
    #[serde(skip)]
    pub network_ids: Vec<String>,
    pub health: Option<crate::container_health::ContainerHealthObservation>,
    /// Mounts observed by the owning daemon; None means not yet observed.
    pub mounts: Option<serde_json::Value>,
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    pub created: i64,
    pub state: String,
    pub status: String,
    pub labels: BTreeMap<String, String>,
    pub ports: serde_json::Value,
    pub stack: Option<String>,
    pub is_system: bool,
    pub system_role: Option<String>,
    pub has_citadel_ownership_labels: bool,
    pub is_swarm_task: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePlatformStats {
    pub image_used_bytes: Option<i64>,
    pub volume_used_bytes: Option<i64>,
    pub image_count: i64,
    pub volume_count: i32,
    pub network_count: i32,
    pub mem_total: i64,
    pub disk_used_bytes: Option<i64>,
    pub disk_total_bytes: Option<i64>,
    pub disk_usage: Option<f64>,
    pub memory_usage: f64,
    pub cpu_usage: f64,
    pub receive_bytes: f64,
    pub transmit_bytes: f64,
    pub container_count: i64,
    pub containers_running: i64,
    pub containers_paused: i64,
    pub containers_stopped: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthorizedReadError {
    #[error(transparent)]
    Runtime(RuntimeCapabilityError),
    #[error("The requested resource was not found.")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("authorized read failed: {0}")]
    Storage(String),
}

pub trait AuthorizedPlatformReader: Send + Sync {
    fn list_authorized<'a>(
        &'a self,
        actor_id: ActorId,
    ) -> BoxFuture<'a, Result<Vec<PlatformSummary>, AuthorizedReadError>>;
}

pub type RuntimeStatsStream =
    Pin<Box<dyn Stream<Item = Result<RuntimePlatformStats, RuntimeCapabilityError>> + Send>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeErrorKind {
    Cancelled,
    Timeout,
    Unavailable,
    Authentication,
    PermissionDenied,
    InvalidRequest,
    NotFound,
    Conflict,
    ResourceExhausted,
    Remote,
}

#[derive(Debug, thiserror::Error)]
#[error("{kind:?}: {message}")]
pub struct RuntimeCapabilityError {
    pub kind: RuntimeErrorKind,
    pub message: String,
    pub retryable: bool,
}

impl RuntimeCapabilityError {
    #[must_use]
    pub fn new(kind: RuntimeErrorKind, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            kind,
            message: message.into(),
            retryable,
        }
    }
}

/// Reachability without inventory discovery. Edge health is owned by its authenticated session.
pub trait PlatformHealthPort: Send + Sync {
    fn probe<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>>;
}

/// Composite for orchestration only; scoped services use individual capabilities.
pub trait PlatformRuntimePort:
    crate::PlatformInfoPort + crate::ContainerInventoryPort + crate::PlatformStatsPort
{
}
impl<T: crate::PlatformInfoPort + crate::ContainerInventoryPort + crate::PlatformStatsPort + ?Sized>
    PlatformRuntimePort for T
{
}

/// A complete, validated host filesystem measurement; unavailable is not zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostDiskUsage {
    pub used_bytes: i64,
    pub total_bytes: i64,
    pub usage_percent: f64,
}

impl HostDiskUsage {
    pub fn new(used_bytes: i64, total_bytes: i64, usage_percent: f64) -> Option<Self> {
        (total_bytes > 0
            && used_bytes >= 0
            && used_bytes <= total_bytes
            && usage_percent.is_finite()
            && (0.0..=100.0).contains(&usage_percent))
        .then_some(Self {
            used_bytes,
            total_bytes,
            usage_percent,
        })
    }
}

impl RuntimePlatformStats {
    pub fn disk(&self) -> Option<HostDiskUsage> {
        HostDiskUsage::new(
            self.disk_used_bytes?,
            self.disk_total_bytes?,
            self.disk_usage?,
        )
    }
}
