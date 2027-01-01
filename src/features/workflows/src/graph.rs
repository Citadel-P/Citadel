use crate::{Definition, Node, WorkflowError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Condition {
    Success,
    Failure,
    Always,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowLink {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub inputs: citadel_primitives::parameters::ParameterValues,
    pub id: String,
    pub needs: Vec<String>,
    pub condition: Condition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Schedule {
    pub cron: String,
    pub time_zone: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventOutcome {
    Succeeded,
    Failed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptEvent {
    pub script_id: Uuid,
    pub outcome: EventOutcome,
}

citadel_primitives::status_enum! {pub enum StepStatus { Waiting, Running, Succeeded, Failed, Skipped, Cancelled, Unconfirmed }}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StepState {
    pub id: String,
    pub status: StepStatus,
    pub reason: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub resume_at: Option<DateTime<Utc>>,
    pub next_check: Option<DateTime<Utc>>,
    pub within_health_window: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<crate::StepOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<crate::StepErrorCode>,
}

impl Definition {
    pub(crate) fn links(&self) -> Vec<WorkflowLink> {
        if self.graph.is_empty() {
            return (0..self.nodes.len())
                .map(|i| WorkflowLink {
                    inputs: Default::default(),
                    id: format!("step-{}", i + 1),
                    needs: if i == 0 {
                        vec![]
                    } else {
                        vec![format!("step-{i}")]
                    },
                    condition: Condition::Success,
                })
                .collect();
        }
        self.graph.clone()
    }

    /// The order is also the immutable index used by native operation claims.
    /// Requiring preceding dependencies makes cycles impossible. Each mask
    /// covers at most 32 nodes, the validated action limit.
    pub(crate) fn validate_graph(&self) -> Result<u32, WorkflowError> {
        use WorkflowError::Invalid;
        if !matches!(self.parallelism, None | Some(1..=8)) {
            return Err(Invalid("Choose between 1 and 8 concurrent steps."));
        }
        if !self.graph.is_empty() && self.graph.len() != self.nodes.len() {
            return Err(Invalid("Provide one connection entry per action."));
        }
        let links = self.links();
        let mut ancestors = [0_u32; 32];
        let mut required = [0_u32; 32];
        let mut waits = [None::<u32>; 32];
        let mut stack_parent = None;
        let mut window = 0;
        let mut input_bytes = 0;
        let mut skipped_on_success = 0_u32;
        for (i, link) in links.iter().enumerate() {
            if !(1..=64).contains(&link.id.len())
                || link.id == "start"
                || !link
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                || links[..i].iter().any(|other| other.id == link.id)
            {
                return Err(Invalid(
                    "Use unique step IDs of 1–64 letters, digits, dashes or underscores. Start is reserved.",
                ));
            }
            if link.needs.is_empty() && link.condition == Condition::Failure {
                return Err(Invalid("On failure needs a preceding action."));
            }
            let mut direct = 0_u32;
            for id in &link.needs {
                let j = links[..i]
                    .iter()
                    .position(|other| &other.id == id)
                    .ok_or(Invalid("Each dependency must name a preceding step."))?;
                if direct & (1 << j) != 0 {
                    return Err(Invalid("Connect each pair of steps only once."));
                }
                direct |= 1 << j;
                ancestors[i] |= (1 << j) | ancestors[j];
                if link.condition == Condition::Success && links[j].condition == Condition::Success
                {
                    required[i] |= (1 << j) | required[j];
                }
                waits[i] = waits[i].max(waits[j]);
            }
            input_bytes += link.validate_inputs(self.nodes[i], &links[..i], ancestors[i])?;
            if input_bytes > 32 * 1024 {
                return Err(Invalid("Limit input settings to 32 KiB per workflow."));
            }
            // A join can have a successful deployment path but also depend
            // on a failure handler that is skipped when every action succeeds.
            if link.condition == Condition::Failure
                || (link.condition == Condition::Success && direct & skipped_on_success != 0)
            {
                skipped_on_success |= 1 << i;
            }
            match self.nodes[i] {
                Node::GitSync { .. } => {
                    if self.nodes[..i].contains(&self.nodes[i]) {
                        return Err(Invalid(
                            "Synchronize each Git Repository only once per workflow.",
                        ));
                    }
                }
                Node::Build { .. } => {
                    // A Build Project advances its version across queue, execution and cleanup.
                    // Never guess a later pin from the live project.
                    if self.nodes[..i].contains(&self.nodes[i]) {
                        return Err(Invalid(
                            "Choose a different Build Project for each Build step.",
                        ));
                    }
                }
                Node::DeploymentAction { .. }
                | Node::ContainerAction { .. }
                | Node::Script { .. }
                | Node::StackAction { .. }
                | Node::Deployment { .. } => {
                    if self.nodes[..i]
                        .iter()
                        .enumerate()
                        .any(|(j, n)| n.same_target(self.nodes[i]) && ancestors[i] & (1 << j) == 0)
                    {
                        return Err(Invalid(
                            if matches!(self.nodes[i], Node::StackAction { .. }) {
                                "Connect changes to the same Stack in sequence."
                            } else if matches!(self.nodes[i], Node::ContainerAction { .. }) {
                                "Connect changes to the same Container in sequence."
                            } else if matches!(
                                self.nodes[i],
                                Node::DeploymentAction { .. } | Node::Deployment { .. }
                            ) {
                                "Connect repeated changes to the same Deployment in sequence."
                            } else {
                                "Connect repeated uses of the same Script in sequence."
                            },
                        ));
                    }
                }
                Node::Delay { seconds } => waits[i] = waits[i].map(|n| n + seconds),
                Node::Backup {} | Node::Deploy {} | Node::Health {} => {
                    if link.condition != Condition::Success
                        || stack_parent.is_some_and(|j: usize| required[i] & (1_u32 << j) == 0)
                    {
                        return Err(Invalid(
                            "Connect Stack actions through successful steps from backup to deployment and health.",
                        ));
                    }
                    match self.nodes[i] {
                        Node::Deploy {} => waits[i] = Some(0),
                        Node::Health {} => {
                            if skipped_on_success & (1 << i) != 0
                                && stack_parent.is_some_and(|j| skipped_on_success & (1 << j) == 0)
                            {
                                return Err(Invalid(
                                    "Check health would be skipped after a successful deployment. Remove the failure-only dependency.",
                                ));
                            }
                            if i64::from(waits[i].unwrap_or_default())
                                >= crate::definition::HEALTH_WINDOW.num_seconds()
                            {
                                return Err(Invalid(
                                    "Delays along each path from deployment to health must total less than five minutes.",
                                ));
                            }
                            let mut mandatory_seconds = 0_i64;
                            for (j, wait) in waits[..i].iter().enumerate() {
                                if wait.is_some()
                                    && ancestors[i] & (1 << j) != 0
                                    && !matches!(self.nodes[j], Node::Deploy {})
                                {
                                    window |= 1 << j;
                                    if required[i] & (1 << j) != 0
                                        && let Node::Delay { seconds } = self.nodes[j]
                                    {
                                        mandatory_seconds += i64::from(seconds);
                                    }
                                }
                            }
                            // Every mandatory delay consumes one slot. Even an
                            // ideal schedule cannot exceed the available slot time.
                            if mandatory_seconds
                                >= crate::definition::HEALTH_WINDOW.num_seconds()
                                    * i64::from(self.parallelism.unwrap_or(4))
                            {
                                return Err(Invalid(
                                    "Delays cannot fit before Check health. Shorten them or increase Parallel steps.",
                                ));
                            }
                        }
                        _ => {}
                    }
                    stack_parent = Some(i);
                }
            }
        }
        Ok(window)
    }

    pub(crate) fn initial_steps(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<StepState>, WorkflowError> {
        let window = self.validate_graph()?;
        Ok(self
            .links()
            .into_iter()
            .enumerate()
            .map(|(i, link)| StepState {
                id: link.id,
                status: if i == 0 {
                    StepStatus::Running
                } else {
                    StepStatus::Waiting
                },
                started_at: (i == 0).then_some(now),
                finished_at: None,
                reason: None,
                resume_at: None,
                next_check: None,
                output: None,
                error_code: None,
                within_health_window: window & (1 << i) != 0,
            })
            .collect())
    }
}
