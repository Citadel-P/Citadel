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
        retire(tx, actor, secret).await?;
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
    sqlx::query("DELETE FROM secretusegrants WHERE scope=$1 AND resourceid=$2")
        .bind(scope)
        .bind(target)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    for secret in secrets {
        retire(tx, actor, secret).await?;
    }
    Ok(())
}

async fn retire(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    secret: Uuid,
) -> Result<(), BindingError> {
    if let Some(Some(credential)) = remove_unused(tx, secret, false).await? {
        credentials::usage_event(tx, actor, Some(credential), None)
            .await
            .map_err(storage)?;
    }
    Ok(())
}

pub(crate) async fn retain_consumers(
    tx: &mut Transaction<'_, Postgres>,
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
    if !retired.is_empty() {
        sqlx::query("DELETE FROM secretusegrants WHERE scope=$1 AND resourceid=$2 AND consumerowned AND secretid=ANY($3)")
            .bind(scope).bind(target).bind(&retired).execute(&mut **tx).await.map_err(storage)?;
        for id in retired {
            remove_unused(tx, id, false).await?;
        }
    }
    Ok(())
}

pub(super) async fn remove_unused(
    tx: &mut Transaction<'_, Postgres>,
    secret: Uuid,
    manual: bool,
) -> Result<Option<Option<Uuid>>, BindingError> {
    sqlx::query_scalar("DELETE FROM secretdefinitions WHERE id=$1 AND ($2 OR isinline)
        AND NOT EXISTS(SELECT FROM secretusegrants WHERE secretid=$1 AND (NOT $2 OR scope<>'Global'))
        AND NOT EXISTS(SELECT FROM resourcebindings WHERE secretid=$1)
        AND NOT EXISTS(SELECT FROM backuprepositories WHERE passwordsecretid=$1 OR $1 IN (
            (spec->>'accessKeySecretId')::uuid, (spec->>'secretKeySecretId')::uuid,
            (spec->>'sessionTokenSecretId')::uuid))
        AND NOT EXISTS(SELECT FROM buildprojects, jsonb_array_elements(buildsecrets) item
            WHERE (item->>'secretId')::uuid=$1)
        RETURNING credentialid")
        .bind(secret).bind(manual).fetch_optional(&mut **tx).await.map_err(database_error)
}
