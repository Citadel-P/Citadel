use citadel_stacks::{
    StackSpec,
    host::{HostEnvMode, HostRoot, HostSpec},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Deserialize, ToSchema)]
#[serde(tag = "action", deny_unknown_fields)]
pub enum HostDirectoryInput {
    Add { path: String },
    Remove { id: Uuid },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostDirectoryView {
    pub id: Uuid,
    pub root_id: String,
    pub path: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostRootsView {
    pub roots: Vec<HostRootView>,
    pub can_manage_directories: bool,
    pub requires_secure_connection: bool,
    pub managed_directories: Vec<HostDirectoryView>,
}

impl HostRootsView {
    pub(crate) fn for_discovery(
        listing: citadel_stacks::host::HostDirectories,
        secure: bool,
        can_manage: bool,
        administrator: bool,
    ) -> Self {
        let can_manage_directories = secure && can_manage && administrator;
        Self {
            roots: listing
                .roots
                .into_iter()
                .map(|root| HostRootView::for_discovery(root, secure, can_manage, administrator))
                .collect(),
            can_manage_directories,
            requires_secure_connection: !secure,
            managed_directories: if can_manage_directories {
                listing
                    .managed
                    .into_iter()
                    .map(|directory| HostDirectoryView {
                        id: directory.approval,
                        root_id: directory.id,
                        path: directory.path,
                    })
                    .collect()
            } else {
                vec![]
            },
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostRootView {
    pub id: String,
    /// Effective filesystem access, independent of the current actor’s grants.
    pub writable: bool,
    /// Whether this executor can render Compose projects.
    pub can_render: bool,
    /// Only directory metadata is available on this connection.
    pub requires_secure_connection: bool,
    pub can_link: bool,
    pub can_import: bool,
    pub can_edit: bool,
    pub can_deploy: bool,
}

impl HostRootView {
    pub(crate) fn for_discovery(
        root: HostRoot,
        secure: bool,
        can_manage: bool,
        administrator: bool,
    ) -> Self {
        let can_link = secure && can_manage;
        let can_import = can_link && root.can_render && citadel_stacks::host::HOST_INTEGRATION;
        Self {
            id: root.id,
            writable: root.writable,
            can_render: root.can_render,
            requires_secure_connection: !secure,
            can_link,
            can_import,
            can_edit: can_import && root.writable,
            // A root has no Stack yet. Only administrators have unconditional
            // Stack rights. Check the actual grant again on the linked Stack.
            can_deploy: can_import && administrator,
        }
    }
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
    pub suggested_name: Option<String>,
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
pub struct HostImagesView {
    pub registry_id: Uuid,
    pub prebuilt: Vec<HostPrebuiltView>,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostPrebuiltView {
    pub service: String,
    pub project_id: Uuid,
    pub run_id: Uuid,
    pub reference: String,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostSelection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<HostImagesView>,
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
            images: h.images.map(|images| HostImagesView {
                registry_id: images.registry_id,
                prebuilt: images
                    .prebuilt
                    .into_iter()
                    .map(|b| HostPrebuiltView {
                        service: b.service,
                        project_id: b.project_id,
                        run_id: b.run_id,
                        reference: b.reference,
                    })
                    .collect(),
            }),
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
    pub summary: Vec<String>,
    pub file_ids: Vec<Uuid>,
    pub binds: Vec<HostBindView>,
    pub selection: HostSelection,
    pub changed_files: Vec<String>,
    #[schema(value_type = Vec<crate::api::resources::schema_models::stacks::HostBindChangeSchema>)]
    pub bind_changes: Vec<citadel_stacks::host::BindChange>,
    pub bind_sources_changed: bool,
    pub selection_changed: bool,
    pub requires_review: bool,
    pub cli: Option<String>,
    pub compose_version: Option<String>,
    pub automatic_membership: bool,
    pub deployment_authorized: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostSelectionInput {
    #[schema(value_type = Option<crate::api::resources::schema_models::stacks::StackSpecSchema>)]
    pub selection: Option<StackSpec>,
    pub revalidate: Option<bool>,
    pub review_id: Option<Uuid>,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostSelectionReviewView {
    pub review_id: Option<Uuid>,
    pub changed_files: Vec<String>,
    pub selection_changed: bool,
    pub binds: Vec<HostBindView>,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostDecisionsView {
    pub last_verified: Option<i64>,
    pub reason: Option<String>,
    pub pending_count: i64,
    pub automatic: Option<Uuid>,
    pub deployment: Option<Uuid>,
}
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevokeHostDecisionInput {
    pub decision_id: Uuid,
}

#[derive(Clone, Copy, Deserialize, ToSchema)]
pub enum HostReviewAction {
    Admit,
    Decline,
    Automatic,
    Deployment,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostPolicyInput {
    pub max_replicas_per_service: Option<u16>,
    pub allow_default_network_replacement: Option<bool>,
    /// One explicitly non-secret service, variable and alternate value.
    pub allowed_literal: Option<HostLiteralInput>,
    pub release_id: Option<Uuid>,
    pub action: HostReviewAction,
    pub review_id: Option<Uuid>,
    pub acknowledge: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostLiteralInput {
    pub service: String,
    pub name: String,
    pub value: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostPolicyReviewView {
    pub effects: Vec<String>,
    pub expires_at: Option<i64>,
    pub review_id: Option<Uuid>,
    pub members: Vec<String>,
    pub services: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostFileInput {
    pub file_id: Uuid,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostFileView {
    pub contents: String,
    pub original: Option<String>,
    pub guard: Uuid,
    pub row_version: i64,
    pub writable: bool,
}
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostFileSaveInput {
    pub file_id: Uuid,
    pub operation_id: Uuid,
    pub guard: Uuid,
    pub review_id: Option<Uuid>,
    pub row_version: i64,
    pub contents: String,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostSaveView {
    pub operation_id: Uuid,
    pub review_id: Option<Uuid>,
    pub status: String,
    pub changed_files: Vec<String>,
}
impl From<citadel_stacks::host::SaveReview> for HostSaveView {
    fn from(v: citadel_stacks::host::SaveReview) -> Self {
        Self {
            operation_id: v.operation,
            review_id: v.review,
            status: v.status.name().into(),
            changed_files: v.changed,
        }
    }
}

#[derive(Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostPreviewInput {
    pub history: Option<bool>,
    pub documents: Option<bool>,
    pub operation_id: Option<Uuid>,
    pub rollback_release_id: Option<Uuid>,
    /// Look up the exact submitted command without preparing or dispatching it.
    pub status_review_id: Option<Uuid>,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostDeploymentPreview {
    pub expires_at: Option<i64>,
    pub operation_id: Uuid,
    pub review_id: Option<Uuid>,
    pub changes: Vec<String>,
    pub outcome: Option<String>,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostAttemptView {
    pub observed_ids: Option<Vec<String>>,
    pub executor: Option<String>,
    pub id: Uuid,
    pub requested_by: Uuid,
    pub claimed_at: i64,
    pub action: String,
    pub command: Option<String>,
    pub verification: Option<String>,
    pub decision: Option<String>,
    pub release_id: Option<Uuid>,
    pub current: bool,
    pub blocked: bool,
}
impl From<citadel_stacks::host::HostAttempt> for HostAttemptView {
    fn from(a: citadel_stacks::host::HostAttempt) -> Self {
        Self {
            id: a.id,
            requested_by: a.requested_by,
            observed_ids: a.observed_ids,
            executor: a.executor,
            claimed_at: a.claimed_at,
            action: a.action,
            command: a.command,
            verification: a.verification,
            decision: a.decision,
            release_id: a.release,
            current: a.current,
            blocked: a.blocked,
        }
    }
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostDocumentView {
    pub file_id: Uuid,
    pub path: String,
}
#[derive(Serialize, ToSchema)]
#[serde(untagged)]
pub enum HostPreview {
    History {
        attempts: Vec<HostAttemptView>,
    },
    Documents {
        documents: Vec<HostDocumentView>,
        #[serde(rename = "pendingSave")]
        pending_save: Option<Uuid>,
    },
    Comparison(Box<HostComparisonView>),
    Deployment(HostDeploymentPreview),
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostRecoveryInput {
    pub review_id: Option<Uuid>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostExecutionRecoveryView {
    pub review_id: Option<Uuid>,
}
