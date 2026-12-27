use super::*;

pub(super) async fn list<'e>(
    executor: impl sqlx::Executor<'e, Database = Postgres>,
    platform: Uuid,
    daemon: &str,
    stack: Option<Uuid>,
) -> Result<Vec<HostDirectory>, StackError> {
    let rows = sqlx::query_as::<_, (Uuid, String, String, String)>(
        "SELECT id,rootid,hostpath,directoryidentity FROM hoststackdirectories d
         WHERE platformid=$1 AND daemonid=$2 AND ($3::uuid IS NULL OR EXISTS(
             SELECT FROM hoststacklinks l WHERE l.stackid=$3 AND l.platformid=d.platformid AND l.daemonid=d.daemonid
             AND COALESCE(l.desiredselection->>'RootId',l.desiredselection->>'rootId')=d.rootid
         )) ORDER BY id LIMIT 33"
    ).bind(platform).bind(daemon).bind(stack).fetch_all(executor).await.map_err(storage)?;
    Ok(rows
        .into_iter()
        .map(|(approval, id, path, identity)| HostDirectory {
            approval,
            id,
            path,
            identity: Some(identity),
        })
        .collect())
}

pub(super) async fn change(
    repo: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    directory: HostDirectory,
    remove: bool,
) -> Result<(), StackError> {
    if !caller.administrator || directory.approval.is_nil() || directory.identity.is_none() {
        return Err(StackError::Forbidden);
    }
    let mut tx = repo.pool.begin().await.map_err(storage)?;
    // The same transaction lock used by link creation serializes approvals,
    // removal and the final permission, session and directory set checks.
    recheck(&mut tx, caller, &target, SourceAction::Link).await?;
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM hoststacklinks WHERE platformid=$1 AND daemonid=$2
         AND COALESCE(desiredselection->>'RootId',desiredselection->>'rootId')=$3)",
    )
    .bind(target.platform)
    .bind(&target.daemon)
    .bind(&directory.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(storage)?;
    if used {
        return Err(StackError::Conflict(
            "This directory ID is in use by a linked Stack.".into(),
        ));
    }
    if remove {
        if !target.directories.contains(&directory) {
            return Err(StackError::ProjectIdentityChanged);
        }
        let result = sqlx::query(
            "DELETE FROM hoststackdirectories WHERE id=$1 AND platformid=$2 AND daemonid=$3",
        )
        .bind(directory.approval)
        .bind(target.platform)
        .bind(&target.daemon)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
        if result.rows_affected() != 1 {
            return Err(StackError::ProjectIdentityChanged);
        }
    } else {
        let path = std::path::Path::new(&directory.path);
        if target.directories.len() >= 32
            || target.directories.iter().any(|d| {
                d.id == directory.id
                    || path.starts_with(&d.path)
                    || std::path::Path::new(&d.path).starts_with(path)
            })
        {
            return Err(StackError::Conflict(
                "Choose a directory outside the configured directories.".into(),
            ));
        }
        sqlx::query("INSERT INTO hoststackdirectories(id,platformid,daemonid,rootid,hostpath,directoryidentity) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(directory.approval).bind(target.platform).bind(&target.daemon)
            .bind(&directory.id).bind(&directory.path).bind(&directory.identity)
            .execute(&mut *tx).await.map_err(database_error)?;
    }
    let name = sqlx::query_scalar("SELECT name FROM platforms WHERE id=$1")
        .bind(target.platform)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?;
    let event = ActivityEvent::new_platform_event(
        target.platform,
        name,
        caller.actor,
        ActivityEventInfo::PlatformHostDirectoryChanged {
            root: directory.id,
            removed: remove,
        },
        Utc::now(),
    )
    .map_err(storage)?;
    insert_activity(&mut tx, &event).await.map_err(storage)?;
    tx.commit().await.map_err(storage)
}
