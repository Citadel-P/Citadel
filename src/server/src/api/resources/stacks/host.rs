use citadel_stacks::{
    StackSpec,
    host::{HostEnvMode, HostSpec},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostRootView {
    pub id: String,
    pub can_link: bool,
    pub can_edit: bool,
    pub can_deploy: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostProjectView {
    pub directory: String,
    pub files: Vec<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostBindView {
    pub service: String,
    pub target: String,
    pub directory: bool,
    pub read_only: bool,
    pub create_host_path: Option<bool>,
}
pub fn effective_binds(binds: Vec<citadel_stacks::host::BindEvidence>) -> Vec<HostBindView> {
    binds
        .into_iter()
        .filter(|v| v.effective)
        .map(|v| HostBindView {
            service: v.service,
            target: v.target,
            directory: v.directory,
            read_only: v.read_only,
            create_host_path: v.creation,
        })
        .collect()
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostProjectsView {
    pub binds: Vec<HostBindView>,
    pub candidates: Vec<HostProjectView>,
    pub incomplete: bool,
    pub link_review_id: Option<Uuid>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostProjectsInput {
    pub root_id: String,
    #[schema(value_type=Option<crate::api::resources::schema_models::stacks::StackSpecSchema>)]
    pub selection: Option<StackSpec>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnmanageStackInput {
    pub row_version: i64,
    pub project_name: String,
}

#[derive(Serialize, ToSchema)]
pub enum HostEnvironment {
    Default,
    Explicit,
    None,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostSelection {
    pub root_id: String,
    pub project_directory: String,
    pub project_name: String,
    pub compose_paths: Vec<String>,
    /// Omit for the first Compose file's parent. Use "." for the project root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
    pub profiles: Vec<String>,
    pub env_mode: HostEnvironment,
    pub env_file_paths: Vec<String>,
    pub destroy_before_deploy: bool,
}

impl From<HostSpec> for HostSelection {
    fn from(h: HostSpec) -> Self {
        Self {
            project_name: h.project_name().into(),
            root_id: h.root_id,
            project_directory: h.project_directory,
            compose_paths: h.compose_paths,
            working_directory: h.working_directory,
            profiles: h.profiles,
            env_mode: match h.env_mode {
                HostEnvMode::Default => HostEnvironment::Default,
                HostEnvMode::Explicit => HostEnvironment::Explicit,
                HostEnvMode::None => HostEnvironment::None,
            },
            env_file_paths: h.env_file_paths,
            destroy_before_deploy: false,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostComparisonView {
    pub binds: Vec<HostBindView>,
    pub selection: HostSelection,
    pub changed_files: Vec<String>,
    #[schema(value_type = Vec<crate::api::resources::schema_models::stacks::HostBindChangeSchema>)]
    pub bind_changes: Vec<citadel_stacks::host::BindChange>,
    pub bind_sources_changed: bool,
    pub automatic_membership: bool,
    pub deployment_authorized: bool,
}
