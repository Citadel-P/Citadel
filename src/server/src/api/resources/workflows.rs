use chrono::{DateTime, Utc};
use citadel_workflows::Run;
use uuid::Uuid;

/// The OpenAPI generator uses the same bindable fields as workflow admission.
pub fn output_catalog() -> serde_json::Value {
    use std::collections::BTreeMap;
    serde_json::json!(
        citadel_workflows::Step::ALL
            .iter()
            .filter(|step| !step.output_fields().is_empty())
            .map(|step| {
                (
                    step.as_str(),
                    step.output_fields()
                        .iter()
                        .copied()
                        .collect::<BTreeMap<_, _>>(),
                )
            })
            .collect::<BTreeMap<_, _>>()
    )
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartWorkflowInput {
    /// Reuse this key when the response to a manual start is lost.
    pub request_id: Uuid,
    pub workflow: Option<WorkflowRevision>,
    pub stack_id: Option<Uuid>,
    /// Required only for a workflow with a backup step.
    pub stack_version: Option<i64>,
    /// Required only for a workflow with a backup step.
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
    /// Omit step outputs, graph, layout and snapshot IDs. Without definitionId, return only active runs.
    pub summary: Option<bool>,
    /// Retrieve one run even if it is outside recent history.
    pub run_id: Option<Uuid>,
    /// Only return the active run on this Stack.
    pub active_stack_id: Option<Uuid>,
    /// Return the latest runs of this personal workflow across revisions.
    pub definition_id: Option<Uuid>,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunView {
    #[serde(default)]
    trigger: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    steps: Vec<WorkflowStepView>,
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
    /// Up to 64 snapshot IDs, each at most 128 bytes.
    snapshot_ids: Vec<String>,
    /// Total verified snapshots when the list is abbreviated.
    #[serde(skip_serializing_if = "Option::is_none")]
    snapshot_count: Option<usize>,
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
        let snapshot_ids = r.public_snapshot_ids();
        Self {
            id: r.id,
            trigger: r
                .plan
                .as_ref()
                .and_then(|p| p.trigger.clone())
                .unwrap_or_else(|| "Manual".into()),
            steps: r
                .plan
                .as_ref()
                .map(|p| {
                    p.steps
                        .iter()
                        .map(|s| WorkflowStepView {
                            id: s.id.clone(),
                            status: s.status.to_string(),
                            reason: s.reason.clone(),
                            output: s.output.clone(),
                            error_code: s.error_code.map(|c| c.as_str()),
                            started_at: s.started_at,
                            finished_at: s.finished_at,
                            resume_at: s.resume_at,
                        })
                        .collect()
                })
                .unwrap_or_default(),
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
            snapshot_count: (snapshot_ids.len() < r.snapshots.len()).then_some(r.snapshots.len()),
            snapshot_ids,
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
#[allow(dead_code)]
pub enum WorkflowStackAction {
    Start,
    Stop,
    Restart,
    Pause,
    Resume,
}

#[derive(utoipa::ToSchema)]
#[serde(tag = "kind")]
#[allow(dead_code)]
pub enum WorkflowNodeSchema {
    StackAction {
        #[serde(rename = "stackId")]
        stack_id: Uuid,
        action: WorkflowStackAction,
    },
    DeploymentAction {
        #[serde(rename = "deploymentId")]
        deployment_id: Uuid,
        action: WorkflowStackAction,
    },
    ContainerAction {
        #[serde(rename = "containerId")]
        container_id: Uuid,
        #[serde(rename = "platformId")]
        platform_id: Uuid,
        action: WorkflowStackAction,
    },
    Backup {},
    Deploy {},
    Health {},
    Script {
        #[serde(rename = "scriptId")]
        script_id: Uuid,
    },
    GitSync {
        #[serde(rename = "gitRepositoryId")]
        git_repository_id: Uuid,
    },
    Build {
        #[serde(rename = "buildProjectId")]
        build_project_id: Uuid,
    },
    Deployment {
        #[serde(rename = "deploymentId")]
        deployment_id: Uuid,
    },
    Delay {
        seconds: u32,
    },
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in=Query,rename_all="camelCase")]
pub(crate) struct WorkflowCatalogQuery {
    /// Match backup targets and Stack actions. Use one resource filter at a time.
    pub stack_id: Option<Uuid>,
    pub deployment_id: Option<Uuid>,
    pub git_repository_id: Option<Uuid>,
    pub build_project_id: Option<Uuid>,
    /// Match both Script steps and the source of a Script event.
    pub script_id: Option<Uuid>,
    pub backup_policy_id: Option<Uuid>,
}

impl WorkflowCatalogQuery {
    pub(crate) fn target(
        self,
    ) -> Result<Option<citadel_workflows::WorkflowTarget>, citadel_workflows::WorkflowError> {
        use citadel_workflows::WorkflowTarget as T;
        let mut targets = [
            self.stack_id.map(T::Stack),
            self.deployment_id.map(T::Deployment),
            self.script_id.map(T::Script),
            self.backup_policy_id.map(T::BackupPolicy),
            self.git_repository_id.map(T::GitRepository),
            self.build_project_id.map(T::Build),
        ]
        .into_iter()
        .flatten();
        let target = targets.next();
        if targets.next().is_some() {
            return Err(citadel_workflows::WorkflowError::Invalid(
                "Filter by one workflow resource at a time.",
            ));
        }
        Ok(target)
    }
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowLastRunView {
    id: Uuid,
    started_at: DateTime<Utc>,
    status: String,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTriggerRejectionView {
    rejected_at: DateTime<Utc>,
    reason: String,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummaryView {
    id: Uuid,
    version: i64,
    name: String,
    description: Option<String>,
    tag_ids: Vec<Uuid>,
    stack_id: Option<Uuid>,
    enabled: Option<bool>,
    #[schema(value_type=Option<WorkflowSchedule>)]
    schedule: Option<citadel_workflows::Schedule>,
    #[schema(value_type=Option<WorkflowScriptEvent>)]
    event: Option<citadel_workflows::ScriptEvent>,
    step_count: u32,
    last_run: Option<WorkflowLastRunView>,
    last_trigger_rejection: Option<WorkflowTriggerRejectionView>,
}

impl From<citadel_workflows::WorkflowSummary> for WorkflowSummaryView {
    fn from(row: citadel_workflows::WorkflowSummary) -> Self {
        Self {
            id: row.id,
            version: row.version,
            name: row.name,
            description: row.description,
            tag_ids: row.tag_ids,
            enabled: row.enabled,
            stack_id: row.stack_id,
            schedule: row.schedule,
            event: row.event,
            step_count: row.step_count,
            last_trigger_rejection: row.last_trigger_rejection.map(|rejection| {
                WorkflowTriggerRejectionView {
                    rejected_at: rejection.rejected_at,
                    reason: rejection.reason.message().to_owned(),
                }
            }),
            last_run: row.last_run.map(|run| WorkflowLastRunView {
                id: run.id,
                status: run.status.to_string(),
                started_at: run.started_at,
            }),
        }
    }
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowDefinitionView {
    pub id: Uuid,
    /// Use zero to create, or the last saved revision to update.
    pub version: i64,
    pub name: String,
    #[schema(value_type=Vec<WorkflowLink>)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graph: Vec<citadel_workflows::WorkflowLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallelism: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tag_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[schema(value_type=Option<WorkflowSchedule>)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<citadel_workflows::Schedule>,
    #[schema(value_type=Option<WorkflowScriptEvent>)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<citadel_workflows::ScriptEvent>,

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

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveWorkflowDefinitionInput {
    pub id: Uuid,
    /// Use zero to create, or the last saved revision to update.
    pub version: i64,
    pub name: String,
    #[schema(value_type=Vec<WorkflowLink>)]
    #[serde(default)]
    pub graph: Vec<citadel_workflows::WorkflowLink>,
    #[serde(default)]
    pub parallelism: Option<u8>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tag_ids: Vec<Uuid>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[schema(value_type=Option<WorkflowSchedule>)]
    #[serde(default)]
    pub schedule: Option<citadel_workflows::Schedule>,
    #[schema(value_type=Option<WorkflowScriptEvent>)]
    #[serde(default)]
    pub event: Option<citadel_workflows::ScriptEvent>,

    #[schema(value_type=Vec<WorkflowNodeSchema>)]
    pub nodes: Vec<citadel_workflows::Node>,
    /// Optional [x, y] coordinates for Start followed by each action in path order.
    #[schema(value_type=Vec<Vec<i32>>)]
    #[serde(default)]
    pub positions: Vec<[i32; 2]>,
    pub stack_id: Option<Uuid>,
    pub backup_policy_id: Option<Uuid>,
    pub success_rule_id: Option<Uuid>,
    pub failure_rule_id: Option<Uuid>,
    pub cancellation_rule_id: Option<Uuid>,
    pub unconfirmed_rule_id: Option<Uuid>,
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchWorkflowMetadataInput {
    pub version: i64,
    pub name: Option<String>,
    #[serde(default)]
    #[schema(value_type=Option<String>,required=false)]
    pub description: citadel_primitives::PatchField<String>,
    pub tag_ids: Option<Vec<Uuid>>,
}

impl From<PatchWorkflowMetadataInput> for citadel_workflows::UpdateWorkflowMetadata {
    fn from(input: PatchWorkflowMetadataInput) -> Self {
        Self {
            version: input.version,
            name: input.name,
            description: input.description,
            tag_ids: input.tag_ids,
        }
    }
}

impl From<citadel_workflows::Definition> for WorkflowDefinitionView {
    fn from(d: citadel_workflows::Definition) -> Self {
        let t = d.targets;
        Self {
            id: d.id,
            version: d.version,
            name: d.name,
            graph: d.graph,
            parallelism: d.parallelism,
            description: d.description,
            tag_ids: d.tag_ids,
            enabled: d.enabled,
            schedule: d.schedule,
            event: d.event,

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
impl From<SaveWorkflowDefinitionInput> for citadel_workflows::Definition {
    fn from(d: SaveWorkflowDefinitionInput) -> Self {
        Self {
            id: d.id,
            version: d.version,
            name: d.name,
            graph: d.graph,
            parallelism: d.parallelism,
            description: d.description,
            tag_ids: d.tag_ids,
            enabled: d.enabled,
            schedule: d.schedule,
            event: d.event,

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

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStepView {
    #[schema(value_type=Option<WorkflowStepOutput>)]
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<citadel_workflows::StepOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type=Option<WorkflowStepErrorCode>)]
    error_code: Option<&'static str>,
    id: String,
    status: String,
    started_at: Option<DateTime<Utc>>,
    finished_at: Option<DateTime<Utc>>,
    resume_at: Option<DateTime<Utc>>,
    reason: Option<String>,
}

#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub struct WorkflowLink {
    #[schema(required = false)]
    inputs: std::collections::BTreeMap<String, serde_json::Value>,
    id: String,
    needs: Vec<String>,
    condition: WorkflowCondition,
}

#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub enum WorkflowCondition {
    Success,
    Failure,
    Always,
}

#[derive(utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct WorkflowSchedule {
    cron: String,
    time_zone: String,
}

#[derive(utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct WorkflowScriptEvent {
    script_id: Uuid,
    outcome: WorkflowEventOutcome,
}

#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub enum WorkflowEventOutcome {
    Succeeded,
    Failed,
}

#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub enum WorkflowStepErrorCode {
    AdmissionRejected,
    PermissionChanged,
    NativeFailed,
    Unconfirmed,
    HealthCheckFailed,
    EvidenceMissing,
}

/// Public fields are deliberately limited to typed results from the exact native attempt.
#[derive(utoipa::ToSchema)]
#[serde(tag = "kind")]
#[allow(dead_code)]
pub enum WorkflowStepOutput {
    GitSync {
        branch: String,
        #[serde(rename = "commitSha")]
        commit_sha: String,
        changed: bool,
    },
    Build {
        #[serde(rename = "buildRunId")]
        build_run_id: Uuid,
        image: Option<String>,
        #[serde(rename = "imageReferences")]
        image_references: Option<Vec<String>>,
        #[serde(rename = "imageDigest")]
        image_digest: Option<String>,
        #[serde(rename = "commitSha")]
        commit_sha: Option<String>,
    },
    Script {
        #[schema(required = false)]
        outputs: std::collections::BTreeMap<String, serde_json::Value>,
        #[serde(rename = "scriptRunId")]
        script_run_id: Uuid,
        #[serde(rename = "exitCode")]
        exit_code: Option<i32>,
    },
    Deployment {
        #[serde(rename = "deploymentId")]
        deployment_id: Uuid,
        #[serde(rename = "activityId")]
        activity_id: Option<Uuid>,
    },
    StackAction {
        #[serde(rename = "stackId")]
        stack_id: Uuid,
        action: WorkflowStackAction,
    },
    DeploymentAction {
        #[serde(rename = "deploymentId")]
        deployment_id: Uuid,
        action: WorkflowStackAction,
    },
    ContainerAction {
        #[serde(rename = "containerId")]
        container_id: Uuid,
        #[serde(rename = "platformId")]
        platform_id: Uuid,
        action: WorkflowStackAction,
    },
    Backup {
        #[serde(rename = "backupRunId")]
        backup_run_id: Uuid,
        #[serde(rename = "snapshotIds")]
        snapshot_ids: Vec<String>,
        #[serde(rename = "snapshotCount")]
        snapshot_count: usize,
    },
    Deploy {
        #[serde(rename = "releaseId")]
        release_id: Uuid,
    },
    Health {
        #[serde(rename = "releaseId")]
        release_id: Uuid,
        #[serde(rename = "verifiedAt")]
        verified_at: DateTime<Utc>,
    },
    Delay {
        seconds: u32,
    },
}
