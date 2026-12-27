use crate::api::resources::capabilities::ResourceCapabilitiesView;
use crate::api::resources::stacks::spec::*;
use crate::api::resources::tags::views::TagSummary;
use crate::api::resources::{
    activities::views::LatestActivityView, common::DuplicateSourceInput,
    platforms::requests::PlatformType, stacks::requests::CreateStackInput,
};
use chrono::{DateTime, Utc};
use citadel_primitives::AuthorizedResource;
use citadel_primitives::PlatformStatus;
use citadel_primitives::ResourceControlState;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackReleaseView {
    pub id: Uuid,
    pub stack_id: Uuid,
    pub platform_id: Uuid,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackReleaseStatusSchema)]
    pub status: StackReleaseStatus,
    pub version: String,
    #[schema(value_type = crate::api::resources::stacks::spec_view::StackSpecView)]
    pub spec: super::spec_view::StackSpecView,
    #[schema(value_type = Option<crate::api::resources::schema_models::stacks::StackReleaseSourceSchema>)]
    pub source: Option<StackReleaseSource>,
    pub resource_bindings: Option<Vec<ResourceBindingSnapshot>>,
    pub created_at: DateTime<Utc>,
    pub created_by_actor_id: Uuid,
    pub actor_name: String,
    #[schema(value_type = crate::api::resources::vocabulary::ActorTypeSchema)]
    pub actor_type: citadel_identity::ActorType,
    #[schema(value_type = crate::api::resources::schema_models::primitives::PlatformStatusSchema)]
    pub platform_status: PlatformStatus,
    pub platform_name: Option<String>,
}

impl TryFrom<citadel_stacks::StackRelease> for StackReleaseView {
    type Error = serde_json::Error;

    fn try_from(value: citadel_stacks::StackRelease) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            stack_id: value.stack_id,
            platform_id: value.platform_id,
            status: value.status,
            version: value.version,
            spec: value.spec.into(),
            source: value.source,
            resource_bindings: value
                .resource_bindings
                .map(|items| {
                    items
                        .into_iter()
                        .map(TryInto::try_into)
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?,
            created_at: value.created_at,
            created_by_actor_id: value.created_by_actor_id,
            actor_name: value.actor_name,
            actor_type: serde_json::from_value(value.actor_type.into())?,
            platform_status: value.platform_status,
            platform_name: value.platform_name,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackReleasesView {
    pub releases: Vec<StackReleaseView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackCapabilities {
    pub can_read: bool,
    pub can_write: bool,
    pub can_execute: bool,
    pub can_delete: bool,
    pub can_unmanage: bool,
    pub can_review_host_source: bool,
    pub can_read_host_files: bool,
    pub can_change_host_selection: bool,
    pub can_revoke_host_decisions: bool,
    pub can_review_host_members: bool,
    pub can_view_logs: bool,
    pub can_inspect: bool,
    pub can_open_terminal: bool,
    pub can_pull: bool,
    pub can_apply: bool,
    pub can_view_resource_bindings: bool,
    pub can_write_files: bool,
    pub can_reveal_private_env_files: bool,
    pub can_view_releases: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackView {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<crate::api::resources::schema_models::stacks::StackCatalogGitSchema>)]
    pub catalog_git: Option<citadel_stacks::StackCatalogGit>,
    pub has_pending_desired_changes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<crate::api::resources::common::WorkloadPorts>)]
    pub published_ports: Option<citadel_primitives::workload_ports::WorkloadPorts>,
    #[schema(value_type = crate::api::resources::platforms::workload_health_views::WorkloadHealth)]
    pub probe_health: citadel_primitives::health::WorkloadHealth,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<crate::api::resources::resource_copies::ResourceCopyEligibility>)]
    pub copy_eligibility: Option<citadel_resource_copies::CopyEligibility>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_coverage:
        Option<crate::api::resources::backups::coverage::ResourceBackupSummaryView>,
    pub id: Uuid,
    pub name: String,
    #[schema(required = true)]
    pub description: Option<String>,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackSourceSchema)]
    pub stack_source: StackSource,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackUpdateStateSchema)]
    pub stack_update_state: StackUpdateState,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackDriftPolicySchema)]
    pub drift_policy: StackDriftPolicy,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackReleaseStatusSchema)]
    pub status: StackReleaseStatus,
    pub created_at: DateTime<Utc>,
    pub created_by_actor_id: Uuid,
    #[schema(value_type = crate::api::resources::schema_models::primitives::ResourceControlStateSchema)]
    pub control_state: ResourceControlState,
    pub current_stack_release_id: Uuid,
    pub platform_type: PlatformType,
    #[schema(required = true)]
    pub platform_id: Option<Uuid>,
    /// Copied storage fixes this Stack to its destination Platform.
    pub has_copied_storage: bool,
    #[schema(required = true)]
    pub version: Option<String>,
    #[schema(required = true, value_type = Option<crate::api::resources::stacks::spec_view::StackSpecView>)]
    pub spec: Option<super::spec_view::StackSpecView>,
    #[schema(required = true, value_type = Option<crate::api::resources::schema_models::stacks::StackReleaseSourceSchema>)]
    pub source: Option<StackReleaseSource>,
    #[schema(required = true)]
    pub resource_bindings: Option<Vec<ResourceBindingSnapshot>>,
    #[schema(value_type = crate::api::resources::schema_models::primitives::PlatformStatusSchema)]
    pub platform_status: PlatformStatus,
    #[schema(required = true)]
    pub platform_name: Option<String>,
    pub tags: Vec<TagSummary>,
    #[schema(required = true)]
    pub latest_activity_view: Option<LatestActivityView>,
    #[schema(required = true)]
    pub capabilities: Option<StackCapabilities>,
    pub row_version: i64,
}

impl TryFrom<AuthorizedResource<citadel_stacks::Stack>> for StackView {
    type Error = serde_json::Error;

    fn try_from(value: AuthorizedResource<citadel_stacks::Stack>) -> Result<Self, Self::Error> {
        let permission = value.effective_permission;
        let value = value.resource;
        let admitted = matches!(
            &value.stack_update_state,
            citadel_stacks::StackUpdateState::Host {
                has_verified_members: true,
                ..
            }
        );
        Ok(Self {
            catalog_git: value.catalog_git,
            has_pending_desired_changes: value.has_pending_desired_changes,
            binding_status: value.binding_status,
            published_ports: (!value.published_ports.bindings.is_empty())
                .then_some(value.published_ports),
            probe_health: value.probe_health,
            copy_eligibility: None,
            backup_coverage: None,
            id: value.id,
            name: value.name,
            description: value.description,
            stack_source: value.stack_source,
            stack_update_state: value.stack_update_state,
            drift_policy: value.drift_policy,
            status: value.status,
            created_at: value.audit.created_at,
            created_by_actor_id: value.audit.created_by_actor_id.value(),
            control_state: value.control_state,
            current_stack_release_id: value.current_stack_release_id,
            platform_type: value.platform_type.into(),
            has_copied_storage: value.has_copied_storage,
            platform_id: value.platform_id,
            version: value.version,
            spec: value.spec.map(Into::into),
            source: value.source,
            resource_bindings: value
                .resource_bindings
                .map(|items| {
                    items
                        .into_iter()
                        .map(TryInto::try_into)
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?,
            platform_status: value.platform_status,
            platform_name: value.platform_name,
            tags: value.tags.into_iter().map(|item| item.into()).collect(),
            latest_activity_view: value.latest_activity.map(LatestActivityView::from),
            capabilities: Some({
                let mut caps =
                    crate::api::resources::stacks::capabilities::capabilities(permission);
                if value.stack_source == StackSource::Host {
                    use citadel_primitives::PermissionPolicy;
                    let verified = citadel_stacks::host::HOST_INTEGRATION;
                    caps.can_apply = verified
                        && caps.can_apply
                        && value.host_source_access.review
                        && value.host_source_access.deployment_enabled
                        && permission
                            .allows(citadel_stacks::permissions::DeployHostStack::REQUIREMENT);
                    caps.can_execute = verified
                        && admitted
                        && permission
                            .allows(citadel_stacks::permissions::ChangeStackState::REQUIREMENT);
                    caps.can_change_host_selection = caps.can_write
                        && value.host_source_access.review
                        && value.host_source_access.manage;
                    caps.can_revoke_host_decisions = matches!(
                        permission,
                        citadel_primitives::EffectivePermission::Administrator
                    );
                    caps.can_read_host_files = verified
                        && caps.can_write
                        && caps.can_reveal_private_env_files
                        && value.host_source_access.review;
                    caps.can_review_host_members = verified && caps.can_change_host_selection;
                    caps.can_write = false;
                    caps.can_review_host_source = caps.can_read && value.host_source_access.review;
                    caps.can_unmanage = caps.can_delete && value.host_source_access.manage;
                    caps.can_view_releases &= value.host_source_access.has_history;
                    caps.can_delete = false;
                    caps.can_write_files = false;
                    caps.can_reveal_private_env_files = false;
                    caps.can_pull = false;
                    caps.can_view_logs &= verified && admitted;
                    caps.can_inspect &= verified && admitted;
                    caps.can_open_terminal &= verified && admitted;
                }
                caps
            }),
            row_version: value.row_version,
        })
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StacksView {
    pub stacks: Vec<StackView>,
    pub capabilities: ResourceCapabilitiesView,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackConfigView {
    pub id: Uuid,
    pub name: String,
    pub platform_id: Uuid,
    pub platform_type: PlatformType,
    #[schema(required = true)]
    pub description: Option<String>,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackSourceSchema)]
    pub stack_source: StackSource,
    #[schema(value_type = crate::api::resources::stacks::spec_view::StackSpecView)]
    pub spec: super::spec_view::StackSpecView,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackUpdateStateSchema)]
    pub stack_update_state: StackUpdateState,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackDriftPolicySchema)]
    pub drift_policy: StackDriftPolicy,
    pub row_version: i64,
    pub files_pending: bool,
}

impl From<citadel_stacks::StackConfig> for StackConfigView {
    fn from(value: citadel_stacks::StackConfig) -> Self {
        Self {
            id: value.id,
            name: value.name,
            platform_id: value.platform_id,
            platform_type: value.platform_type.into(),
            description: value.description,
            stack_source: value.stack_source,
            spec: value.spec.into(),
            stack_update_state: value.stack_update_state,
            drift_policy: value.drift_policy,
            row_version: value.row_version,
            files_pending: value.files_pending,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackStreamItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_decision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(rename = "type")]
    pub event_type: StackApplyEventType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<crate::api::resources::schema_models::stacks::StackReleaseStatusSchema>)]
    pub stack_status: Option<StackReleaseStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<String>,
}

impl From<citadel_stacks::StackProgressItem> for StackStreamItem {
    fn from(value: citadel_stacks::StackProgressItem) -> Self {
        let severity = value
            .severity
            .clone()
            .or_else(|| value.error_detail().map(|_| "error".to_owned()));
        let (message, progress_message) = if value.exit_code.is_some_and(|code| code != 0) {
            (value.message, None)
        } else {
            (None, value.message)
        };
        Self {
            service: value.service,
            host_decision: None,
            event_type: value.event_type.into(),
            message,
            progress_message,
            exit_code: value.exit_code,
            stack_status: value.stack_status,
            severity,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub enum StackApplyEventType {
    Unknown,
    StdOut,
    StdErr,
    SystemMessage,
    PolicyFinding,
    CommandCompleted,
}

impl From<citadel_stacks::StackApplyEventType> for StackApplyEventType {
    fn from(value: citadel_stacks::StackApplyEventType) -> Self {
        match value {
            citadel_stacks::StackApplyEventType::Unknown => Self::Unknown,
            citadel_stacks::StackApplyEventType::StdOut => Self::StdOut,
            citadel_stacks::StackApplyEventType::StdErr => Self::StdErr,
            citadel_stacks::StackApplyEventType::PolicyFinding => Self::PolicyFinding,
            citadel_stacks::StackApplyEventType::SystemMessage => Self::SystemMessage,
            citadel_stacks::StackApplyEventType::CommandCompleted => Self::CommandCompleted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackDuplicateDraftView {
    pub draft: CreateStackInput,
    pub warnings: Vec<DuplicateDraftWarning>,
}

impl From<citadel_stacks::StackDuplicateDraft> for StackDuplicateDraftView {
    fn from(value: citadel_stacks::StackDuplicateDraft) -> Self {
        Self {
            draft: CreateStackInput {
                host_review_id: None,
                name: value.draft.name,
                platform_id: value.draft.platform_id,
                description: value.draft.description,
                stack_source: value.draft.stack_source,
                spec: value.draft.spec,
                drift_policy: Some(value.draft.drift_policy),
                tag_ids: value.draft.tag_ids,
                duplicate_source: Some(DuplicateSourceInput {
                    resource_type: citadel_activities::ActivityResourceType::Stack,
                    resource_id: value.draft.source_id,
                    resource_name: value.draft.source_name,
                }),
            },
            warnings: value.warnings.into_iter().map(|item| item.into()).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProjectImportSourceView {
    pub platform_id: Uuid,
    pub platform_name: String,
    pub project_name: String,
    pub container_ids: Vec<String>,
    pub container_names: Vec<String>,
    #[schema(value_type = Vec<crate::api::resources::schema_models::stacks::ComposeProjectRuntimeServiceSchema>)]
    pub services: Vec<ComposeProjectRuntimeService>,
}

impl From<citadel_stacks::ComposeProjectImportSource> for ComposeProjectImportSourceView {
    fn from(value: citadel_stacks::ComposeProjectImportSource) -> Self {
        Self {
            platform_id: value.platform_id,
            platform_name: value.platform_name,
            project_name: value.project_name,
            container_ids: value.container_ids,
            container_names: value.container_names,
            services: value.services,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProjectStackDraftView {
    pub name: String,
    pub platform_id: Uuid,
    #[schema(required = true)]
    pub description: Option<String>,
    #[schema(value_type = crate::api::resources::schema_models::stacks::StackDriftPolicySchema)]
    pub drift_policy: StackDriftPolicy,
    pub tag_ids: Vec<Uuid>,
}

impl From<citadel_stacks::ComposeProjectStackDraft> for ComposeProjectStackDraftView {
    fn from(value: citadel_stacks::ComposeProjectStackDraft) -> Self {
        Self {
            name: value.name,
            platform_id: value.platform_id,
            description: value.description,
            drift_policy: value.drift_policy,
            tag_ids: value.tag_ids,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProjectImportDraftView {
    pub import_kind: StackImportKind,
    pub source: ComposeProjectImportSourceView,
    pub draft: ComposeProjectStackDraftView,
    #[schema(value_type = Vec<crate::api::resources::schema_models::stacks::StackAdoptionIssueSchema>)]
    pub issues: Vec<StackAdoptionIssue>,
    pub runtime_fingerprint: String,
}

impl From<citadel_stacks::ComposeProjectImportDraft> for ComposeProjectImportDraftView {
    fn from(value: citadel_stacks::ComposeProjectImportDraft) -> Self {
        Self {
            import_kind: value.import_kind.into(),
            source: value.source.into(),
            draft: value.draft.into(),
            issues: value.issues,
            runtime_fingerprint: value.runtime_fingerprint,
        }
    }
}

pub(crate) async fn decorate_list(
    principal: &citadel_identity::ActorPrincipal,
    mut views: Vec<StackView>,
    coverage: Option<&crate::api::resources::backups::coverage::BackupCoverageService>,
    copies: Option<&citadel_resource_copies::CopyService>,
    hint_deadline: Option<tokio::time::Instant>,
) -> Vec<StackView> {
    if let Some(coverage) = coverage {
        views = coverage.enrich_stacks(principal, views).await;
    }
    if let Some(copies) = copies {
        crate::api::resources::resource_copies::enrich_stacks(
            copies,
            principal.actor_id,
            &mut views,
            hint_deadline,
        )
        .await;
    }
    views
}

pub(crate) async fn decorate_detail(
    principal: &citadel_identity::ActorPrincipal,
    mut view: StackView,
    coverage: Option<&crate::api::resources::backups::coverage::BackupCoverageService>,
    copies: Option<&citadel_resource_copies::CopyService>,
    deadline: Option<tokio::time::Instant>,
) -> StackView {
    if let Some(service) = coverage
        && let Some(platform) = view.platform_id
    {
        view.backup_coverage = Some(
            service
                .workload(
                    principal,
                    citadel_backups::policies::read_models::BackupPreviewKind::Stack,
                    view.id,
                    platform,
                )
                .await,
        );
    }
    if let Some(service) = copies {
        view.copy_eligibility = Some(
            crate::api::resources::resource_copies::eligibility(
                service,
                principal.actor_id,
                citadel_resource_copies::CopyKind::Stack,
                view.id,
                deadline,
            )
            .await,
        );
    }
    view
}

#[cfg(test)]
mod tests {
    use crate::api::resources::stacks::views::*;

    #[test]
    fn stack_stream_serializes_normal_output_as_progress() {
        for event_type in [
            citadel_stacks::StackApplyEventType::SystemMessage,
            citadel_stacks::StackApplyEventType::StdOut,
            citadel_stacks::StackApplyEventType::StdErr,
        ] {
            let mut item = citadel_stacks::StackProgressItem::system("Container demo-app Started");
            item.event_type = event_type;
            let wire = serde_json::to_value(StackStreamItem::from(item)).unwrap();
            assert_eq!(wire["progressMessage"], "Container demo-app Started");
            assert!(
                wire.get("message").is_none(),
                "Normal output must not populate the error field"
            );
        }
    }

    #[test]
    fn stack_stream_keeps_success_and_failure_distinct() {
        let success = serde_json::to_value(StackStreamItem::from(
            citadel_stacks::StackProgressItem::completed(
                citadel_stacks::StackReleaseStatus::Healthy,
                "Stack deployment completed.",
            ),
        ))
        .unwrap();
        assert_eq!(success["progressMessage"], "Stack deployment completed.");
        assert_eq!(success["exitCode"], 0);
        assert_eq!(success["severity"], "success");
        assert!(success.get("message").is_none());
        let failed = serde_json::to_value(StackStreamItem::from(
            citadel_stacks::StackProgressItem::completed(
                citadel_stacks::StackReleaseStatus::Failed,
                "Docker deployment failed.",
            ),
        ))
        .unwrap();
        assert_eq!(failed["message"], "Docker deployment failed.");
        assert_eq!(failed["exitCode"], 1);
        assert_eq!(failed["severity"], "error");
        assert!(failed.get("progressMessage").is_none());
    }

    #[test]
    fn bindings_capability_uses_the_frontend_contract() {
        let value = serde_json::to_value(StackCapabilities {
            can_view_resource_bindings: true,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(value["canViewResourceBindings"], true);
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackFileView {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type=Option<Vec<crate::api::resources::schema_models::primitives::FileBindingSchema>>)]
    pub bindings: Option<Vec<citadel_primitives::file_binding::FileBinding>>,
    pub path: String,
    #[schema(value_type=String)]
    pub kind: citadel_stacks::files::FileKind,
    pub project: bool,
    pub revision: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}
impl From<citadel_stacks::files::StackFile> for StackFileView {
    fn from(file: citadel_stacks::files::StackFile) -> Self {
        let citadel_stacks::files::StackFile {
            path,
            kind,
            project,
            bindings,
            revision,
            content,
        } = file;
        Self {
            path,
            kind,
            project,
            bindings,
            revision,
            content,
        }
    }
}
