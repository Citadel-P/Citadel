use chrono::{DateTime, Utc};
use citadel_workflows::Run;
use uuid::Uuid;

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartWorkflowInput {
    /// Reuse this key when the response to a manual start is lost.
    pub request_id: Uuid,
    pub stack_id: Uuid,
    pub stack_version: i64,
    pub backup_policy_version: i64,
    pub backup_policy_id: Uuid,
    pub success_rule_id: Option<Uuid>,
    pub failure_rule_id: Option<Uuid>,
    pub cancellation_rule_id: Option<Uuid>,
    pub unconfirmed_rule_id: Option<Uuid>,
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in=Query, rename_all="camelCase")]
pub(crate) struct WorkflowRunsQuery {
    /// Retrieve one run even if it is outside recent history.
    pub run_id: Option<Uuid>,
    /// Only return the active run on this Stack.
    pub active_stack_id: Option<Uuid>,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunView {
    id: Uuid,
    stack_id: Uuid,
    backup_policy_id: Uuid,
    alert_event_id: Option<Uuid>,
    status: String,
    step: String,
    cancel_requested: bool,
    backup_run_id: Option<Uuid>,
    snapshot_ids: Vec<String>,
    operation_id: Option<String>,
    release_id: Option<Uuid>,
    healthy_at: Option<DateTime<Utc>>,
    failed_step: Option<String>,
    reason: Option<String>,
    alert_status: Option<String>,
    started_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}
impl From<Run> for WorkflowRunView {
    fn from(r: Run) -> Self {
        Self {
            id: r.id,
            stack_id: r.targets.stack,
            backup_policy_id: r.targets.policy,
            alert_event_id: r.alert_event_id,
            status: r.outcome.to_string(),
            step: r.step.to_string(),
            cancel_requested: r.cancel_requested,
            backup_run_id: r.backup,
            snapshot_ids: r.snapshots,
            operation_id: r.operation,
            release_id: r.release,
            healthy_at: r.healthy_at,
            failed_step: r.failed_step.map(|s| s.to_string()),
            reason: r.reason,
            alert_status: r.alert_status,
            started_at: r.started_at,
            finished_at: r.finished_at,
        }
    }
}
