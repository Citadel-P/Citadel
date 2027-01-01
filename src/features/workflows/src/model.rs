use chrono::{DateTime, Utc};
use citadel_primitives::{ActorId, status_enum};
use uuid::Uuid;

status_enum! {pub enum Step { Backup, Deploy, Health, Delay, GitSync, Build, Deployment, DeploymentAction, ContainerAction, StackAction, Script, Notify, Delivering }}
status_enum! {pub enum Outcome { Running, Succeeded, Failed, Cancelled, Unconfirmed }}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Targets {
    pub stack: Option<Uuid>,
    pub policy: Option<Uuid>,
    pub rules: OutcomeRules,
}

impl Targets {
    pub fn stack_pair(self) -> Result<Option<(Uuid, Uuid)>, WorkflowError> {
        match (self.stack, self.policy) {
            (None, None) => Ok(None),
            (Some(stack), Some(policy)) if !stack.is_nil() && !policy.is_nil() => {
                Ok(Some((stack, policy)))
            }
            _ => Err(WorkflowError::Invalid(
                "Choose both a Stack and its backup policy.",
            )),
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeRules {
    pub success: Option<Uuid>,
    pub failure: Option<Uuid>,
    pub cancellation: Option<Uuid>,
    pub unconfirmed: Option<Uuid>,
}

impl OutcomeRules {
    pub fn selected(self) -> impl Iterator<Item = (Outcome, Uuid)> {
        [
            (Outcome::Succeeded, self.success),
            (Outcome::Failed, self.failure),
            (Outcome::Cancelled, self.cancellation),
            (Outcome::Unconfirmed, self.unconfirmed),
        ]
        .into_iter()
        .filter_map(|(outcome, id)| id.map(|id| (outcome, id)))
    }
}

impl Outcome {
    pub fn alert_type(self) -> Option<citadel_alerts::AlertType> {
        use citadel_alerts::AlertType::*;
        match self {
            Self::Running => None,
            Self::Succeeded => Some(WorkflowSucceeded),
            Self::Failed => Some(WorkflowFailed),
            Self::Cancelled => Some(WorkflowCancelled),
            Self::Unconfirmed => Some(WorkflowUnconfirmed),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Run {
    pub plan: Option<crate::Plan>,
    pub cursor: i32,
    pub children: std::collections::BTreeMap<i32, String>,
    pub resume_at: Option<DateTime<Utc>>,
    pub id: Uuid,
    pub actor: ActorId,
    pub targets: Targets,
    pub stack_version: i64,
    pub policy_version: i64,
    pub version: i64,
    pub step: Step,
    pub outcome: Outcome,
    pub cancel_requested: bool,
    pub backup: Option<Uuid>,
    pub snapshots: Vec<String>,
    pub operation: Option<String>,
    pub release: Option<Uuid>,
    pub health_after: Option<DateTime<Utc>>,
    pub healthy_at: Option<DateTime<Utc>>,
    pub failed_step: Option<Step>,
    pub reason: Option<String>,
    pub alert_status: Option<String>,
    pub alert_event_id: Option<Uuid>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug)]
pub struct Settlement {
    pub containers: Vec<String>,
    pub success: bool,
    pub release: Option<Uuid>,
    pub finished_at: DateTime<Utc>,
    pub version: i64,
}

#[derive(thiserror::Error, Debug)]
pub enum WorkflowError {
    #[error("Workflow access denied.")]
    Forbidden,
    #[error("Workflow or run unavailable.")]
    NotFound,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("This workflow or Stack is already active, or the request key was reused.")]
    Conflict,
    #[error("Workflow or target changed. Refresh the settings and review them before starting.")]
    Changed,
    #[error("This run has already finished.")]
    NotCancellable,
    #[error("Workflow storage failed: {0}")]
    Storage(String),
}

impl Run {
    pub fn matches_request(
        &self,
        targets: Targets,
        stack_version: i64,
        policy_version: i64,
    ) -> bool {
        self.targets == targets
            && self.stack_version == stack_version
            && self.policy_version == policy_version
    }

    pub fn awaiting_child(&self) -> bool {
        self.outcome == Outcome::Running
            && (self.children.contains_key(&self.cursor)
                || (self.step == Step::Backup && self.backup.is_some())
                || (self.step == Step::Deploy && self.operation.is_some()))
    }

    pub fn stop_remaining(&mut self) {
        self.outcome = if self.failed_step.is_some() {
            Outcome::Failed
        } else {
            Outcome::Cancelled
        };
    }

    pub fn deny_execution(&mut self) {
        self.block("Execution permissions changed. Remaining steps were blocked.");
    }

    pub fn block(&mut self, reason: &'static str) {
        if self.failed_step.is_none() {
            self.failed_step = Some(self.step);
            self.reason = Some(reason.into());
        }
        self.outcome = Outcome::Failed;
    }

    /// A one-time run has no saved definition to attach its activity to.
    pub fn activity_resource_id(&self) -> Uuid {
        self.plan
            .as_ref()
            .map_or(self.id, |plan| plan.definition.id)
    }

    pub fn selected_rule(&self) -> Option<Uuid> {
        self.targets
            .rules
            .selected()
            .find(|(outcome, _)| *outcome == self.outcome)
            .map(|(_, id)| id)
    }
}
