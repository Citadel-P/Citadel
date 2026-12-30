use super::*;
use citadel_primitives::{AuthorizedResource, PermissionPolicy};
impl SwarmServiceService {
    pub async fn create(
        &self,
        actor_id: ActorId,
        administrator: bool,
        mut input: CreateSwarmService,
    ) -> Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError> {
        if input.duplicate_source.as_ref().is_some_and(|source| {
            source.resource_type != "SwarmService" || source.resource_id.is_nil()
        }) {
            return Err(validation("Duplicate source must be a Swarm Service."));
        }
        normalize_name(&mut input.name)?;
        normalize_description(&mut input.description)?;
        if input.platform_id.is_nil() {
            return Err(validation("A Platform must be selected."));
        }
        if input.tag_ids.len() > 100 {
            return Err(validation("A Service cannot contain more than 100 Tags."));
        }
        input.tag_ids = unique_ids(&input.tag_ids);
        input.spec = input.spec.for_create();
        if input.duplicate_source.is_some() {
            input.spec.validate_duplicate()?;
        }
        input.spec.validate()?;
        self.prepare_sops(actor_id, input.platform_id, &mut input.spec, None)
            .await?;
        let created = self.store.create(actor_id, administrator, &input).await?;
        self.notifier.changed(created.id, "created");
        Ok(created)
    }

    pub async fn update(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        input: UpdateSwarmService,
    ) -> Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError> {
        let replace_sops = input.spec.sops.is_some();
        self.update_with_sops(actor_id, administrator, id, input, replace_sops)
            .await
    }

    pub async fn update_with_sops(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        mut input: UpdateSwarmService,
        replace_sops: bool,
    ) -> Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError> {
        let current = self
            .store
            .get_authorized(actor_id, administrator, id)
            .await?;
        if replace_sops
            && !current
                .effective_permission
                .allows(crate::permissions::WriteSwarmServiceBindings::REQUIREMENT)
        {
            return Err(SwarmServiceError::Forbidden);
        }
        if input.row_version != current.row_version {
            return Err(SwarmServiceError::Conflict(
                "The Service changed. Reload and retry.".into(),
            ));
        }
        // A writer without private binding access can still save ordinary settings.
        // Only an explicit null from an authorized actor disconnects and removes the file.
        if !replace_sops {
            input.spec.sops.clone_from(&current.spec.sops);
        }
        // Full specification updates never require reading back the saved credential.
        // Removing the webhook (null) clears it; an empty supplied secret is deliberate.
        if let Some(webhook) = &mut input.spec.webhook
            && webhook.secret.is_none()
        {
            webhook.secret = current
                .spec
                .webhook
                .as_ref()
                .and_then(|saved| saved.secret.clone());
        }
        input.spec.validate()?;
        if current.is_adopted
            && input.spec.update_behavior == crate::UpdateBehavior::AutoDeploy
            && current.spec.update_behavior != crate::UpdateBehavior::AutoDeploy
        {
            return Err(validation(
                "Choose Notify only until the first successful Service Apply.",
            ));
        }
        if current.spec.scheduling_mode != input.spec.scheduling_mode
            && current.applied_image_digest.is_some()
            && !current.is_adopted
        {
            return Err(validation(
                "Service scheduling mode cannot change after the first successful Apply.",
            ));
        }
        if replace_sops {
            self.prepare_sops(
                actor_id,
                current.platform_id,
                &mut input.spec,
                current.spec.sops.as_ref(),
            )
            .await?;
        }
        let updated = self
            .store
            .update(actor_id, administrator, id, &input)
            .await?;
        self.notifier.changed(id, "updated");
        Ok(updated)
    }

    pub async fn update_description(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        description: Option<&str>,
    ) -> Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError> {
        if id.is_nil() || description.is_some_and(|v| v.chars().count() > 600) {
            return Err(SwarmServiceError::Validation(
                "A valid Service id and a description of at most 600 characters are required."
                    .into(),
            ));
        }
        let updated = self
            .store
            .update_description(actor_id, administrator, id, description)
            .await?;
        self.notifier.changed(id, "updated");
        Ok(updated)
    }

    pub async fn rename(
        &self,
        actor_id: ActorId,
        administrator: bool,
        mut input: RenameSwarmService,
    ) -> Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError> {
        normalize_name(&mut input.name)?;
        let updated = self.store.rename(actor_id, administrator, &input).await?;
        self.notifier.changed(input.id, "renamed");
        Ok(updated)
    }
    pub fn scale(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        replicas: i32,
    ) -> mpsc::Receiver<SwarmServiceProgressItem> {
        self.run_operation(
            actor_id,
            administrator,
            id,
            ServiceOperationKind::Scale,
            Some(replicas),
        )
    }
    pub fn force_update(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> mpsc::Receiver<SwarmServiceProgressItem> {
        self.run_operation(
            actor_id,
            administrator,
            id,
            ServiceOperationKind::ForceUpdate,
            None,
        )
    }
}
