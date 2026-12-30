//! Host inputs share Stack file encryption, backup, key rotation and deletion.
//! Save comparisons are private revisions keyed by the corresponding activity.
use super::*;
use citadel_stacks::host::HostSnapshot;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

type EditorFiles = sqlx::types::Json<BTreeMap<String, String>>;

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

pub(super) async fn read(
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
        // A protected capture can be saved before a key is attached. Its
        // file identity stays fixed while Compose resolves the release services.
        || (services != &input.services
            && (input.encrypted_paths.is_empty()
                || services.is_empty()
                || common.sops.as_ref().is_none_or(|s| s.approval.is_none())))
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
            || prior.encrypted_paths != input.encrypted_paths
            || (prior.services != input.services && prior.services != *services)
            || !input.changed_files(&prior).is_empty()
        {
            return Err(unavailable());
        }
    }
    Ok(())
}

// Keep the initial encrypted input for the creation/import activity. The live
// comparison baseline still advances to the first successful deployment.
pub(super) async fn advance_initial(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    deployed: &str,
) -> Result<(), StackError> {
    sqlx::query(
        "UPDATE stackhostsources SET initialrevision=$2 WHERE stackid=$1 AND initialrevision<>$2",
    )
    .bind(id)
    .bind(deployed)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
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
    let (revision, files): (Option<String>, EditorFiles) = sqlx::query_as(
        "SELECT COALESCE(s.lastappliedspec->>'Revision',CASE WHEN NOT $2 THEN h.initialrevision END), h.editorfiles
        FROM stacks s JOIN stackhostsources h ON h.stackid=s.id WHERE s.id=$1 FOR SHARE OF s")
        .bind(id).bind(applied_only).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
    let result = if let Some(revision) = revision {
        let mut reference = read(&mut tx, repo.protector.as_deref(), id, &revision).await?;
        reference.editor_files = files.0;
        Some(reference)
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

// The filesystem has already acknowledged the save. Record its outcome even
// if the list of pending files is unchanged or a newer Stack version won.
pub(super) async fn record_save(
    repo: &PostgresStackRepository,
    actor: ActorId,
    stack: &citadel_stacks::Stack,
    disk: &HostSnapshot,
    changed: &[String],
    edits: &[citadel_stacks::host::HostEdit],
    settings: Option<&citadel_stacks::host::HostSettingsUpdate>,
) -> Result<(i64, Option<StackError>), StackError> {
    let platform = stack.platform_id.ok_or(StackError::NotFound)?;
    let saved = disk.saved.len();
    let uncertain = disk.uncertain.len();
    let complete = saved == edits.len()
        && uncertain == 0
        && edits.iter().all(|edit| disk.saved.contains(&edit.path));
    let mut warning = None;
    let mut version = stack.row_version;
    let staged = if let Some(settings) = settings {
        if complete {
            match repo
                .stage_update(
                    settings.caller,
                    settings.administrator,
                    stack.id,
                    version,
                    &settings.patch,
                    &settings.spec,
                )
                .await
            {
                Ok(update) => {
                    version += 1;
                    Some(update)
                }
                Err(error) => {
                    // The uncommitted settings transaction rolled back. The
                    // executor already wrote the files, so retain that result.
                    warning = Some(error);
                    None
                }
            }
        } else {
            warning = Some(StackError::Conflict(
                "Check the host file results before retrying.".into(),
            ));
            None
        }
    } else {
        None
    };
    let mut update = match staged {
        Some(update) => update,
        None => {
            let old_stack = stack_snapshot(
                stack.id,
                &stack.name,
                stack.description.clone(),
                StackSource::Host,
                stack.drift_policy.clone(),
                platform,
                stack.spec.as_ref().ok_or(StackError::NotFound)?,
                actor,
                stack.version.as_deref().unwrap_or_default(),
            );
            PendingStackUpdate {
                tx: repo.pool.begin().await.map_err(storage)?,
                platform,
                new_stack: old_stack.clone(),
                old_stack,
                changes: Vec::new(),
            }
        }
    };
    update.changes = citadel_stacks::host::saved_files(disk, edits);
    // Only confirmed creations grant access. A file may be saved before its
    // Compose reference, or survive a failed settings edit in the same request.
    let additions: BTreeMap<_, _> = edits
        .iter()
        .filter(|edit| {
            edit.revision.is_empty() && update.changes.iter().any(|file| file.path == edit.path)
        })
        .filter_map(|edit| Some((&edit.path, edit.editor_role()?)))
        .collect();
    let mut tracked = true;
    if !additions.is_empty() {
        let spec = stack
            .spec
            .as_ref()
            .ok_or_else(unavailable)?
            .to_storage_value()?;
        // Merge on the locked row so concurrent saves keep each other's paths.
        // An unrelated settings edit can win; never attach to a changed selection.
        let result = sqlx::query(
            "WITH current AS (
                SELECT s.id FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
                WHERE s.id=$1 AND r.platformid=$2 AND r.spec->'Host'=$3 FOR SHARE OF s
             )
             UPDATE stackhostsources h SET editorfiles=$4::jsonb || h.editorfiles
             FROM current WHERE h.stackid=current.id
               AND (SELECT count(*) FROM jsonb_object_keys(h.editorfiles || $4)) <= 64",
        )
        .bind(stack.id)
        .bind(platform)
        .bind(&spec["Host"])
        .bind(sqlx::types::Json(additions))
        .execute(&mut *update.tx)
        .await
        .map_err(storage)?;
        tracked = result.rows_affected() == 1;
    }
    let release = update
        .new_stack
        .stack_release
        .as_mut()
        .ok_or_else(unavailable)?;
    release["HostFileSave"] = json!({
        "HasDiff": !update.changes.is_empty(), "Saved": saved, "Uncertain": uncertain,
        "Unsaved": edits.len().saturating_sub(saved + uncertain)
    });
    if warning.is_some() {
        release["HostFileSave"]["SettingsFailed"] = json!(true);
    }
    if !tracked {
        release["HostFileSave"]["LinkFailed"] = json!(true);
        warning = Some(StackError::Conflict(
            "The new files could not be linked. Check the project and its file limit before retrying.".into(),
        ));
    }
    record(
        &mut *update.tx,
        stack.id,
        version,
        disk.problem.as_deref(),
        changed,
    )
    .await?;
    let status = if complete && warning.is_none() {
        ActivityStatus::Success
    } else {
        ActivityStatus::Warning
    };
    update.commit(repo, actor, status).await?;
    Ok((version, warning))
}

pub(super) async fn record(
    pool: impl sqlx::PgExecutor<'_>,
    id: Uuid,
    version: i64,
    problem: Option<&str>,
    changed: &[String],
) -> Result<bool, StackError> {
    let update=sqlx::query("WITH current AS (SELECT id FROM stacks WHERE id=$1 AND rowversion=$2 AND controlstate='Idle' FOR SHARE)
        UPDATE stackhostsources h SET problem=$3,changedfiles=$4 FROM current WHERE h.stackid=current.id
        AND (h.problem,h.changedfiles) IS DISTINCT FROM ($3,$4)")
        .bind(id).bind(version).bind(problem).bind(changed).execute(pool).await.map_err(storage)?;
    Ok(update.rows_affected() == 1)
}

// The applied snapshot belongs to the selected release. The editable row
// keeps monitoring the live selection with its own credential and approval.
pub(super) fn rollback_draft(current: &Value, applied: &Value) -> Result<Value, StackError> {
    let mut draft = applied.clone();
    let fields = draft.as_object_mut().ok_or_else(unavailable)?;
    fields.insert(
        "Host".into(),
        current.get("Host").ok_or_else(unavailable)?.clone(),
    );
    if let Some(binding) = current.get("Sops") {
        fields.insert("Sops".into(), binding.clone());
        // A previous unprotected release may have used deployment hooks.
        fields.remove("PreDeploy");
        fields.remove("PostDeploy");
    } else {
        fields.remove("Sops");
    }
    Ok(draft)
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
    let row=sqlx::query("SELECT s.name,s.description,s.driftpolicy,s.controlstate,s.stackupdatestate,r.spec,r.version FROM stacks s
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
    let members=sqlx::query_as::<_,(String,String)>("UPDATE containers SET stackid=$1 WHERE platformid=$2 AND stack=$3
        AND (stackid IS NULL OR stackid=$1) AND deploymentid IS NULL AND NOT issystem AND NOT isswarmtask
        AND controlstate='Idle' AND projectionstalesince IS NULL RETURNING dockercontainerid,lower(state)")
        .bind(id).bind(claim.platform_id).bind(&claim.project_name).fetch_all(&mut *tx).await.map_err(storage)?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM containers WHERE platformid=$1 AND stack=$2")
            .bind(claim.platform_id)
            .bind(&claim.project_name)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?;
    if count != members.len() as i64
        || members
            .iter()
            .map(|(id, _)| id)
            .collect::<std::collections::BTreeSet<_>>()
            != claim.container_ids.iter().collect()
    {
        return Err(StackError::Conflict(
            "Compose project membership changed. Refresh and retry.".into(),
        ));
    }
    // Review replaces membership, never an existing definition or a full Apply.
    // A files-only draft can acquire its first containers through this same path.
    let states: Vec<_> = members.iter().map(|(_, state)| state.as_str()).collect();
    let status = super::super::platforms::status::stack_status(&states, true);
    let update_state = update_checks::invalidate_observation(&row, false, &[])?;
    sqlx::query("WITH reviewed AS (
        UPDATE stacks s SET rowversion=s.rowversion+1,stackupdatestate=COALESCE($5::json,s.stackupdatestate),
          importreference=CASE WHEN s.lastappliedspec IS NULL THEN
            COALESCE(s.importreference, jsonb_build_object('project',$2::text,'swarm',false,
                'definition',stack_import_definition(r.spec))) || jsonb_build_object('services',$3::text[])
            END
        FROM stackreleases r WHERE s.id=$1 AND s.currentstackreleaseid=r.id
        RETURNING s.currentstackreleaseid,s.importreference)
        UPDATE stackreleases r SET status=$4 FROM reviewed
        WHERE r.id=reviewed.currentstackreleaseid AND reviewed.importreference IS NOT NULL AND r.status='Created'")
        .bind(id).bind(&claim.project_name).bind(&claim.service_names).bind(status.as_str()).bind(update_state)
        .execute(&mut *tx).await.map_err(storage)?;
    let name: String = row.try_get("name").map_err(storage)?;
    let spec = StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
    let stack = stack_snapshot(
        id,
        &name,
        row.try_get("description").map_err(storage)?,
        StackSource::Host,
        StackDriftPolicy::from_storage_value(row.try_get("driftpolicy").map_err(storage)?)?,
        claim.platform_id,
        &spec,
        actor,
        row.try_get("version").map_err(storage)?,
    );
    insert_snapshot_activity(
        &mut tx,
        repo.protector.as_deref(),
        claim.platform_id,
        actor,
        stack,
        &spec,
        None,
        &[],
        ActivityStatus::Information,
        |stack| ActivityEventInfo::StackImported {
            stack,
            project_name: claim.project_name,
            service_names: claim.service_names,
        },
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
    let (initial,files,clean,unowned):(String,EditorFiles,bool,bool)=sqlx::query_as(
        "SELECT h.initialrevision,h.editorfiles,h.problem IS NULL AND cardinality(h.changedfiles)=0,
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
    let mut selected = read(tx, key, id, revision).await?;
    if selected.target != host.target
        || Some(&selected.project) != common.project_name.as_ref()
        || ((rollback || automatic) && selected.selection != *host)
    {
        return Err(unavailable());
    }
    if !rollback {
        selected.editor_files = files.0;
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
) -> Result<Vec<citadel_stacks::files::FileComparison>, StackError> {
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
    files::audit_comparison(tx, actor, id, files).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_keeps_the_live_source_and_its_binding_together() {
        let current = json!({
            "Host":{"SopsFiles":[{"Path":"new.env","UseAs":".env"}]},
            "Sops":{"CredentialId":Uuid::now_v7(),"Approval":"new","Files":[{"Path":"new.env","UseAs":".env"}]}
        });
        let historical = json!({
            "Host":{"SopsFiles":[{"Path":"old.env","UseAs":".env"}]},
            "Sops":{"CredentialId":Uuid::now_v7(),"Approval":"old","Files":[{"Path":"old.env","UseAs":".env"}]},
            "Revision":"old","Services":["web"]
        });
        let plain = json!({"Host":{}, "PreDeploy":{"Commands":["run"]}});
        for release in [&historical, &plain] {
            let draft = rollback_draft(&current, release).unwrap();
            assert_eq!(draft["Host"], current["Host"]);
            assert_eq!(draft["Sops"], current["Sops"]);
            assert!(draft.get("PreDeploy").is_none());
            assert_eq!(draft["Revision"], release["Revision"]);
            assert_eq!(draft["Services"], release["Services"]);
        }
        let draft = rollback_draft(&plain, &historical).unwrap();
        assert!(draft.get("Sops").is_none());
        assert_eq!(draft["Host"], plain["Host"]);
    }
}
