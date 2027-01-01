use super::*;

/// Edits and Apply may replace the observed image. Drop display data in the
/// same write, leaving digest decisions and unrelated services alone.
pub(super) fn invalidate_observation(
    row: &PgRow,
    invalidate_git: bool,
    services: &[String],
) -> Result<Option<Value>, StackError> {
    let mut state =
        StackUpdateState::from_storage_value(row.try_get("stackupdatestate").map_err(storage)?)?;
    if invalidate_git {
        state.invalidate_git_check();
    }
    let (StackUpdateState::WebEditor {
        recreate_stack_on_new_image_state,
    }
    | StackUpdateState::Git {
        recreate_stack_on_new_image_state,
        ..
    }) = &mut state;
    let mut changed = invalidate_git;
    for image in &mut recreate_stack_on_new_image_state.auto_update_states {
        if !image.image_details.is_empty()
            && (services.is_empty() || services.contains(&image.service_name))
        {
            image.image_details.clear();
            changed = true;
        }
    }
    changed.then(|| state.to_storage_value()).transpose()
}

pub(super) async fn lock_registry(
    tx: &mut Transaction<'_, Postgres>,
    registry: Option<Uuid>,
    observed: &citadel_stacks::StackRegistryObservation,
) -> Result<(Uuid, i64), StackError> {
    use super::super::registries::pull_configuration;
    let stale =
        || StackError::Conflict("The Stack registry observation is stale. Check again.".into());
    if registry != Some(observed.registry_id) {
        return Err(stale());
    }
    pull_configuration::lock_revision(tx, registry, &observed.revision, observed.oldest_checked_at)
        .await
        .map_err(storage)?
        .ok_or_else(stale)
}

/// Keep the observed revisions stable through the decision or Apply claim.
/// Always take the Stack lock first, in the same order as Apply.
pub(super) async fn lock_git_inputs(
    tx: &mut Transaction<'_, Postgres>,
    release: Uuid,
    inputs: GitCheckInputs,
) -> Result<(), StackError> {
    sqlx::query(
        "SELECT 1 FROM stackreleases r JOIN gitrepositoryrefs ref
        ON ref.gitrepositoryid=CASE WHEN pg_input_is_valid(r.spec->>'GitRepoId','uuid')
            THEN (r.spec->>'GitRepoId')::uuid END AND ref.branch=r.spec->>'Branch'
        WHERE r.id=$1 AND ref.status='Healthy'
          AND COALESCE(r.gitcheckrevision,r.id)=$2 AND COALESCE(ref.gitcheckrevision,ref.id)=$3
        FOR SHARE OF r,ref",
    )
    .bind(release)
    .bind(inputs.release_revision)
    .bind(inputs.ref_revision)
    .fetch_optional(&mut **tx)
    .await
    .map_err(storage)?
    .ok_or_else(|| StackError::Conflict("The Stack Git inputs changed. Check again.".into()))?;
    Ok(())
}

pub(super) async fn save(
    store: &PostgresStackRepository,
    actor: ActorId,
    administrator: bool,
    expected: &citadel_stacks::Stack,
    check: &citadel_stacks::StackUpdateCheck,
    git_inputs: Option<GitCheckInputs>,
) -> Result<(), StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    ensure_access(
        &mut tx,
        actor,
        administrator,
        expected.id,
        policy::WriteStack::REQUIREMENT,
    )
    .await?;
    let state = &check.state;
    let inputs = git_inputs.map(|pair| vec![pair.release_revision, pair.ref_revision]);
    // Apply may refresh image metadata while the workflow waits for probes.
    // Advance only an unbroken sequence of checks on the exact committed
    // release. Fence a worker that read the receipt before this transaction
    // and the Stack after it by advancing the run revision in the same write.
    if !sqlx::query_scalar::<_, bool>(
        "WITH refreshed AS (
            UPDATE stacks SET stackupdatestate=$4,rowversion=rowversion+1,
                checkedgitinputs=COALESCE($5,checkedgitinputs)
            WHERE id=$1 AND rowversion=$2 AND currentstackreleaseid=$3 AND controlstate='Idle'
            RETURNING id,rowversion
        ), advanced AS (
            UPDATE workflowruns w SET healthstackversion=s.rowversion,
                rowversion=w.rowversion+1,nextcheck=clock_timestamp()
            FROM refreshed s, operationreceipts o
            WHERE w.stackid=s.id AND w.finishedat IS NULL AND w.healthyat IS NULL
              AND o.id=w.operationid AND o.targetid=s.id AND o.actorid=w.actorid
              AND o.kind='Stack' AND o.releaseid=$3 AND o.status='Succeeded' AND o.finishedat IS NOT NULL
              AND COALESCE(w.healthstackversion,o.claimversion+1)=$2
            RETURNING pg_notify('citadel_workflow_work','')
        )
        SELECT EXISTS(SELECT FROM refreshed)",
    )
    .bind(expected.id)
    .bind(expected.row_version)
    .bind(expected.current_stack_release_id)
    .bind(state.to_storage_value()?)
    .bind(inputs)
    .fetch_one(&mut *tx)
    .await
    .map_err(storage)?
    {
        return Err(StackError::Conflict(
            "The Stack or its Git inputs changed during the update check. Check again.".into(),
        ));
    }
    if let Some(inputs) = git_inputs {
        lock_git_inputs(&mut tx, expected.current_stack_release_id, inputs).await?;
    }
    if let Some((id, version)) = check.git_association {
        sqlx::query(
            "SELECT id FROM gitrepositories WHERE id=$1 AND associationversion=$2 FOR SHARE",
        )
        .bind(id)
        .bind(version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?
        .ok_or_else(|| StackError::Conflict("The Stack Git source changed. Check again.".into()))?;
    }
    // The Stack CAS and revision locks must both succeed before committing
    // the state or queuing any alert resolution.
    if let Some(observed) = &check.registry {
        let registry = expected
            .spec
            .as_ref()
            .and_then(|spec| spec.common().registry_id);
        lock_registry(&mut tx, registry, observed).await?;
    }
    let resolution = &crate::persistence::postgres::alerts::update_resolution::stack_images(state);
    crate::persistence::postgres::alerts::update_resolution::enqueue(
        &mut tx,
        expected.id,
        resolution,
    )
    .await
    .map_err(storage)?;
    crate::persistence::postgres::alerts::update_resolution::enqueue_stack_git(
        &mut tx,
        expected.id,
        state,
    )
    .await
    .map_err(storage)?;
    tx.commit().await.map_err(storage)
}
pub(super) async fn candidates(
    pool: &PgPool,
    after: Uuid,
    images: bool,
    limit: i64,
    reference: Option<Uuid>,
) -> Result<Vec<StackCheckCandidate>, StackError> {
    let limit = limit.clamp(1, 100);
    if images {
        let ids = sqlx::query_scalar("SELECT s.id FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
            JOIN platforms p ON p.id=r.platformid WHERE s.id>$1 AND s.controlstate='Idle' AND p.status='Online'
            AND r.status IN ('Healthy','Degraded') AND r.spec->>'UpdateBehavior' IN ('Notify','StackAutoDeploy','ServiceAutoDeploy')
            AND (s.lastappliedspec IS NOT NULL OR (s.importreference IS NOT NULL AND (s.stacksource<>'Git' OR stack_import_git_matches(s.importreference,r.spec))))
            AND COALESCE(r.spec->>'RegistryId','') NOT IN ('','00000000-0000-0000-0000-000000000000')
            AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone','DockerSwarm') ORDER BY s.id LIMIT $2")
            .bind(after).bind(limit).fetch_all(pool).await.map_err(storage)?;
        return Ok(ids
            .into_iter()
            .map(|id| StackCheckCandidate {
                id,
                work: citadel_stacks::StackCheckWork::Images,
            })
            .collect());
    }
    let rows = sqlx::query_as::<_, (Uuid, Uuid, Uuid, Option<i64>)>(include_str!(
        "git_check_candidates.sql"
    ))
    .bind(after)
    .bind(limit)
    .bind(reference)
    .fetch_all(pool)
    .await
    .map_err(storage)?;
    Ok(rows
        .into_iter()
        .map(|(id, release_revision, ref_revision, pending_version)| {
            let inputs = GitCheckInputs {
                release_revision,
                ref_revision,
            };
            let work = match pending_version {
                Some(version) => citadel_stacks::StackCheckWork::PendingGit(inputs, version),
                None => citadel_stacks::StackCheckWork::CompareGit(inputs),
            };
            StackCheckCandidate { id, work }
        })
        .collect())
}

/// Earlier candidates in the same page can spend minutes applying a Stack.
pub(super) async fn pending_git_action(
    pool: &PgPool,
    id: Uuid,
    version: i64,
    inputs: GitCheckInputs,
) -> Result<Option<citadel_stacks::StackUpdateAction>, StackError> {
    let row = sqlx::query("SELECT s.name,s.stackupdatestate,r.id,CASE WHEN s.importreference IS NOT NULL OR
        (r.spec ? 'Sops' AND r.spec #>> '{Sops,CredentialId}' IS NULL) THEN 'Notify' ELSE r.spec->>'UpdateBehavior' END AS behavior,
        ref.branch,ref.lastsyncedat,r.source->>'GitRepositoryName' AS repository_name
        FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
        JOIN platforms p ON p.id=r.platformid AND p.status='Online'
        JOIN gitrepositoryrefs ref ON ref.branch=r.spec->>'Branch' AND ref.status='Healthy'
          AND ref.gitrepositoryid=CASE WHEN pg_input_is_valid(r.spec->>'GitRepoId','uuid') THEN (r.spec->>'GitRepoId')::uuid END
        WHERE s.id=$1 AND s.rowversion=$2 AND s.controlstate='Idle' AND r.status IN ('Healthy','Degraded')
          AND COALESCE(r.gitcheckrevision,r.id)=$3 AND COALESCE(ref.gitcheckrevision,ref.id)=$4
          AND s.checkedgitinputs=ARRAY[$3,$4]")
        .bind(id).bind(version).bind(inputs.release_revision).bind(inputs.ref_revision)
        .fetch_optional(pool).await.map_err(storage)?;
    row.map(|row| {
        Ok(citadel_stacks::StackUpdateAction {
            image_observation: None,
            id,
            row_version: version,
            current_stack_release_id: row.try_get("id").map_err(storage)?,
            name: row.try_get("name").map_err(storage)?,
            branch: Some(row.try_get("branch").map_err(storage)?),
            repository_name: row.try_get("repository_name").map_err(storage)?,
            behavior: serde_json::from_value(Value::String(
                row.try_get("behavior").map_err(storage)?,
            ))
            .map_err(storage)?,
            service_only_supported: false,
            pending_sync_at: Some(row.try_get("lastsyncedat").map_err(storage)?),
            applied_commit: None,
            stack_update_state: StackUpdateState::from_storage_value(
                row.try_get("stackupdatestate").map_err(storage)?,
            )?,
        })
    })
    .transpose()
}

/// Consume this successful sync once before retrying an automatic Apply. Full checks
/// record their own LastCheckedAt. Notify observations never write this cursor.
pub(super) async fn claim_git_apply_retry(
    pool: &PgPool,
    id: Uuid,
    version: i64,
    inputs: GitCheckInputs,
) -> Result<bool, StackError> {
    Ok(sqlx::query("UPDATE stackreleases r SET lastgitapplysyncat=ref.lastsyncedat
        FROM stacks s, gitrepositoryrefs ref
        WHERE s.id=$1 AND s.currentstackreleaseid=r.id AND s.rowversion=$2 AND s.controlstate='Idle'
          AND r.spec->>'UpdateBehavior'='StackAutoDeploy' AND r.status IN ('Healthy','Degraded')
          AND ref.branch=r.spec->>'Branch' AND ref.status='Healthy'
          AND ref.gitrepositoryid=CASE WHEN pg_input_is_valid(r.spec->>'GitRepoId','uuid') THEN (r.spec->>'GitRepoId')::uuid END
          AND COALESCE(r.gitcheckrevision,r.id)=$3 AND COALESCE(ref.gitcheckrevision,ref.id)=$4
          AND s.checkedgitinputs=ARRAY[$3,$4] AND (r.lastgitapplysyncat IS NULL OR r.lastgitapplysyncat<ref.lastsyncedat)")
        .bind(id).bind(version).bind(inputs.release_revision).bind(inputs.ref_revision)
        .execute(pool).await.map_err(storage)?.rows_affected()==1)
}
