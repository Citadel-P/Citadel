//! Scope and permission checks for Stack references to sealed age credentials.
use super::*;
use crate::persistence::postgres::{
    bindings::secret_resolver::PostgresSecretValueResolver, credentials,
    identity::authorization_cache::AuthorizationCache,
};
use citadel_bindings::secret_providers::FileDecryptionError;
use citadel_credentials::{Method, Scope};
use citadel_primitives::{PermissionLevel, ResourceType, SpecificPermission};
use citadel_stacks::sops::{OpenedDocuments, SopsResolver, SopsSource};
use tokio_util::sync::CancellationToken;

impl SopsResolver for PostgresSecretValueResolver {
    fn open<'a>(
        &'a self,
        actor: Option<ActorId>,
        id: Uuid,
        scope: &'a SopsSource,
        documents: Vec<&'a [u8]>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<OpenedDocuments, StackError>> {
        Box::pin(async move {
            let (decryptor, material, revision) = {
                let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
                let mut tx = self.pool.begin().await.map_err(storage)?;
                let (saved, revision) = credential(&mut tx, actor, id, scope).await?;
                let (decryptor, material) = self
                    .file_provider(&mut tx, id, &saved, revision)
                    .await
                    .map_err(|_| {
                        StackError::Validation("The selected age credential is unavailable.".into())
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
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let (_, current) = credential(&mut tx, actor, id, scope).await?;
            check_revision(Some(revision), current)?;
            tx.commit().await.map_err(storage)
        })
    }
}

fn decryption_error(error: FileDecryptionError) -> StackError {
    match error {
        FileDecryptionError::Cancelled => StackError::Cancelled,
        FileDecryptionError::Unavailable => StackError::Validation(
            "SOPS is unavailable. An administrator can install or repair it in Instance → Tools."
                .into(),
        ),
        FileDecryptionError::Invalid => StackError::Validation(
            "SOPS could not verify the file. Check its integrity and the selected age credential."
                .into(),
        ),
    }
}

fn check_revision(expected: Option<i64>, current: i64) -> Result<(), StackError> {
    if expected != Some(current) {
        return Err(StackError::Conflict(
            "The age credential changed. Test access again.".into(),
        ));
    }
    Ok(())
}

/// Check the Stack source independently of access to the selected credential.
/// The project identity is checked against the live Host selection on use.
async fn authorize_source(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    source: &SopsSource,
) -> Result<(), StackError> {
    let (resource, id, table) = match source {
        SopsSource::Git(id) => (
            ResourceType::GitRepository,
            *id,
            "SELECT id FROM gitrepositories WHERE id=$1 FOR KEY SHARE",
        ),
        SopsSource::WebEditor(id) | SopsSource::Host { platform: id, .. } => (
            ResourceType::Platform,
            *id,
            "SELECT id FROM platforms WHERE id=$1 FOR KEY SHARE",
        ),
    };
    let required = if matches!(source, SopsSource::Host { .. })
        && !sqlx::query_scalar::<_, bool>(super::super::authorization::ENABLED_HUMAN_ADMINISTRATOR)
            .bind(actor.value())
            .bind(citadel_identity::ADMIN_ROLE_ID)
            .fetch_one(&mut **tx)
            .await
            .map_err(|_| StackError::Forbidden)?
    {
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
    .map_err(|_| StackError::Forbidden)?;
    sqlx::query(table)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| StackError::Forbidden)?
        .ok_or(StackError::Forbidden)?;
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
                SopsSource::WebEditor(id) => format!("web:{id}"),
                SopsSource::Host { platform, target } => format!("host:{platform}:{target}"),
            }
}

async fn credential(
    tx: &mut Transaction<'_, Postgres>,
    actor: Option<ActorId>,
    id: Uuid,
    scope: &SopsSource,
) -> Result<(Scope, i64), StackError> {
    if let Some(actor) = actor {
        authorize_source(tx, actor, scope).await?;
        credentials::authorize_use(tx, actor, id, PermissionLevel::Execute)
            .await
            .map_err(|_| StackError::Forbidden)?;
    }
    // FOR SHARE fences both deletion and rotation through the final reference write.
    let (saved, revision) = credentials::scope(tx, id)
        .await
        .map_err(|_| StackError::Forbidden)?;
    if !accepts_source(&saved, scope) {
        return Err(StackError::Forbidden);
    }
    Ok((saved, revision))
}

fn keeps_approval(
    prior: &StackSpec,
    from: Uuid,
    next: &StackSpec,
    platform: Uuid,
    rollback: bool,
) -> Result<bool, StackError> {
    Ok(prior.common().sops == next.common().sops
        && from == platform
        && prior.sops_source(from)? == next.sops_source(platform)?
        && (rollback || !prior.sops_inputs_changed(next)))
}

/// Ordinary settings changes keep the existing association. Only new protected
/// uses require the actor to re-authorize access to the private material.
pub(super) async fn associate(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    previous: Option<(Uuid, Uuid, &StackSpec)>,
    platform: Uuid,
    next: &StackSpec,
    rollback: bool,
) -> Result<(), StackError> {
    let old = previous.and_then(|(_, _, s)| s.common().sops.as_ref());
    let new = next.common().sops.as_ref();
    if old.is_none() && new.is_none() {
        return Ok(());
    }
    if let Some((_, prior_platform, prior)) = previous
        && keeps_approval(prior, prior_platform, next, platform, rollback)?
    {
        return Ok(());
    }

    super::super::identity::users::repository::lock_identity_mutations(tx)
        .await
        .map_err(storage)?;
    if administrator {
        ensure_host_administrator(tx, actor).await?;
    } else {
        let stack = previous.map(|(id, _, _)| id);
        let host = matches!(next, StackSpec::Host { .. }).then_some(platform);
        ensure_private_stack_files(tx, actor, stack, host).await?;
        // Moving it still requires access to both endpoints of the move.
        if !can_read_platform(&mut **tx, actor, platform).await? {
            return Err(StackError::Forbidden);
        }
        if let Some((_, from, _)) = previous
            && from != platform
            && !can_read_platform(&mut **tx, actor, from).await?
        {
            return Err(StackError::Forbidden);
        }
        if new.is_none_or(|config| config.credential_id.is_none())
            && let StackSpec::Git { git_repo_id, .. } = next
        {
            credentials::check_grant(
                tx,
                actor,
                ResourceType::GitRepository,
                *git_repo_id,
                READ,
                0,
            )
            .await
            .map_err(|_| StackError::Forbidden)?;
        }
    }
    if let Some(config) = new
        && let Some(id) = config.credential_id
    {
        if config.approval.as_ref().is_none_or(String::is_empty) || config.files.is_empty() {
            return Err(StackError::Validation(
                "Test access and review the protected Stack files.".into(),
            ));
        }
        sqlx::query("SELECT pg_advisory_xact_lock_shared(23807303)")
            .execute(&mut **tx)
            .await
            .map_err(storage)?;
        if !crate::external::sops::installed().await {
            return Err(StackError::Validation(
                "Install SOPS to connect protected Stack files.".into(),
            ));
        }
        let (_, current) = credential(tx, Some(actor), id, &next.sops_source(platform)?).await?;
        if !rollback {
            check_revision(config.material_revision, current)?;
        }
    }
    // Host rollback runs against the snapshot without replacing the saved source.
    if !(rollback && matches!(next, StackSpec::Host { .. })) {
        credentials::usage_event(
            tx,
            actor,
            old.and_then(|c| c.credential_id),
            new.and_then(|c| c.credential_id),
        )
        .await
        .map_err(storage)?;
    }
    Ok(())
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
        saved.method = Method::Doppler;
        assert!(!accepts_source(&saved, &web));
    }

    #[test]
    fn protected_stack_edits_and_moves_recheck_access() {
        let platform = Uuid::now_v7();
        let prior: StackSpec = serde_json::from_value(serde_json::json!({
            "$type": "Git", "gitRepoId": Uuid::now_v7(), "branch": "main",
            "composePaths": ["compose.yaml"],
            "sops": {
                "credentialId": Uuid::now_v7(), "files": [{"path": ".env"}],
                "approval": "approved", "materialRevision": 1
            }
        }))
        .unwrap();
        let mut next = prior.clone();
        next.common_mut().registry_id = Some(Uuid::now_v7());
        assert!(keeps_approval(&prior, platform, &next, platform, false).unwrap());
        assert!(!keeps_approval(&prior, platform, &next, Uuid::now_v7(), false).unwrap());
        if let StackSpec::Git { branch, .. } = &mut next {
            *branch = "other".into();
        }
        assert!(!keeps_approval(&prior, platform, &next, platform, false).unwrap());
    }
}
