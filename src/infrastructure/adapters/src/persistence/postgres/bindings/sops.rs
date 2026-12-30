//! Keep age credential scope, material revision and installation checks
//! identical for workload file bindings. Never hold a transaction across I/O.
use super::secret_resolver::PostgresSecretValueResolver;
use crate::persistence::postgres::{
    authorization::effective_workload_permission, credentials,
    identity::authorization_cache::AuthorizationCache,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use citadel_bindings::secret_providers::FileDecryptionError;
use citadel_bindings::sops::{
    OpenedDocuments, SopsError as Error, SopsResolver, SopsSource, UploadedEnvironment,
    check_revision,
};
use citadel_credentials::{Method, Scope};
use citadel_primitives::{
    ActorId, PermissionLevel, PermissionPolicy, ResourceType, SpecificPermission,
};
use futures_util::future::BoxFuture;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

fn storage(error: sqlx::Error) -> Error {
    Error::Storage(error.to_string())
}

impl SopsResolver for PostgresSecretValueResolver {
    fn seal(&self, content: &str) -> Result<String, Error> {
        self.protector
            .protect(content.as_bytes())
            .map_err(|_| Error::Storage("Could not protect this encrypted file.".into()))
    }

    fn unseal(&self, sealed: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
        self.protector
            .unprotect(sealed)
            .map_err(|_| Error::Validation("Could not open this encrypted file.".into()))
    }

    fn open<'a>(
        &'a self,
        actor: Option<ActorId>,
        id: Uuid,
        scope: &'a SopsSource,
        documents: Vec<&'a [u8]>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<OpenedDocuments, Error>> {
        Box::pin(async move {
            let (decryptor, material, revision) = {
                let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
                let mut tx = self.pool.begin().await.map_err(storage)?;
                let (saved, revision) = credential(&mut tx, actor, id, scope).await?;
                let (decryptor, material) = self
                    .file_provider(&mut tx, id, &saved, revision)
                    .await
                    .map_err(|_| {
                        Error::Validation("The selected age credential is unavailable.".into())
                    })?;
                tx.commit().await.map_err(storage)?;
                (decryptor, material, revision)
            };
            let files = decryptor
                .decrypt(&material.secret, documents, cancel)
                .await
                .map_err(decryption_error)?;
            Ok((files, revision))
        })
    }

    fn verify<'a>(
        &'a self,
        actor: Option<ActorId>,
        id: Uuid,
        scope: &'a SopsSource,
        revision: i64,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let (_, current) = credential(&mut tx, actor, id, scope).await?;
            check_revision(Some(revision), current)?;
            tx.commit().await.map_err(storage)
        })
    }
}

fn decryption_error(error: FileDecryptionError) -> Error {
    match error {
        FileDecryptionError::Cancelled => Error::Cancelled,
        FileDecryptionError::Unavailable => Error::Validation(
            "SOPS is unavailable. An administrator can install or repair it in Instance → Tools."
                .into(),
        ),
        FileDecryptionError::Invalid => Error::Validation(
            "SOPS could not verify the file. Check its integrity and the selected age credential."
                .into(),
        ),
    }
}

async fn is_administrator(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
) -> Result<bool, Error> {
    sqlx::query_scalar(super::super::authorization::ENABLED_HUMAN_ADMINISTRATOR)
        .bind(actor.value())
        .bind(citadel_identity::ADMIN_ROLE_ID)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)
}

/// Fence all changes, including uploads and disconnections that require no
/// credential. The caller checks its workload-specific grants under this lock.
pub(in crate::persistence::postgres) async fn authorize_edit(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    platform: Uuid,
) -> Result<(), Error> {
    super::super::identity::users::repository::lock_identity_mutations(tx)
        .await
        .map_err(|error| Error::Storage(error.to_string()))?;
    if administrator {
        return is_administrator(tx, actor)
            .await?
            .then_some(())
            .ok_or(Error::Forbidden);
    }
    credentials::check_grant(
        tx,
        actor,
        ResourceType::Platform,
        platform,
        PermissionLevel::Read as i32,
        0,
    )
    .await
    .map_err(|_| Error::Forbidden)
}

/// Check the workload source independently of access to the selected credential.
/// The project identity is checked against the live Host selection on use.
async fn authorize_source(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    source: &SopsSource,
) -> Result<(), Error> {
    let (resource, id, table) = match source {
        SopsSource::Git(id) => (
            ResourceType::GitRepository,
            *id,
            "SELECT id FROM gitrepositories WHERE id=$1 FOR KEY SHARE",
        ),
        SopsSource::Deployment(id)
        | SopsSource::SwarmService(id)
        | SopsSource::WebEditor(id)
        | SopsSource::Host { platform: id, .. } => (
            ResourceType::Platform,
            *id,
            "SELECT id FROM platforms WHERE id=$1 FOR KEY SHARE",
        ),
    };
    let required =
        if matches!(source, SopsSource::Host { .. }) && !is_administrator(tx, actor).await? {
            SpecificPermission::ManageHostStackFiles as i32
        } else {
            0
        };
    credentials::check_grant(
        tx,
        actor,
        resource,
        id,
        PermissionLevel::Read as i32,
        required,
    )
    .await
    .map_err(|_| Error::Forbidden)?;
    sqlx::query(table)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| Error::Forbidden)?
        .ok_or(Error::Forbidden)?;
    Ok(())
}

// Never broaden an existing restriction sealed into a stored key.
fn accepts_source(saved: &Scope, source: &SopsSource) -> bool {
    if saved.method != Method::SopsAge
        || matches!(source, SopsSource::Host { target, .. } if target.is_empty())
    {
        return false;
    }
    saved.destination.is_empty()
        || saved.destination
            == match source {
                SopsSource::Git(id) => format!("git:{id}"),
                SopsSource::Deployment(_) | SopsSource::SwarmService(_) => return false,
                SopsSource::WebEditor(id) => format!("web:{id}"),
                SopsSource::Host { platform, target } => format!("host:{platform}:{target}"),
            }
}

async fn credential(
    tx: &mut Transaction<'_, Postgres>,
    actor: Option<ActorId>,
    id: Uuid,
    scope: &SopsSource,
) -> Result<(Scope, i64), Error> {
    if let Some(actor) = actor {
        authorize_source(tx, actor, scope).await?;
        credentials::authorize_use(tx, actor, id, PermissionLevel::Execute)
            .await
            .map_err(|_| Error::Forbidden)?;
    }
    // FOR SHARE fences both deletion and rotation through the final reference write.
    let (saved, revision) = credentials::scope(tx, id)
        .await
        .map_err(|_| Error::Forbidden)?;
    if !accepts_source(&saved, scope) {
        return Err(Error::Forbidden);
    }
    Ok((saved, revision))
}

pub(in crate::persistence::postgres) async fn authorize_binding(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    source: &SopsSource,
    id: Uuid,
    revision: Option<i64>,
    rollback: bool,
) -> Result<(), Error> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared(23807303)")
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    if !crate::external::sops::installed().await {
        return Err(Error::Validation(
            "Install SOPS to connect protected files.".into(),
        ));
    }
    let (_, current) = credential(tx, Some(actor), id, source).await?;
    if !rollback {
        check_revision(revision, current)?;
    }
    Ok(())
}

/// Recheck the file grant and credential revision after any external access
/// test, inside the transaction that changes the saved association.
pub(in crate::persistence::postgres) async fn associate_upload(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    source: SopsSource,
    previous: Option<(Uuid, Option<&UploadedEnvironment>)>,
    new: Option<&UploadedEnvironment>,
) -> Result<(), Error> {
    let old = previous.and_then(|(_, file)| file);
    if old == new {
        return Ok(());
    }

    let (platform, grant) = match source {
        SopsSource::Deployment(id) => (
            id,
            citadel_deployments::permissions::WriteDeploymentBindings::REQUIREMENT,
        ),
        SopsSource::SwarmService(id) => (
            id,
            citadel_swarm_services::permissions::WriteSwarmServiceBindings::REQUIREMENT,
        ),
        _ => return Err(Error::Forbidden),
    };
    authorize_edit(tx, actor, administrator, platform).await?;
    if !administrator
        && !effective_workload_permission(
            tx,
            actor,
            grant.resource_type as i32,
            previous.map(|(id, _)| id),
        )
        .await
        .map_err(Error::Storage)?
        .allows(grant)
    {
        return Err(Error::Forbidden);
    }
    if let Some(file) = new {
        if file.sealed.is_empty() || file.revision.is_empty() {
            return Err(Error::Validation(
                "Upload an encrypted environment file.".into(),
            ));
        }
        if let Some(id) = file.credential_id {
            authorize_binding(tx, actor, &source, id, file.material_revision, false).await?;
        }
    }
    credentials::usage_event(
        tx,
        actor,
        old.and_then(|file| file.credential_id),
        new.and_then(|file| file.credential_id),
    )
    .await
    .map_err(|_| Error::Storage("Could not record SOPS credential usage.".into()))
}

pub(in crate::persistence::postgres) fn activity_spec(mut spec: Value) -> Value {
    // Activity readers may lack Resource Bindings. Show changes without
    // publishing the file name or linking a credential across workloads.
    if let Some(file) = spec.get_mut("Sops") {
        let revision = file["Revision"].as_str().unwrap_or_default();
        let binding = file["CredentialId"].as_str().map(|id| {
            let material = file["MaterialRevision"].as_i64().unwrap_or_default();
            URL_SAFE_NO_PAD.encode(Sha256::digest(format!("{revision}:{id}:{material}")))
        });
        *file = serde_json::json!({
            "Revision": revision,
            "Connected": binding.is_some(),
            "BindingRevision": binding,
        });
    }
    spec
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reusable_age_keys_preserve_restrictions_on_existing_credentials() {
        let git = SopsSource::Git(Uuid::now_v7());
        let platform = Uuid::now_v7();
        let web = SopsSource::WebEditor(platform);
        let mut saved = Scope {
            method: Method::SopsAge,
            destination: String::new(),
            project: None,
            environment: None,
            config: None,
            mount_path: None,
        };
        assert!(accepts_source(&saved, &git));
        assert!(accepts_source(&saved, &web));
        assert!(accepts_source(&saved, &SopsSource::Deployment(platform)));
        assert!(accepts_source(&saved, &SopsSource::SwarmService(platform)));
        assert!(!accepts_source(
            &saved,
            &SopsSource::Host {
                platform,
                target: String::new()
            }
        ));
        saved.destination = format!("host:{platform}:node:1");
        assert!(accepts_source(
            &saved,
            &SopsSource::Host {
                platform,
                target: "node:1".into()
            }
        ));
        assert!(!accepts_source(
            &saved,
            &SopsSource::Host {
                platform,
                target: "node:2".into()
            }
        ));
        saved.destination = format!("web:{platform}");
        assert!(accepts_source(&saved, &web));
        assert!(!accepts_source(&saved, &git));
        assert!(!accepts_source(&saved, &SopsSource::Deployment(platform)));
        assert!(!accepts_source(&saved, &SopsSource::SwarmService(platform)));
        saved.method = Method::Doppler;
        assert!(!accepts_source(&saved, &web));
    }
}
