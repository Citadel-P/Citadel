use super::super::{
    activities::store::insert_activity, authorization::EFFECTIVE_RESOURCE_PERMISSION,
};
use citadel_activities::{ActivityEvent, ActivityEventInfo};
use citadel_credentials::{CredentialError as Error, Scope};
use citadel_primitives::{ActorId, PermissionLevel, ResourceType, SpecificPermission};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(crate) async fn authorize(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
    level: i32,
    specific: i32,
) -> Result<(), Error> {
    check_grant(tx, actor, ResourceType::Credential, id, level, specific).await
}

pub(crate) async fn authorize_use(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
    level: PermissionLevel,
) -> Result<(), Error> {
    authorize(tx, actor, id, level as i32, SpecificPermission::Use as i32).await
}

// The HTTP grant may have changed during a provider probe. Check the target
// again inside the same permission fence and transaction as the reference.
pub(crate) async fn authorize_attachment(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    target: ResourceType,
    id: Uuid,
) -> Result<(), Error> {
    check_grant(tx, actor, target, id, PermissionLevel::Write as i32, 0).await
}

pub(crate) async fn check_grant(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    resource: ResourceType,
    id: Uuid,
    level: i32,
    specific: i32,
) -> Result<(), Error> {
    let (effective, bits): (i32, i32) = sqlx::query_as(EFFECTIVE_RESOURCE_PERMISSION)
        .bind(actor.value())
        .bind(resource as i32)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| Error::Storage)?;
    if effective < level || bits & specific != specific {
        return Err(Error::Denied);
    }
    Ok(())
}

pub(crate) async fn scope(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<(Scope, i64), Error> {
    use sqlx::Row as _;
    let row = sqlx::query(
        "SELECT method,destination,mountpath,materialrevision,providerproject,providerenvironment,providerconfig FROM credentials WHERE id=$1 FOR SHARE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| Error::Storage)?
    .ok_or(Error::NotFound)?;
    let method: String = row.get("method");
    Ok((
        Scope {
            project: row.get("providerproject"),
            environment: row.get("providerenvironment"),
            config: row.get("providerconfig"),
            mount_path: row.get("mountpath"),
            method: serde_json::from_value(method.into()).map_err(|_| Error::Storage)?,
            destination: row.get("destination"),
        },
        row.get("materialrevision"),
    ))
}
pub(super) async fn event(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
    name: String,
    action: &str,
) -> Result<(), Error> {
    let event = ActivityEvent::new_credential_event(
        id,
        name,
        actor,
        ActivityEventInfo::CredentialChanged {
            action: action.to_owned(),
        },
        chrono::Utc::now(),
    )
    .map_err(|_| Error::Storage)?;
    insert_activity(tx, &event)
        .await
        .map_err(|_| Error::Storage)
}
pub(crate) async fn usage_event(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    old: Option<Uuid>,
    new: Option<Uuid>,
) -> Result<(), Error> {
    if old != new {
        for (reference, action) in [(old, "Detached"), (new, "Attached")] {
            if let Some(id) = reference {
                let name = sqlx::query_scalar("SELECT name FROM credentials WHERE id=$1")
                    .bind(id)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(|_| Error::Storage)?;
                event(tx, actor, id, name, action).await?;
            }
        }
    }
    Ok(())
}

// Removing the tool and deleting one identity must agree on which workloads
// still need SOPS. Deployments and Services keep active settings on the row.
pub(crate) async fn sops_in_use(
    tx: &mut Transaction<'_, Postgres>,
    credential: Option<Uuid>,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM (
                SELECT spec #>> '{Sops,CredentialId}' AS credential FROM deployments
                UNION ALL
                SELECT spec #>> '{Sops,CredentialId}' FROM swarmservices
                UNION ALL
                SELECT r.spec #>> '{Sops,CredentialId}' FROM stacks s JOIN stackreleases r ON r.stackid=s.id
                WHERE r.id=s.currentstackreleaseid OR r.status='Applying' OR s.controlstate='Processing'
            ) refs WHERE credential IS NOT NULL AND ($1::uuid IS NULL OR credential=$1::uuid::text)
        )",
    )
    .bind(credential)
    .fetch_one(&mut **tx)
    .await
}
