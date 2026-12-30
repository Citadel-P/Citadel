use chrono::{DateTime, Utc};

use crate::*;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackRelease {
    pub id: Uuid,
    pub stack_id: Uuid,
    pub platform_id: Uuid,
    pub status: StackReleaseStatus,
    pub version: String,
    pub spec: StackSpec,
    pub source: Option<StackReleaseSource>,
    pub resource_bindings: Option<Vec<ResourceBindingSnapshot>>,
    pub created_at: DateTime<Utc>,
    pub created_by_actor_id: Uuid,

    // Related data populated by full resource reads.
    pub actor_name: String,
    pub actor_type: String,
    pub platform_status: citadel_primitives::PlatformStatus,
    pub platform_name: Option<String>,
}

/// Reviewed Docker membership and source for observation until the first full Apply.
/// Never use an import as rollout, recovery or rollback evidence.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StackImportReference {
    pub project: String,
    pub services: Vec<String>,
    pub swarm: bool,
    pub git: Option<StackReleaseSource>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stack {
    pub import_reference: Option<StackImportReference>,
    /// Git commit acknowledged by the most recent successful full Apply on this platform.
    pub last_applied_git_commit: Option<String>,
    /// Only present when a Git draft differs from the last successful full Apply.
    pub git_drift_spec: Option<Box<StackSpec>>,
    pub files_pending: bool,
    /// A successful full Apply established a deployment on this Stack.
    pub has_applied: bool,
    pub has_pending_desired_changes: bool,
    /// Also available on catalog rows that omit the specification.
    pub needs_sops_credential: bool,
    pub binding_status: Option<String>,
    pub catalog_git: Option<StackCatalogGit>,
    pub published_ports: citadel_primitives::workload_ports::WorkloadPorts,
    pub probe_health: citadel_primitives::health::WorkloadHealth,
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub stack_source: StackSource,
    pub stack_update_state: StackUpdateState,
    pub drift_policy: StackDriftPolicy,
    pub control_state: citadel_primitives::ResourceControlState,
    pub current_stack_release_id: Uuid,
    pub row_version: i64,
    pub audit: citadel_primitives::AuditMetadata,

    // Related data populated by full resource reads.
    pub status: StackReleaseStatus,
    pub platform_type: citadel_platforms::PlatformKind,
    pub platform_id: Option<Uuid>,
    /// Data copied for this Stack is tied to its destination Platform.
    pub has_copied_storage: bool,
    pub version: Option<String>,
    pub spec: Option<StackSpec>,
    pub source: Option<StackReleaseSource>,
    pub resource_bindings: Option<Vec<ResourceBindingSnapshot>>,
    pub platform_status: citadel_primitives::PlatformStatus,
    pub platform_name: Option<String>,
    pub tags: Vec<citadel_tags::TagSummary>,
    pub latest_activity: Option<citadel_activities::ActivitySummary>,
}

impl Stack {
    pub fn can_observe_drift(&self) -> bool {
        self.has_applied
            || (self.platform_type == citadel_platforms::PlatformKind::Docker
                && self
                    .import_reference
                    .as_ref()
                    .is_some_and(|reference| !reference.swarm && !reference.services.is_empty()))
    }
}
