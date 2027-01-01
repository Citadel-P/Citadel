use crate::{NodeTarget, Outcome, Run, Step};
use chrono::{DateTime, Utc};
use citadel_alerts::{AlertObservation, AlertType};
use uuid::Uuid;

impl Run {
    /// Keep Stack-scoped rules and single-resource alert history. A run with
    /// multiple independent targets must not inherit the first step's scope.
    pub fn alert_target(&self) -> Option<(&'static str, Uuid)> {
        if let Some(id) = self.targets.stack {
            return Some(("Stack", id));
        }
        let definition = &self.plan.as_ref()?.definition;
        let mut targets = definition
            .nodes
            .iter()
            .filter_map(|node| node.target())
            .map(|target| match target {
                NodeTarget::StackAction(id, _) => ("Stack", id),
                NodeTarget::Script(id) => ("Script", id),
                NodeTarget::GitSync(id) => ("GitRepository", id),
                NodeTarget::Build(id) => ("Build", id),
                NodeTarget::ContainerAction(..) => ("Workflow", definition.id),
                NodeTarget::DeploymentAction(id, _) | NodeTarget::Deployment(id) => {
                    ("Deployment", id)
                }
            });
        let first = targets.next()?;
        Some(if targets.any(|target| target != first) {
            ("Workflow", definition.id)
        } else {
            first
        })
    }

    pub fn observation(
        &self,
        name: String,
        kind: AlertType,
        observed_at: DateTime<Utc>,
    ) -> Option<AlertObservation> {
        let (resource_type, resource_id) = self.alert_target()?;
        // The worker passes the committed finish time, even on a delayed retry.
        let elapsed = (observed_at - self.started_at).num_milliseconds().max(0);
        let detail = self.outcome_detail();
        let workflow = self
            .plan
            .as_ref()
            .map_or("Back up and deploy", |p| p.definition.name.as_str());
        let message = if resource_type == "Workflow" {
            format!("{workflow} · {}\n{detail}", self.outcome)
        } else {
            format!("{workflow} · {name} · {}\n{detail}", self.outcome)
        };
        Some(AlertObservation {
            alert_type: kind.to_string(),
            info: serde_json::json!({
                "HumanMessage": message,
                "WorkflowRunId": self.id,
                "WorkflowName": workflow,
                "DurationMs": elapsed,
                "Outcome": self.outcome.as_str(),
                "FailedStep": self.failed_step.map(|s|s.as_str()),
                "Summary": detail,
            }),
            resource_id,
            resource_name: name,
            resource_type: resource_type.into(),
            deduplication_component: self.id.to_string(),
            observed_at,
            value: None,
            matched: true,
        })
    }

    fn outcome_detail(&self) -> String {
        match self.outcome {
            Outcome::Succeeded if self.plan.is_some() => {
                let steps = &self.plan.as_ref().unwrap().steps;
                let skipped = steps
                    .iter()
                    .filter(|s| s.status == crate::StepStatus::Skipped)
                    .count();
                if skipped == 0 {
                    "All workflow steps completed.".into()
                } else {
                    format!(
                        "Workflow completed. {} succeeded, {skipped} skipped.",
                        steps.len() - skipped
                    )
                }
            }
            Outcome::Cancelled if self.plan.is_some() => "Remaining steps were cancelled.".into(),
            Outcome::Succeeded => "Backup completed and Stack health verified.".into(),
            Outcome::Cancelled => match self.step {
                Step::Backup if self.backup.is_none() => {
                    "Cancelled before backup. Deployment skipped."
                }
                Step::Backup => "Backup cancelled. Deployment skipped.",
                Step::Deploy => "Backup completed. Deployment cancelled before it started.",
                Step::Health => "Backup and deployment completed. Health verification cancelled.",
                _ => "Remaining steps were cancelled.",
            }
            .into(),
            _ => {
                let reason = self
                    .reason
                    .as_deref()
                    .unwrap_or("Review the workflow run for details.");
                match self.failed_step {
                    Some(Step::Health) if self.health_after.is_some() => {
                        format!("Backup and deployment completed. {reason}")
                    }
                    Some(Step::Deploy) if !self.snapshots.is_empty() => {
                        format!("Backup completed. {reason}")
                    }
                    _ => reason.to_owned(),
                }
            }
        }
    }
}
