use super::*;
use crate::host::*;

impl StackService {
    // Writers with open descriptors may change a displaced file long after
    // exchange. Check the original inode on the same executor before another
    // mutation, as well as during the leased refresh. Never replay a save.
    pub(super) async fn check_host_receipts(
        &self,
        stack: Uuid,
        target: &Target,
    ) -> Result<(), StackError> {
        let generation = target
            .link
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?
            .generation;
        let store = self.store.host_sources()?;
        let files = store.receipts(generation).await?;
        if files.is_empty() {
            return Ok(());
        }
        if let Some(claim) = self
            .runtime
            .host_sources()?
            .check_receipts(target, files, self.shutdown.child_token())
            .await?
        {
            store.changed_receipt(generation, claim).await?;
            self.notifier.changed(stack, "updated");
            return Err(StackError::Conflict("A displaced Compose file changed after saving. Review the saved operation before continuing.".into()));
        }
        Ok(())
    }

    async fn read_host_file(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        file: Uuid,
        candidate: Option<String>,
    ) -> Result<(Target, EditedFile), StackError> {
        require_integration()?;
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        let Some(StackSpec::Host(selection)) = &current.spec else {
            return Err(StackError::NotFound);
        };
        let platform = current.platform_id.ok_or(StackError::NotFound)?;
        let store = self.store.host_sources()?;
        let action = if candidate.is_some() {
            SourceAction::Save(stack)
        } else {
            SourceAction::Reveal(stack)
        };
        let target = store.authorize_source(caller, platform, action).await?;
        let (approved, pending) = store
            .editor_selection(caller, stack, target.clone())
            .await?;
        if approved.as_ref() != Some(selection) || pending.is_some() {
            return Err(StackError::ProjectIdentityChanged);
        }
        if candidate.is_some() {
            self.check_host_receipts(stack, &target).await?;
        }
        let link = target
            .link
            .clone()
            .ok_or(StackError::ProjectIdentityChanged)?;
        let index = selection
            .compose_paths
            .iter()
            .position(|path| link.file_id(path) == file)
            .ok_or(StackError::NotFound)?;
        let request = EditRequest {
            selection: selection.clone(),
            link,
            index,
            candidate,
        };
        let result = self
            .runtime
            .host_sources()?
            .edit(&target, request, self.shutdown.child_token())
            .await;
        if store.authorize_source(caller, platform, action).await? != target {
            return Err(StackError::ProjectIdentityChanged);
        }
        let edit = result?;
        if edit.original.input.path != selection.compose_paths[index]
            || edit.original.input.role != "compose"
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok((target, edit))
    }

    pub async fn selected_documents(
        &self,
        caller: SourceCaller,
        stack: Uuid,
    ) -> Result<(Vec<(Uuid, String)>, Option<Uuid>), StackError> {
        require_integration()?;
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        if !matches!(current.spec, Some(StackSpec::Host(_))) {
            return Err(StackError::NotFound);
        }
        let target = self
            .store
            .host_sources()?
            .authorize_source(
                caller,
                current.platform_id.ok_or(StackError::NotFound)?,
                SourceAction::Reveal(stack),
            )
            .await?;
        let (selection, pending) = self
            .store
            .host_sources()?
            .editor_selection(caller, stack, target.clone())
            .await?;
        let link = target.link.ok_or(StackError::ProjectIdentityChanged)?;
        Ok((
            selection
                .into_iter()
                .flat_map(|selection| selection.compose_paths)
                .map(|path| (link.file_id(&path), path))
                .collect(),
            pending,
        ))
    }

    pub async fn open_host_file(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        file: Uuid,
    ) -> Result<FileView, StackError> {
        let (target, edit) = self.read_host_file(caller, stack, file, None).await?;
        self.store
            .host_sources()?
            .open_file(caller, target, stack, file, edit.original)
            .await
    }

    pub async fn host_save_status(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        operation: Uuid,
    ) -> Result<SaveReview, StackError> {
        self.store
            .host_sources()?
            .save_status(caller, stack, operation, None)
            .await?
            .ok_or(StackError::NotFound)
    }
    pub async fn resolve_host_save(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        operation: Uuid,
        review: Option<Uuid>,
    ) -> Result<SaveReview, StackError> {
        require_integration()?;
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        if !matches!(current.spec, Some(StackSpec::Host(_))) {
            return Err(StackError::Forbidden);
        }
        let store = self.store.host_sources()?;
        let target = store
            .authorize_source(
                caller,
                current.platform_id.ok_or(StackError::NotFound)?,
                SourceAction::Save(stack),
            )
            .await?;
        let request = store
            .recovery_request(caller, target.clone(), stack, operation)
            .await?;
        let observation = self
            .runtime
            .host_sources()?
            .recover_save(&target, request, self.shutdown.child_token())
            .await?;
        let result = store
            .resolve_save(caller, target, stack, operation, review, observation)
            .await?;
        if result.status == SaveStatus::Resolved {
            self.notifier.changed(stack, "updated");
        }
        Ok(result)
    }
    pub async fn save_host_file(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        payload: SaveFile,
    ) -> Result<SaveReview, StackError> {
        let operation = payload.operation;
        if payload.contents.len() > 4 * 1024 * 1024
            || payload.contents.contains('\0')
            || operation.is_nil()
            || payload.guard.is_nil()
        {
            return Err(validation("Invalid Host save request."));
        }
        let host = self.store.host_sources()?;
        if let Some(result) = host
            .save_status(caller, stack, operation, Some(&payload))
            .await?
        {
            return Ok(result);
        }
        let (target, edit) = self
            .read_host_file(caller, stack, payload.file, Some(payload.contents.clone()))
            .await?;
        let permit = self
            .operations
            .clone()
            .try_acquire_owned()
            .map_err(|_| StackError::Conflict("Another Stack operation is running.".into()))?;
        let store = self.store.clone();
        let runtime = self.runtime.clone();
        let notifier = self.notifier.clone();
        let cancel = self.shutdown.child_token();
        let (tx, rx) = tokio::sync::oneshot::channel();
        // Keep ownership through both claim and settlement. Dropping the
        // response must never strand a claimed exchange or replay it.
        if !self.tasks.spawn(
            "stack.host.save",
            Box::pin(async move {
                let _slot = permit;
                let result = async {
                    let host = store.host_sources()?;
                    let runtime = runtime.host_sources()?;
                    match host.save_file(caller, target, stack, payload, edit).await? {
                        SaveResult::Status(result) => Ok(result),
                        SaveResult::Claim(claim) => {
                            let status = match host.save_permit(&claim).await {
                                Ok(permit) => runtime
                                    .save(&claim, permit, cancel)
                                    .await
                                    .unwrap_or(SaveStatus::Unknown),
                                Err(_) => SaveStatus::Rejected,
                            };
                            host.settle_save(&claim, status).await?;
                            notifier.changed(stack, "updated");
                            host.save_status(caller, stack, operation, None)
                                .await?
                                .ok_or(StackError::NotFound)
                        }
                    }
                }
                .await;
                let _ = tx.send(result);
                Ok(())
            }),
        ) {
            return Err(StackError::Cancelled);
        }
        rx.await.map_err(|_| StackError::Cancelled)?
    }
}
