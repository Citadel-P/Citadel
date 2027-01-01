use crate::api::resources::scripts::spec::ScriptContractSummary;
use uuid::Uuid;

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LookupTarget {
    pub id: Uuid,
    pub name: String,
    pub platform_id: Option<Uuid>,
    pub platform_name: Option<String>,
    pub default_branch: Option<String>,
    pub builder_kind: Option<String>,
    /// Last observed resource state, latest run status, or default branch sync status.
    pub status: Option<String>,
    /// Completion time of the latest run or time of the default branch check, when available.
    pub status_at: Option<chrono::DateTime<chrono::Utc>>,
    pub contract: Option<ScriptContractSummary>,
}
impl From<citadel_discovery::lookup::targets::Target> for LookupTarget {
    fn from(t: citadel_discovery::lookup::targets::Target) -> Self {
        Self {
            id: t.id,
            name: t.name,
            platform_id: t.platform_id,
            platform_name: t.platform_name,
            default_branch: t.default_branch,
            builder_kind: t.builder_kind,
            status: t.status,
            status_at: t.status_at,
            contract: t
                .contract
                .filter(|c| !c.is_empty())
                .map(|contract| ScriptContractSummary {
                    contract,
                    defaults: t.defaults,
                }),
        }
    }
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TargetPage {
    pub items: Vec<LookupTarget>,
    pub has_more: bool,
}
