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
    // A grant was revoked while preparing a native claim.
    Revoked,
}

pub struct WorkflowService {
    pub containers: Arc<citadel_platforms::containers::ContainerMutationService>,
    pub git: Arc<citadel_git::GitRepositoryExecutionService>,
    pub builds: Arc<citadel_builds::BuildService>,
    pub scripts: Arc<citadel_scripts::ScriptService>,
    pub deployments: Arc<citadel_deployments::DeploymentService>,
    pub store: Arc<dyn WorkflowRepository>,
    pub identity: Arc<IdentityService>,
    pub backups: Arc<BackupService>,
    pub stacks: Arc<StackService>,
    pub alerts: Arc<dyn WorkflowAlerts>,
    pub notifier: Arc<dyn crate::WorkflowChangeNotifier>,
    pub entitlements: Arc<dyn crate::WorkflowEntitlements>,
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
        definition_id: Option<Uuid>,
        summary: bool,
    ) -> Result<Vec<Run>, Error> {
        let p = self
            .identity
            .execution_principal(actor)
            .await
            .map_err(access)?;
        if summary {
            if run_id.is_some() || active_stack_id.is_some() {
                return Err(Error::Invalid(
                    "Use summaries with a workflow filter or no other filters.",
                ));
            }
            return self
                .store
                .summaries(actor, p.is_administrator(), definition_id)
                .await;
        }
        if let Some(id) = definition_id {
            if run_id.is_some() || active_stack_id.is_some() {
                return Err(Error::Invalid("Use the workflow filter on its own."));
            }
            return self
                .store
                .definition_runs(actor, p.is_administrator(), id)
                .await;
        }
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
        self.start_triggered(actor, id, t, (stack_version, policy_version), saved, None)
            .await
    }

    pub(super) async fn start_triggered(
        &self,
        actor: ActorId,
        id: Uuid,
        t: Targets,
        (stack_version, policy_version): (i64, i64),
        saved: Option<(Uuid, i64)>,
        trigger: Option<&'static str>,
    ) -> Result<Run, Error> {
        let p = self.authorize(actor, t).await?;
        if id.is_nil() {
            return Err(Error::Invalid("Supply a unique request ID."));
        }
        if let Some(run) = self.store.find(actor, id).await? {
            return if run.matches_request(t, stack_version, policy_version)
                && run.plan.as_ref().and_then(|p| p.trigger.as_deref()) == trigger
                && run
                    .plan
                    .as_ref()
                    .map(|plan| (plan.definition.id, plan.definition.version))
                    == saved
            {
                if let Some(plan) = &run.plan {
                    if let Some(source) = plan.definition.event {
                        let script_id = source.script_id;
                        if trigger.is_some() {
                            self.authorize_node(&p, crate::Node::Script { script_id })
                                .await?;
                        } else {
                            // A manual start only reads the event source through
                            // the definition. Script actions are checked below.
                            self.identity
                                .require_resource::<citadel_scripts::permissions::ReadScript>(
                                    &p, script_id,
                                )
                                .await
                                .map_err(access)?;
                        }
                    }
                    for node in plan.definition.action_targets() {
                        self.authorize_node(&p, node).await?;
                    }
                }
                Ok(run)
            } else {
                Err(Error::Conflict)
            };
        }
        self.validate_rules(&p, t).await?;
        let mut plan = if let Some((key, version)) = saved {
            let d = self
                .store
                .definition(actor, p.is_administrator(), key)
                .await?
                .ok_or(Error::NotFound)?;
            if d.version != version || t != d.targets {
                return Err(Error::Changed);
            }
            if trigger.is_some() {
                self.authorize_trigger(&p, &d).await?;
            }
            let mut plan = self.prepare_plan(&p, d).await?;
            plan.trigger = trigger.map(str::to_owned);
            Some(plan)
        } else {
            None
        };
        if let Some((stack_id, policy_id)) = t.stack_pair()? {
            if !self.backups.scheduling_available() {
                return Err(Error::Invalid(
                    "Enable backup workers before starting a workflow with a backup step.",
                ));
            }
            let policy = self
                .backups
                .store()
                .get_policy(policy_id)
                .await
                .map_err(|e| match e {
                    citadel_backups::BackupError::Storage(detail) => Error::Storage(detail),
                    _ => Error::NotFound,
                })?;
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
                .map_err(|e| match e {
                    citadel_stacks::StackError::Storage(detail) => Error::Storage(detail),
                    _ => Error::NotFound,
                })?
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
        if let Some(plan) = &mut plan {
            plan.steps = plan.definition.initial_steps(Utc::now())?;
        }
        let run = self
            .store
            .insert_plan(id, actor, t, stack_version, policy_version, plan)
            .await?;
        self.notifier.run_changed(actor, run.id, None);
        Ok(run)
    }

    pub async fn cancel(&self, actor: ActorId, id: Uuid) -> Result<Run, Error> {
        let run = self
            .list(actor, Some(id), None, None, false)
            .await?
            .pop()
            .ok_or(Error::NotFound)?;
        self.authorize(actor, run.targets).await?;
        let run = self.store.cancel(actor, id).await?;
        self.notifier.run_changed(actor, run.id, None);
        Ok(run)
    }

    /// Reconcile a run selected by the single Core dispatcher. Only one
    /// native admission is allowed per turn, fenced by its stored cursor.
    pub async fn advance(&self, mut run: Run, stop: &CancellationToken) -> Result<(), Error> {
        let actor = run.actor;
        let before = (run.step, run.outcome, run.cursor, run.resume_at);
        if run.outcome != Outcome::Running {
            if let Some(rule) = run.selected_rule() {
                let allowed = async {
                    let p = self.authorize(actor, run.targets).await?;
                    if let Some(plan) = &run.plan {
                        for node in plan.definition.action_targets() {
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
                self.notifier.run_changed(actor, run.id, None);
            }
            return Ok(());
        }
        let graph = run.current_state().is_some();
        // A pass can admit only the persisted cursor. Reuse its identity,
        // Stack and trigger checks for read-only sibling observations, but
        // still check the grant of every native target individually.
        let mut scope = None;
        let transition = self.transition(&mut run, stop, &mut scope).await?;
        if transition == Transition::Committed {
            self.notifier.run_changed(actor, run.id, None);
            return Ok(());
        }
        let revoked = transition == Transition::Revoked;
        let changed = if graph {
            let previous = run.visible_steps();
            run.record_graph(before.0, revoked, Utc::now());
            for i in 0..previous.len() {
                if i == before.2 as usize || !run.select_observation(i) {
                    continue;
                }
                let step = run.step;
                let observation = self.transition(&mut run, stop, &mut scope).await?;
                debug_assert!(observation != Transition::Committed);
                run.record_graph(step, observation == Transition::Revoked, Utc::now());
            }
            run.schedule_graph(Utc::now());
            previous != run.visible_steps() || (before.2 != run.cursor && run.needs_admission())
        } else {
            run.advance_node(before.0);
            if revoked && run.outcome == Outcome::Running && !run.awaiting_child() {
                run.deny_execution();
            }
            before != (run.step, run.outcome, run.cursor, run.resume_at)
        };
        // Only rotate an otherwise unchanged cursor for a pending admission. due()
        // already reserved the fallback check, including the earliest delay.
        if changed && self.store.save(&run).await? {
            self.notifier.run_changed(
                actor,
                run.id,
                (run.outcome != Outcome::Running).then(|| run.activity_resource_id()),
            );
        }
        Ok(())
    }

    async fn transition(
        &self,
        run: &mut Run,
        stop: &CancellationToken,
        scope: &mut Option<ActorPrincipal>,
    ) -> Result<Transition, Error> {
        if run.cancel_requested && !run.awaiting_child() {
            run.stop_remaining();
            return Ok(Transition::Local);
        }
        // Cancelling a native backup is a mutation even for a sibling.
        if run.cancel_requested && run.step == Step::Backup {
            *scope = None;
        }
        let admin = match self.step_access(run, scope).await {
            Ok(p) => p,
            Err(Error::Forbidden) => {
                // Finish observing committed native work even after the
                // initiating actor has lost access. Never claim another step.
                if run.awaiting_child() {
                    match run.step {
                        Step::Backup => {
                            self.observe_backup(run, false).await?;
                        }
                        Step::Deploy => {
                            self.observe_release(run, false).await?;
                        }
                        Step::Script
                        | Step::StackAction
                        | Step::DeploymentAction
                        | Step::ContainerAction
                        | Step::GitSync
                        | Step::Build
                        | Step::Deployment => self.observe_node(run).await?,
                        _ => unreachable!(),
                    }
                }
                return Ok(Transition::Revoked);
            }
            Err(error) => return Err(error),
        };
        if !run.check_health_window(Utc::now()) {
            return Ok(Transition::Local);
        }
        let observing = run.awaiting_child();
        let transition = self.execute(run, admin, stop).await?;
        // A rejected native claim may be a changed run or a revoked grant.
        // Recheck before permitting a conditional recovery action.
        if transition == Transition::Local
            && !observing
            && run.outcome == Outcome::Failed
            && run.current_state().is_some()
        {
            match self.step_access(run, &mut None).await {
                Err(Error::Forbidden) => return Ok(Transition::Revoked),
                Err(error) => return Err(error),
                Ok(_) => {}
            }
        }
        Ok(transition)
    }

    async fn step_access(
        &self,
        run: &Run,
        scope: &mut Option<ActorPrincipal>,
    ) -> Result<bool, Error> {
        let principal = if let Some(p) = scope.as_ref() {
            p
        } else {
            let p = self.authorize(run.actor, run.targets).await?;
            self.check_dispatch(&p, run).await?;
            scope.insert(p)
        };
        if let Some(node) = run.current_node() {
            self.authorize_node(principal, node).await?;
        }
        Ok(principal.is_administrator())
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
            Step::Script
            | Step::StackAction
            | Step::DeploymentAction
            | Step::ContainerAction
            | Step::GitSync
            | Step::Build
            | Step::Deployment
            | Step::Delay => self.execute_node(run, admin).await,
            Step::Notify | Step::Delivering => {
                unreachable!("migration settles direct notifications")
            }
        }
    }

    async fn stack_ready(&self, run: &Run, admin: bool) -> Result<bool, Error> {
        let Some(stack) = run.targets.stack else {
            return Ok(false);
        };
        match self.stacks.get(run.actor, admin, stack).await {
            Err(citadel_stacks::StackError::Storage(e)) => Err(Error::Storage(e)),
            Err(_) => Ok(false),
            Ok(s) => Ok(s.row_version == run.stack_version
                && s.control_state.is_idle()
                && s.status == StackReleaseStatus::Healthy
                && evidence::ready(&s.probe_health, Utc::now().timestamp_millis())),
        }
    }

    async fn backup(&self, run: &mut Run, admin: bool) -> Result<Transition, Error> {
        let t = run.targets;
        if !self.backups.scheduling_available() {
            run.block("Backup workers are disabled. No backup was queued.");
            return Ok(Transition::Local);
        }
        if !self.stack_ready(run, admin).await? {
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
            Err(citadel_backups::BackupError::Storage(e)) => Err(Error::Storage(e)),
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
        if backup.status == citadel_backups::BackupRunStatus::Interrupted {
            run.block("Backup was interrupted. Verify the backup before running again.");
            run.outcome = Outcome::Unconfirmed;
        } else if let Some(ids) = snapshots(&backup, run) {
            run.snapshots = ids;
            run.step = Step::Deploy;
        } else if matches!(
            backup.status,
            citadel_backups::BackupRunStatus::Succeeded
                | citadel_backups::BackupRunStatus::SucceededWithWarnings
        ) {
            run.block_evidence("Backup did not produce a verified available snapshot for every item. Check the backup logs.");
        } else {
            run.block("Backup did not complete successfully. Check the backup logs.");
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
        // Preview can perform remote I/O. Recheck grants after it and use
        // the current principal when entering the native claim.
        let admin = match self.step_access(run, &mut None).await {
            Ok(p) => p,
            Err(Error::Forbidden) => {
                return Ok(Transition::Revoked);
            }
            Err(e) => return Err(e),
        };
        let covered = match (backup, preview) {
            (Ok(b), Ok(Ok(p))) => {
                snapshots(&b, run).as_ref() == Some(&run.snapshots) && evidence::covers(&b, &p)
            }
            (Err(citadel_backups::BackupError::Storage(e)), _)
            | (_, Ok(Err(citadel_backups::BackupError::Storage(e)))) => {
                return Err(Error::Storage(e));
            }
            _ => false,
        };
        if !covered {
            run.block_evidence(
                "Backup coverage changed or could not be verified. Deployment blocked.",
            );
            return Ok(Transition::Local);
        }
        if !self.stack_ready(run, admin).await? {
            run.block("The Stack changed or is no longer healthy. Deployment blocked.");
            return Ok(Transition::Local);
        }
        if stop.is_cancelled() {
            return Ok(Transition::Local);
        }
        let options = StackApplyOptions {
            caller: Some(StackCaller::Workflow {
                actor: run.actor,
                run: run.id,
            }),
            expected_version: Some(run.stack_version),
            ..Default::default()
        };
        match self
            .stacks
            .apply_selected_tracked(run.actor, admin, t.stack.ok_or(Error::NotFound)?, options)
            .await
        {
            Ok(_) => return Ok(Transition::Committed),
            Err(citadel_stacks::StackError::Forbidden) => return Ok(Transition::Revoked),
            Err(citadel_stacks::StackError::Storage(e)) => return Err(Error::Storage(e)),
            Err(_) => {}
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
            run.block_evidence(
                "The deployment did not capture container IDs. Health cannot be verified.",
            );
        } else {
            let stack = self
                .stacks
                .get(run.actor, admin, t.stack.ok_or(Error::NotFound)?)
                .await;
            let now = Utc::now();
            let after = receipt.finished_at;
            match stack {
                Err(citadel_stacks::StackError::Storage(e)) => return Err(Error::Storage(e)),
                Ok(s) if Some(s.current_stack_release_id) != receipt.release => run.block(
                    "A different Stack release is now active. Check Releases before running again.",
                ),
                Ok(s) if !s.control_state.is_idle() => run.block(
                    "The Stack is busy with another operation. Wait for it to finish before checking health.",
                ),
                Ok(s) if s.row_version != receipt.version => run.block(
                    "The Stack changed after deployment. Check its History to see what changed before running again.",
                ),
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
