//! Only bounded, explicitly typed fields can cross a step boundary.
//! Raw logs, commands, arguments and provider errors stay with the native run.
use crate::{Outcome, Step, StepStatus};
use chrono::{DateTime, Utc};
use citadel_primitives::parameters::{ParameterType as Type, ParameterValues};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Shared allowlist for binding validation and generated editor suggestions.
/// Script-defined outputs are added per authorized target, never globally.
impl Step {
    pub(crate) fn output_type(self, field: &str) -> Option<Type> {
        self.output_fields()
            .iter()
            .find_map(|(name, ty)| (*name == field).then_some(*ty))
    }

    pub fn output_fields(self) -> &'static [(&'static str, Type)] {
        match self {
            Self::Script => &[("scriptRunId", Type::String), ("exitCode", Type::Number)],
            Self::GitSync => &[
                ("branch", Type::String),
                ("commitSha", Type::String),
                ("changed", Type::Boolean),
            ],
            Self::Build => &[
                ("buildRunId", Type::String),
                ("image", Type::String),
                ("imageReferences", Type::Strings),
                ("imageDigest", Type::String),
                ("commitSha", Type::String),
            ],
            Self::Deployment => &[("deploymentId", Type::String), ("activityId", Type::String)],
            Self::DeploymentAction => &[("deploymentId", Type::String), ("action", Type::String)],
            Self::ContainerAction => &[
                ("platformId", Type::String),
                ("containerId", Type::String),
                ("action", Type::String),
            ],
            Self::StackAction => &[("stackId", Type::String), ("action", Type::String)],
            Self::Backup => &[
                ("backupRunId", Type::String),
                ("snapshotCount", Type::Number),
                ("snapshotIds", Type::Strings),
            ],
            Self::Deploy => &[("releaseId", Type::String)],
            Self::Health => &[("releaseId", Type::String), ("verifiedAt", Type::String)],
            Self::Delay => &[("seconds", Type::Number)],
            Self::Notify | Self::Delivering => &[],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum StepOutput {
    Script {
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        outputs: ParameterValues,
        script_run_id: Uuid,
        exit_code: Option<i32>,
    },
    GitSync {
        branch: String,
        commit_sha: String,
        changed: bool,
    },
    Build {
        build_run_id: Uuid,
        image: Option<String>,
        image_references: Option<Vec<String>>,
        image_digest: Option<String>,
        commit_sha: Option<String>,
    },
    Deployment {
        deployment_id: Uuid,
        activity_id: Option<Uuid>,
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
    Backup {
        backup_run_id: Uuid,
        snapshot_ids: Vec<String>,
        snapshot_count: usize,
    },
    Deploy {
        release_id: Uuid,
    },
    Health {
        release_id: Uuid,
        verified_at: DateTime<Utc>,
    },
    Delay {
        seconds: u32,
    },
}

impl StepOutput {
    /// Omit oversized or private metadata without changing a confirmed build
    /// outcome. A consumer requiring the missing output will stop at admission.
    pub fn build(
        build_run_id: Uuid,
        references: Vec<String>,
        digest: Option<String>,
        commit: Option<String>,
    ) -> Self {
        let public = |value: &String| Type::String.accepts(&Value::String(value.clone()));
        let image = references.first().filter(|s| public(s)).cloned();
        let image_references =
            (references.len() <= 64 && references.iter().all(public)).then_some(references);
        Self::Build {
            build_run_id,
            image,
            image_references,
            image_digest: digest.filter(public),
            commit_sha: commit.filter(public),
        }
    }

    pub(crate) fn field(&self, step: Step, status: StepStatus, field: &str) -> Option<Value> {
        // A failed Script can expose diagnostic metadata, never user output.
        if status != StepStatus::Succeeded
            && !(status == StepStatus::Failed
                && matches!(self, Self::Script { .. })
                && matches!(field, "exitCode" | "scriptRunId"))
        {
            return None;
        }
        // Never substitute a public preview for the complete set of snapshots.
        if let Self::Backup {
            snapshot_ids,
            snapshot_count,
            ..
        } = self
            && field == "snapshotIds"
            && snapshot_ids.len() != *snapshot_count
        {
            return None;
        }
        let Some(ty) = step.output_type(field) else {
            return match (step, self) {
                (Step::Script, Self::Script { outputs, .. }) => outputs.get(field).cloned(),
                _ => None,
            };
        };
        // Scalar metadata uses the same spelling and JSON type on the wire.
        let mut output = serde_json::to_value(self).ok()?;
        // Deploy and Health both publish releaseId. The name and type
        // alone cannot establish that the expected step produced it.
        if output.get("kind")?.as_str()? != step.as_str() {
            return None;
        }
        output
            .as_object_mut()?
            .remove(field)
            .filter(|v| ty.accepts(v))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub outcome: Outcome,
    pub output: Option<StepOutput>,
}

impl Completion {
    pub fn without_output(outcome: Outcome) -> Self {
        Self {
            outcome,
            output: None,
        }
    }
}

citadel_primitives::status_enum! {
    pub enum StepErrorCode { AdmissionRejected, PermissionChanged, NativeFailed, Unconfirmed, HealthCheckFailed, EvidenceMissing }
}

impl crate::Run {
    pub(crate) fn block_evidence(&mut self, reason: &'static str) {
        self.block(reason);
        if let Some(state) = self
            .plan
            .as_mut()
            .and_then(|p| p.steps.get_mut(self.cursor as usize))
        {
            state.error_code = Some(StepErrorCode::EvidenceMissing);
        }
    }

    pub(crate) fn set_output(&mut self, output: StepOutput) {
        if let Some(state) = self
            .plan
            .as_mut()
            .and_then(|p| p.steps.get_mut(self.cursor as usize))
        {
            state.output = Some(output);
        }
    }

    /// Keep a bounded public summary separate from the complete internal
    /// evidence required by the protected Stack admission transaction.
    pub fn public_snapshot_ids(&self) -> Vec<String> {
        self.snapshots
            .iter()
            .take(64)
            .filter(|s| s.len() <= 128)
            .cloned()
            .collect()
    }

    pub(crate) fn local_output(&self, step: crate::Step) -> Option<StepOutput> {
        use crate::Step;
        match step {
            Step::Backup => Some(StepOutput::Backup {
                backup_run_id: self.backup?,
                snapshot_count: self.snapshots.len(),
                snapshot_ids: self.public_snapshot_ids(),
            }),
            Step::Deploy => Some(StepOutput::Deploy {
                release_id: self.release?,
            }),
            Step::Health => Some(StepOutput::Health {
                release_id: self.release?,
                verified_at: self.healthy_at?,
            }),
            Step::Delay => match self.current_node()? {
                crate::Node::Delay { seconds } => Some(StepOutput::Delay { seconds }),
                _ => None,
            },
            _ => None,
        }
    }
}
