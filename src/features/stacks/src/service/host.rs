use super::*;
use crate::{StackSource, host::*};

impl StackService {
    pub async fn host_roots(
        &self,
        caller: SourceCaller,
        platform: Uuid,
    ) -> Result<HostDirectories, StackError> {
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
        Ok(HostDirectories {
            roots: result?,
            managed: if caller.administrator {
                target.directories
            } else {
                vec![]
            },
        })
    }

    pub async fn change_host_directory(
        &self,
        caller: SourceCaller,
        platform: Uuid,
        change: DirectoryChange,
    ) -> Result<(), StackError> {
        if !caller.administrator {
            return Err(StackError::Forbidden);
        }
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Link)
            .await?;
        let path = match change {
            DirectoryChange::Remove(id) => {
                let directory = target
                    .directories
                    .iter()
                    .find(|d| d.approval == id)
                    .cloned()
                    .ok_or(StackError::NotFound)?;
                return store
                    .change_directory(caller, target, directory, true)
                    .await;
            }
            DirectoryChange::Add(path) => path,
        };
        let path = path.trim_end_matches('/');
        if !path.strip_prefix('/').is_some_and(valid_selector) {
            return Err(validation(
                "Enter an absolute path to the parent directory of your Compose projects.",
            ));
        }
        if target.directories.iter().any(|d| d.path == path) {
            return Err(StackError::Conflict(
                "This directory has already been added.".into(),
            ));
        }
        let runtime = self.runtime.host_sources()?;
        let roots = runtime
            .root_details(&target, self.shutdown.child_token())
            .await?;
        let ids = roots
            .iter()
            .map(|r| &r.id)
            .chain(target.directories.iter().map(|d| &d.id))
            .collect::<BTreeSet<_>>();
        if ids.len() >= 32 {
            return Err(validation("A platform can have up to 32 Host directories."));
        }
        let id = (1..=32)
            .map(|n| {
                if n == 1 {
                    "apps".to_owned()
                } else {
                    format!("apps-{n}")
                }
            })
            .find(|id| !ids.contains(id))
            .ok_or(StackError::Forbidden)?;
        let mut directory = HostDirectory {
            approval: Uuid::now_v7(),
            id,
            path: path.into(),
            identity: None,
        };
        let mut proposed = target.clone();
        proposed.directories.push(directory.clone());
        let checked = runtime
            .root_details(&proposed, self.shutdown.child_token())
            .await?;
        let identity = checked.into_iter().find(|r| r.id == directory.id && !r.writable)
            .and_then(|r| r.identity)
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or_else(|| validation("Cannot verify this directory. Choose an existing, readable project folder outside protected storage and other configured directories."))?;
        directory.identity = Some(identity);
        store
            .change_directory(caller, target, directory, false)
            .await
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
                matches!(action, SourceAction::Discover | SourceAction::Link),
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
    ) -> Result<LinkPreview, StackError> {
        selection.validate()?;
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Discover)
            .await?;
        let source = self
            .capture_host_source(caller, &target, &selection, SourceAction::Discover)
            .await?;
        let binds = source.binds.clone();
        let suggested_name = source.suggested_name();
        let id = store.preview_link(caller, target, source, false).await?;
        Ok(LinkPreview {
            id,
            binds,
            suggested_name,
        })
    }

    pub async fn link_host(
        &self,
        caller: SourceCaller,
        review: Uuid,
        mut input: CreateStack,
    ) -> Result<citadel_primitives::AuthorizedResource<crate::Stack>, StackError> {
        normalize_name(&mut input.name)?;
        normalize_description(&mut input.description)?;
        input.tag_ids = normalize_tags(&input.tag_ids);
        let StackSpec::Host(selection) = &input.spec else {
            return Err(validation("A Host selection is required."));
        };
        if input.stack_source != StackSource::Host
            || input.duplicate_source.is_some()
            || input.drift_policy.is_some()
            || input.tag_ids.len() > 100
        {
            return Err(validation(
                "Host links cannot copy resources or enable automation.",
            ));
        }
        selection.validate()?;
        input.drift_policy = Some(
            crate::StackDriftPolicy {
                mode: crate::StackDriftMode::Disabled,
                ..Default::default()
            }
            .normalized(),
        );
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, input.platform_id, SourceAction::Link)
            .await?;
        let source = self
            .capture_host_source(caller, &target, selection, SourceAction::Link)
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
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        let Some(StackSpec::Host(selection)) = &current.spec else {
            return Err(StackError::NotFound);
        };
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(
                caller,
                current.platform_id.ok_or(StackError::NotFound)?,
                SourceAction::Review(stack),
            )
            .await?;
        let source = self
            .capture_host_source(caller, &target, selection, SourceAction::Review(stack))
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
                let current = self
                    .store
                    .get_authorized(caller.actor, caller.administrator, stack)
                    .await?;
                if !matches!(&current.spec,Some(StackSpec::Host(s)) if s == selection)
                    || current.platform_id != Some(target.platform)
                {
                    return Err(StackError::ProjectIdentityChanged);
                }
                let source = self
                    .capture_host_source(caller, &fresh, selection, SourceAction::Review(stack))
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
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        let Some(StackSpec::Host(prior)) = &current.spec else {
            return Err(StackError::NotFound);
        };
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
        let target = store
            .authorize_source(
                caller,
                current.platform_id.ok_or(StackError::NotFound)?,
                action,
            )
            .await?;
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
