//! One uploaded dotenv targets one container. Unlike Compose, there is no
//! project interpolation or mapping between services.
use super::*;
use crate::{DeploymentSops, permissions::WriteDeploymentBindings};
use citadel_bindings::sops::{SopsSource, UploadReview};
use citadel_primitives::PermissionPolicy;

impl DeploymentService {
    async fn writable_sops_source(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> Result<crate::Deployment, DeploymentError> {
        let current = self.get(actor, administrator, id).await?;
        if !current
            .effective_permission
            .allows(WriteDeploymentBindings::REQUIREMENT)
        {
            return Err(DeploymentError::Forbidden);
        }
        Ok(current.resource)
    }

    /// Return the original upload for the current revision, without opening the age credential.
    pub async fn preview_sops(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        revision: Uuid,
    ) -> Result<(Uuid, String), DeploymentError> {
        let resource = self.writable_sops_source(actor, administrator, id).await?;
        let text =
            DeploymentSops::preview(resource.spec.sops.as_ref(), revision, self.bindings.sops()?)
                .map_err(DeploymentError::from_sops)?;
        Ok((resource.platform_id, text))
    }

    pub async fn review_sops(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        row_version: i64,
        credential: Uuid,
    ) -> Result<(Vec<String>, i64), DeploymentError> {
        let resource = self.writable_sops_source(actor, administrator, id).await?;
        if resource.row_version != row_version {
            return Err(DeploymentError::Conflict(
                "The Deployment changed. Reload and retry.".into(),
            ));
        }
        DeploymentSops::test_access(
            resource.spec.sops,
            credential,
            resource
                .spec
                .environment_variables
                .as_deref()
                .unwrap_or_default(),
            self.upload_review(actor, resource.platform_id)?,
        )
        .await
        .map_err(DeploymentError::from_sops)
    }

    pub(super) async fn prepare_sops(
        &self,
        actor: ActorId,
        platform: Uuid,
        spec: &mut DeploymentSpec,
        saved: Option<&DeploymentSops>,
    ) -> Result<(), DeploymentError> {
        let Some(file) = &mut spec.sops else {
            return Ok(());
        };
        file.prepare(
            saved,
            spec.environment_variables.as_deref().unwrap_or_default(),
            self.upload_review(actor, platform)?,
        )
        .await
        .map_err(DeploymentError::from_sops)
    }

    fn upload_review(
        &self,
        actor: ActorId,
        platform: Uuid,
    ) -> Result<UploadReview<'_>, DeploymentError> {
        Ok(UploadReview {
            resolver: self.bindings.sops()?,
            actor,
            source: SopsSource::Deployment(platform),
            slots: &self.review_slots,
            shutdown: &self.shutdown,
        })
    }
}
