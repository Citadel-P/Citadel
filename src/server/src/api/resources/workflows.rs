use chrono::{DateTime, Utc};
use citadel_workflows::Run;
use uuid::Uuid;

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartWorkflowInput {
    /// Reuse this key when the response to a manual start is lost.
    pub request_id: Uuid,
    pub workflow: Option<WorkflowRevision>,
    pub stack_id: Option<Uuid>,
    /// Required for workflows with a Stack.
    pub stack_version: Option<i64>,
    /// Required for workflows with a Stack.
    pub backup_policy_version: Option<i64>,
    pub backup_policy_id: Option<Uuid>,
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
    definition: Option<WorkflowDefinitionView>,
    cursor: Option<i32>,
    resume_at: Option<DateTime<Utc>>,
    node_operations: Option<std::collections::BTreeMap<String, String>>,
    id: Uuid,
    stack_id: Option<Uuid>,
    backup_policy_id: Option<Uuid>,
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
            cursor: r.plan.as_ref().map(|_| r.cursor),
            resume_at: r.resume_at,
            node_operations: r.plan.as_ref().map(|_| {
                r.children
                    .into_iter()
                    .map(|(i, k)| (i.to_string(), k))
                    .collect()
            }),
            definition: r.plan.map(|p| p.definition.into()),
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

#[derive(utoipa::ToSchema)]
#[serde(tag = "kind")]
#[allow(dead_code)]
pub enum WorkflowNodeSchema {
    Backup {},
    Deploy {},
    Health {},
    Script {
        #[serde(rename = "scriptId")]
        script_id: Uuid,
    },
    Deployment {
        #[serde(rename = "deploymentId")]
        deployment_id: Uuid,
    },
    Delay {
        seconds: u32,
    },
}

#[derive(serde::Deserialize, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowDefinitionView {
    pub id: Uuid,
    /// Use zero to create, or the last saved revision to update.
    pub version: i64,
    pub name: String,
    #[schema(value_type=Vec<WorkflowNodeSchema>)]
    pub nodes: Vec<citadel_workflows::Node>,
    /// Optional [x, y] coordinates for Start followed by each action in path order.
    #[schema(value_type=Vec<Vec<i32>>)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positions: Vec<[i32; 2]>,
    pub stack_id: Option<Uuid>,
    pub backup_policy_id: Option<Uuid>,
    pub success_rule_id: Option<Uuid>,
    pub failure_rule_id: Option<Uuid>,
    pub cancellation_rule_id: Option<Uuid>,
    pub unconfirmed_rule_id: Option<Uuid>,
}

impl From<citadel_workflows::Definition> for WorkflowDefinitionView {
    fn from(d: citadel_workflows::Definition) -> Self {
        let t = d.targets;
        Self {
            id: d.id,
            version: d.version,
            name: d.name,
            nodes: d.nodes,
            positions: d.positions,
            stack_id: t.stack,
            backup_policy_id: t.policy,
            success_rule_id: t.rules.success,
            failure_rule_id: t.rules.failure,
            cancellation_rule_id: t.rules.cancellation,
            unconfirmed_rule_id: t.rules.unconfirmed,
        }
    }
}
impl From<WorkflowDefinitionView> for citadel_workflows::Definition {
    fn from(d: WorkflowDefinitionView) -> Self {
        Self {
            id: d.id,
            version: d.version,
            name: d.name,
            nodes: d.nodes,
            positions: d.positions,
            targets: citadel_workflows::Targets {
                stack: d.stack_id,
                policy: d.backup_policy_id,
                rules: citadel_workflows::OutcomeRules {
                    success: d.success_rule_id,
                    failure: d.failure_rule_id,
                    cancellation: d.cancellation_rule_id,
                    unconfirmed: d.unconfirmed_rule_id,
                },
            },
        }
    }
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRevision {
    pub id: Uuid,
    pub version: i64,
}
