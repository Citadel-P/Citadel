use crate::api::resources::capabilities::ResourceCapabilitiesView;
use crate::api::resources::swarm_services::spec_view::SwarmServiceSpecView;
use crate::api::resources::tags::views::TagSummary;
use crate::api::resources::{
    common::DuplicateSourceInput, swarm_services::requests::CreateSwarmServiceInput,
};
use chrono::{DateTime, Utc};
use citadel_primitives::AuthorizedResource;
use citadel_primitives::AutoUpdateState;
use citadel_primitives::PlatformStatus;
use citadel_primitives::ResourceControlState;
pub use citadel_swarm_services::{
    SwarmServiceHealth, SwarmServiceOperationKind, SwarmServiceOperationState,
    SwarmServiceSynchronizationState,
};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmServiceCapabilities {
    pub can_view_logs: bool,
    pub can_inspect: bool,
    pub can_apply: bool,
    pub can_view_resource_bindings: bool,
    pub can_read: bool,
    pub can_write: bool,
    pub can_execute: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmServiceOperationView {
    pub id: Uuid,
    #[schema(value_type = crate::api::resources::schema_models::swarm_services::SwarmServiceOperationKindSchema)]
    pub kind: SwarmServiceOperationKind,
    #[schema(value_type = crate::api::resources::schema_models::swarm_services::SwarmServiceOperationStateSchema)]
    pub state: SwarmServiceOperationState,
    pub prepared_at: DateTime<Utc>,
    #[schema(required = true)]
    pub attempted_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub completed_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub result_code: Option<String>,
    pub warnings: Vec<String>,
    #[schema(required = true)]
    pub result_message: Option<String>,
}

impl TryFrom<citadel_swarm_services::SwarmServiceOperation> for SwarmServiceOperationView {
    type Error = serde_json::Error;

    fn try_from(value: citadel_swarm_services::SwarmServiceOperation) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            kind: value.kind,
            state: value.state,
            prepared_at: value.prepared_at,
            attempted_at: value.attempted_at,
            completed_at: value.completed_at,
            result_code: value.result_code,
            warnings: value.warnings,
            result_message: value.result_message,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ManagedSwarmServiceView {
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
    pub platform_id: Uuid,
    pub name: String,
    #[schema(required = true)]
    pub description: Option<String>,
    pub docker_name: String,
    #[schema(required = true)]
    pub docker_service_id: Option<String>,
    pub spec: SwarmServiceSpecView,
    #[schema(value_type = crate::api::resources::schema_models::swarm_services::SwarmServiceHealthSchema)]
    pub health: SwarmServiceHealth,
    #[schema(value_type = crate::api::resources::schema_models::swarm_services::SwarmServiceSynchronizationStateSchema)]
    pub synchronization_state: SwarmServiceSynchronizationState,
    #[schema(value_type = crate::api::resources::schema_models::primitives::ResourceControlStateSchema)]
    pub control_state: ResourceControlState,
    #[schema(value_type = crate::api::resources::schema_models::primitives::AutoUpdateStateSchema)]
    pub auto_update_state: AutoUpdateState,
    /// An existing Docker Service is linked and has yet to receive a full Apply.
    pub is_adopted: bool,
    /// Verified Docker Service digest. For an adoption, this comes from live inventory.
    #[schema(required = true)]
    pub applied_image_digest: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[schema(required = false)]
    pub needs_sops_credential: bool,
    pub has_pending_desired_changes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding_status: Option<String>,
    pub has_runtime_drift: bool,
    pub row_version: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[schema(required = true)]
    pub platform_name: Option<String>,
    #[schema(value_type = crate::api::resources::schema_models::primitives::PlatformStatusSchema)]
    pub platform_status: PlatformStatus,
    #[schema(required = true)]
    pub running_task_count: Option<i32>,
    #[schema(required = true)]
    pub desired_task_count: Option<i32>,
    #[schema(required = true)]
    pub update_state: Option<String>,
    #[schema(required = true)]
    pub update_message: Option<String>,
    #[schema(required = true)]
    pub current_operation: Option<SwarmServiceOperationView>,
    pub tags: Vec<TagSummary>,
    #[schema(required = true)]
    pub tasks: Option<Vec<Value>>,
    #[schema(required = true)]
    pub capabilities: Option<SwarmServiceCapabilities>,
}

impl TryFrom<AuthorizedResource<citadel_swarm_services::SwarmService>> for ManagedSwarmServiceView {
    type Error = serde_json::Error;

    fn try_from(
        value: AuthorizedResource<citadel_swarm_services::SwarmService>,
    ) -> Result<Self, Self::Error> {
        let capabilities = super::capabilities::capabilities(value.effective_permission);
        let mut value = value.resource;
        let needs_sops_credential = value.spec.needs_sops_credential();
        if !capabilities.can_view_resource_bindings {
            value.spec.sops = None;
        }
        Ok(Self {
            published_ports: (!value.published_ports.bindings.is_empty())
                .then_some(value.published_ports),
            probe_health: value.probe_health,
            copy_eligibility: None,
            backup_coverage: None,
            id: value.id,
            platform_id: value.platform_id,
            name: value.name,
            description: value.description,
            docker_name: value.docker_name,
            docker_service_id: value.docker_service_id,
            spec: value.spec.try_into()?,
            health: if value.platform_status.paused() {
                SwarmServiceHealth::Unknown
            } else {
                value.health
            },
            synchronization_state: value.synchronization_state,
            control_state: value.control_state,
            auto_update_state: value.auto_update_state,
            is_adopted: value.is_adopted,
            applied_image_digest: value.applied_image_digest,
            needs_sops_credential,
            has_pending_desired_changes: value.has_pending_desired_changes,
            binding_status: value.binding_status,
            has_runtime_drift: value.has_runtime_drift,
            row_version: value.row_version,
            created_at: value.audit.created_at,
            updated_at: value.updated_at,
            platform_name: value.platform_name,
            platform_status: value.platform_status,
            running_task_count: value.running_task_count,
            desired_task_count: value.desired_task_count,
            update_state: value.update_state,
            update_message: value.update_message,
            current_operation: value.current_operation.map(TryInto::try_into).transpose()?,
            tags: value.tags.into_iter().map(|item| item.into()).collect(),
            tasks: value.tasks,
            capabilities: Some(capabilities),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ManagedSwarmServicesView {
    pub swarm_services: Vec<ManagedSwarmServiceView>,
    pub capabilities: ResourceCapabilitiesView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmServiceProgressItem {
    pub service_id: Uuid,
    #[schema(required = true)]
    pub operation_id: Option<Uuid>,
    pub stage: String,
    pub message: String,
    #[serde(default)]
    pub is_completed: bool,
    #[serde(default)]
    pub is_warning: bool,
    #[schema(required = true)]
    pub error_message: Option<String>,
}

impl From<citadel_swarm_services::SwarmServiceProgressItem> for SwarmServiceProgressItem {
    fn from(value: citadel_swarm_services::SwarmServiceProgressItem) -> Self {
        Self {
            service_id: value.service_id,
            operation_id: value.operation_id,
            stage: value.stage,
            message: value.message,
            is_completed: value.is_completed,
            is_warning: value.is_warning,
            error_message: value.error_message,
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmServiceAdoptionSource {
    pub docker_service_id: String,
    pub name: String,
    pub platform_id: Uuid,
    pub platform_name: String,
}

impl From<citadel_swarm_services::adoption::SwarmServiceAdoptionSource>
    for SwarmServiceAdoptionSource
{
    fn from(value: citadel_swarm_services::adoption::SwarmServiceAdoptionSource) -> Self {
        Self {
            docker_service_id: value.docker_service_id,
            name: value.name,
            platform_id: value.platform_id,
            platform_name: value.platform_name,
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmServiceAdoptionIssue {
    pub code: String,
    pub message: String,
}

impl From<citadel_swarm_services::adoption::SwarmServiceAdoptionIssue>
    for SwarmServiceAdoptionIssue
{
    fn from(value: citadel_swarm_services::adoption::SwarmServiceAdoptionIssue) -> Self {
        Self {
            code: value.code,
            message: value.message,
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmServiceAdoptionDraftView {
    pub source: SwarmServiceAdoptionSource,
    pub draft: CreateSwarmServiceInput,
    pub issues: Vec<SwarmServiceAdoptionIssue>,
    pub preview_fingerprint: String,
}

impl TryFrom<citadel_swarm_services::adoption::SwarmServiceAdoptionDraft>
    for SwarmServiceAdoptionDraftView
{
    type Error = serde_json::Error;
    fn try_from(
        value: citadel_swarm_services::adoption::SwarmServiceAdoptionDraft,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            draft: CreateSwarmServiceInput {
                name: value.name,
                platform_id: value.source.platform_id,
                description: value.description,
                spec: value.spec.try_into()?,
                tag_ids: vec![],
                duplicate_source: None,
            },
            source: value.source.into(),
            issues: value.issues.into_iter().map(Into::into).collect(),
            preview_fingerprint: value.preview_fingerprint,
        })
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmServiceDuplicateDraftView {
    pub draft: CreateSwarmServiceInput,
    pub warnings: Vec<String>,
}

impl SwarmServiceDuplicateDraftView {
    pub fn from_draft(
        value: citadel_swarm_services::SwarmServiceDuplicateDraft,
        source_id: Uuid,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            draft: CreateSwarmServiceInput {
                name: value.name,
                platform_id: value.platform_id,
                description: value.description,
                spec: value.spec.try_into()?,
                tag_ids: value.tag_ids,
                duplicate_source: Some(DuplicateSourceInput {
                    resource_type: citadel_activities::ActivityResourceType::SwarmService,
                    resource_id: source_id,
                    resource_name: value.source_name,
                }),
            },
            warnings: value.warnings,
        })
    }
}

pub(crate) async fn decorate_list(
    principal: &citadel_identity::ActorPrincipal,
    mut views: Vec<ManagedSwarmServiceView>,
    coverage: Option<&crate::api::resources::backups::coverage::BackupCoverageService>,
    copies: Option<&citadel_resource_copies::CopyService>,
    hint_deadline: Option<tokio::time::Instant>,
) -> Vec<ManagedSwarmServiceView> {
    for view in &mut views {
        view.published_ports = None;
    }
    if let Some(coverage) = coverage {
        views = coverage.enrich_services(principal, views).await;
    }
    if let Some(copies) = copies {
        crate::api::resources::resource_copies::enrich_swarm_services(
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
    mut view: ManagedSwarmServiceView,
    coverage: Option<&crate::api::resources::backups::coverage::BackupCoverageService>,
    copies: Option<&citadel_resource_copies::CopyService>,
    deadline: Option<tokio::time::Instant>,
) -> ManagedSwarmServiceView {
    if let Some(service) = coverage {
        view.backup_coverage = Some(
            service
                .workload(
                    principal,
                    citadel_backups::policies::read_models::BackupPreviewKind::SwarmService,
                    view.id,
                    view.platform_id,
                )
                .await,
        );
    }
    if let Some(service) = copies {
        view.copy_eligibility = Some(
            crate::api::resources::resource_copies::eligibility(
                service,
                principal.actor_id,
                citadel_resource_copies::CopyKind::SwarmService,
                view.id,
                deadline,
            )
            .await,
        );
    }
    view
}
