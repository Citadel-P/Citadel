use crate::api::error::ApiError;
use citadel_activities::{ActivityEventType, ActivityRecord, ActivityResourceType, ActivityStatus};
use citadel_identity::ActorType;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActivityView {
    pub(crate) id: Uuid,
    #[schema(required = true)]
    pub(crate) platform_id: Option<Uuid>,
    #[schema(required = true)]
    pub(crate) resource_id: Option<Uuid>,
    pub(crate) platform_name: String,
    pub(crate) resource_name: String,
    #[schema(value_type = crate::api::resources::schema_models::primitives::PlatformStatusSchema)]
    pub(crate) platform_status: citadel_primitives::PlatformStatus,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityResourceTypeSchema)]
    pub(crate) resource_type: ActivityResourceType,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityEventTypeSchema)]
    pub(crate) event_type: ActivityEventType,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityStatusSchema)]
    pub(crate) status: ActivityStatus,
    pub(crate) created_at: chrono::DateTime<chrono::Utc>,
    #[schema(value_type = crate::api::resources::activities::schema::PublicActivityEventInfo)]
    pub(crate) info: Value,
    pub(crate) actor_id: Uuid,
    pub(crate) actor_name: String,
    #[schema(value_type = crate::api::resources::vocabulary::ActorTypeSchema)]
    pub(crate) actor_type: ActorType,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PagedActivityView {
    pub(crate) items: Vec<ActivityView>,
    pub(crate) total_count: i64,
    pub(crate) page: i32,
    pub(crate) page_size: i32,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActivitiesView {
    pub(crate) paged_result: PagedActivityView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecentActivityView {
    #[schema(value_type = crate::api::resources::vocabulary::ActivityResourceTypeSchema)]
    resource_type: ActivityResourceType,
    id: Uuid,
    resource_name: String,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityEventTypeSchema)]
    event_type: ActivityEventType,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityStatusSchema)]
    status: ActivityStatus,
    created_at: chrono::DateTime<chrono::Utc>,
}

impl From<citadel_activities::RecentActivity> for RecentActivityView {
    fn from(row: citadel_activities::RecentActivity) -> Self {
        Self {
            id: row.id,
            resource_type: row.resource_type,
            resource_name: row.resource_name,
            event_type: row.event_type,
            status: row.status,
            created_at: row.created_at,
        }
    }
}

pub(crate) fn map_activity(record: ActivityRecord) -> Result<ActivityView, ApiError> {
    let info = serde_json::from_str::<Value>(&record.info_json).map_err(ApiError::internal)?;
    Ok(ActivityView {
        id: record.id,
        platform_id: record.platform_id,
        resource_id: record.resource_id,
        platform_name: record.platform_name,
        resource_name: record.resource_name,
        platform_status: record.platform_status,
        resource_type: record.resource_type,
        event_type: record.event_type,
        status: record.status,
        created_at: record.created_at,
        info: crate::api::resources::activities::presentation::public_activity_info(info),
        actor_id: record.actor_id,
        actor_name: record.actor_name,
        actor_type: ActorType::from_database_str(&record.actor_type).ok_or_else(|| {
            ApiError::Storage(format!(
                "Unknown persisted ActorType '{}'.",
                record.actor_type
            ))
        })?,
    })
}

/// Activity summary embedded in resource HTTP and realtime responses.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LatestActivityView {
    pub id: Uuid,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityResourceTypeSchema)]
    pub resource_type: ActivityResourceType,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityEventTypeSchema)]
    pub event_type: ActivityEventType,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityStatusSchema)]
    pub status: ActivityStatus,
    #[schema(value_type = crate::api::resources::activities::schema::PublicActivityEventInfo)]
    pub info: Value,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

impl From<citadel_activities::ActivitySummary> for LatestActivityView {
    fn from(value: citadel_activities::ActivitySummary) -> Self {
        Self {
            id: value.id,
            resource_type: value.resource_type,
            event_type: value.event_type,
            status: value.status,
            info: crate::api::resources::activities::presentation::public_activity_info(value.info),
            created_at: value.created_at,
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationReceiptView {
    id: String,
    kind: String,
    target_id: Uuid,
    platform_id: Uuid,
    name: String,
    platform_name: Option<String>,
    status: String,
    started_at: chrono::DateTime<chrono::Utc>,
    finished_at: Option<chrono::DateTime<chrono::Utc>>,
    activity_id: Option<Uuid>,
    release_id: Option<Uuid>,
}
impl From<citadel_activities::OperationReceipt> for OperationReceiptView {
    fn from(r: citadel_activities::OperationReceipt) -> Self {
        Self {
            id: r.id,
            kind: r.kind,
            target_id: r.target_id,
            platform_id: r.platform_id,
            name: r.name,
            platform_name: r.platform_name,
            status: r.status,
            started_at: r.started_at,
            finished_at: r.finished_at,
            activity_id: r.activity_id,
            release_id: r.release_id,
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationLogEntryView {
    sequence: i32,
    created_at: chrono::DateTime<chrono::Utc>,
    stage: Option<String>,
    severity: String,
    message: String,
    kind: String,
    truncated: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationLogPage {
    id: String,
    has_more: bool,
    expired: bool,
    entries: Vec<OperationLogEntryView>,
}

impl OperationLogPage {
    pub(crate) fn new(id: &str, page: citadel_activities::operation_logs::Page) -> Self {
        Self {
            id: id.into(),
            has_more: page.has_more,
            expired: page.expired,
            entries: page
                .entries
                .into_iter()
                .map(|r| OperationLogEntryView {
                    sequence: r.sequence,
                    created_at: r.created_at,
                    stage: r.stage,
                    severity: r.severity,
                    message: r.message,
                    kind: r.kind,
                    truncated: r.truncated,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationHistoryView {
    items: Vec<OperationHistoryItem>,
    total_count: i64,
}
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationHistoryItem {
    id: String,
    kind: String,
    #[schema(value_type = crate::api::resources::vocabulary::ActivityResourceTypeSchema)]
    resource_type: ActivityResourceType,
    resource_name: Option<String>,
    #[schema(value_type = Option<crate::api::resources::vocabulary::ActorTypeSchema>)]
    actor_type: Option<ActorType>,
    actor_name: Option<String>,
    resource_id: Uuid,
    name: String,
    platform_name: Option<String>,
    status: String,
    trigger: Option<String>,
    started_at: chrono::DateTime<chrono::Utc>,
    finished_at: Option<chrono::DateTime<chrono::Utc>>,
    activity_id: Option<Uuid>,
}
impl From<citadel_activities::OperationPage> for OperationHistoryView {
    fn from(page: citadel_activities::OperationPage) -> Self {
        Self {
            total_count: page.total_count,
            items: page
                .items
                .into_iter()
                .map(|r| OperationHistoryItem {
                    id: r.id,
                    kind: r.kind,
                    resource_type: r.resource_type,
                    resource_name: r.resource_name,
                    actor_type: r
                        .actor_type
                        .as_deref()
                        .and_then(ActorType::from_database_str),
                    actor_name: r.actor_name,
                    resource_id: r.resource_id,
                    name: r.name,
                    platform_name: r.platform_name,
                    status: r.status,
                    trigger: r.trigger,
                    started_at: r.started_at,
                    finished_at: r.finished_at,
                    activity_id: r.activity_id,
                })
                .collect(),
        }
    }
}
