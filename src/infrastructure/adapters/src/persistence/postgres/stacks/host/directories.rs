use super::*;

pub(super) async fn list<'e>(
    executor: impl sqlx::Executor<'e, Database = Postgres>,
    platform: Uuid,
    daemon: &str,
    stack: Uuid,
) -> Result<Vec<HostDirectory>, StackError> {
    let row = sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT id,directory FROM hoststackprojectpaths
         WHERE platformid=$1 AND daemonid=$2 AND stackid=$3",
    )
    .bind(platform)
    .bind(daemon)
    .bind(stack)
    .fetch_optional(executor)
    .await
    .map_err(storage)?;
    let Some((id, value)) = row else {
        return Ok(vec![]);
    };
    let directory: HostDirectory = serde_json::from_value(value).map_err(storage)?;
    if directory.approval != id
        || directory.preview_revision.is_some()
        || directory.identity.is_none()
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    Ok(vec![directory])
}

pub(super) async fn stage(
    repo: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    directory: HostDirectory,
) -> Result<(), StackError> {
    if !caller.administrator
        || directory.approval.is_nil()
        || directory.identity.is_none()
        || directory.preview_revision.is_none()
        || directory.id != format!("project-{}", directory.approval.simple())
        || directory.project.len() > 128
    {
        return Err(StackError::Forbidden);
    }
    let mut tx = repo.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, SourceAction::Link).await?;
    sqlx::query(
        "DELETE FROM hoststackprojectpaths WHERE stackid IS NULL AND expiresat<=clock_timestamp()",
    )
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    // Recheck holds this session row. Keep the pending path only as long
    // as the browser session and the credential that loaded it are valid.
    sqlx::query(
        "INSERT INTO hoststackprojectpaths(id,platformid,daemonid,actorid,credentialid,sessionid,expiresat,directory)
         SELECT $1,$2,$3,$4,$5,id,least(expiresat,to_timestamp($7::bigint)),$8
         FROM refreshtokens WHERE id=$6 RETURNING id",
    )
    .bind(directory.approval)
    .bind(target.platform)
    .bind(&target.daemon)
    .bind(caller.actor.value())
    .bind(caller.credential)
    .bind(caller.session.id)
    .bind(caller.session.expires)
    .bind(serde_json::to_value(directory).map_err(storage)?)
    .fetch_one(&mut *tx)
    .await
    .map_err(storage)?;
    tx.commit().await.map_err(storage)
}

pub(super) async fn pending(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    target: &Target,
    approval: Uuid,
) -> Result<HostDirectory, StackError> {
    let value: Value = sqlx::query_scalar("SELECT directory FROM hoststackprojectpaths
        WHERE id=$1 AND platformid=$2 AND daemonid=$3 AND actorid=$4 AND credentialid=$5 AND sessionid=$6
        AND stackid IS NULL AND expiresat>clock_timestamp() FOR SHARE")
        .bind(approval).bind(target.platform).bind(&target.daemon)
        .bind(caller.actor.value()).bind(caller.credential).bind(caller.session.id)
        .fetch_optional(&mut **tx).await.map_err(storage)?
        .ok_or_else(|| StackError::Conflict("Load the Compose file again to refresh this selection.".into()))?;
    let directory: HostDirectory = serde_json::from_value(value).map_err(storage)?;
    if directory.approval != approval
        || directory.preview_revision.is_none()
        || directory.identity.is_none()
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    Ok(directory)
}

pub(super) async fn attach(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    target: &Target,
    approval: Uuid,
    stack: Uuid,
) -> Result<(), StackError> {
    let changed = sqlx::query("UPDATE hoststackprojectpaths SET stackid=$7,directory=directory-'preview_revision',actorid=NULL,credentialid=NULL,sessionid=NULL,expiresat=NULL
        WHERE id=$1 AND platformid=$2 AND daemonid=$3 AND actorid=$4 AND credentialid=$5 AND sessionid=$6
        AND stackid IS NULL AND expiresat>clock_timestamp()")
        .bind(approval).bind(target.platform).bind(&target.daemon)
        .bind(caller.actor.value()).bind(caller.credential).bind(caller.session.id).bind(stack)
        .execute(&mut **tx).await.map_err(storage)?;
    if changed.rows_affected() != 1 {
        return Err(StackError::ProjectIdentityChanged);
    }
    Ok(())
}
