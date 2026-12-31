use citadel_activities::{ActivityEventType, ActivityFilter, ActivityResourceType, ActivityStatus};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActivityFilterQuery {
    #[serde(alias = "ResourceId")]
    pub(crate) resource_id: Option<Uuid>,
    #[serde(alias = "ResourceType")]
    pub(crate) resource_type: Option<ActivityResourceType>,
    #[serde(alias = "EventType")]
    pub(crate) event_type: Option<ActivityEventType>,
    #[serde(alias = "Status")]
    pub(crate) status: Option<ActivityStatus>,
    #[serde(alias = "Page")]
    pub(crate) page: Option<i32>,
    #[serde(alias = "PageSize")]
    pub(crate) page_size: Option<i32>,
}

impl From<ActivityFilterQuery> for ActivityFilter {
    fn from(value: ActivityFilterQuery) -> Self {
        Self {
            resource_id: value.resource_id,
            resource_type: value.resource_type,
            event_type: value.event_type,
            status: value.status,
            page: value.page,
            page_size: value.page_size,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecentActivityQuery {
    pub(crate) event_type: Option<ActivityEventType>,
    pub(crate) limit: Option<i32>,
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct OperationLogsQuery {
    pub before: Option<i32>,
    /// Request the full retained attempt for search or export. Exclusive with before.
    pub all: Option<bool>,
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in=Query, rename_all="camelCase")]
pub(crate) struct OperationQuery {
    pub resource_type: Option<String>,
    pub resource_id: Option<Uuid>,
    pub platform_id: Option<Uuid>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    pub id: Option<String>,
    pub activity_id: Option<Uuid>,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
}
impl From<OperationQuery> for citadel_activities::OperationFilter {
    fn from(q: OperationQuery) -> Self {
        Self {
            resource_type: q.resource_type,
            resource_id: q.resource_id,
            platform_id: q.platform_id,
            kind: q.kind,
            status: q.status,
            since: q.since,
            until: q.until,
            id: q.id,
            activity_id: q.activity_id,
            page: q.page.unwrap_or(1),
            page_size: q.page_size.unwrap_or(25),
        }
    }
}
