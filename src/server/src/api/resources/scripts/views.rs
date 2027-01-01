use super::spec::{ScriptRunStatus, ScriptRunTrigger};
use crate::api::resources::webhooks::views::WebhookView;
use chrono::{DateTime, Utc};
use citadel_primitives::ResourceControlState;
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ScriptReference {
    pub name: String,
    pub output: bool,
    pub line: usize,
    /// One-based UTF-16 column of the name.
    pub column: usize,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ScriptAnalysis {
    pub references: Vec<ScriptReference>,
    /// Editor suggestions only. Conflicting or unknown input types are omitted.
    #[serde(
        rename = "inferredInputs",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    #[schema(value_type = std::collections::BTreeMap<String, String>, required = false)]
    pub inferred_inputs: std::collections::BTreeMap<String, citadel_scripts::ScriptValueType>,
    pub issue: Option<String>,
    pub truncated: bool,
}

impl From<citadel_scripts::ScriptAnalysis> for ScriptAnalysis {
    fn from(value: citadel_scripts::ScriptAnalysis) -> Self {
        Self {
            inferred_inputs: value.inferred_inputs,
            references: value
                .references
                .into_iter()
                .map(|r| ScriptReference {
                    name: r.name,
                    output: r.output,
                    line: r.line,
                    column: r.column,
                })
                .collect(),
            issue: value.issue,
            truncated: value.truncated,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
pub struct ScriptOutputPreview {
    #[serde(flatten)]
    #[schema(value_type = super::spec::ScriptContract)]
    pub contract: citadel_scripts::ScriptContract,
    pub analysis: ScriptAnalysis,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptView {
    pub id: Uuid,
    pub name: String,
    #[schema(required = true)]
    pub description: Option<String>,
    pub code: String,
    pub analysis: Option<ScriptAnalysis>,
    #[serde(skip_serializing_if = "citadel_scripts::ScriptContract::is_empty")]
    #[schema(value_type = super::spec::ScriptContract, required = false)]
    pub contract: citadel_scripts::ScriptContract,
    pub default_args_json: String,
    pub enabled: bool,
    pub schedule_enabled: bool,
    #[schema(required = true)]
    pub schedule_cron: Option<String>,
    pub schedule_time_zone: String,
    #[schema(required = true, value_type = Option<crate::api::resources::webhooks::views::WebhookView>)]
    pub webhook: Option<WebhookView>,
    pub timeout_seconds: i32,
    pub alert_on_failure: bool,
    #[schema(value_type = super::spec::ScriptExecutorSchema)]
    pub executor: citadel_scripts::ScriptExecutor,
    pub run_as_actor_id: Uuid,
    #[schema(value_type = crate::api::resources::schema_models::primitives::ResourceControlStateSchema)]
    pub control_state: ResourceControlState,
    #[schema(required = true)]
    pub current_run_id: Option<Uuid>,
    pub row_version: i64,
    pub created_by_actor_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[schema(required = true)]
    pub last_scheduled_run_at: Option<DateTime<Utc>>,
    pub tags: Vec<crate::api::resources::tags::views::TagSummary>,
    #[schema(required = true)]
    pub latest_run: Option<ScriptRunView>,
}

// Both HTTP and realtime detail reads hit this path on run status changes.
// Only memoize editor hints. Save and execution admission always validate independently.
pub(super) fn saved_analysis(
    code: &str,
    contract: &citadel_scripts::ScriptContract,
) -> Option<ScriptAnalysis> {
    use std::{collections::VecDeque, sync::Mutex};
    if !code.contains("args") && !code.contains("setOutput") {
        return None;
    }
    type Entry = (String, citadel_scripts::ScriptContract, ScriptAnalysis);
    static CACHE: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
    let hash = citadel_scripts::code_hash(code);
    let lock = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, analysis)) = lock()
        .iter()
        .find(|(key, inputs, _)| *key == hash && inputs == contract)
    {
        return Some(analysis.clone());
    }
    // Never hold the lock during parsing or retain Script source/default values.
    let analysis: ScriptAnalysis = contract.clone().preview(code).into();
    if analysis.issue.is_none() {
        let mut cache = lock();
        cache.truncate(31);
        cache.push_front((hash, contract.clone(), analysis.clone()));
    }
    Some(analysis)
}

impl TryFrom<citadel_scripts::Script> for ScriptView {
    type Error = serde_json::Error;
    fn try_from(value: citadel_scripts::Script) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            name: value.name,
            description: value.description,
            analysis: saved_analysis(&value.code, &value.contract),
            code: value.code,
            contract: value.contract,
            default_args_json: value.default_args_json,
            enabled: value.enabled,
            schedule_enabled: value.schedule_enabled,
            schedule_cron: value.schedule_cron,
            schedule_time_zone: value.schedule_time_zone,
            webhook: value.webhook.map(Into::into),
            timeout_seconds: value.timeout_seconds,
            alert_on_failure: value.alert_on_failure,
            executor: value.executor,
            run_as_actor_id: value.run_as_actor_id,
            control_state: value.control_state,
            current_run_id: value.current_run_id,
            row_version: value.row_version,
            created_by_actor_id: value.audit.created_by_actor_id.value(),
            created_at: value.audit.created_at,
            updated_at: value.updated_at,
            last_scheduled_run_at: value.last_scheduled_run_at,
            tags: value.tags.into_iter().map(Into::into).collect(),
            latest_run: value.latest_run.map(ScriptRunView::try_from).transpose()?,
        })
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRunView {
    pub id: Uuid,
    #[schema(required = true)]
    pub executor_id: Option<Uuid>,
    #[schema(required = true)]
    pub attempt_id: Option<Uuid>,
    pub cleanup_pending: bool,
    pub script_id: Uuid,
    pub script_name: String,
    pub trigger: ScriptRunTrigger,
    #[schema(value_type = crate::api::resources::schema_models::scripts::ScriptRunStatusSchema)]
    pub status: ScriptRunStatus,
    pub run_as_actor_id: Uuid,
    #[schema(required = true)]
    pub triggered_by_actor_id: Option<Uuid>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[schema(value_type = std::collections::BTreeMap<String, serde_json::Value>,required=false)]
    pub outputs: citadel_scripts::ScriptValues,
    pub args_json: String,
    #[schema(required = true)]
    pub code_snapshot: Option<String>,
    pub code_hash: String,
    pub timeout_seconds: i32,
    pub queued_at: DateTime<Utc>,
    #[schema(required = true)]
    pub started_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub finished_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub duration_ms: Option<i64>,
    #[schema(required = true)]
    pub exit_code: Option<i32>,
    #[schema(required = true)]
    pub logs: Option<String>,
    #[schema(required = true)]
    pub error_message: Option<String>,
}

impl TryFrom<citadel_scripts::ScriptRun> for ScriptRunView {
    type Error = serde_json::Error;
    fn try_from(value: citadel_scripts::ScriptRun) -> Result<Self, Self::Error> {
        // Script readers may not have access to the supplying workflow or its other targets.
        let bound_inputs = value.trigger == "Workflow" && !value.contract.inputs.is_empty();
        Ok(Self {
            id: value.id,
            executor_id: value.executor_id,
            attempt_id: value.attempt_id,
            cleanup_pending: value.cleanup_pending,
            script_id: value.script_id,
            script_name: value.script_name,
            trigger: serde_json::from_value(value.trigger.into())?,
            status: value.status,
            run_as_actor_id: value.run_as_actor_id,
            triggered_by_actor_id: value.triggered_by_actor_id,
            outputs: value.outputs,
            args_json: if bound_inputs {
                "{}".into()
            } else {
                value.args_json
            },
            code_snapshot: value.code_snapshot,
            code_hash: value.code_hash,
            timeout_seconds: value.timeout_seconds,
            queued_at: value.queued_at,
            started_at: value.started_at,
            finished_at: value.finished_at,
            duration_ms: value.duration_ms,
            exit_code: value.exit_code,
            logs: value.logs,
            error_message: value.error_message,
        })
    }
}

#[derive(Debug, Default, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptProgress {
    #[schema(required = true)]
    pub run_id: Option<Uuid>,
    #[schema(required = true, value_type = Option<crate::api::resources::schema_models::scripts::ScriptRunStatusSchema>)]
    pub status: Option<ScriptRunStatus>,
    #[schema(required = true)]
    pub stream: Option<String>,
    #[schema(required = true)]
    pub progress_message: Option<String>,
    #[schema(required = true)]
    pub error_message: Option<String>,
    #[schema(required = true)]
    pub error: Option<ScriptProgressError>,
}

impl TryFrom<citadel_scripts::ScriptProgress> for ScriptProgress {
    type Error = serde_json::Error;
    fn try_from(value: citadel_scripts::ScriptProgress) -> Result<Self, Self::Error> {
        Ok(Self {
            run_id: value.run_id,
            status: value.status,
            stream: value.stream,
            progress_message: value.progress_message,
            error_message: value.error_message,
            error: value.error.map(Into::into),
        })
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ScriptProgressError {
    pub code: i32,
    pub message: String,
}

impl From<citadel_scripts::ScriptProgressError> for ScriptProgressError {
    fn from(value: citadel_scripts::ScriptProgressError) -> Self {
        Self {
            code: value.code,
            message: value.message,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScriptList {
    pub(crate) scripts: Vec<ScriptSummaryView>,
    pub(crate) capabilities: crate::api::resources::capabilities::ResourceCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScriptSummaryView {
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<super::spec::ScriptContractSummary>,
    pub id: Uuid,
    pub name: String,
    #[schema(required = true)]
    pub description: Option<String>,
    pub enabled: bool,
    #[schema(value_type = crate::api::resources::schema_models::primitives::ResourceControlStateSchema)]
    pub control_state: ResourceControlState,
    pub schedule_enabled: bool,
    #[schema(required = true)]
    pub schedule_cron: Option<String>,
    pub tags: Vec<crate::api::resources::tags::views::TagSummary>,
    #[schema(required = true)]
    pub latest_run: Option<ScriptRunView>,
    pub capabilities: crate::api::resources::capabilities::ResourceCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(crate) struct AuthorizedScript {
    #[serde(flatten)]
    pub(crate) script: ScriptView,
    pub(crate) capabilities: crate::api::resources::capabilities::ResourceCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunList {
    pub(crate) runs: Vec<ScriptRunView>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScriptRunLogsView {
    pub(crate) run_id: Uuid,
    pub(crate) logs: String,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDuplicateDraftView {
    pub source_name: String,
    pub draft: super::requests::ScriptInput,
}
