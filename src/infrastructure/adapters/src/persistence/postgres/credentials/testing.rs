use super::{
    super::identity::authorization_cache::AuthorizationCache,
    PostgresCredentialRepository,
    access::{authorize, authorize_attachment, event},
    repository::storage,
};
use citadel_credentials::{CredentialError as Error, CredentialTest, Method};
use citadel_primitives::{ActorId, PermissionLevel, ResourceType, SpecificPermission};
use uuid::Uuid;

impl PostgresCredentialRepository {
    // Both transactions lock the target before the login, as attachment does.
    // No fence, database connection or row lock survives the provider request.
    pub(super) async fn test_snapshot(
        &self,
        actor: ActorId,
        credential_id: Uuid,
        method: Method,
        target_id: Uuid,
        completion: Option<(CredentialTest, bool)>,
    ) -> Result<CredentialTest, Error> {
        let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
        let mut tx = self.pool.begin().await.map_err(storage)?;
        authorize(
            &mut tx,
            actor,
            credential_id,
            PermissionLevel::Read as i32,
            SpecificPermission::Use as i32,
        )
        .await?;
        let (target, query) = match method {
            Method::Basic | Method::Token | Method::SshKey => (
                ResourceType::GitRepository,
                "SELECT rowversion,associationversion FROM gitrepositories WHERE id=$1 AND credentialid=$2 FOR SHARE",
            ),
            _ => (
                ResourceType::Registry,
                "SELECT rowversion,associationversion FROM registries WHERE id=$1 AND credentialid=$2 AND status<>'Disabled' FOR SHARE",
            ),
        };
        authorize_attachment(&mut tx, actor, target, target_id).await?;
        let changed = || Error::Conflict("Credential or target changed. Reload and retry.".into());
        let (target_version, association_version) = sqlx::query_as(query)
            .bind(target_id)
            .bind(credential_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or_else(changed)?;
        let (name, material_revision) = sqlx::query_as(
            "SELECT name,materialrevision FROM credentials WHERE id=$1 AND method=$2 FOR SHARE",
        )
        .bind(credential_id)
        .bind(method.name())
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?
        .ok_or_else(changed)?;
        let current = CredentialTest {
            actor,
            credential_id,
            method,
            target_id,
            material_revision,
            target_version,
            association_version,
        };
        if let Some((expected, success)) = completion {
            if current != expected {
                return Err(changed());
            }
            event(
                &mut tx,
                actor,
                credential_id,
                name,
                if success {
                    "Read succeeded"
                } else {
                    "Read failed"
                },
            )
            .await?;
        }
        tx.commit().await.map_err(storage)?;
        Ok(current)
    }
}
