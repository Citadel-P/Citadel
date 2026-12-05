use super::limit_exceptions::WorkloadLimitExceptionView;
use crate::api::resources::schema_models::platforms::WorkloadPolicySchema;
use citadel_platforms::host_updates::HostUpdates;
use citadel_platforms::security::{StoredPolicy, WorkloadFinding, WorkloadPolicy};
use uuid::Uuid;

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSecurityView {
    #[schema(value_type=WorkloadPolicySchema)]
    pub(crate) policy: WorkloadPolicy,
    pub(crate) revision: i64,
    pub(crate) changed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) changed_by: Option<Uuid>,
    pub(crate) can_manage: bool,
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplacePlatformPolicy {
    pub(crate) revision: i64,
    #[schema(value_type=WorkloadPolicySchema)]
    pub(crate) policy: WorkloadPolicy,
}

pub(crate) fn policy_view(value: StoredPolicy, can_manage: bool) -> PlatformSecurityView {
    PlatformSecurityView {
        policy: value.policy,
        revision: value.revision,
        changed_at: value.changed_at,
        changed_by: value.changed_by,
        can_manage,
    }
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct InheritedProtections {
    pub exceptions: Vec<WorkloadLimitExceptionView>,
    #[schema(value_type=WorkloadPolicySchema)]
    pub(crate) policy: WorkloadPolicy,
    pub(crate) revision: i64,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlatformFinding {
    pub(crate) resource_id: Uuid,
    pub(crate) resource_type: String,
    pub(crate) name: String,
    pub(crate) revision: i64,
    pub(crate) mixed_revisions: bool,
    pub(crate) evaluated_at: chrono::DateTime<chrono::Utc>,
    pub(crate) reasons: Vec<String>,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct PlatformFindings {
    pub items: Vec<PlatformFinding>,
    pub truncated: bool,
    pub unevaluated: i64,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostPackageView {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) architecture: String,
    pub(crate) classification: Option<String>,
}
#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostUpdatesView {
    pub(crate) checking: bool,
    pub(crate) unavailable: bool,
    pub(crate) total: u32,
    pub(crate) refreshed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) queried_at: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) packages: Vec<HostPackageView>,
}

impl From<WorkloadFinding> for PlatformFinding {
    fn from(row: WorkloadFinding) -> Self {
        PlatformFinding {
            resource_id: row.resource_id,
            resource_type: format!("{:?}", row.resource_type),
            name: row.name,
            revision: row.revision,
            mixed_revisions: row.mixed_revisions,
            evaluated_at: row.evaluated_at,
            reasons: row.reasons,
        }
    }
}

impl From<HostUpdates> for HostUpdatesView {
    fn from(v: HostUpdates) -> Self {
        HostUpdatesView {
            checking: v.checking,
            unavailable: v.unavailable,
            total: v.total,
            queried_at: v.queried_at,
            refreshed_at: v.refreshed_at,
            packages: v
                .packages
                .into_iter()
                .map(|p| HostPackageView {
                    name: p.name,
                    version: p.version,
                    architecture: p.architecture,
                    classification: p.classification,
                })
                .collect(),
        }
    }
}
