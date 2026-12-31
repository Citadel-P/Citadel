use crate::{Outcome, Run, Step, Targets, WorkflowError};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(crate) const HEALTH_WINDOW: Duration = Duration::minutes(5);

/// Ordered nodes have exactly one successor. Manual start is implicit and
/// cannot be moved or repeated. The index is stable within a run snapshot.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Node {
    Backup {},
    Deploy {},
    Health {},
    Script { script_id: Uuid },
    Deployment { deployment_id: Uuid },
    Delay { seconds: u32 },
}

impl Node {
    pub fn step(self) -> Step {
        match self {
            Self::Backup {} => Step::Backup,
            Self::Deploy {} => Step::Deploy,
            Self::Health {} => Step::Health,
            Self::Script { .. } => Step::Script,
            Self::Deployment { .. } => Step::Deployment,
            Self::Delay { .. } => Step::Delay,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Definition {
    pub id: Uuid,
    pub version: i64,
    pub name: String,
    pub targets: Targets,
    pub nodes: Vec<Node>,
    /// Canvas coordinates in path order, including Manual start. Never used for dispatch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positions: Vec<[i32; 2]>,
}

impl Definition {
    pub fn validate(&self) -> Result<(), WorkflowError> {
        use WorkflowError::Invalid;
        if self.id.is_nil()
            || self.version < 0
            || self.name.trim().is_empty()
            || self.name.chars().count() > 80
            || self.name.chars().any(char::is_control)
        {
            return Err(Invalid(
                "Provide a workflow name of 1–80 characters and a valid ID.",
            ));
        }
        if !(1..=32).contains(&self.nodes.len()) {
            return Err(Invalid("A workflow needs 1–32 actions."));
        }
        if !self.positions.is_empty()
            && (self.positions.len() != self.nodes.len() + 1
                || self
                    .positions
                    .iter()
                    .flatten()
                    .any(|v| v.unsigned_abs() > 100_000))
        {
            return Err(Invalid(
                "Provide one valid canvas position per step including Start.",
            ));
        }
        let mut stack_steps = vec![];
        let mut health_wait = 0;
        for (index, node) in self.nodes.iter().enumerate() {
            match node {
                Node::Backup {} | Node::Deploy {} | Node::Health {} => {
                    stack_steps.push(node.step())
                }
                Node::Delay { seconds } => {
                    if !(1..=86400).contains(seconds) {
                        return Err(Invalid("Delay must be between 1 second and 24 hours."));
                    }
                    if stack_steps.last() == Some(&Step::Deploy) {
                        health_wait += i64::from(*seconds);
                        if health_wait >= HEALTH_WINDOW.num_seconds() {
                            return Err(Invalid(
                                "Delays between Deploy Stack and Check health must total less than five minutes.",
                            ));
                        }
                    }
                }
                Node::Script { script_id } => {
                    if script_id.is_nil() {
                        return Err(Invalid("Select a Script."));
                    }
                }
                Node::Deployment { deployment_id } => {
                    if deployment_id.is_nil() || self.nodes[..index].contains(node) {
                        return Err(Invalid(
                            "Select a different Deployment for each Apply step.",
                        ));
                    }
                }
            }
        }
        if self.targets.stack_pair()?.is_none() {
            if !stack_steps.is_empty() {
                return Err(Invalid("Stack actions require a Stack and backup policy."));
            }
            if self.nodes.iter().all(|n| matches!(n, Node::Delay { .. })) {
                return Err(Invalid("Add a backup, Script or Deployment."));
            }
        } else if !matches!(
            stack_steps.as_slice(),
            [Step::Backup] | [Step::Backup, Step::Deploy, Step::Health]
        ) {
            return Err(Invalid(
                "Include one backup. Stack deployment requires a preceding backup and a subsequent health check.",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub definition: Definition,
    /// Expected resource revisions for additional native claims, by node.
    pub revisions: std::collections::BTreeMap<i32, i64>,
}

impl Plan {
    /// Called within a linked child transaction. An unexpected revision gap
    /// leaves the original pin in place to reject any later execution.
    pub fn advance_script_revision(&mut self, index: i32, script: Uuid, version: i64) -> bool {
        let target = Node::Script { script_id: script };
        if self.definition.nodes.get(index as usize) != Some(&target) {
            return false;
        }
        let mut changed = false;
        for (&next, pin) in &mut self.revisions {
            if next > index
                && self.definition.nodes.get(next as usize) == Some(&target)
                && pin.checked_add(1) == Some(version)
            {
                *pin = version;
                changed = true;
            }
        }
        changed
    }
}

impl Run {
    pub fn current_node(&self) -> Option<Node> {
        self.plan
            .as_ref()?
            .definition
            .nodes
            .get(self.cursor as usize)
            .copied()
    }

    /// Even a valid graph can run out of time after waiting on another child
    /// or recovering from downtime. Do not start another action in that case.
    pub(crate) fn check_health_window(&mut self, now: DateTime<Utc>) -> bool {
        if self.healthy_at.is_some() || self.awaiting_child() || self.step == Step::Health {
            return true;
        }
        let Some(after) = self.health_after else {
            return true;
        };
        let earliest = match self.current_node() {
            Some(Node::Delay { seconds }) => self
                .resume_at
                .unwrap_or(now + Duration::seconds(i64::from(seconds)))
                .max(now),
            _ => now,
        };
        if earliest >= after + HEALTH_WINDOW {
            self.block(
                "The current step cannot finish within the five-minute Stack health window.",
            );
            return false;
        }
        true
    }

    pub fn advance_node(&mut self, previous: Step) {
        if self.outcome != Outcome::Running {
            self.resume_at = None;
        }
        let Some(plan) = &self.plan else { return };
        if !(self.outcome == Outcome::Succeeded
            || (self.outcome == Outcome::Running && self.step != previous))
        {
            return;
        }
        self.resume_at = None;
        if let Some(next) = plan.definition.nodes.get(self.cursor as usize + 1) {
            self.cursor += 1;
            self.step = next.step();
            self.outcome = Outcome::Running;
        } else {
            self.step = previous;
            self.outcome = Outcome::Succeeded;
        }
    }
}
