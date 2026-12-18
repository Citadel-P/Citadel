use super::*;
use crate::persistence::postgres::credentials;
pub(super) async fn validate_credential(
    protector: Option<&dyn citadel_credentials::CredentialProtector>,
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Option<Uuid>,
    url: &str,
) -> Result<(), GitRepositoryError> {
    if url.trim().starts_with("file:") {
        return Err(GitRepositoryError::Validation(
            "Choose a remote Git repository URL.".into(),
        ));
    }
    let scope = if let Some(id) = id {
        credentials::authorize(
            tx,
            actor,
            id,
            1,
            citadel_primitives::SpecificPermission::Use as i32,
        )
        .await
        .map_err(|_| GitRepositoryError::NotFound)?;
        let (scope, revision) = credentials::scope(tx, id)
            .await
            .map_err(|_| GitRepositoryError::NotFound)?;
        if scope.method == citadel_credentials::Method::SshKey {
            citadel_credentials::git_remote(url, Some(&scope), None)
                .map_err(|e| GitRepositoryError::Validation(e.to_string()))?;
            // The SSH username lives only in the encrypted record. Check it
            // against the explicit login under the same lock as the association.
            let envelope =
                sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
                    .bind(id)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(storage)?;
            let sealed = citadel_credentials::SealedCredential {
                scope,
                revision,
                envelope,
            };
            let material = sealed
                .open(id, protector.ok_or(GitRepositoryError::Credential)?)
                .map_err(|_| GitRepositoryError::Credential)?;
            citadel_credentials::git_remote(url, Some(&sealed.scope), material.username.as_deref())
                .map_err(|e| GitRepositoryError::Validation(e.to_string()))?;
            return Ok(());
        }
        Some(scope)
    } else {
        None
    };
    citadel_credentials::git_remote(url, scope.as_ref(), None)
        .map_err(|e| GitRepositoryError::Validation(e.to_string()))?;
    Ok(())
}
pub(super) async fn association_event(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    old: Option<Uuid>,
    new: Option<Uuid>,
) -> Result<(), GitRepositoryError> {
    credentials::usage_event(tx, actor, old, new)
        .await
        .map_err(storage)
}
