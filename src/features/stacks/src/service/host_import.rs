use super::*;
use crate::{StackImportKind, StackSource, host::*};

impl StackService {
    async fn host_import_capture(
        &self,
        caller: SourceCaller,
        platform: Uuid,
        project: &str,
        selection: &HostSpec,
        automatic: bool,
    ) -> Result<(Target, Capture), StackError> {
        require_integration()?;
        if automatic && !caller.administrator {
            return Err(StackError::Forbidden);
        }
        selection.validate()?;
        if project != selection.project_name() {
            return Err(StackError::ProjectIdentityChanged);
        }
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Link)
            .await?;
        let cancel = self.shutdown.child_token();
        let result = async {
            let claim = self
                .runtime
                .import_claim(
                    platform,
                    project,
                    Some(StackImportKind::ComposeProject),
                    &cancel,
                )
                .await?;
            if claim.platform_id != platform
                || claim.project_name != project
                || claim.import_kind != StackImportKind::ComposeProject
                || claim.orphaned_owner_id.is_some()
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            let source = self
                .runtime
                .host_sources()?
                .inspect_project(
                    &target,
                    selection,
                    ProjectInspection::import(automatic),
                    cancel.clone(),
                )
                .await?;
            if automatic {
                source.verify_scope(HostDecision::Automatic)?;
            }
            let observed = source.import_candidates()?;
            let mut claimed = claim.container_ids;
            claimed.sort();
            if source.selection != *selection || claimed.iter().ne(observed.instances.keys()) {
                return Err(StackError::ProjectIdentityChanged);
            }
            Ok(source)
        }
        .await;
        if store
            .authorize_source(caller, platform, SourceAction::Link)
            .await?
            != target
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok((target, result?))
    }
    pub async fn preview_host_import(
        &self,
        caller: SourceCaller,
        platform: Uuid,
        project: &str,
        mut name: String,
        selection: HostSpec,
        automatic: bool,
    ) -> Result<crate::ComposeProjectImportValidation, StackError> {
        normalize_name(&mut name)?;
        let (target, source) = self
            .host_import_capture(caller, platform, project, &selection, automatic)
            .await?;
        let mut comparison = source.import_comparison(automatic)?;
        comparison.preview_fingerprint = self
            .store
            .host_sources()?
            .preview_link(caller, target, source, automatic)
            .await?
            .to_string();
        Ok(comparison)
    }
    pub async fn import_host(
        &self,
        caller: SourceCaller,
        project: &str,
        review: Uuid,
        automatic: bool,
        mut input: CreateStack,
    ) -> Result<citadel_primitives::AuthorizedResource<crate::Stack>, StackError> {
        normalize_name(&mut input.name)?;
        normalize_description(&mut input.description)?;
        input.tag_ids = normalize_tags(&input.tag_ids);
        let StackSpec::Host(selection) = &input.spec else {
            return Err(StackError::Forbidden);
        };
        if input.stack_source != StackSource::Host
            || input.duplicate_source.is_some()
            || input.drift_policy.is_some()
            || input.tag_ids.len() > 100
        {
            return Err(StackError::Forbidden);
        }
        input.drift_policy = Some(
            crate::StackDriftPolicy {
                mode: crate::StackDriftMode::Disabled,
                ..Default::default()
            }
            .normalized(),
        );
        let (target, source) = self
            .host_import_capture(caller, input.platform_id, project, selection, automatic)
            .await?;
        let store = self.store.host_sources()?;
        let selection = selection.clone();
        let platform = input.platform_id;
        let id = store
            .link(caller, target, input, source, automatic, review)
            .await?;
        // Never undo a committed import because the follow-up scan failed.
        // The link stays reserved and candidates remain suspended on failure.
        if let Ok(target) = store
            .authorize_source(caller, platform, SourceAction::Change(id))
            .await
            && let Ok(current) = self
                .runtime
                .host_sources()?
                .inspect_project(
                    &target,
                    &selection,
                    ProjectInspection::import(automatic),
                    self.shutdown.child_token(),
                )
                .await
        {
            let _ = store.activate_import(caller, target, id, current).await;
        }
        self.notifier.changed(id, "created");
        self.store
            .get_authorized(caller.actor, caller.administrator, id)
            .await
    }
}

impl StackService {
    pub async fn host_policy(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        action: HostDecision,
        review: Option<Uuid>,
    ) -> Result<DecisionReview, StackError> {
        require_integration()?;
        if action.administrator() && !caller.administrator {
            return Err(StackError::Forbidden);
        }
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        let Some(StackSpec::Host(selection)) = &current.spec else {
            return Err(StackError::NotFound);
        };
        let platform = current.platform_id.ok_or(StackError::NotFound)?;
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Change(stack))
            .await?;
        let runtime = self.runtime.host_sources()?;
        let read = if let HostDecision::AdmitRelease(release) = action {
            let snapshot = store
                .approved_snapshot(caller, target.clone(), stack, release)
                .await?;
            runtime
                .frozen(&target, snapshot, self.shutdown.child_token())
                .await
        } else {
            runtime
                .inspect_project(
                    &target,
                    selection,
                    ProjectInspection::Review,
                    self.shutdown.child_token(),
                )
                .await
        };
        if store
            .authorize_source(caller, platform, SourceAction::Change(stack))
            .await?
            != target
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        let mut source = read?;
        if action.automatic() {
            let expected = source.project.clone();
            let (state, checked) = runtime
                .scan(&target, source, self.shutdown.child_token())
                .await?;
            source=checked.filter(|s|state==SourceState::Unchanged && s.project==expected && s.model.is_some())
                .ok_or_else(||StackError::Conflict("Verify the live service settings against the approved files before enabling Automatic.".into()))?;
        }
        source.verify_scope(action)?;
        let mut result = store
            .policy(caller, target, stack, source, action, review)
            .await?;
        if let Some((admission, source)) = result.admission.take() {
            self.notifier.changed(stack, "updated");
            let fresh = if matches!(action, HostDecision::AdmitRelease(_)) {
                runtime
                    .frozen(&admission.target, source, self.shutdown.child_token())
                    .await?
            } else {
                runtime
                    .inspect_project(
                        &admission.target,
                        selection,
                        ProjectInspection::Review,
                        self.shutdown.child_token(),
                    )
                    .await?
            };
            store.activate_members(admission, fresh).await?;
        }
        if review.is_some() {
            self.notifier.changed(stack, "updated");
        }
        Ok(result)
    }
}
