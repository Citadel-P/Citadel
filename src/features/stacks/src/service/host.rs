use super::*;
use crate::{StackSource, host::*};

impl StackService {
    pub async fn host_roots(
        &self,
        caller: SourceCaller,
        platform: Uuid,
    ) -> Result<Vec<String>, StackError> {
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(caller, platform, SourceAction::Discover)
            .await?;
        let result = self
            .runtime
            .host_sources()?
            .roots(&target, self.shutdown.child_token())
            .await;
        let checked = store
            .authorize_source(caller, platform, SourceAction::Discover)
            .await?;
        if checked != target {
            return Err(StackError::ProjectIdentityChanged);
        }
        result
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
                !matches!(action, SourceAction::Review(_)),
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
        let id = store.preview_link(caller, target, source).await?;
        Ok(LinkPreview { id, binds })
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
        let id = store.link(caller, target, input, source, review).await?;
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
        let comparison = store.compare(caller, target, stack, source).await?;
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
            let state = match check.baseline.take() {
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
            if store.finish_observation(check, state).await? {
                self.notifier.changed(id, "updated");
            }
        }
        Ok(())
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
