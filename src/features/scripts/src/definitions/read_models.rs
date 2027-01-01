use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct ScriptSummary {
    pub contract: crate::ScriptContract,
    pub defaults: Vec<String>,
    pub id: Uuid,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub control_state: citadel_primitives::ResourceControlState,
    pub schedule_enabled: bool,
    pub schedule_cron: Option<String>,
    pub tags: Vec<citadel_tags::TagSummary>,
    pub latest_run: Option<crate::ScriptRun>,
}

/// Only the configuration needed to check and pin a Script before execution.
#[derive(Debug, Default)]
pub struct ScriptExecutionSpec {
    pub executor: crate::ScriptExecutor,
    pub timeout_seconds: i32,
    pub enabled: bool,
    pub row_version: i64,
    pub contract: crate::ScriptContract,
    pub defaults: std::collections::BTreeSet<String>,
}
