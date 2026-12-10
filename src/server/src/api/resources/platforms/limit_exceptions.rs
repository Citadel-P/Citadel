use chrono::{DateTime, Utc};
use citadel_platforms::security::{ExceptionKind, HostRequest, LimitException};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Serialize, ToSchema)]
pub struct PlatformExceptionWorkloads {
    pub(crate) revision: i64,
    pub(crate) items: Vec<WorkloadExceptionSummaryView>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadExceptionSummaryView {
    pub(crate) id: Uuid,
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) expires_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Copy, Serialize, Deserialize, ToSchema)]
pub enum ExceptionMetric {
    Cpu,
    Memory,
    HostNetwork,
    HostDevice,
    HostPath,
}
impl From<ExceptionKind> for ExceptionMetric {
    fn from(value: ExceptionKind) -> Self {
        match value {
            ExceptionKind::Cpu => Self::Cpu,
            ExceptionKind::Memory => Self::Memory,
            ExceptionKind::HostNetwork => Self::HostNetwork,
            ExceptionKind::HostDevice => Self::HostDevice,
            ExceptionKind::HostPath => Self::HostPath,
        }
    }
}
impl From<ExceptionMetric> for ExceptionKind {
    fn from(value: ExceptionMetric) -> Self {
        match value {
            ExceptionMetric::Cpu => Self::Cpu,
            ExceptionMetric::Memory => Self::Memory,
            ExceptionMetric::HostNetwork => Self::HostNetwork,
            ExceptionMetric::HostDevice => Self::HostDevice,
            ExceptionMetric::HostPath => Self::HostPath,
        }
    }
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostRequestView {
    pub metric: ExceptionMetric,
    pub service: Option<String>,
    pub access: String,
    pub image: String,
    pub fingerprint: String,
    pub checked_commit: Option<String>,
}
impl From<HostRequest> for HostRequestView {
    fn from(value: HostRequest) -> Self {
        Self {
            metric: value.metric.into(),
            service: value.service,
            access: value.access,
            image: value.image,
            fingerprint: value.fingerprint,
            checked_commit: value.checked_commit,
        }
    }
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadLimitExceptionView {
    pub(crate) id: Uuid,
    pub(crate) access: Option<String>,
    pub(crate) metric: ExceptionMetric,
    pub(crate) maximum: Option<i64>,
    pub(crate) service: Option<String>,
    pub(crate) principal: Option<Uuid>,
    pub(crate) reason: String,
    pub(crate) creator: Uuid,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) expires_at: Option<DateTime<Utc>>,
    pub(crate) revoked_at: Option<DateTime<Utc>>,
}
impl From<LimitException> for WorkloadLimitExceptionView {
    fn from(e: LimitException) -> Self {
        Self {
            id: e.id,
            metric: e.allowance.metric.into(),
            access: e.allowance.host_request.and_then(|request| {
                // Older Stack approvals were recorded before checking display fields for secrets.
                (request.service.is_none() || request.checked_definition.is_some())
                    .then_some(request.access)
            }),
            maximum: e.allowance.maximum,
            service: e.allowance.service,
            principal: e.principal,
            reason: e.reason,
            creator: e.creator,
            created_at: e.created_at,
            expires_at: e.allowance.expires_at,
            revoked_at: e.revoked_at,
        }
    }
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadLimitExceptions {
    pub(crate) revision: i64,
    pub(crate) can_delegate: bool,
    pub(crate) items: Vec<WorkloadLimitExceptionView>,
    pub(crate) requests: Vec<HostRequestView>,
}
#[derive(Deserialize, ToSchema)]
pub enum ExceptionScope {
    AuthorizedWorkloadExecutions,
    SelectedPrincipal,
}
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GrantLimitException {
    pub(crate) fingerprint: Option<String>,
    pub(crate) revision: i64,
    pub(crate) metric: ExceptionMetric,
    pub(crate) maximum: Option<i64>,
    pub(crate) service: Option<String>,
    pub(crate) scope: ExceptionScope,
    pub(crate) principal: Option<Uuid>,
    pub(crate) reason: String,
    pub(crate) expires_at: Option<DateTime<Utc>>,
}
#[derive(Deserialize, ToSchema)]
pub struct RevokeLimitException {
    pub(crate) revision: i64,
}
