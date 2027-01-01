use crate::{Outcome, Run, Step, Targets, WorkflowError};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(crate) const HEALTH_WINDOW: Duration = Duration::minutes(5);

/// Action indices are stable within the topologically ordered run snapshot.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Node {
    Backup {},
    Deploy {},
    Health {},
    Script {
        script_id: Uuid,
    },
    GitSync {
        git_repository_id: Uuid,
    },
    Build {
        build_project_id: Uuid,
    },
    Deployment {
        deployment_id: Uuid,
    },
    StackAction {
        stack_id: Uuid,
        action: citadel_stacks::StackAction,
    },
    DeploymentAction {
        deployment_id: Uuid,
        action: citadel_stacks::StackAction,
    },
    ContainerAction {
        container_id: Uuid,
        platform_id: Uuid,
        action: citadel_stacks::StackAction,
    },
    Delay {
        seconds: u32,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum NodeTarget {
    Script(Uuid),
    GitSync(Uuid),
    Build(Uuid),
    Deployment(Uuid),
    DeploymentAction(Uuid, citadel_stacks::StackAction),
    ContainerAction(Uuid, Uuid, citadel_stacks::StackAction),
    StackAction(Uuid, citadel_stacks::StackAction),
}

impl Node {
    pub(crate) fn accepts_inputs(self) -> bool {
        matches!(self, Self::Script { .. })
    }

    pub(crate) fn target(self) -> Option<NodeTarget> {
        match self {
            Self::Script { script_id } => Some(NodeTarget::Script(script_id)),
            Self::StackAction { stack_id, action } => {
                Some(NodeTarget::StackAction(stack_id, action))
            }
            Self::GitSync { git_repository_id } => Some(NodeTarget::GitSync(git_repository_id)),
            Self::Build { build_project_id } => Some(NodeTarget::Build(build_project_id)),
            Self::ContainerAction {
                platform_id,
                container_id,
                action,
            } => Some(NodeTarget::ContainerAction(
                platform_id,
                container_id,
                action,
            )),
            Self::DeploymentAction {
                deployment_id,
                action,
            } => Some(NodeTarget::DeploymentAction(deployment_id, action)),
            Self::Deployment { deployment_id } => Some(NodeTarget::Deployment(deployment_id)),
            Self::Backup {} | Self::Deploy {} | Self::Health {} | Self::Delay { .. } => None,
        }
    }

    pub fn same_target(self, other: Self) -> bool {
        match (self, other) {
            (Self::StackAction { stack_id: a, .. }, Self::StackAction { stack_id: b, .. }) => {
                a == b
            }
            (
                Self::Deployment { deployment_id: a }
                | Self::DeploymentAction {
                    deployment_id: a, ..
                },
                Self::Deployment { deployment_id: b }
                | Self::DeploymentAction {
                    deployment_id: b, ..
                },
            ) => a == b,
            (
                Self::ContainerAction {
                    container_id: a, ..
                },
                Self::ContainerAction {
                    container_id: b, ..
                },
            ) => a == b,
            _ => self == other,
        }
    }

    /// Validate local settings and identify actions using the shared Stack target.
    fn validate(&self) -> Result<Option<Step>, WorkflowError> {
        use WorkflowError::Invalid;
        match self {
            Node::Backup {} | Node::Deploy {} | Node::Health {} => return Ok(Some(self.step())),
            Node::Delay { seconds } => {
                if !(1..=86400).contains(seconds) {
                    return Err(Invalid("Delay must be between 1 second and 24 hours."));
                }
            }
            Node::Script { script_id } => {
                if script_id.is_nil() {
                    return Err(Invalid("Select a Script."));
                }
            }
            Node::StackAction { stack_id, .. } => {
                if stack_id.is_nil() {
                    return Err(Invalid("Select a Stack."));
                }
            }
            Node::GitSync { git_repository_id } => {
                if git_repository_id.is_nil() {
                    return Err(Invalid("Select a Git Repository."));
                }
            }
            Node::Build { build_project_id } => {
                if build_project_id.is_nil() {
                    return Err(Invalid("Select a Build Project."));
                }
            }
            Node::ContainerAction {
                platform_id,
                container_id,
                ..
            } => {
                if platform_id.is_nil() || container_id.is_nil() {
                    return Err(Invalid("Select a Platform and a Container."));
                }
            }
            Node::DeploymentAction { deployment_id, .. } | Node::Deployment { deployment_id } => {
                if deployment_id.is_nil() {
                    return Err(Invalid("Select a Deployment."));
                }
            }
        }

        Ok(None)
    }
    pub fn step(self) -> Step {
        match self {
            Self::Backup {} => Step::Backup,
            Self::Deploy {} => Step::Deploy,
            Self::Health {} => Step::Health,
            Self::Script { .. } => Step::Script,
            Self::GitSync { .. } => Step::GitSync,
            Self::Build { .. } => Step::Build,
            Self::Deployment { .. } => Step::Deployment,
            Self::StackAction { .. } => Step::StackAction,
            Self::DeploymentAction { .. } => Step::DeploymentAction,
            Self::ContainerAction { .. } => Step::ContainerAction,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graph: Vec<crate::WorkflowLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallelism: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Catalog metadata comes from resource tags and is never part of a run plan.
    #[serde(default, skip_serializing)]
    pub tag_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<crate::Schedule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<crate::ScriptEvent>,

    /// Canvas coordinates in path order, including Manual start. Never used for dispatch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positions: Vec<[i32; 2]>,
}

pub struct UpdateWorkflowMetadata {
    pub version: i64,
    pub name: Option<String>,
    pub description: citadel_primitives::PatchField<String>,
    pub tag_ids: Option<Vec<Uuid>>,
}

impl UpdateWorkflowMetadata {
    pub(crate) fn apply_to(
        self,
        current: &Definition,
    ) -> Result<Option<Definition>, WorkflowError> {
        let mut next = current.clone();
        if let Some(name) = self.name {
            next.name = name.trim().to_owned();
            if next.name != current.name {
                next.validate_name()?;
            }
        }
        next.description = self
            .description
            .merge_optional(current.description.as_ref());
        if let Some(mut tags) = self.tag_ids {
            tags.sort_unstable();
            tags.dedup();
            next.tag_ids = tags;
        }
        next.validate_metadata()?;
        if self.version <= 0 {
            return Err(WorkflowError::Changed);
        }
        if &next == current
            && (self.version == current.version
                || self.version.checked_add(1) == Some(current.version))
        {
            return Ok(None);
        }
        if self.version != current.version {
            return Err(WorkflowError::Changed);
        }
        Ok(Some(next))
    }
}

impl Definition {
    /// Recheck each action grant once when reading a committed plan. Dispatch
    /// still checks the individual step immediately before a native claim.
    pub(crate) fn action_targets(&self) -> impl Iterator<Item = Node> + '_ {
        self.nodes
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(i, node)| {
                node.target()?;
                (!self.nodes[..i]
                    .iter()
                    .any(|n| n.step() == node.step() && n.same_target(node)))
                .then_some(node)
            })
    }

    // Enforce the resource naming policy on writes. A stored name must
    // never interrupt execution of an already scheduled workflow.
    pub(crate) fn validate_name(&self) -> Result<(), WorkflowError> {
        if self.name.len() > 64
            || !self
                .name
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !self
                .name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        {
            return Err(WorkflowError::Invalid(
                "Start the workflow name with a letter or digit. Use up to 64 letters, digits, dots, hyphens or underscores.",
            ));
        }
        Ok(())
    }

    fn validate_metadata(&self) -> Result<(), WorkflowError> {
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
        if self
            .description
            .as_ref()
            .is_some_and(|s| s.chars().count() > 1024 || s.contains('\0'))
        {
            return Err(Invalid("Use up to 1024 characters for the description."));
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), WorkflowError> {
        use WorkflowError::Invalid;
        self.validate_metadata()?;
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

        let mut inventory = std::collections::BTreeMap::new();
        for node in &self.nodes {
            if let Node::ContainerAction {
                platform_id,
                container_id,
                ..
            } = node
                && inventory
                    .insert(container_id, platform_id)
                    .is_some_and(|previous| previous != platform_id)
            {
                return Err(Invalid(
                    "Select the same Platform for each use of a Container.",
                ));
            }
            if matches!(node, Node::StackAction { stack_id, .. } if Some(*stack_id) == self.targets.stack)
            {
                return Err(Invalid(
                    "Choose a different Stack for state changes and protected deployment.",
                ));
            }
            if let Some(step) = node.validate()? {
                stack_steps.push(step);
            }
        }
        if self.targets.stack_pair()?.is_none() {
            if !stack_steps.is_empty() {
                return Err(Invalid("Back up requires a Stack and a backup policy."));
            }
            if self.nodes.iter().all(|n| matches!(n, Node::Delay { .. })) {
                return Err(Invalid("Add an action to the workflow."));
            }
        } else if !matches!(
            stack_steps.as_slice(),
            [Step::Backup] | [Step::Backup, Step::Deploy, Step::Health]
        ) {
            return Err(Invalid(
                "Include one backup. Stack deployment requires a preceding backup and a subsequent health check.",
            ));
        }
        self.validate_triggers()?;
        self.validate_graph()?;
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<crate::StepState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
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
        self.advance_target_revision(index, version, 1)
    }

    /// Advance only later uses of the same target, and only across writes
    /// accounted for by the exact child operation.
    pub fn advance_target_revision(&mut self, index: i32, version: i64, writes: i64) -> bool {
        let Some(&target) = self.definition.nodes.get(index as usize) else {
            return false;
        };
        let mut changed = false;
        for (&next, pin) in &mut self.revisions {
            if next > index
                && self
                    .definition
                    .nodes
                    .get(next as usize)
                    .is_some_and(|node| node.same_target(target))
                && pin.checked_add(writes) == Some(version)
            {
                *pin = version;
                changed = true;
            }
        }
        changed
    }
}

impl Run {
    pub fn current_state(&self) -> Option<&crate::StepState> {
        self.plan.as_ref()?.steps.get(self.cursor as usize)
    }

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
        if self
            .current_state()
            .is_some_and(|s| !s.within_health_window)
            || self.healthy_at.is_some()
            || self.awaiting_child()
            || self.step == Step::Health
        {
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

pub fn container_command(
    action: citadel_stacks::StackAction,
) -> citadel_platforms::containers::ContainerAction {
    use citadel_platforms::containers::ContainerAction as C;
    use citadel_stacks::StackAction as A;
    match action {
        A::Start => C::Start,
        A::Stop => C::Stop,
        A::Restart => C::Restart,
        A::Pause => C::Pause,
        A::Resume => C::Unpause,
    }
}
