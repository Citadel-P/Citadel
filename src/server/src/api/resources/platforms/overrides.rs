use crate::api::resources::schema_models::platforms::{OverridesSchema, WorkloadPolicySchema};
use citadel_platforms::security::{WorkloadOverrides, WorkloadPolicy};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OverrideWorkloads {
    pub revision: i64,
    pub items: Vec<OverrideWorkload>,
    pub can_edit: bool,
}
#[derive(Serialize, ToSchema)]
pub struct OverrideWorkload {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub count: usize,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadOverridesView {
    #[schema(value_type=WorkloadPolicySchema)]
    pub platform: WorkloadPolicy,
    #[schema(value_type=WorkloadPolicySchema)]
    pub policy: WorkloadPolicy,
    #[schema(value_type=OverridesSchema)]
    pub overrides: WorkloadOverrides,
    pub revision: i64,
    pub can_edit: bool,
    pub can_reset: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplaceWorkloadOverrides {
    pub revision: i64,
    #[schema(value_type=OverridesSchema)]
    pub overrides: WorkloadOverrides,
    pub reason: Option<String>,
}
