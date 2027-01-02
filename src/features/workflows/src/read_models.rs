use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Clone, Copy)]
pub enum WorkflowTarget {
    Stack(Uuid),
    GitRepository(Uuid),
    Build(Uuid),
    Deployment(Uuid),
    Script(Uuid),
    BackupPolicy(Uuid),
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
    pub last_trigger_rejection: Option<WorkflowTriggerRejection>,
}

#[derive(Debug, Deserialize)]
pub struct WorkflowLastRun {
    pub id: Uuid,
    pub status: crate::Outcome,
    pub started_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct WorkflowTriggerRejection {
    pub rejected_at: DateTime<Utc>,
    pub reason: TriggerRefusal,
}

// Store a closed category only. Native error messages can include details
// about resources that are no longer visible to the workflow owner.
citadel_primitives::status_enum! {
    pub enum TriggerRefusal { Access, Unavailable, Changed, Busy, Configuration }
}

impl TriggerRefusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Access => {
                "Check the owner’s permissions on each target. Script events also require Automated Operations."
            }
            Self::Unavailable => "Check that the selected resources are available.",
            Self::Changed => "A resource changed. Review the saved steps.",
            Self::Busy => "The workflow or a target was already busy.",
            Self::Configuration => "Review the workflow settings and target readiness.",
        }
    }
}
