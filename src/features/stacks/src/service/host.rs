use super::*;
use crate::host::*;

impl StackService {
    // All operations start from the persisted Stack. A selected project still
    // needs action-specific authorization and a fresh target before execution.
    pub(super) async fn host_selection(
        &self,
        caller: SourceCaller,
        stack: Uuid,
    ) -> Result<Option<(Uuid, HostSpec)>, StackError> {
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?
            .resource;
        match (current.stack_source, current.spec) {
            (crate::StackSource::Host, Some(StackSpec::Host(spec))) => Ok(Some((
                current.platform_id.ok_or(StackError::NotFound)?,
                spec,
            ))),
            _ => Ok(None),
        }
    }

    pub async fn host_roots(
        &self,
        caller: SourceCaller,
        platform: Uuid,
    ) -> Result<Vec<HostRoot>, StackError> {
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Discover)
            .await?;
        let result = self
            .runtime
            .host_sources()?
            .root_details(&target, self.shutdown.child_token())
            .await;
        let checked = store
            .authorize_source(caller, platform, SourceAction::Discover)
            .await?;
        if checked != target {
            return Err(StackError::ProjectIdentityChanged);
        }
        result
    }

    /// Inspect one administrator-supplied path. Nothing is added to the
    /// discoverable catalog. A short-lived selection can only become durable
    /// as part of the existing reviewed link/import transaction.
    pub async fn preview_host_file(
        &self,
        caller: SourceCaller,
        platform: Uuid,
        request: PreviewFile,
    ) -> Result<FilePreview, StackError> {
        if !caller.administrator {
            return Err(StackError::Forbidden);
        }
        request.selection.validate()?;
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Link)
            .await?;
        let expected = (request.approval, request.directory.clone());
        let documents = request.selection.compose_paths.clone();
        let include_compose = request.include_compose;
        let result = self
            .runtime
            .host_sources()?
            .preview_file(&target, request, self.shutdown.child_token())
            .await;
        if store
            .authorize_source(caller, platform, SourceAction::Link)
            .await?
            != target
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        let mut preview = result?;
        preview.selection.validate()?;
        if preview.selection.compose_paths != documents
            || preview.files.iter().any(|file| {
                file.content.is_some()
                    && (!include_compose
                        || file.role != "compose"
                        || !file.present
                        || !documents.contains(&file.path))
            })
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        if let Some(directory) = preview.directory.take() {
            if directory.approval != expected.0
                || directory.path != expected.1
                || directory.id != preview.selection.root_id
                || directory.preview_revision.is_none()
                || directory.identity.is_none()
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            if !preview.needs_name && preview.files.iter().all(|f| f.present || f.optional) {
                store.stage_project(caller, target, directory).await?;
            }
        }
        Ok(preview)
    }

    pub async fn host_projects(
        &self,
        caller: SourceCaller,
        platform: Uuid,
        root: &str,
    ) -> Result<DirectoryPage, StackError> {
        if !valid_root_id(root) {
            return Err(validation("Invalid Host root."));
        }
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Discover)
            .await?;
        let result = self
            .runtime
            .host_sources()?
            .discover(&target, root, self.shutdown.child_token())
            .await;
        let checked = store
            .authorize_source(caller, platform, SourceAction::Discover)
            .await?;
        if checked != target {
            return Err(StackError::ProjectIdentityChanged);
        }
        result
    }

    async fn capture_host_source(
        &self,
        caller: SourceCaller,
        target: &Target,
        selection: &HostSpec,
        action: SourceAction,
    ) -> Result<Capture, StackError> {
        let result = self
            .runtime
            .host_sources()?
            .capture(
                target,
                selection,
                matches!(
                    action,
                    SourceAction::Discover | SourceAction::Link | SourceAction::Project(_)
                ),
                self.shutdown.child_token(),
            )
            .await;
        // The commit path rechecks access for successful captures. A failed
        // read can also contain source diagnostics, so gate those too.
        if result.is_err()
            && self
                .store
                .host_sources()?
                .authorize_source(caller, target.platform, action)
                .await?
                != *target
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        result
    }

    pub async fn preview_host_link(
        &self,
        caller: SourceCaller,
        platform: Uuid,
        selection: HostSpec,
        include_compose: bool,
    ) -> Result<LinkPreview, StackError> {
        if include_compose && !caller.administrator {
            return Err(StackError::Forbidden);
        }
        selection.validate()?;
        let store = self.store.host_sources()?;
        let action = selection.selection_action(SourceAction::Discover);
        let target = store.authorize_source(caller, platform, action).await?;
        let source = self
            .capture_host_source(caller, &target, &selection, action)
            .await?;
        let binds = source.binds.clone();
        let suggested_name = source.suggested_name();
        // A shared-directory review has no separate path load. Project only
        // the original selected YAML, never rendered values or dependencies.
        let files = if include_compose {
            source.project_files(true)
        } else {
            vec![]
        };
        let id = store.preview_link(caller, target, source, false).await?;
        Ok(LinkPreview {
            id,
            binds,
            suggested_name,
            files,
        })
    }

    pub async fn link_host(
        &self,
        caller: SourceCaller,
        review: Uuid,
        mut input: CreateStack,
    ) -> Result<citadel_primitives::AuthorizedResource<crate::Stack>, StackError> {
        let platform = input.platform_id;
        let selection = input.reviewed_selection()?;
        let store = self.store.host_sources()?;
        let action = selection.selection_action(SourceAction::Link);
        let target = store.authorize_source(caller, platform, action).await?;
        let source = self
            .capture_host_source(caller, &target, selection, action)
            .await?;
        let id = store
            .link(caller, target, input, source, false, review)
            .await?;
        self.notifier.changed(id, "created");
        self.store
            .get_authorized(caller.actor, caller.administrator, id)
            .await
    }

    pub async fn review_host(
        &self,
        caller: SourceCaller,
        stack: Uuid,
    ) -> Result<Comparison, StackError> {
        let (platform, selection) = self
            .host_selection(caller, stack)
            .await?
            .ok_or(StackError::NotFound)?;
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Review(stack))
            .await?;
        let source = self
            .capture_host_source(caller, &target, &selection, SourceAction::Review(stack))
            .await?;
        // The post-deployment scan can publish a new membership or drift
        // revision during this informational read. Discard those bytes and
        // recapture once if only that fence advanced on the same link.
        // Never repeat a confirmation or a request that can issue a permit.
        let comparison = match store.compare(caller, target.clone(), stack, source).await {
            Err(StackError::ProjectIdentityChanged) => {
                let fresh = store
                    .authorize_source(caller, target.platform, SourceAction::Review(stack))
                    .await?;
                if !target.can_refresh_comparison(&fresh) {
                    return Err(StackError::ProjectIdentityChanged);
                }
                if !matches!(self.host_selection(caller, stack).await?, Some((platform, spec)) if platform == target.platform && spec == selection)
                {
                    return Err(StackError::ProjectIdentityChanged);
                }
                let source = self
                    .capture_host_source(caller, &fresh, &selection, SourceAction::Review(stack))
                    .await?;
                store.compare(caller, fresh, stack, source).await?
            }
            result => result?,
        };
        if comparison.status_changed {
            self.notifier.changed(stack, "updated");
        }
        Ok(comparison)
    }

    /// The leased monitor may compare only the sealed, previously approved
    /// inputs. It has no caller, discovery authority or mutation capability.
    pub async fn monitor_host_sources(&self, limit: usize) -> Result<(), StackError> {
        let (Ok(store), Ok(runtime)) = (self.store.host_sources(), self.runtime.host_sources())
        else {
            return Ok(());
        };
        for _ in 0..limit {
            if self.shutdown.is_cancelled() {
                break;
            }
            let Some(mut check) = store.next_observation().await? else {
                break;
            };
            let id = check.stack;
            if HOST_INTEGRATION && check.baseline.is_some() {
                // Receipt conflicts install their own dispatch fence. An
                // unavailable executor still needs normal outage handling.
                let _ = self.check_host_receipts(id, &check.target).await;
            }
            let state = match check.baseline.take() {
                Some(baseline) if check.reconcile => {
                    let (status, scanned) = tokio::time::timeout(
                        Duration::from_secs(25),
                        runtime.scan(&check.target, baseline, self.shutdown.child_token()),
                    )
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or((SourceState::Unavailable, None));
                    check.scanned = scanned;
                    status
                }
                Some(baseline) => tokio::time::timeout(
                    Duration::from_secs(15),
                    runtime.observe(&check.target, baseline, self.shutdown.child_token()),
                )
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(SourceState::Unavailable),
                None => SourceState::Unavailable,
            };
            if self.shutdown.is_cancelled() {
                break;
            }
            let result = store.finish_observation(check, state).await?;
            if result.changed {
                self.notifier.changed(id, "updated");
            }
            if let Some((admission, source)) = result.admission {
                let fresh = tokio::time::timeout(
                    Duration::from_secs(25),
                    runtime.scan(&admission.target, source, self.shutdown.child_token()),
                )
                .await;
                if let Ok(Ok((SourceState::Unchanged, Some(fresh)))) = fresh {
                    match store.activate_members(admission, fresh).await {
                        Ok(()) => self.notifier.changed(id, "updated"),
                        Err(StackError::ProjectIdentityChanged) => (),
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn host_decisions(
        &self,
        caller: SourceCaller,
        stack: Uuid,
    ) -> Result<HostDecisions, StackError> {
        if !caller.administrator {
            return Err(StackError::Forbidden);
        }
        self.store.host_sources()?.decisions(caller, stack).await
    }

    pub async fn revoke_host_decision(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        decision: Uuid,
        kind: HostDecision,
    ) -> Result<(), StackError> {
        if !caller.administrator {
            return Err(StackError::Forbidden);
        }
        self.store
            .host_sources()?
            .revoke(caller, stack, decision, kind)
            .await?;
        self.notifier.changed(stack, "updated");
        Ok(())
    }

    pub async fn change_host_selection(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        selection: Option<HostSpec>,
        review: Option<Uuid>,
    ) -> Result<SelectionReview, StackError> {
        let revalidate = selection.is_none();
        if revalidate && (!caller.administrator || !HOST_INTEGRATION) {
            return Err(StackError::Forbidden);
        }
        let (platform, prior) = self
            .host_selection(caller, stack)
            .await?
            .ok_or(StackError::NotFound)?;
        let selection = selection.unwrap_or_else(|| prior.clone());
        selection.validate()?;
        if prior.root_id != selection.root_id
            || prior.project_directory != selection.project_directory
            || prior.project_name() != selection.project_name()
        {
            return Err(validation("Link a different project separately."));
        }
        let store = self.store.host_sources()?;
        let action = SourceAction::Change(stack);
        let target = store.authorize_source(caller, platform, action).await?;
        let source = if HOST_INTEGRATION {
            // Refresh only the installed mapping. Keep the original
            // tree and the private input roles for all descriptor opens.
            let inspection = if revalidate {
                ProjectInspection::RevalidateMapping
            } else {
                ProjectInspection::Review
            };
            let scan = self
                .runtime
                .host_sources()?
                .inspect_project(&target, &selection, inspection, self.shutdown.child_token())
                .await;
            if store
                .authorize_source(caller, target.platform, action)
                .await?
                != target
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            scan?
        } else {
            self.capture_host_source(caller, &target, &selection, action)
                .await?
        };
        let result = store
            .change_selection(caller, target, stack, source, review)
            .await?;
        if review.is_some() {
            self.notifier.changed(stack, "updated");
        }
        Ok(result)
    }

    pub async fn unmanage_host(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        expected: i64,
        project: String,
    ) -> Result<(), StackError> {
        self.store
            .host_sources()?
            .unmanage(caller, stack, expected, project)
            .await?;
        self.notifier.changed(stack, "deleted");
        Ok(())
    }
}
