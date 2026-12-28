//! Host inputs share Stack file encryption, backup, key rotation and deletion.
//! Only the daemon reservation and the latest disk observation outlive a release.
use super::*;
use citadel_stacks::host::HostSnapshot;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

fn unavailable() -> StackError {
    StackError::Conflict(
        "The protected Host revision is unavailable or no longer matches this project.".into(),
    )
}

fn revision_id(revision: &str) -> Uuid {
    let digest = Sha256::digest(revision);
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

async fn read(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    id: Uuid,
    revision: &str,
) -> Result<HostSnapshot, StackError> {
    let encrypted:String=sqlx::query_scalar("SELECT encryptedcontent FROM stackfilerevisions WHERE stackid=$1 AND id=$2 AND kind='Environment'")
        .bind(id).bind(revision_id(revision)).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or_else(unavailable)?;
    let bytes = key
        .ok_or_else(unavailable)?
        .unprotect(&encrypted)
        .map_err(|_| unavailable())?;
    let (owner, snapshot): (Uuid, HostSnapshot) =
        serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
    if owner != id || snapshot.revision != revision {
        return Err(unavailable());
    }
    Ok(snapshot)
}

pub(super) async fn save(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    id: Uuid,
    actor: ActorId,
    spec: &StackSpec,
) -> Result<(), StackError> {
    let StackSpec::Host {
        host,
        revision,
        snapshot,
        services,
        common,
        applied,
        source_problem,
        changed_files,
        ..
    } = spec
    else {
        return Ok(());
    };
    let input = snapshot.as_ref().ok_or_else(unavailable)?;
    if input.revision.is_empty()
        || input.revision != *revision
        || input.target.is_empty()
        || host.target != input.target
        || host != &input.selection
        || common.project_name.as_ref() != Some(&input.project)
        || input.problem.is_some()
        || *applied
        || services != &input.services
        || source_problem.is_some()
        || !changed_files.is_empty()
    {
        return Err(unavailable());
    }
    let bytes = Zeroizing::new(serde_json::to_vec(&(id, input)).map_err(|_| unavailable())?);
    let encrypted = key
        .ok_or_else(unavailable)?
        .protect(&bytes)
        .map_err(|_| unavailable())?;
    let rows = sqlx::query(
        "INSERT INTO stackfilerevisions(stackid,id,kind,encryptedcontent,createdbyactorid)
        VALUES($1,$2,'Environment',$3,$4) ON CONFLICT(stackid,id) DO NOTHING",
    )
    .bind(id)
    .bind(revision_id(revision))
    .bind(encrypted)
    .bind(actor.value())
    .execute(&mut **tx)
    .await
    .map_err(storage)?
    .rows_affected();
    if rows == 0 {
        let prior = read(tx, key, id, revision).await?;
        if prior.target != input.target
            || prior.project != input.project
            || prior.selection != input.selection
            || prior.services != input.services
            || !input.changed_files(&prior).is_empty()
        {
            return Err(unavailable());
        }
    }
    Ok(())
}

// The link snapshot is only a comparison point until the first full Apply.
// A different initial revision was never deployed, so it has no rollback value.
pub(super) async fn discard_initial(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    deployed: &str,
) -> Result<(), StackError> {
    let initial: String =
        sqlx::query_scalar("SELECT initialrevision FROM stackhostsources WHERE stackid=$1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?;
    if initial != deployed {
        sqlx::query("UPDATE stackhostsources SET initialrevision=$2 WHERE stackid=$1")
            .bind(id)
            .bind(deployed)
            .execute(&mut **tx)
            .await
            .map_err(storage)?;
        sqlx::query(
            "DELETE FROM stackfilerevisions WHERE stackid=$1 AND id=$2 AND kind='Environment'",
        )
        .bind(id)
        .bind(revision_id(&initial))
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    }
    Ok(())
}

// Platform IDs are not unique Docker targets. Serialize competing reservations
// on the same daemon even when one connection uses Web Editor or Git.
pub(super) async fn guard_project(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    platform: Uuid,
    project: &str,
    observed: Option<&str>,
) -> Result<(), StackError> {
    let cached: Option<String> = sqlx::query_scalar("SELECT NULLIF(COALESCE(platformdescriptor->>'daemonId',platformdescriptor->>'DaemonId'),'') FROM platforms WHERE id=$1")
        .bind(platform).fetch_one(&mut **tx).await.map_err(storage)?;
    if observed
        .zip(cached.as_deref())
        .is_some_and(|(actual, known)| actual != known)
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    let Some(daemon) = observed.or(cached.as_deref()) else {
        return Ok(());
    };
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 213))")
        .bind(format!("{daemon}/{project}"))
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    let occupied:bool=sqlx::query_scalar("SELECT EXISTS(
        SELECT FROM stackhostsources WHERE daemonid=$1 AND project=$2 AND stackid<>$3
        UNION ALL SELECT FROM stackswarmnamespacereservations n JOIN platforms p ON n.platformid=p.id
        WHERE $4 AND n.namespace=$2 AND n.stackid<>$3 AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=$1)")
        .bind(daemon).bind(project).bind(id).bind(observed.is_some()).fetch_one(&mut **tx).await.map_err(storage)?;
    if occupied {
        return Err(StackError::ProjectInUse);
    }
    Ok(())
}

pub(super) fn daemon(spec: &StackSpec) -> Result<Option<&str>, StackError> {
    let StackSpec::Host { host, .. } = spec else {
        return Ok(None);
    };
    host.target
        .rsplitn(3, ':')
        .nth(2)
        .filter(|s| !s.is_empty())
        .map(Some)
        .ok_or_else(unavailable)
}

pub(super) async fn link(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    platform: Uuid,
    spec: &StackSpec,
    create: bool,
) -> Result<(), StackError> {
    let StackSpec::Host {
        revision, common, ..
    } = spec
    else {
        return Ok(());
    };
    let project = common.project_name.as_deref().ok_or_else(unavailable)?;
    let daemon = daemon(spec)?.ok_or_else(unavailable)?;
    guard_project(tx, id, platform, project, Some(daemon)).await?;
    sqlx::query("INSERT INTO stackhostsources(stackid,daemonid,project,initialrevision) VALUES($1,$2,$3,$4)")
        .bind(id).bind(daemon).bind(project).bind(revision).execute(&mut **tx).await.map_err(database_error)?;
    if create {
        let occupied: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM containers WHERE platformid=$1 AND stack=$2)",
        )
        .bind(platform)
        .bind(project)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
        if occupied {
            return Err(StackError::ProjectInUse);
        }
        sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,createdat) VALUES($1,$2,$3,now())")
            .bind(id).bind(platform).bind(project).execute(&mut **tx).await.map_err(database_error)?;
    }
    Ok(())
}

pub(super) async fn reference(
    repo: &PostgresStackRepository,
    id: Uuid,
    applied_only: bool,
) -> Result<Option<HostSnapshot>, StackError> {
    let mut tx = repo.pool.begin().await.map_err(storage)?;
    let revision:Option<String>=sqlx::query_scalar("SELECT COALESCE(s.lastappliedspec->>'Revision',CASE WHEN NOT $2 THEN h.initialrevision END)
        FROM stacks s JOIN stackhostsources h ON h.stackid=s.id WHERE s.id=$1 FOR SHARE OF s")
        .bind(id).bind(applied_only).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
    let result = if let Some(revision) = revision {
        Some(read(&mut tx, repo.protector.as_deref(), id, &revision).await?)
    } else {
        None
    };
    tx.commit().await.map_err(storage)?;
    Ok(result)
}

pub(super) async fn candidates(
    pool: &PgPool,
    after: Option<Uuid>,
    limit: i64,
) -> Result<Vec<Uuid>, StackError> {
    sqlx::query_scalar("SELECT h.stackid FROM stackhostsources h JOIN stacks s ON s.id=h.stackid WHERE s.controlstate='Idle'
          AND ($1::uuid IS NULL OR h.stackid>$1) ORDER BY h.stackid LIMIT $2")
     .bind(after).bind(limit.clamp(1,101)).fetch_all(pool).await.map_err(storage)
}

pub(super) async fn record(
    pool: &PgPool,
    id: Uuid,
    version: i64,
    problem: Option<String>,
    changed: Vec<String>,
) -> Result<bool, StackError> {
    let update=sqlx::query("WITH current AS (SELECT id FROM stacks WHERE id=$1 AND rowversion=$2 AND controlstate='Idle' FOR SHARE)
        UPDATE stackhostsources h SET problem=$3,changedfiles=$4 FROM current WHERE h.stackid=current.id
        AND (h.problem,h.changedfiles) IS DISTINCT FROM ($3,$4)")
        .bind(id).bind(version).bind(problem).bind(changed).execute(pool).await.map_err(storage)?;
    Ok(update.rows_affected() == 1)
}

// A settings edit never accepts release metadata from the client.
pub(super) fn preserve_source(
    old: &StackSpec,
    next: &mut StackSpec,
    admin: bool,
    same_platform: bool,
) -> Result<(), StackError> {
    if old.source() != next.source() {
        return Err(StackError::ProjectIdentityChanged);
    }
    if let (
        StackSpec::Host {
            host: previous,
            common: prior,
            revision: base,
            applied: success,
            services: names,
            ..
        },
        StackSpec::Host {
            host,
            common,
            revision,
            applied,
            services,
            snapshot,
            source_problem,
            changed_files,
            ..
        },
    ) = (old, next)
    {
        if !same_platform
            || prior.project_name != common.project_name
            || previous.directory != host.directory
            || (!host.target.is_empty() && previous.target != host.target)
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        host.target.clone_from(&previous.target);
        if !admin && host != previous {
            return Err(StackError::Forbidden);
        }
        revision.clone_from(base);
        services.clone_from(names);
        *applied = *success;
        *snapshot = None;
        *source_problem = None;
        changed_files.clear();
    }
    Ok(())
}

pub(super) async fn refresh(
    repo: &PostgresStackRepository,
    actor: ActorId,
    admin: bool,
    id: Uuid,
    version: i64,
    claim: StackImportClaim,
) -> Result<(), StackError> {
    if !admin
        || claim.import_kind != citadel_stacks::StackImportKind::ComposeProject
        || claim.container_ids.is_empty()
    {
        return Err(StackError::Forbidden);
    }
    let mut tx = repo.pool.begin().await.map_err(storage)?;
    let row=sqlx::query("SELECT s.name,s.description,s.driftpolicy,s.controlstate,r.spec,r.version FROM stacks s
        JOIN stackhostsources h ON h.stackid=s.id JOIN stackreleases r ON r.id=s.currentstackreleaseid
        JOIN platforms p ON p.id=r.platformid
        WHERE s.id=$1 AND s.rowversion=$2 AND r.platformid=$3 AND h.project=$4 AND p.status='Online'
        AND COALESCE(NULLIF(COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId'),''),h.daemonid)=h.daemonid
        FOR NO KEY UPDATE OF s FOR SHARE OF p")
        .bind(id).bind(version).bind(claim.platform_id).bind(&claim.project_name).fetch_optional(&mut *tx).await.map_err(storage)?
        .ok_or_else(||StackError::Conflict("Refresh this Stack and review the current project.".into()))?;
    ensure_idle(&row)?;
    let updated = sqlx::query(
        "UPDATE stackswarmnamespacereservations SET importedcontainers=$4
        WHERE stackid=$1 AND platformid=$2 AND namespace=$3 AND applyingreleaseid IS NULL
          AND importedownerid IS NOT DISTINCT FROM $5 AND NOT EXISTS(SELECT FROM stacks WHERE id=$5)",
    )
    .bind(id)
    .bind(claim.platform_id)
    .bind(&claim.project_name)
    .bind(&claim.container_ids)
    .bind(claim.orphaned_owner_id)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    if updated.rows_affected() != 1 {
        return Err(StackError::ProjectIdentityChanged);
    }
    let ids=sqlx::query_scalar::<_,String>("UPDATE containers SET stackid=$1 WHERE platformid=$2 AND stack=$3
        AND (stackid IS NULL OR stackid=$1) AND deploymentid IS NULL AND NOT issystem AND NOT isswarmtask
        AND controlstate='Idle' AND projectionstalesince IS NULL RETURNING dockercontainerid")
        .bind(id).bind(claim.platform_id).bind(&claim.project_name).fetch_all(&mut *tx).await.map_err(storage)?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM containers WHERE platformid=$1 AND stack=$2")
            .bind(claim.platform_id)
            .bind(&claim.project_name)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?;
    if count != ids.len() as i64
        || ids.iter().collect::<std::collections::BTreeSet<_>>()
            != claim.container_ids.iter().collect()
    {
        return Err(StackError::Conflict(
            "Compose project membership changed. Refresh and retry.".into(),
        ));
    }
    sqlx::query("UPDATE stacks SET rowversion=rowversion+1 WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    let name: String = row.try_get("name").map_err(storage)?;
    let stack = stack_snapshot(
        id,
        &name,
        row.try_get("description").map_err(storage)?,
        StackSource::Host,
        StackDriftPolicy::from_storage_value(row.try_get("driftpolicy").map_err(storage)?)?,
        claim.platform_id,
        &StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?,
        actor,
        row.try_get("version").map_err(storage)?,
    );
    insert_stack_activity(
        &mut tx,
        id,
        &name,
        claim.platform_id,
        actor,
        ActivityEventInfo::StackImported {
            stack,
            project_name: claim.project_name,
            service_names: claim.service_names,
        },
        ActivityStatus::Information,
    )
    .await?;
    tx.commit().await.map_err(storage)
}

// Resolve the approved input set while the Stack is locked. The runtime
// separately checks live membership and compares the captured bytes.
pub(super) async fn prepare(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    row: &PgRow,
    spec: &mut StackSpec,
    rollback: bool,
    automatic: bool,
) -> Result<(), StackError> {
    let StackSpec::Host {
        revision,
        applied,
        host,
        common,
        snapshot,
        ..
    } = spec
    else {
        return Ok(());
    };
    let id: Uuid = row.try_get("id").map_err(storage)?;
    let platform: Uuid = row.try_get("platformid").map_err(storage)?;
    let baseline: Option<Value> = row.try_get("lastappliedspec").map_err(storage)?;
    let (initial,clean,unowned):(String,bool,bool)=sqlx::query_as(
        "SELECT h.initialrevision,h.problem IS NULL AND cardinality(h.changedfiles)=0,
            EXISTS(SELECT FROM containers c WHERE c.platformid=$2 AND c.stack=h.project
              AND (c.stackid IS DISTINCT FROM h.stackid OR c.deploymentid IS NOT NULL OR c.issystem
              OR c.isswarmtask OR c.controlstate='Processing' OR c.projectionstalesince IS NOT NULL))
         FROM stackhostsources h WHERE h.stackid=$1")
        .bind(id).bind(platform).fetch_one(&mut **tx).await.map_err(storage)?;
    if unowned {
        return Err(StackError::Conflict(
            "Review changed Compose project membership before deployment.".into(),
        ));
    }
    if automatic
        && (!clean
            || baseline.is_none()
            || baseline.as_ref().and_then(|v| v.get("Host"))
                != row
                    .try_get::<Value, _>("spec")
                    .map_err(storage)?
                    .get("Host"))
    {
        return Err(StackError::Conflict(
            "Host automation is paused until files match a successful deployment.".into(),
        ));
    }
    if rollback {
        if !*applied {
            return Err(unavailable());
        }
    } else {
        *revision = baseline
            .as_ref()
            .and_then(|v| v.get("Revision"))
            .and_then(Value::as_str)
            .map_or(initial, str::to_owned);
    }
    *applied = false;
    let selected = read(tx, key, id, revision).await?;
    if selected.target != host.target
        || Some(&selected.project) != common.project_name.as_ref()
        || ((rollback || automatic) && selected.selection != *host)
    {
        return Err(unavailable());
    }
    *snapshot = Some(selected);
    Ok(())
}

pub(super) async fn release_files(
    repo: &PostgresStackRepository,
    actor: ActorId,
    admin: bool,
    id: Uuid,
    query: citadel_stacks::host::ReleaseFilesQuery,
) -> Result<Vec<citadel_stacks::host::ReleaseFile>, StackError> {
    let mut tx = repo.pool.begin().await.map_err(storage)?;
    for requirement in [
        policy::ViewStackReleases::REQUIREMENT,
        policy::WriteStack::REQUIREMENT,
        policy::ReadStackBindings::REQUIREMENT,
        policy::RevealPrivateEnvFiles::REQUIREMENT,
    ] {
        ensure_access(&mut tx, actor, admin, id, requirement).await?;
    }
    // Resolve both sides from the same authorized release history, never from a draft.
    let rows = sqlx::query_as::<_, (Uuid, String)>(AssertSqlSafe(format!(
        "{RELEASE_HISTORY} SELECT id, spec->>'Revision' FROM history
         WHERE platformid=$2 AND (id=$3 OR id=$4) AND spec->>'Applied'='true'
         AND spec->>'Revision' IS NOT NULL AND EXISTS (SELECT 1 FROM stackhostsources WHERE stackid=$1)"
    )))
    .bind(id).bind(query.platform_id).bind(query.release_id).bind(query.base_release_id)
    .fetch_all(&mut *tx).await.map_err(storage)?;
    let revision = |release| {
        rows.iter()
            .find(|r| r.0 == release)
            .map(|r| r.1.as_str())
            .ok_or(StackError::NotFound)
    };
    let key = repo.protector.as_deref();
    let release = read(&mut tx, key, id, revision(query.release_id)?).await?;
    let base = match query.base_release_id {
        Some(base) => Some(read(&mut tx, key, id, revision(base)?).await?),
        None => None,
    };
    let files = citadel_stacks::host::release_files(base, release, query.path.as_deref())?;
    if let Some(file) = files
        .iter()
        .find(|f| f.original.is_some() || f.content.is_some())
    {
        files::audit(
            &mut tx,
            actor,
            id,
            None,
            "Reveal",
            std::slice::from_ref(&file.path),
        )
        .await?;
    }
    tx.commit().await.map_err(storage)?;
    Ok(files)
}
