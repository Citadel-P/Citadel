use super::*;
use citadel_primitives::AuthorizedResource;
impl StackService {
    // Editor discovery, credential tests and import previews can run in
    // bursts. Keep them bounded without reserving deployment slots.
    pub(super) async fn reserve_review_capacity(
        &self,
    ) -> Result<tokio::sync::SemaphorePermit<'_>, StackError> {
        tokio::select! {
            biased;
            () = self.shutdown.cancelled() => Err(StackError::Cancelled),
            permit = self.source_reviews.acquire() => permit.map_err(|_| StackError::Cancelled),
        }
    }

    pub async fn list(
        &self,
        actor: ActorId,
        administrator: bool,
        filter: &StackFilter,
    ) -> Result<Vec<AuthorizedResource<crate::Stack>>, StackError> {
        self.store
            .list_authorized(actor, administrator, filter)
            .await
    }

    pub async fn get(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        self.store.get_authorized(actor, administrator, id).await
    }

    pub async fn files(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        request: crate::files::FileRequest,
    ) -> Result<Vec<crate::files::StackFile>, StackError> {
        self.store.files(actor, administrator, id, request).await
    }
    pub async fn get_config(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> Result<StackConfig, StackError> {
        self.get(actor, administrator, id).await.map(Into::into)
    }

    pub async fn activity_files(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        query: crate::files::ActivityFilesQuery,
    ) -> Result<Vec<crate::files::FileComparison>, StackError> {
        self.store
            .activity_files(actor, administrator, id, query)
            .await
    }

    pub async fn release_files(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        query: crate::host::ReleaseFilesQuery,
    ) -> Result<Vec<crate::files::FileComparison>, StackError> {
        self.store
            .release_files(actor, administrator, id, query)
            .await
    }

    pub async fn releases(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> Result<Vec<StackRelease>, StackError> {
        self.store.releases(actor, administrator, id).await
    }

    pub async fn duplicate_draft(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> Result<crate::StackDuplicateDraft, StackError> {
        let stack = self.store.get_authorized(actor, administrator, id).await?;
        let spec = stack
            .spec
            .clone()
            .ok_or(StackError::NotFound)?
            .for_duplicate();
        Ok(crate::StackDuplicateDraft {
            draft: crate::StackDraft {
                name: format!("{} Copy", stack.name.chars().take(95).collect::<String>()),
                platform_id: stack.platform_id.ok_or(StackError::NotFound)?,
                description: stack.description.clone(),
                stack_source: stack.stack_source,
                spec,
                drift_policy: stack.drift_policy.clone().without_repairs(),
                tag_ids: stack.tags.iter().map(|tag| tag.id).collect(),
                source_id: stack.id,
                source_name: stack.name.clone(),
            },
            warnings: Vec::new(),
        })
    }
}
