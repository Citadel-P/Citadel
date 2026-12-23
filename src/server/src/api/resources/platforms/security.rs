use crate::api::resources::schema_models::platforms::OverridesSchema;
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) edge_connection: Option<EdgeConnectionView>,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EdgeConnectionView {
    pub connected_at: chrono::DateTime<chrono::Utc>,
    /// Protocol of the authenticated session on the responding Core.
    pub protocol_version: i32,
    pub transport: super::super::common::IngressTransportView,
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplacePlatformPolicy {
    pub(crate) revision: i64,
    #[schema(value_type=WorkloadPolicySchema)]
    pub(crate) policy: WorkloadPolicy,
}

pub(crate) fn policy_view(
    value: StoredPolicy,
    can_manage: bool,
    edge: Option<citadel_platforms::edge_management::EdgeConnection>,
) -> PlatformSecurityView {
    PlatformSecurityView {
        policy: value.policy,
        revision: value.revision,
        changed_at: value.changed_at,
        changed_by: value.changed_by,
        can_manage,
        edge_connection: edge.map(|session| EdgeConnectionView {
            connected_at: session.connected_at,
            protocol_version: session.protocol_version,
            transport: session.transport.into(),
        }),
    }
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct InheritedProtections {
    #[schema(value_type=OverridesSchema)]
    pub overrides: citadel_platforms::security::WorkloadOverrides,
    #[schema(value_type=WorkloadPolicySchema)]
    pub platform: WorkloadPolicy,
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
    pub runtime: RuntimeScanSummary,
    pub items: Vec<PlatformFinding>,
    pub truncated: bool,
    pub unevaluated: i64,
    pub affected: i64,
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
    /// Security updates in the full PackageKit result, including packages beyond the display limit.
    pub(crate) security_count: Option<u32>,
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
            security_count: v.security_count,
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

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeScanSummary {
    pub total: i64,
    pub drafts: i64,
    pub unmanaged: Option<i64>,
    pub complete: i64,
    pub deviations: i64,
    pub coverage_valid_until: Option<chrono::DateTime<chrono::Utc>>,
    pub next_at: Option<chrono::DateTime<chrono::Utc>>,
    pub latest: Option<chrono::DateTime<chrono::Utc>>,
    pub queued: bool,
    pub running: bool,
    pub truncated: bool,
    pub items: Vec<RuntimeScanFinding>,
}
impl From<citadel_platforms::security::RuntimeScanSummary> for RuntimeScanSummary {
    fn from(v: citadel_platforms::security::RuntimeScanSummary) -> Self {
        Self {
            total: v.total,
            drafts: v.drafts,
            unmanaged: v.unmanaged,
            complete: v.complete,
            deviations: v.deviations,
            coverage_valid_until: v.coverage_valid_until,
            next_at: v.next_at,
            latest: v.latest,
            queued: v.queued,
            running: v.running,
            truncated: v.truncated,
            items: v.items.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeScanFinding {
    pub resource_id: uuid::Uuid,
    pub resource_type: String,
    pub name: String,
    pub state: String,
    pub template: bool,
    pub revision: Option<i64>,
    pub observed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_attempt_at: Option<chrono::DateTime<chrono::Utc>>,
    pub attempt_issue: Option<String>,
    pub completed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub valid_until: Option<chrono::DateTime<chrono::Utc>>,
    pub findings: Vec<String>,
    pub truncated: bool,
}
impl From<citadel_platforms::security::RuntimeScanFinding> for RuntimeScanFinding {
    fn from(v: citadel_platforms::security::RuntimeScanFinding) -> Self {
        Self {
            resource_id: v.resource_id,
            resource_type: v.resource_type,
            name: v.name,
            state: v.state,
            template: v.template,
            revision: v.revision,
            observed_at: v.observed_at,
            last_attempt_at: v.last_attempt_at,
            attempt_issue: v.attempt_issue,
            completed_at: v.completed_at,
            valid_until: v.valid_until,
            findings: v.findings,
            truncated: v.truncated,
        }
    }
}
