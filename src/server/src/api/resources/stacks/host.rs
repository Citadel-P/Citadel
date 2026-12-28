use citadel_stacks::{
    StackSpec,
    host::{HostEnvMode, HostRoot, HostSpec},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostRootsView {
    pub roots: Vec<HostRootView>,
    pub can_load_file: bool,
    pub requires_secure_connection: bool,
}

impl HostRootsView {
    pub(crate) fn for_discovery(
        roots: Vec<HostRoot>,
        secure: bool,
        can_manage: bool,
        administrator: bool,
    ) -> Self {
        let can_load_file = secure && can_manage && administrator;
        Self {
            roots: roots
                .into_iter()
                .map(|root| HostRootView::for_discovery(root, secure, can_manage, administrator))
                .collect(),
            can_load_file,
            requires_secure_connection: !secure,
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
    /// Only returned with an administrator's selected project preview.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub service: String,
    pub target: String,
    pub directory: bool,
    pub read_only: bool,
    pub create_host_path: Option<bool>,
}
pub fn effective_binds(binds: Vec<citadel_stacks::host::BindEvidence>) -> Vec<HostBindView> {
    preview_binds(binds, false)
}
pub fn preview_binds(
    binds: Vec<citadel_stacks::host::BindEvidence>,
    include_source: bool,
) -> Vec<HostBindView> {
    binds
        .into_iter()
        .filter(|v| v.effective)
        .map(|v| HostBindView {
            source: include_source.then_some(v.source),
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<HostProjectFileView>,
    pub suggested_name: Option<String>,
    pub binds: Vec<HostBindView>,
    pub candidates: Vec<HostProjectView>,
    pub incomplete: bool,
    pub link_review_id: Option<Uuid>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostFilePreviewInput {
    pub path: String,
    /// Include the original selected Compose YAML in this private response.
    #[serde(default)]
    pub include_compose: bool,
    pub project_name: Option<String>,
    #[serde(default)]
    pub additional_compose_paths: Vec<String>,
    pub working_directory: Option<String>,
    pub env_mode: Option<HostEnvironment>,
    #[serde(default)]
    pub env_file_paths: Vec<String>,
    #[serde(default)]
    pub profiles: Vec<String>,
}

impl TryFrom<HostFilePreviewInput> for citadel_stacks::host::PreviewFile {
    type Error = citadel_stacks::StackError;
    fn try_from(input: HostFilePreviewInput) -> Result<Self, Self::Error> {
        let mut request = Self::new(
            input.path,
            input.project_name,
            input.additional_compose_paths,
            input.working_directory,
            match input.env_mode.unwrap_or(HostEnvironment::Default) {
                HostEnvironment::Default => HostEnvMode::Default,
                HostEnvironment::Explicit => HostEnvMode::Explicit,
                HostEnvironment::None => HostEnvMode::None,
            },
            input.env_file_paths,
            input.profiles,
        )?;
        request.include_compose = input.include_compose;
        Ok(request)
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostProjectFileView {
    /// Only selected Compose documents can have content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    pub path: String,
    pub role: String,
    pub present: bool,
    pub optional: bool,
    pub read_only: bool,
}

impl From<citadel_stacks::host::ProjectFile> for HostProjectFileView {
    fn from(file: citadel_stacks::host::ProjectFile) -> Self {
        Self {
            content: file.content,
            path: file.path,
            role: file.role,
            present: file.present,
            optional: file.optional,
            read_only: file.read_only,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostFilePreviewView {
    pub selection: HostSelection,
    pub services: Vec<String>,
    pub files: Vec<HostProjectFileView>,
    pub can_render: bool,
    pub needs_name: bool,
}

impl From<citadel_stacks::host::FilePreview> for HostFilePreviewView {
    fn from(value: citadel_stacks::host::FilePreview) -> Self {
        Self {
            selection: value.selection.into(),
            services: value.services,
            needs_name: value.needs_name,
            can_render: value.can_render,
            files: value.files.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostProjectsInput {
    pub root_id: String,
    /// Administrators may inspect selected YAML and mount sources during review.
    #[serde(default)]
    pub include_compose: bool,
    #[schema(value_type=Option<crate::api::resources::schema_models::stacks::StackSpecSchema>)]
    pub selection: Option<StackSpec>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostInputRequest {
    /// Supply the linked Stack ID or an administrator's current Host selection.
    pub stack_id: Option<Uuid>,
    #[schema(value_type=Option<crate::api::resources::schema_models::stacks::StackSpecSchema>)]
    pub selection: Option<StackSpec>,
    pub path: String,
    pub role: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostInputView {
    pub contents: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnmanageStackInput {
    pub row_version: i64,
    pub project_name: String,
}

#[derive(Deserialize, Serialize, ToSchema)]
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
            images: h.registry_id().map(|registry_id| HostImagesView {
                registry_id,
                prebuilt: h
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
    pub inputs: Vec<HostProjectFileView>,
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
    pub binds: Vec<HostBindView>,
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

#[derive(Deserialize, ToSchema)]
#[serde(tag = "$type", deny_unknown_fields)]
pub enum HostPreviewInput {
    Comparison {},
    Documents {},
    History {},
    Deployment {
        #[serde(rename = "operationId")]
        operation_id: Uuid,
        #[serde(rename = "rollbackReleaseId")]
        rollback_release_id: Option<Uuid>,
    },
    /// Look up the exact submitted command without preparing or dispatching it.
    Status {
        #[serde(rename = "operationId")]
        operation_id: Uuid,
        #[serde(rename = "reviewId")]
        review_id: Uuid,
        #[serde(rename = "rollbackReleaseId")]
        rollback_release_id: Option<Uuid>,
    },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostDeploymentPreview {
    pub expires_at: Option<i64>,
    pub operation_id: Uuid,
    pub review_id: Option<Uuid>,
    pub changes: Vec<String>,
    pub binds: Vec<HostBindView>,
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
#[serde(tag = "$type")]
pub enum HostPreview {
    History {
        attempts: Vec<HostAttemptView>,
    },
    Documents {
        documents: Vec<HostDocumentView>,
        inputs: Vec<HostProjectFileView>,
        #[serde(rename = "pendingSave")]
        pending_save: Option<Uuid>,
    },
    Comparison(Box<HostComparisonView>),
    Deployment(HostDeploymentPreview),
}

impl From<citadel_stacks::host::Comparison> for HostPreview {
    fn from(comparison: citadel_stacks::host::Comparison) -> Self {
        Self::Comparison(Box::new(HostComparisonView {
            inputs: comparison.inputs.into_iter().map(Into::into).collect(),
            summary: comparison.summary,
            file_ids: comparison.files,
            selection: comparison.selection.into(),
            changed_files: comparison.changed,
            bind_changes: comparison.bind_changes,
            bind_sources_changed: comparison.bind_sources_changed,
            binds: effective_binds(comparison.binds),
            selection_changed: comparison.selection_changed,
            requires_review: comparison.requires_review,
            cli: comparison.cli,
            compose_version: comparison.compose_version,
            automatic_membership: comparison.automatic,
            deployment_authorized: comparison.deployment,
        }))
    }
}

impl From<citadel_stacks::host::DeployReview> for HostPreview {
    fn from(result: citadel_stacks::host::DeployReview) -> Self {
        Self::Deployment(HostDeploymentPreview {
            expires_at: result.expires_at,
            operation_id: result.operation,
            review_id: result.review,
            changes: result.changes,
            binds: effective_binds(result.binds),
            outcome: result.outcome,
        })
    }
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
