use super::super::credentials;
use super::*;
use citadel_primitives::ActorId;

pub(crate) async fn create_encrypted(
    tx: &mut Transaction<'_, Postgres>,
    name: &str,
    envelope: &str,
    scope: &str,
    target: Uuid,
) -> Result<Uuid, BindingError> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO secretdefinitions(id,name,providertype,isinline) VALUES($1,$2,'InternalEncrypted',true)")
        .bind(id).bind(name).execute(&mut **tx).await.map_err(database_error)?;
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue,createdat,updatedat) VALUES($1,$2,now(),now())")
        .bind(id).bind(envelope).execute(&mut **tx).await.map_err(storage)?;
    access::grant_consumer(tx, id, scope, target).await?;
    Ok(id)
}

pub(super) async fn release_binding(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    secret: Uuid,
    scope: ResourceBindingScope,
    target: Option<Uuid>,
) -> Result<(), BindingError> {
    let released=sqlx::query("DELETE FROM secretusegrants WHERE secretid=$1 AND scope=$2 AND resourceid=$3 AND consumerowned
        AND NOT EXISTS(SELECT FROM resourcebindings WHERE secretid=$1 AND scope=$2 AND resourceid IS NOT DISTINCT FROM $4)")
        .bind(secret).bind(scope.as_database_str()).bind(target.unwrap_or_default()).bind(target)
        .execute(&mut **tx).await.map_err(storage)?;
    if released.rows_affected() != 0 {
        retire(tx, actor, &[secret]).await?;
    }
    Ok(())
}

pub(crate) async fn remove_workload(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    scope: ResourceBindingScope,
    target: Uuid,
) -> Result<(), BindingError> {
    // The parent is locked for deletion. Serialize with explicit reuse before releasing grants.
    let scope = scope.as_database_str();
    let secrets: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM secretdefinitions WHERE id IN (
           SELECT secretid FROM resourcebindings WHERE scope=$1 AND resourceid=$2
           UNION SELECT secretid FROM secretusegrants WHERE scope=$1 AND resourceid=$2
         ) ORDER BY id FOR UPDATE",
    )
    .bind(scope)
    .bind(target)
    .fetch_all(&mut **tx)
    .await
    .map_err(storage)?;
    sqlx::query("DELETE FROM resourcebindings WHERE scope=$1 AND resourceid=$2")
        .bind(scope)
        .bind(target)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    release_consumers(tx, actor, scope, target, &secrets).await
}

async fn release_consumers(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    scope: &str,
    target: Uuid,
    secrets: &[Uuid],
) -> Result<(), BindingError> {
    if secrets.is_empty() {
        return Ok(());
    }
    sqlx::query("WITH removed AS (
        DELETE FROM secretusegrants WHERE scope=$1 AND resourceid=$2 AND secretid=ANY($3)
        RETURNING secretid
    ) SELECT pg_notify('citadel_credential_usage','') WHERE EXISTS (
        SELECT FROM removed r JOIN secretdefinitions d ON d.id=r.secretid WHERE d.credentialid IS NOT NULL
    )")
        .bind(scope).bind(target).bind(secrets)
        .execute(&mut **tx).await.map_err(storage)?;
    retire(tx, actor, secrets).await
}

async fn retire(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    secrets: &[Uuid],
) -> Result<(), BindingError> {
    for credential in remove_unused(tx, secrets, false)
        .await?
        .into_iter()
        .flatten()
    {
        credentials::usage_event(tx, actor, Some(credential), None)
            .await
            .map_err(storage)?;
    }
    Ok(())
}

pub(crate) async fn retain_consumers(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    scope: &str,
    target: Uuid,
    current: &[Uuid],
) -> Result<(), BindingError> {
    let retired: Vec<Uuid> = sqlx::query_scalar(
        "SELECT d.id FROM secretdefinitions d JOIN secretusegrants g ON g.secretid=d.id
         WHERE g.scope=$1 AND g.resourceid=$2 AND g.consumerowned AND NOT (d.id=ANY($3))
         ORDER BY d.id FOR UPDATE OF d",
    )
    .bind(scope)
    .bind(target)
    .bind(current)
    .fetch_all(&mut **tx)
    .await
    .map_err(storage)?;
    release_consumers(tx, actor, scope, target, &retired).await
}

pub(super) async fn remove_unused(
    tx: &mut Transaction<'_, Postgres>,
    secrets: &[Uuid],
    manual: bool,
) -> Result<Vec<Option<Uuid>>, BindingError> {
    if secrets.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar(concat!(
        "DELETE FROM secretdefinitions d WHERE d.id=ANY($1) AND ($2 OR d.isinline)
         AND NOT EXISTS(SELECT FROM secretusegrants g WHERE g.secretid=d.id AND (NOT $2 OR g.scope<>'Global'))
         AND NOT EXISTS(SELECT FROM resourcebindings b WHERE b.secretid=d.id)
         AND d.id NOT IN (SELECT secretid FROM (",
        include_str!("backup_secret_ids.sql"),
        " UNION ALL
           SELECT (item->>'secretId')::uuid FROM buildprojects, jsonb_array_elements(buildsecrets) item
         ) refs WHERE secretid IS NOT NULL)
         RETURNING d.credentialid",
    ))
    .bind(secrets)
    .bind(manual)
    .fetch_all(&mut **tx)
    .await
    .map_err(database_error)
}
