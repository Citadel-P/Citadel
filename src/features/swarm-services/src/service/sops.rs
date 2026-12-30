use super::*;
use crate::permissions::WriteSwarmServiceBindings;
use citadel_bindings::sops::{SopsSource, UploadReview};
use citadel_primitives::PermissionPolicy;

impl SwarmServiceService {
    async fn writable_sops_source(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> Result<SwarmService, SwarmServiceError> {
        let current = self.get(actor, administrator, id).await?;
        if !current
            .effective_permission
            .allows(WriteSwarmServiceBindings::REQUIREMENT)
        {
            return Err(SwarmServiceError::Forbidden);
        }
        Ok(current.resource)
    }

    pub async fn preview_sops(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        revision: Uuid,
    ) -> Result<(Uuid, String), SwarmServiceError> {
        let resource = self.writable_sops_source(actor, administrator, id).await?;
        let text =
            SwarmServiceSops::preview(resource.spec.sops.as_ref(), revision, self.bindings.sops()?)
                .map_err(SwarmServiceError::from_sops)?;
        Ok((resource.platform_id, text))
    }

    pub async fn review_sops(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        row_version: i64,
        credential: Uuid,
    ) -> Result<(Vec<String>, i64), SwarmServiceError> {
        let resource = self.writable_sops_source(actor, administrator, id).await?;
        if resource.row_version != row_version {
            return Err(SwarmServiceError::Conflict(
                "The Service changed. Reload and retry.".into(),
            ));
        }
        SwarmServiceSops::test_access(
            resource.spec.sops,
            credential,
            &resource.spec.environment,
            self.upload_review(actor, resource.platform_id)?,
        )
        .await
        .map_err(SwarmServiceError::from_sops)
    }

    pub(super) async fn prepare_sops(
        &self,
        actor: ActorId,
        platform: Uuid,
        spec: &mut SwarmServiceSpec,
        saved: Option<&SwarmServiceSops>,
    ) -> Result<(), SwarmServiceError> {
        let Some(file) = &mut spec.sops else {
            return Ok(());
        };
        file.prepare(
            saved,
            &spec.environment,
            self.upload_review(actor, platform)?,
        )
        .await
        .map_err(SwarmServiceError::from_sops)
    }

    fn upload_review(
        &self,
        actor: ActorId,
        platform: Uuid,
    ) -> Result<UploadReview<'_>, SwarmServiceError> {
        Ok(UploadReview {
            resolver: self.bindings.sops()?,
            actor,
            source: SopsSource::SwarmService(platform),
            slots: &self.review_slots,
            shutdown: &self.shutdown,
        })
    }
}
