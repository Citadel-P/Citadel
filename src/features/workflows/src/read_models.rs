use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Clone, Copy)]
pub enum WorkflowTarget {
    Stack(Uuid),
    Deployment(Uuid),
}

/// The catalog never needs to retrieve graph layout, actions or alert rules.
#[derive(Debug, Deserialize)]
pub struct WorkflowSummary {
    pub id: Uuid,
    pub version: i64,
    pub name: String,
    pub description: Option<String>,
    pub tag_ids: Vec<Uuid>,
    pub stack_id: Option<Uuid>,
    pub enabled: Option<bool>,
    pub schedule: Option<crate::Schedule>,
    pub event: Option<crate::ScriptEvent>,
    pub step_count: u32,
    pub last_run: Option<WorkflowLastRun>,
}

#[derive(Debug, Deserialize)]
pub struct WorkflowLastRun {
    pub id: Uuid,
    pub status: crate::Outcome,
    pub started_at: DateTime<Utc>,
}
