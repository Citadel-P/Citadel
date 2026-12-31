use crate::{
    Outcome, Run, Step, Targets, WorkflowAlerts, WorkflowError as Error, WorkflowRepository,
};
use chrono::Utc;
use citadel_backups::{
    BackupService, policies::read_models::BackupPreviewKind, spec::BackupSourceSpec,
};
use citadel_identity::{ActorPrincipal, IdentityService};
use citadel_primitives::ActorId;
use citadel_stacks::{
    StackApplyOptions, StackCaller, StackReleaseStatus, StackService, StackSource,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::evidence;
use evidence::{healthy, snapshots};

#[derive(PartialEq, Eq)]
pub(super) enum Transition {
    // The feature owns this step. Save only if state changed.
    Local,
    // A native claim already persisted this step.
    Committed,
}

pub struct WorkflowService {
    pub scripts: Arc<citadel_scripts::ScriptService>,
    pub deployments: Arc<citadel_deployments::DeploymentService>,
    pub store: Arc<dyn WorkflowRepository>,
    pub identity: Arc<IdentityService>,
    pub backups: Arc<BackupService>,
    pub stacks: Arc<StackService>,
    pub alerts: Arc<dyn WorkflowAlerts>,
    pub definitions_changed: Arc<dyn Fn(ActorId) + Send + Sync>,
    pub changed: Arc<dyn Fn(ActorId) + Send + Sync>,
}

pub(super) fn access(err: citadel_identity::IdentityError) -> Error {
    match err {
        citadel_identity::IdentityError::Storage(e) => Error::Storage(e),
        _ => Error::Forbidden,
    }
}

impl WorkflowService {
    pub(super) async fn authorize(
        &self,
        actor: ActorId,
        t: Targets,
    ) -> Result<ActorPrincipal, Error> {
        let p = self
            .identity
            .execution_principal(actor)
            .await
            .map_err(access)?;
        if let Some((stack, policy)) = t.stack_pair()? {
            self.identity
                .require_resource::<citadel_backups::permissions::ExecuteBackupPolicy>(&p, policy)
                .await
                .map_err(access)?;
            self.identity
                .require_resource::<citadel_stacks::permissions::ApplyStack>(&p, stack)
                .await
                .map_err(access)?;
        }
        Ok(p)
    }

    pub async fn list(
        &self,
        actor: ActorId,
        run_id: Option<Uuid>,
        active_stack_id: Option<Uuid>,
    ) -> Result<Vec<Run>, Error> {
        let p = self
            .identity
            .execution_principal(actor)
            .await
            .map_err(access)?;
        self.store
            .list(actor, p.is_administrator(), run_id, active_stack_id)
            .await
    }

    pub(super) async fn validate_rules(&self, p: &ActorPrincipal, t: Targets) -> Result<(), Error> {
        for (outcome, rule) in t.rules.selected() {
            self.identity
                .require_resource::<citadel_alerts::permissions::ExecuteAlertRule>(p, rule)
                .await
                .map_err(access)?;
            self.alerts
                .validate(
                    rule,
                    outcome
                        .alert_type()
                        .expect("only terminal outcomes have rules"),
                    t.stack,
                )
                .await?;
        }
        Ok(())
    }
    pub async fn start(
        &self,
        actor: ActorId,
        id: Uuid,
        t: Targets,
        stack_version: i64,
        policy_version: i64,
        saved: Option<(Uuid, i64)>,
    ) -> Result<Run, Error> {
        let p = self.authorize(actor, t).await?;
        if id.is_nil() {
            return Err(Error::Invalid("Supply a unique request ID."));
        }
        if let Some(run) = self.store.find(actor, id).await? {
            return if run.matches_request(t, stack_version, policy_version)
                && run
                    .plan
                    .as_ref()
                    .map(|plan| (plan.definition.id, plan.definition.version))
                    == saved
            {
                if let Some(plan) = &run.plan {
                    for &node in &plan.definition.nodes {
                        self.authorize_node(&p, node).await?;
                    }
                }
                Ok(run)
            } else {
                Err(Error::Conflict)
            };
        }
        self.validate_rules(&p, t).await?;
        let plan = if let Some((key, version)) = saved {
            let d = self
                .store
                .definitions(actor, p.is_administrator(), Some(key))
                .await?
                .pop()
                .ok_or(Error::NotFound)?;
            if d.version != version || t != d.targets {
                return Err(Error::Changed);
            }
            Some(self.prepare_plan(&p, d).await?)
        } else {
            None
        };
        if let Some((stack_id, policy_id)) = t.stack_pair()? {
            let policy = self
                .backups
                .store()
                .get_policy(policy_id)
                .await
                .map_err(|_| Error::NotFound)?;
            if policy.row_version != policy_version {
                return Err(Error::Changed);
            }
            if policy.archived_at.is_some()
                || !policy.enabled
                || !policy.control_state.is_idle()
                || !matches!(policy.source,BackupSourceSpec::Stack{stack_id:id} if id==stack_id)
            {
                return Err(Error::Invalid(
                    "Choose an idle, enabled backup policy for this Stack.",
                ));
            }
            let stack = self
                .stacks
                .get(actor, p.is_administrator(), stack_id)
                .await
                .map_err(|_| Error::NotFound)?
                .resource;
            if stack.row_version != stack_version {
                return Err(Error::Changed);
            }
            if stack.stack_source != StackSource::WebEditor
                || stack.platform_type != citadel_platforms::PlatformKind::Docker
                || !stack.has_applied
                || stack.import_reference.is_some()
                || !stack.control_state.is_idle()
                || stack.status != StackReleaseStatus::Healthy
                || stack.spec.as_ref().is_none_or(|s| s.has_host_commands())
            {
                return Err(Error::Invalid(
                    "Choose an idle, deployed Standalone Web Editor Stack without host commands.",
                ));
            }
            if !evidence::ready(&stack.probe_health, Utc::now().timestamp_millis()) {
                return Err(Error::Invalid(
                    "The Stack needs complete, healthy container checks before backup.",
                ));
            }
        } else if plan.is_none() || stack_version != 0 || policy_version != 0 {
            return Err(Error::Invalid(
                "Only saved workflows can run without a Stack.",
            ));
        }
        let run = self
            .store
            .insert_plan(id, actor, t, stack_version, policy_version, plan)
            .await?;
        (self.changed)(actor);
        Ok(run)
    }

    pub async fn cancel(&self, actor: ActorId, id: Uuid) -> Result<Run, Error> {
        let run = self
            .list(actor, Some(id), None)
            .await?
            .pop()
            .ok_or(Error::NotFound)?;
        self.authorize(actor, run.targets).await?;
        let run = self.store.cancel(actor, id).await?;
        (self.changed)(actor);
        Ok(run)
    }

    // One bounded transition per turn. Native admission writes the child ID
    // and advances the same version as save(), even if the response is lost.
    pub async fn advance(&self, stop: &CancellationToken) -> Result<bool, Error> {
        let Some(mut run) = self.store.due().await? else {
            return Ok(false);
        };
        let actor = run.actor;
        let before = (run.step, run.outcome, run.cursor, run.resume_at);
        if run.outcome != Outcome::Running {
            if let Some(rule) = run.selected_rule() {
                let allowed = async {
                    let p = self.authorize(actor, run.targets).await?;
                    if run.targets.stack.is_none()
                        && let Some(plan) = &run.plan
                    {
                        for &node in &plan.definition.nodes {
                            self.authorize_node(&p, node).await?;
                        }
                    }
                    self.identity
                        .require_resource::<citadel_alerts::permissions::ExecuteAlertRule>(&p, rule)
                        .await
                        .map_err(access)
                }
                .await;
                let authorized = match allowed {
                    Ok(_) => true,
                    Err(Error::Forbidden) => false,
                    Err(e) => return Err(e),
                };
                self.alerts.evaluate(&run, authorized).await?;
                (self.changed)(actor);
            }
            return Ok(true);
        }
        let mut revoked = false;
        if run.cancel_requested && !run.awaiting_child() {
            run.stop_remaining();
        } else {
            let authorized = async {
                let p = self.authorize(actor, run.targets).await?;
                if let Some(node) = run.current_node() {
                    self.authorize_node(&p, node).await?;
                }
                Ok(p)
            }
            .await;
            match authorized {
                Ok(p) => {
                    if run.check_health_window(Utc::now())
                        && self.execute(&mut run, p.is_administrator(), stop).await?
                            == Transition::Committed
                    {
                        (self.changed)(actor);
                        return Ok(true);
                    }
                }
                Err(Error::Forbidden) => {
                    // A permission change stops new actions. Reconcile only an
                    // already committed native claim, keeping the Stack reserved.
                    if run.awaiting_child() {
                        match run.step {
                            Step::Backup => self.observe_backup(&mut run, false).await?,
                            Step::Deploy => self.observe_release(&mut run, false).await?,
                            Step::Script | Step::Deployment => {
                                self.observe_node(&mut run).await?;
                                Transition::Local
                            }
                            _ => unreachable!(),
                        };
                        if run.awaiting_child() {
                            return Ok(true);
                        }
                    }
                    revoked = true;
                }
                Err(e) => return Err(e),
            }
        }
        // Preserve the actual outcome of the accepted child. A revoked
        // grant blocks the next configured node, not a hardcoded successor.
        run.advance_node(before.0);
        if revoked && run.outcome == Outcome::Running {
            run.deny_execution();
        }
        if before != (run.step, run.outcome, run.cursor, run.resume_at)
            && self.store.save(&run).await?
        {
            (self.changed)(actor);
        }
        Ok(true)
    }

    async fn execute(
        &self,
        run: &mut Run,
        admin: bool,
        stop: &CancellationToken,
    ) -> Result<Transition, Error> {
        match run.step {
            Step::Backup if run.backup.is_some() => self.observe_backup(run, true).await,
            Step::Backup => self.backup(run, admin).await,
            Step::Deploy if run.operation.is_none() => self.deploy(run, admin, stop).await,
            Step::Deploy | Step::Health => self.observe_release(run, admin).await,
            Step::Script | Step::Deployment | Step::Delay => self.execute_node(run, admin).await,
            Step::Notify | Step::Delivering => {
                unreachable!("migration settles direct notifications")
            }
        }
    }

    async fn stack_ready(&self, run: &Run, admin: bool) -> bool {
        let Some(stack) = run.targets.stack else {
            return false;
        };
        self.stacks
            .get(run.actor, admin, stack)
            .await
            .is_ok_and(|s| {
                s.row_version == run.stack_version
                    && s.control_state.is_idle()
                    && s.status == StackReleaseStatus::Healthy
                    && evidence::ready(&s.probe_health, Utc::now().timestamp_millis())
            })
    }

    async fn backup(&self, run: &mut Run, admin: bool) -> Result<Transition, Error> {
        let t = run.targets;
        if !self.stack_ready(run, admin).await {
            run.block("The Stack changed or is no longer healthy. Backup blocked.");
            return Ok(Transition::Local);
        }
        match self
            .backups
            .queue_workflow_backup(
                run.actor,
                t.policy.ok_or(Error::NotFound)?,
                run.policy_version,
                run.id,
            )
            .await
        {
            Ok(()) => Ok(Transition::Committed),
            Err(_) => {
                run.block("Backup could not start. Check the policy, repository and Stack.");
                Ok(Transition::Local)
            }
        }
    }

    async fn observe_backup(&self, run: &mut Run, may_cancel: bool) -> Result<Transition, Error> {
        let id = run.backup.ok_or(Error::NotFound)?;
        let backup = match self.backups.store().get_run(id).await {
            Ok(b) => b,
            Err(citadel_backups::BackupError::NotFound) => {
                run.failed_step = Some(Step::Backup);
                run.reason = Some(
                    "Backup outcome unknown. Check the original backup before running again."
                        .into(),
                );
                run.outcome = Outcome::Unconfirmed;
                return Ok(Transition::Local);
            }
            Err(e) => return Err(Error::Storage(e.to_string())),
        };
        if backup.completed_at.is_none() {
            if may_cancel && run.cancel_requested {
                let _ = self.backups.cancel_backup(id).await;
            }
            return Ok(Transition::Local);
        }
        if run.cancel_requested && backup.status == citadel_backups::BackupRunStatus::Cancelled {
            run.stop_remaining();
            return Ok(Transition::Local);
        }
        if let Some(ids) = snapshots(&backup, run) {
            run.snapshots = ids;
            run.step = Step::Deploy;
        } else {
            run.block("Backup did not produce a verified available snapshot for every item. Deployment blocked.");
        }
        Ok(Transition::Local)
    }

    async fn deploy(
        &self,
        run: &mut Run,
        admin: bool,
        stop: &CancellationToken,
    ) -> Result<Transition, Error> {
        let t = run.targets;
        let backup = self
            .backups
            .store()
            .get_run(run.backup.ok_or(Error::NotFound)?)
            .await;
        let check = stop.child_token();
        let _guard = check.clone().drop_guard();
        let preview = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            self.backups.planner().preview(
                BackupPreviewKind::Stack,
                t.stack.ok_or(Error::NotFound)?,
                run.actor,
                admin,
                &check,
            ),
        )
        .await;
        if stop.is_cancelled() {
            return Ok(Transition::Local);
        }
        let covered = match (backup, preview) {
            (Ok(b), Ok(Ok(p))) => {
                snapshots(&b, run).as_ref() == Some(&run.snapshots) && evidence::covers(&b, &p)
            }
            _ => false,
        };
        if !covered {
            run.block("Backup coverage changed or could not be verified. Deployment blocked.");
            return Ok(Transition::Local);
        }
        if !self.stack_ready(run, admin).await {
            run.block("The Stack changed or is no longer healthy. Deployment blocked.");
            return Ok(Transition::Local);
        }
        // Preview can perform remote I/O. Recheck grants after it and use
        // the current principal when entering the native claim.
        if stop.is_cancelled() {
            return Ok(Transition::Local);
        }
        let principal = match self.authorize(run.actor, t).await {
            Ok(p) => p,
            Err(Error::Forbidden) => {
                run.deny_execution();
                return Ok(Transition::Local);
            }
            Err(e) => return Err(e),
        };
        let options = StackApplyOptions {
            caller: Some(StackCaller::Workflow {
                actor: run.actor,
                run: run.id,
            }),
            expected_version: Some(run.stack_version),
            ..Default::default()
        };
        if self
            .stacks
            .apply_selected_tracked(
                run.actor,
                principal.is_administrator(),
                t.stack.ok_or(Error::NotFound)?,
                options,
            )
            .await
            .is_ok()
        {
            return Ok(Transition::Committed);
        }
        run.block("Stack Apply was not admitted. Check for configuration, snapshot or permission changes.");
        Ok(Transition::Local)
    }

    async fn observe_release(&self, run: &mut Run, admin: bool) -> Result<Transition, Error> {
        let t = run.targets;
        let receipt = match self.store.settlement(run).await {
            Ok(Some(receipt)) => receipt,
            Ok(None) => return Ok(Transition::Local),
            Err(Error::NotFound) => {
                run.failed_step = Some(run.step);
                run.reason=Some("Deployment outcome unknown. Check the original operation before running again.".into());
                run.outcome = Outcome::Unconfirmed;
                return Ok(Transition::Local);
            }
            Err(e) => return Err(e),
        };
        run.release = receipt.release;
        if !receipt.success || receipt.release.is_none() {
            run.block("Stack Apply did not confirm a successful release.");
        } else if run.step == Step::Deploy {
            // Persist the successful release before honouring a cancellation
            // at the next boundary. Apply itself cannot be rolled back.
            run.health_after = Some(receipt.finished_at);
            run.step = Step::Health;
        } else if receipt.containers.is_empty() {
            run.step = Step::Health;
            run.block("The deployment did not capture container IDs. Health cannot be verified.");
        } else {
            let stack = self
                .stacks
                .get(run.actor, admin, t.stack.ok_or(Error::NotFound)?)
                .await;
            let now = Utc::now();
            let after = receipt.finished_at;
            match stack {
                Ok(s)
                    if Some(s.current_stack_release_id) != receipt.release
                        || s.row_version != receipt.version
                        || !s.control_state.is_idle() =>
                {
                    run.block("The deployed release was superseded.")
                }
                _ if now >= after + crate::definition::HEALTH_WINDOW => run
                    .block("Timed out waiting for fresh health checks on the deployed containers."),
                Ok(s)
                    if healthy(
                        &s.probe_health,
                        &receipt.containers,
                        after.timestamp_millis(),
                        now.timestamp_millis(),
                    ) =>
                {
                    run.healthy_at = Some(now);
                    run.outcome = Outcome::Succeeded;
                }
                _ => {}
            }
        }
        Ok(Transition::Local)
    }
}
