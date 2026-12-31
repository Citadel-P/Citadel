use super::*;
use crate::StackUpdateBehavior;
use crate::StackUpdateState;
use citadel_primitives::AuthorizedResource;
use sha2::Digest;

#[derive(Clone, Copy)]
enum CheckMode {
    Manual,
    Git(crate::GitCheckInputs),
    Images,
}

pub trait StackUpdateScanner: Send + Sync {
    /// A scanner scoped to one bounded candidate page can reuse observations on the same daemon.
    fn image_batch(&self) -> Option<Box<dyn StackUpdateScanner>> {
        None
    }

    /// Read deployed images and current registry digests without checking Git.
    fn scan_images<'a>(
        &'a self,
        stack: &'a crate::Stack,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<crate::StackUpdateCheck, StackError>>;
    fn scan_cached<'a>(
        &'a self,
        stack: &'a crate::Stack,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<crate::StackUpdateCheck, StackError>> {
        self.scan(stack, cancellation)
    }
    fn scan_images_cached<'a>(
        &'a self,
        stack: &'a crate::Stack,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<crate::StackUpdateCheck, StackError>> {
        self.scan_cached(stack, cancellation)
    }
    fn scan<'a>(
        &'a self,
        stack: &'a crate::Stack,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<crate::StackUpdateCheck, StackError>>;
}
impl StackService {
    pub fn with_update_scanner(mut self, scanner: Arc<dyn StackUpdateScanner>) -> Self {
        self.update_scanner = Some(scanner);
        self
    }

    pub async fn check_updates(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        cancellation: &CancellationToken,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        self.check_updates_mode(
            actor,
            administrator,
            id,
            CheckMode::Manual,
            None,
            cancellation,
        )
        .await
        .map(|(checked, _)| checked)
    }
    async fn check_updates_mode(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        mode: CheckMode,
        batch: Option<&dyn StackUpdateScanner>,
        cancellation: &CancellationToken,
    ) -> Result<
        (
            AuthorizedResource<crate::Stack>,
            Option<crate::StackRegistryObservation>,
        ),
        StackError,
    > {
        let _permit = self
            .operations
            .clone()
            .try_acquire_owned()
            .map_err(|_| StackError::Conflict("Stack operations are busy.".into()))?;
        let mut snapshot = self.store.get_authorized(actor, administrator, id).await?;
        // Authorize before admission. Hold the key through the final CAS, not
        // just through the external scan; no persistent result is cached here.
        let _check = self.update_checks.try_enter(id).ok_or_else(|| {
            self.notifier.update_check_duplicate();
            StackError::Conflict("A Stack update check is already running.".into())
        })?;
        if (!snapshot.has_applied && snapshot.import_reference.is_none())
            || snapshot.control_state != citadel_primitives::ResourceControlState::Idle
            || !matches!(
                snapshot.status,
                StackReleaseStatus::Healthy
                    | StackReleaseStatus::Degraded
                    | StackReleaseStatus::Stopped
                    | StackReleaseStatus::Paused
            )
        {
            return Err(StackError::Conflict(
                "The Stack release state does not support update checks.".into(),
            ));
        }
        let scanner = batch
            .or(self.update_scanner.as_deref())
            .ok_or_else(|| StackError::Runtime("Stack update checks are unavailable.".into()))?;
        let cancel = cancellation.child_token();
        let _guard = cancel.clone().drop_guard();
        if let Some(crate::StackSpec::Host {
            snapshot: inputs, ..
        }) = snapshot.resource.spec.as_mut()
        {
            *inputs = self
                .store
                .host_reference(id, snapshot.resource.has_applied)
                .await?;
        }
        // The imported Git source is only a comparison point, never a release.
        let original_source = snapshot.source.clone();
        if let Some(reference) = &snapshot.import_reference {
            if snapshot
                .spec
                .as_ref()
                .and_then(|spec| spec.common().project_name.as_ref())
                != Some(&reference.project)
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            snapshot.resource.source = reference.git.clone();
        }
        let scan = match mode {
            CheckMode::Manual => scanner.scan(&snapshot, &cancel),
            CheckMode::Git(_) => scanner.scan_cached(&snapshot, &cancel),
            CheckMode::Images => scanner.scan_images_cached(&snapshot, &cancel),
        };
        let next = tokio::select! {
            ()=cancel.cancelled()=>return Err(StackError::Cancelled),
            ()=self.shutdown.cancelled()=>return Err(StackError::Cancelled),
            result=tokio::time::timeout(crate::STACK_UPDATE_TIMEOUT,scan)=>
                result.map_err(|_|StackError::Runtime("Stack update check timed out.".into()))??,
        };
        if let Some(crate::StackSpec::Host {
            snapshot: inputs, ..
        }) = snapshot.resource.spec.as_mut()
        {
            *inputs = None;
        }
        snapshot.resource.source = original_source;
        // The scan only reads Docker/Git. Compare-and-swap at commit rejects a
        // concurrent Apply/edit; no durable processing lease needs crash recovery.
        self.store
            .save_update_check(
                actor,
                administrator,
                &snapshot,
                &next,
                match mode {
                    CheckMode::Git(inputs) => Some(inputs),
                    _ => None,
                },
            )
            .await?;
        self.notifier.changed(id, "updated");
        let mut checked = snapshot;
        checked.resource.stack_update_state = next.state;
        checked.resource.row_version += 1;
        Ok((checked, next.registry))
    }

    pub async fn run_update_checks(
        &self,
        images: bool,
        cancellation: &CancellationToken,
    ) -> Result<(), StackError> {
        self.run_update_check_pass(false, cancellation).await?;
        if images {
            self.run_update_check_pass(true, cancellation).await?;
        }
        Ok(())
    }

    pub async fn run_update_check_pass(
        &self,
        images: bool,
        cancellation: &CancellationToken,
    ) -> Result<(), StackError> {
        self.run_scoped_update_check_pass(images, None, cancellation)
            .await
    }

    pub async fn run_scoped_update_check_pass(
        &self,
        images: bool,
        reference: Option<Uuid>,
        cancellation: &CancellationToken,
    ) -> Result<(), StackError> {
        // Detection/Notify is available in Community. Gate only automatic Apply.
        let actor = ActorId::new(Uuid::from_u128(1));
        let mut after = Uuid::nil();
        loop {
            let ids = self
                .store
                .update_check_candidates(after, images, 25, reference)
                .await?;
            if ids.is_empty() {
                break;
            }
            let new_batch = || {
                self.update_scanner
                    .as_ref()
                    .filter(|_| images)
                    .and_then(|s| s.image_batch())
            };
            let mut batch = new_batch();
            for candidate in ids {
                let id = candidate.id;
                after = id;
                if cancellation.is_cancelled() || self.shutdown.is_cancelled() {
                    return Ok(());
                }
                let result = async {
                    let git_inputs = match candidate.work {
                        crate::StackCheckWork::CompareGit(inputs) | crate::StackCheckWork::PendingGit(inputs,_) => Some(inputs),
                        crate::StackCheckWork::Images => None,
                    };
                    let Some((checked, retry)) = self
                        .scheduled_update_action(actor, candidate, batch.as_deref(), cancellation)
                        .await?
                    else {
                        return Ok(());
                    };
                    let behavior = checked.behavior;
                    let available = if images {
                        let (StackUpdateState::Git { recreate_stack_on_new_image_state, .. }
                            | StackUpdateState::WebEditor { recreate_stack_on_new_image_state }) = &checked.stack_update_state;
                        recreate_stack_on_new_image_state.auto_update_states.iter().any(|image| image.update_available)
                    } else {
                        matches!(&checked.stack_update_state, StackUpdateState::Git { recreate_stack_on_new_commit_state: commit, .. }
                            if commit.remote_commit_sha.as_deref().is_some_and(|remote| !remote.eq_ignore_ascii_case(&commit.current_commit_sha)))
                    };
                    if !available {
                        return Ok(());
                    }
                    let git = !images;
                    // An unusable Git source is actionable as a notification only.
                    // Image updates use the deployed revision independently.
                    let auto = !(git && git_source_warning(&checked.stack_update_state).is_some())
                        && (behavior != StackUpdateBehavior::ServiceAutoDeploy
                            || checked.service_only_supported)
                        && matches!(
                            behavior,
                            StackUpdateBehavior::StackAutoDeploy
                                | StackUpdateBehavior::ServiceAutoDeploy
                        )
                        && self.automated_operations_enabled().await?
                        && match &self.entitlements {
                            Some(entitlements) => entitlements.operational_guardrails().await?,
                            None => false,
                        };
                    if !auto {
                        // Entitlement checks can yield after the candidate was read.
                        if let Some(inputs)=git_inputs
                            && self.store.pending_git_action(id,checked.row_version,inputs).await?.is_none() {
                            return Ok(());
                        }
                        self.report_update(
                            &checked,
                            if git {
                                "StackGitUpdateAvailable"
                            } else {
                                "StackImageUpdateAvailable"
                            },
                            None,
                        )
                        .await;
                        return Ok(());
                    }
                    if let Some(inputs) = retry
                        && !self.store.claim_git_apply_retry(id, checked.row_version, inputs).await?
                    {
                        return Ok(());
                    }
                    let service_names =
                        if behavior == StackUpdateBehavior::ServiceAutoDeploy {
                            match &checked.stack_update_state {
                                StackUpdateState::WebEditor {
                                    recreate_stack_on_new_image_state,
                                } => recreate_stack_on_new_image_state
                                    .auto_update_states
                                    .iter()
                                    .filter(|image| image.update_available)
                                    .map(|image| image.service_name.clone())
                                    .collect(),
                                _ => return Err(StackError::Validation(
                                    "Service-only automatic updates require a Web Editor Stack."
                                        .into(),
                                )),
                            }
                        } else {
                            Vec::new()
                        };
                    batch = new_batch();
                    let (reply, mut committed) = tokio::sync::oneshot::channel();
                    let applied = async {
                        let (_, mut output) = self
                            .start_apply_with_permit(
                                actor,
                                true,
                                id,
                                None,
                                None,
                                crate::StackApplyOptions {
                                    host_revision:None,
                                    source_commit: if images { checked.applied_commit.clone() } else { None },
                                    caller: None,
                                    expected_version: Some(checked.row_version),
                                    git_inputs,
                                    image_observation: checked.image_observation.clone(),
                                    service_names,
                                },
                                self.reserve_apply_capacity()?,
                                Some(reply),
                            )
                            .await?;
                        let mut success = false;
                        while let Some(item) = output.recv().await {
                            if item.exit_code.is_some_and(|code| code != 0) {
                                return Ok(false);
                            }
                            success |= item.exit_code == Some(0);
                        }
                        Ok::<_, StackError>(success)
                    }
                    .await;
                    if matches!(applied, Err(StackError::Conflict(_))) && let Some(inputs)=git_inputs
                        && self.store.pending_git_action(id,checked.row_version,inputs).await?.is_none() {
                        return Ok(());
                    }
                    let success = matches!(applied, Ok(true));
                    let kind = match (
                        git,
                        behavior == StackUpdateBehavior::ServiceAutoDeploy,
                        success,
                    ) {
                        (true, _, true) => "StackGitAutoUpdated",
                        (true, _, false) => "StackGitAutoDeployFailed",
                        (_, true, true) => "StackServiceAutoUpdated",
                        (_, true, false) => "StackServiceAutoDeployFailed",
                        (_, _, true) => "StackAutoUpdated",
                        _ => "StackAutoDeployFailed",
                    };
                    let applied_commit = if success && git {
                        committed.try_recv().ok()
                    } else {
                        None
                    };
                    self.report_update(&checked, kind, applied_commit.as_deref())
                        .await;
                    applied?;
                    Ok::<_, StackError>(())
                }
                .await;
                if let Err(error) = result {
                    tracing::warn!(%id,%error,"Stack update check failed");
                }
            }
        }
        Ok(())
    }

    async fn scheduled_update_action(
        &self,
        actor: ActorId,
        candidate: crate::StackCheckCandidate,
        batch: Option<&dyn StackUpdateScanner>,
        cancellation: &CancellationToken,
    ) -> Result<Option<(crate::StackUpdateAction, Option<crate::GitCheckInputs>)>, StackError> {
        use crate::StackCheckWork;
        let mode = match candidate.work {
            StackCheckWork::PendingGit(inputs, version) => {
                return Ok(self
                    .store
                    .pending_git_action(candidate.id, version, inputs)
                    .await?
                    .map(|action| (action, Some(inputs))));
            }
            StackCheckWork::CompareGit(inputs) => CheckMode::Git(inputs),
            StackCheckWork::Images => CheckMode::Images,
        };
        let (checked, observation) = self
            .check_updates_mode(actor, true, candidate.id, mode, batch, cancellation)
            .await?;
        let paused = !checked.has_applied
            || checked.needs_sops_credential
            || matches!(&checked.spec,
            Some(StackSpec::Host { changed_files, source_problem, needs_container_review, applied, .. })
            if !*applied || !changed_files.is_empty() || source_problem.is_some() || *needs_container_review);
        let mut action = crate::StackUpdateAction::try_from(checked.resource)?;
        if paused {
            action.behavior = StackUpdateBehavior::Notify;
        }
        action.image_observation = observation;
        Ok(Some((action, None)))
    }

    async fn report_update(
        &self,
        stack: &crate::StackUpdateAction,
        kind: &str,
        applied_commit: Option<&str>,
    ) {
        let Some(alerts) = &self.alerts else {
            return;
        };
        let state = &stack.stack_update_state;
        let images = match state {
            StackUpdateState::Git {
                recreate_stack_on_new_image_state,
                ..
            }
            | StackUpdateState::WebEditor {
                recreate_stack_on_new_image_state,
            } => &recreate_stack_on_new_image_state.auto_update_states,
        };
        let identity = if kind.starts_with("StackGit") {
            match state {
                StackUpdateState::Git {
                    recreate_stack_on_new_commit_state: commit,
                    ..
                } => commit.remote_commit_sha.clone().unwrap_or_default(),
                _ => String::new(),
            }
        } else {
            images
                .iter()
                .filter(|image| image.update_available)
                .map(|image| {
                    format!(
                        "{}:{}",
                        image.service_name,
                        image.remote_digest.as_deref().unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("|")
        };
        let updates = images.iter().filter(|image| image.update_available).map(|image|serde_json::json!({
            "ServiceName":image.service_name,"ImageName":image.image_name,"CurrentDigest":image.current_digest,"LatestDigest":image.remote_digest,
        })).collect::<Vec<_>>();
        let (current, remote) = match state {
            StackUpdateState::Git {
                recreate_stack_on_new_commit_state: commit,
                ..
            } => (
                commit.current_commit_sha.as_str(),
                commit.remote_commit_sha.as_deref().unwrap_or_default(),
            ),
            _ => ("", ""),
        };
        let warning = if kind == "StackGitUpdateAvailable" {
            git_source_warning(state)
        } else {
            None
        };
        let reason =
            warning.unwrap_or("Automatic Stack Apply did not complete. Review the Stack activity.");
        let observation = AlertObservation {
            alert_type: kind.into(),
            resource_id: stack.id,
            resource_name: stack.name.clone(),
            resource_type: "Stack".into(),
            deduplication_component: sha2::Sha256::digest(
                applied_commit.unwrap_or(&identity).as_bytes(),
            )
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
            observed_at: if kind == "StackGitUpdateAvailable" {
                stack.pending_sync_at.unwrap_or_else(chrono::Utc::now)
            } else {
                chrono::Utc::now()
            },
            value: None,
            matched: true,
            info: serde_json::json!({ "StackId":stack.id,"StackName":stack.name,"Updates":updates,
                "ServiceNames":images.iter().filter(|image|image.update_available).map(|image|&image.service_name).collect::<Vec<_>>(),
                "Branch":stack.branch.as_deref().unwrap_or_default(),"GitRepositoryName":stack.repository_name.as_deref().unwrap_or_default(),
                "CurrentCommitSha":current,"PreviousCommitSha":current,"RemoteCommitSha":remote,"UpdatedCommitSha":applied_commit,"Reason":reason,
                "GitSourceUnavailable":warning.is_some(),
                "HumanMessage": if warning.is_some() || kind.ends_with("Failed") { reason }
                    else if kind.ends_with("Available") { "A Stack update is available." } else { "The Stack was automatically updated." } }),
        };
        if let Err(error) = alerts.observe(&observation).await {
            tracing::warn!(%error,stack_id=%stack.id,"Stack update Alert evaluation failed");
        }
    }
}

fn git_source_warning(state: &StackUpdateState) -> Option<&'static str> {
    let StackUpdateState::Git {
        recreate_stack_on_new_commit_state: commit,
        ..
    } = state
    else {
        return None;
    };
    match commit.change? {
        crate::StackGitChange::MissingConfiguration => Some(
            "A required Compose or environment file is missing. Restore it in Git or update its path in the Stack.",
        ),
        crate::StackGitChange::UnsupportedSource => Some(
            "Remove symlinks and submodules from the entire Git tree and keep it within Stack source limits before redeploying.",
        ),
        _ => None,
    }
}

/// Refresh an observation only after the durable Apply outcome has committed.
/// A failed scan must not turn a successful deployment into a failed operation.
pub(super) async fn refresh_applied_images(
    store: &dyn StackRepository,
    scanner: Option<&dyn StackUpdateScanner>,
    actor: ActorId,
    administrator: bool,
    claim: &StackOperationClaim,
    cancellation: &CancellationToken,
) -> Result<(), StackError> {
    let Some(scanner) = scanner else {
        return Ok(());
    };
    let cancel = cancellation.child_token();
    let _guard = cancel.clone().drop_guard();
    let refresh = async {
        let mut snapshot = store
            .get_authorized(actor, administrator, claim.stack_id)
            .await?;
        if snapshot.current_stack_release_id != claim.release_id
            || snapshot.row_version != claim.row_version + 1
            || snapshot.control_state != citadel_primitives::ResourceControlState::Idle
        {
            return Err(StackError::Conflict(
                "The Stack changed after Apply.".into(),
            ));
        }
        if !snapshot
            .spec
            .as_ref()
            .is_some_and(|spec| spec.common().registry_id.is_some_and(|id| !id.is_nil()))
        {
            return Ok(());
        }
        // Compare against observed runtime digests, never assume the previously
        // advertised remote digest is what Docker actually deployed.
        if let Some(crate::StackSpec::Host {
            snapshot: inputs, ..
        }) = snapshot.resource.spec.as_mut()
        {
            *inputs = store.host_reference(claim.stack_id, true).await?;
        }
        let next = scanner.scan_images(&snapshot, &cancel).await?;
        store
            .save_update_check(actor, administrator, &snapshot, &next, None)
            .await
    };
    tokio::select! {
        () = cancel.cancelled() => Err(StackError::Cancelled),
        result = tokio::time::timeout(Duration::from_secs(60), refresh) =>
            result.map_err(|_| StackError::Runtime("Post-Apply image update check timed out.".into()))?,
    }
}
