use crate::{Condition, Outcome, Plan, Run, Step, StepState, StepStatus as Status};
use chrono::{DateTime, Duration, Utc};

impl StepState {
    fn finish(&mut self, status: Status, now: DateTime<Utc>, reason: Option<String>) {
        if status == Status::Unconfirmed {
            self.error_code = Some(crate::StepErrorCode::Unconfirmed);
        }
        if status == Status::Failed && self.error_code.is_none() {
            self.error_code = Some(crate::StepErrorCode::PermissionChanged);
        }
        self.status = status;
        self.finished_at = Some(now);
        self.reason = reason;
        self.resume_at = None;
        self.next_check = None;
    }
}

enum HealthJoin {
    Pending,
    Blocked,
    Ready,
}

impl Plan {
    // Finish independent prerequisites of the health join before starting
    // the deployment clock. A node inside the window may itself be a join.
    fn health_join(&self, links: &[crate::WorkflowLink], deploy: usize) -> HealthJoin {
        let Some(health) = self
            .definition
            .nodes
            .iter()
            .position(|node| node.step() == Step::Health)
        else {
            return HealthJoin::Ready;
        };
        let mut visit = 1u32 << health;
        let mut required = visit;
        for i in (0..=health).rev() {
            if visit & (1 << i) == 0 {
                continue;
            }
            // Always and Failure branches can still complete successfully
            // when their own dependencies fail or are skipped.
            let needs_success =
                required & (1 << i) != 0 && links[i].condition == Condition::Success;
            for (j, parent) in self.steps[..i].iter().enumerate() {
                if j == deploy || !links[i].needs.contains(&parent.id) {
                    continue;
                }
                if parent.within_health_window {
                    visit |= 1 << j;
                    if needs_success {
                        required |= 1 << j;
                    }
                } else if matches!(parent.status, Status::Running | Status::Waiting) {
                    return HealthJoin::Pending;
                } else if needs_success && parent.status != Status::Succeeded {
                    return HealthJoin::Blocked;
                }
            }
        }
        HealthJoin::Ready
    }

    /// Resolve skipped branches in topological order, then admit at most one
    /// action. This keeps native admission atomic with the persisted cursor.
    fn ready(&mut self, now: DateTime<Utc>) -> Option<usize> {
        let active = self
            .steps
            .iter()
            .filter(|s| s.status == Status::Running)
            .count();
        let limit = usize::from(self.definition.parallelism.unwrap_or(4));
        let mut ready = 0u32;
        let links = self.definition.links();
        for (i, link) in links.iter().enumerate() {
            if self.steps[i].status != Status::Waiting {
                continue;
            }
            let mut parents = self.steps[..i]
                .iter()
                .filter(|s| link.needs.contains(&s.id));
            if parents
                .clone()
                .any(|s| matches!(s.status, Status::Running | Status::Waiting))
            {
                continue;
            }
            let matches = match link.condition {
                Condition::Success => parents.all(|s| s.status == Status::Succeeded),
                Condition::Failure => parents.any(|s| s.status == Status::Failed),
                Condition::Always => true,
            };
            if !matches {
                self.steps[i].finish(
                    Status::Skipped,
                    now,
                    Some("Dependency condition was not met.".into()),
                );
            } else if active < limit {
                ready |= 1 << i;
            }
        }
        // A later branch may have been skipped during this pass. Decide
        // whether its join still blocks deployment only after resolving skips.
        if let Some(deploy) = (0..links.len())
            .find(|&i| ready & (1 << i) != 0 && self.definition.nodes[i].step() == Step::Deploy)
        {
            match self.health_join(&links, deploy) {
                HealthJoin::Pending => ready &= !(1 << deploy),
                HealthJoin::Blocked => {
                    let reason =
                        "A required health check dependency did not succeed. Deployment skipped.";
                    self.steps[deploy].finish(Status::Skipped, now, Some(reason.into()));
                    // Resolve downstream skips and cleanup once more. A valid
                    // workflow has at most one Deploy, which is now terminal.
                    return self.ready(now);
                }
                HealthJoin::Ready => {}
            }
        }
        let index = (0..links.len())
            .filter(|&i| ready & (1 << i) != 0)
            .min_by_key(|&i| {
                if self.definition.nodes[i].step() == Step::Health {
                    0
                } else if self.steps[i].within_health_window {
                    1
                } else {
                    2
                }
            })?;
        self.steps[index].status = Status::Running;
        self.steps[index].started_at = Some(now);
        Some(index)
    }
}

impl Run {
    // A native step can remain Running without a child while the executor
    // is full. Only the persisted cursor can retry admission. Observing a
    // sibling is insufficient, even when both steps look unchanged.
    pub(crate) fn needs_admission(&self) -> bool {
        self.outcome == Outcome::Running
            && matches!(
                self.step,
                Step::Backup
                    | Step::Deploy
                    | Step::GitSync
                    | Step::Build
                    | Step::Deployment
                    | Step::Script
                    | Step::StackAction
                    | Step::DeploymentAction
                    | Step::ContainerAction
            )
            && !self.awaiting_child()
    }

    pub(crate) fn visible_steps(&self) -> Vec<(Status, Option<DateTime<Utc>>)> {
        self.plan
            .as_ref()
            .expect("graph run")
            .steps
            .iter()
            .map(|s| (s.status, s.resume_at))
            .collect()
    }

    /// Reconcile the persisted cursor first. Siblings may be observed in
    /// the same turn, but only the persisted cursor can claim a new action.
    pub(crate) fn select_observation(&mut self, index: usize) -> bool {
        let Some(plan) = &self.plan else {
            return false;
        };
        let state = &plan.steps[index];
        if state.status != Status::Running {
            return false;
        }
        let step = plan.definition.nodes[index].step();
        let claimed = match step {
            Step::Backup => self.backup.is_some(),
            Step::Deploy => self.operation.is_some(),
            Step::GitSync
            | Step::Build
            | Step::Deployment
            | Step::StackAction
            | Step::DeploymentAction
            | Step::ContainerAction
            | Step::Script => self.children.contains_key(&(index as i32)),
            Step::Delay => state.resume_at.is_some_and(|at| at <= Utc::now()),
            Step::Health => true,
            Step::Notify | Step::Delivering => false,
        };
        if claimed {
            self.cursor = index as i32;
            self.step = step;
            self.resume_at = state.resume_at;
        }
        claimed
    }

    pub(crate) fn record_graph(&mut self, previous: Step, revoked: bool, now: DateTime<Utc>) {
        let index = self.cursor as usize;
        let claimed = self.awaiting_child();
        let local = self.local_output(previous);
        let admitted = self.children.contains_key(&self.cursor);
        let plan = self.plan.as_mut().expect("graph run");
        let state = &mut plan.steps[index];
        let status = match self.outcome {
            Outcome::Running if self.step != previous => Status::Succeeded,
            Outcome::Running if revoked && !claimed => Status::Failed,
            Outcome::Running => Status::Running,
            Outcome::Failed => Status::Failed,
            Outcome::Succeeded => Status::Succeeded,
            Outcome::Unconfirmed => Status::Unconfirmed,
            Outcome::Cancelled => Status::Cancelled,
        };
        let denied = "Execution permissions changed. Remaining steps were blocked.";
        if status == Status::Running {
            state.resume_at = self.resume_at;
            state.next_check = Some(self.resume_at.unwrap_or(now + Duration::seconds(2)));
        } else {
            if status == Status::Succeeded && state.output.is_none() {
                state.output = local;
            }
            if status == Status::Failed {
                use crate::StepErrorCode as Code;
                state.error_code = Some(if revoked {
                    Code::PermissionChanged
                } else if let Some(code) = state.error_code {
                    code
                } else if admitted
                    || previous == Step::Backup && self.backup.is_some()
                    || previous == Step::Deploy && self.operation.is_some()
                {
                    Code::NativeFailed
                } else if previous == Step::Health {
                    Code::HealthCheckFailed
                } else {
                    Code::AdmissionRejected
                });
            }
            let reason = self
                .reason
                .take()
                .or_else(|| (revoked && status == Status::Failed).then(|| denied.into()));
            state.finish(status, now, reason);
        }
        self.resume_at = None;
        self.failed_step = None;
        self.step = previous;
        self.outcome = Outcome::Running;
        if revoked || self.cancel_requested || status == Status::Unconfirmed {
            // Never abandon a committed mutation. The parent stays active until
            // all accepted children have been reconciled, even after revocation.
            let mut failed = plan.steps.iter().any(|s| s.status == Status::Failed);
            for (i, state) in plan.steps.iter_mut().enumerate() {
                if state.status == Status::Waiting
                    || (state.status == Status::Running
                        && !self.children.contains_key(&(i as i32))
                        && !(plan.definition.nodes[i].step() == Step::Backup
                            && self.backup.is_some())
                        && !(plan.definition.nodes[i].step() == Step::Deploy
                            && self.operation.is_some()))
                {
                    if self.cancel_requested {
                        state.finish(Status::Cancelled, now, None);
                    } else if revoked {
                        // Attribute the denial once. Later blocked nodes never ran.
                        state.finish(
                            if failed {
                                Status::Skipped
                            } else {
                                Status::Failed
                            },
                            now,
                            Some(denied.into()),
                        );
                        failed = true;
                    } else {
                        state.finish(
                            Status::Skipped,
                            now,
                            Some("An operation outcome is unknown.".into()),
                        );
                    }
                }
            }
        }
    }

    /// Decide once after all observations so a terminal sibling, lost
    /// grant or unknown outcome takes effect before another admission.
    pub(crate) fn schedule_graph(&mut self, now: DateTime<Utc>) {
        let plan = self.plan.as_mut().expect("graph run");
        let next = plan.ready(now).or_else(|| {
            plan.steps
                .iter()
                .enumerate()
                .filter(|(_, s)| s.status == Status::Running)
                .min_by_key(|(_, s)| s.next_check)
                .map(|(i, _)| i)
        });
        if let Some(i) = next {
            self.cursor = i as i32;
            self.step = plan.definition.nodes[i].step();
            self.resume_at = plan.steps[i].resume_at;
            return;
        }
        // A handler can perform cleanup but never erase a failure. Ambiguous
        // mutations take priority over other results in the single final alert.
        for (status, outcome) in [
            (Status::Unconfirmed, Outcome::Unconfirmed),
            (Status::Failed, Outcome::Failed),
            (Status::Cancelled, Outcome::Cancelled),
        ] {
            if let Some(i) = plan.steps.iter().position(|s| s.status == status) {
                self.outcome = outcome;
                self.cursor = i as i32;
                self.step = plan.definition.nodes[i].step();
                self.reason = plan.steps[i].reason.clone();
                if outcome != Outcome::Cancelled {
                    self.failed_step = Some(self.step);
                }
                return;
            }
        }
        self.outcome = Outcome::Succeeded;
    }
}
