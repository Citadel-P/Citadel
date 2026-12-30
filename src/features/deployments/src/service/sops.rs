//! One uploaded dotenv targets one container. Unlike Compose, there is no
//! project interpolation or mapping between services.
use super::*;
use crate::{DeploymentSops, permissions::WriteDeploymentBindings};
use citadel_bindings::sops::{SopsSource, check_revision};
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
        let current = self.writable_sops_source(actor, administrator, id).await?;
        let file = current
            .spec
            .sops
            .filter(|file| file.revision == revision.to_string())
            .ok_or_else(|| {
                DeploymentError::Conflict("The encrypted file changed. Reload and retry.".into())
            })?;
        let bytes = self
            .bindings
            .sops()?
            .unseal(&file.sealed)
            .map_err(DeploymentError::from_sops)?;
        citadel_primitives::sops::inspect(&bytes)
            .map_err(|message| DeploymentError::Validation(message.into()))?;
        let text = std::str::from_utf8(&bytes).map_err(|_| {
            DeploymentError::Validation("Invalid encrypted environment file.".into())
        })?;
        Ok((current.platform_id, text.to_owned()))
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
        let mut file = resource.spec.sops.ok_or_else(|| {
            DeploymentError::Validation("Save an encrypted environment file first.".into())
        })?;
        file.credential_id = Some(credential);
        self.test_file(
            actor,
            resource.platform_id,
            &file,
            resource
                .spec
                .environment_variables
                .as_deref()
                .unwrap_or_default(),
        )
        .await
    }

    async fn test_file(
        &self,
        actor: ActorId,
        platform: Uuid,
        file: &DeploymentSops,
        configured: &[String],
    ) -> Result<(Vec<String>, i64), DeploymentError> {
        let _permit = tokio::select! {
            () = self.shutdown.cancelled() => return Err(DeploymentError::Cancelled),
            p = self.review_slots.acquire() => p.map_err(|_| DeploymentError::Cancelled)?,
        };
        let cancel = self.shutdown.child_token();
        let _guard = cancel.clone().drop_guard();
        let environment = file
            .resolve(
                self.bindings.sops()?,
                Some(actor),
                SopsSource::Deployment(platform),
                configured,
                &cancel,
            )
            .await
            .map_err(DeploymentError::from_sops)?;
        Ok((environment.names(), environment.evidence.revision))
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
        if let Some(expected) = file
            .prepare(saved, self.bindings.sops()?)
            .map_err(DeploymentError::from_sops)?
        {
            let (_, revision) = self
                .test_file(
                    actor,
                    platform,
                    file,
                    spec.environment_variables.as_deref().unwrap_or_default(),
                )
                .await?;
            check_revision(Some(expected), revision).map_err(DeploymentError::from_sops)?;
        }
        Ok(())
    }
}
