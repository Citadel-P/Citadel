use super::*;
use citadel_stacks::{StackWebhookJob, can_queue_stack_webhook, stack_webhook_fingerprint};

pub(super) fn matches_applied(
    key: Protector<'_>,
    row: &sqlx::postgres::PgRow,
    fingerprint: &str,
) -> Result<bool, StackError> {
    let Some(applied) = row
        .try_get::<Option<serde_json::Value>, _>("healthappliedspec")
        .map_err(storage)?
    else {
        return Ok(false);
    };
    Ok(row
        .try_get::<Option<Uuid>, _>("healthappliedplatformid")
        .map_err(storage)?
        == Some(row.try_get("platformid").map_err(storage)?)
        && stack_webhook_fingerprint(&read_spec(key, applied)?)? == fingerprint)
}

impl PostgresStackRepository {
    pub(super) async fn enqueue_stack_webhook(
        &self,
        expected: &citadel_stacks::Stack,
        commit: Option<&str>,
        compare_paths: bool,
    ) -> Result<citadel_stacks::StackWebhookOutcome, StackError> {
        if commit.is_some_and(|sha| {
            !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return Err(StackError::Validation(
                "Webhook commit must be a full commit ID.".into(),
            ));
        }
        if expected.import_reference.is_some() {
            return Err(StackError::Conflict(
                "Deploy this imported Stack before enabling webhooks.".into(),
            ));
        }
        let expected_spec = expected.spec.as_ref().ok_or(StackError::NotFound)?;
        if !can_queue_stack_webhook(expected_spec) {
            return Err(StackError::Conflict(
                "Stack webhook configuration changed.".into(),
            ));
        }
        let fingerprint = stack_webhook_fingerprint(expected_spec)?;
        let mut tx = self.pool.begin().await.map_err(storage)?;
        let row = sqlx::query("SELECT s.currentstackreleaseid,s.lastappliedgitcommitsha,s.healthappliedspec,s.healthappliedplatformid,r.platformid,r.spec,r.status,
            EXISTS (SELECT 1 FROM stackwebhookdeployqueue q WHERE q.stackid=s.id AND q.status='Checking') AS branch_check_active FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 FOR NO KEY UPDATE OF s,r")
            .bind(expected.id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
        let spec = read_spec(
            self.protector.as_deref(),
            row.try_get("spec").map_err(storage)?,
        )?;
        if row
            .try_get::<Uuid, _>("currentstackreleaseid")
            .map_err(storage)?
            != expected.current_stack_release_id
            || stack_webhook_fingerprint(&spec)? != fingerprint
        {
            return Err(StackError::Conflict(
                "Stack webhook configuration changed.".into(),
            ));
        }
        let applied_commit: Option<String> =
            row.try_get("lastappliedgitcommitsha").map_err(storage)?;
        // An in-flight Apply can replace the installed commit before this push is claimed.
        let installed = commit
            .zip(applied_commit.as_deref())
            .is_some_and(|(commit, applied)| commit.eq_ignore_ascii_case(applied));
        let checking: bool = row.try_get("branch_check_active").map_err(storage)?;
        let applying = row.try_get::<&str, _>("status").map_err(storage)? == "Applying";
        let same_config =
            installed && matches_applied(self.protector.as_deref(), &row, &fingerprint)?;
        if same_config && !checking && !applying {
            tx.commit().await.map_err(storage)?;
            return Ok(citadel_stacks::StackWebhookOutcome::AlreadyApplied);
        }
        let uncertain = installed && !same_config && !applying;
        if uncertain {
            // A delayed receipt and a branch reset look identical after partial failure.
            // Recheck the branch at the pending retry's due time, keeping its budget.
            let pending = sqlx::query(
                "UPDATE stackwebhookdeployqueue SET dispatchedcommitsha=NULL,comparepaths=true
                WHERE stackid=$1 AND expectedstackreleaseid=$2 AND expectedspecfingerprint=$3
                AND status='Queued' AND attempts>0",
            )
            .bind(expected.id)
            .bind(expected.current_stack_release_id)
            .bind(&fingerprint)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
            if pending.rows_affected() != 0 {
                tx.commit().await.map_err(storage)?;
                return Ok(citadel_stacks::StackWebhookOutcome::Queued);
            }
        }
        let compare_paths = compare_paths || uncertain || (installed && checking);
        let StackSpec::Git {
            git_repo_id,
            branch,
            ..
        } = &spec
        else {
            return Err(StackError::NotFound);
        };
        // A receipt replaces only the pending follow-up, leaving any active
        // branch lookup in place.
        let duplicate: bool = sqlx::query_scalar(
            "SELECT EXISTS(
            SELECT 1 FROM stackwebhookdeployqueue
            WHERE stackid=$1 AND expectedspecfingerprint=$2 AND expectedstackreleaseid=$5 AND (
                (status='Queued' AND resolvedcommitsha IS NULL AND (comparepaths=$4 OR $3::text IS NULL)
                    AND lower(dispatchedcommitsha) IS NOT DISTINCT FROM lower($3))
                OR (status='Queued' AND dispatchedcommitsha IS NULL AND $3 IS NULL AND NOT $6)
                OR (status IN ('Queued','Processing') AND lower(resolvedcommitsha)=lower($3))))",
        )
        .bind(expected.id)
        .bind(&fingerprint)
        .bind(commit)
        .bind(compare_paths)
        .bind(expected.current_stack_release_id)
        .bind(applying)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?;
        if !duplicate {
            // Coalesce pending pushes for this Stack; never replace an executing claim.
            sqlx::query("DELETE FROM stackwebhookdeployqueue WHERE stackid=$1 AND status='Queued'")
                .bind(expected.id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            sqlx::query("INSERT INTO stackwebhookdeployqueue(id,stackid,gitrepositoryid,expectedstackreleaseid,expectedspecfingerprint,branch,dispatchedcommitsha,attempts,queuedat,availableat,status,comparepaths) VALUES($1,$2,$3,$4,$5,$6,$7,0,now(),now(),'Queued',$8)")
                .bind(Uuid::now_v7()).bind(expected.id).bind(git_repo_id).bind(expected.current_stack_release_id)
                .bind(fingerprint).bind(branch).bind(commit).bind(compare_paths).execute(&mut *tx).await.map_err(storage)?;
            sqlx::query("SELECT pg_notify($1, '')")
                .bind(citadel_runtime::RuntimeSignal::StackWebhooks.channel())
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
        }
        tx.commit().await.map_err(storage)?;
        Ok(citadel_stacks::StackWebhookOutcome::Queued)
    }
}

pub(super) async fn claim(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    stack_id: Uuid,
    release_id: Uuid,
    spec: &StackSpec,
    applied_git_commit: Option<&str>,
    checked_head: Option<&str>,
) -> Result<(), StackError> {
    let row = sqlx::query("SELECT * FROM stackwebhookdeployqueue WHERE id=$1 AND stackid=$2 AND status IN ('Queued','Checking') AND availableat<=now() FOR UPDATE")
        .bind(id).bind(stack_id).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or(StackError::Conflict("Webhook is no longer queued.".into()))?;
    if row
        .try_get::<Uuid, _>("expectedstackreleaseid")
        .map_err(storage)?
        != release_id
        || !can_queue_stack_webhook(spec)
        || row
            .try_get::<String, _>("expectedspecfingerprint")
            .map_err(storage)?
            != stack_webhook_fingerprint(spec)?
    {
        return Err(StackError::NotFound);
    }
    if !row.try_get::<bool, _>("comparepaths").map_err(storage)?
        && row.try_get::<i32, _>("attempts").map_err(storage)? == 0
        && let Some(commit) = row
            .try_get::<Option<String>, _>("dispatchedcommitsha")
            .map_err(storage)?
        && applied_git_commit.is_some_and(|applied| applied.eq_ignore_ascii_case(&commit))
    {
        return Err(StackError::NotFound);
    }
    let previous: Option<String> = row.try_get("resolvedcommitsha").map_err(storage)?;
    let changed = checked_head
        .zip(previous.as_deref())
        .is_some_and(|(new, old)| !new.eq_ignore_ascii_case(old));
    if !changed && row.get::<i32, _>("attempts") >= 3 {
        return Err(StackError::NotFound);
    }
    sqlx::query("UPDATE stackwebhookdeployqueue SET status='Processing',startedat=now(),attempts=CASE WHEN $2 THEN 1 ELSE attempts+1 END,resolvedcommitsha=NULL WHERE id=$1")
        .bind(id).bind(changed).execute(&mut **tx).await.map_err(storage)?;
    Ok(())
}

pub(super) async fn record_revision(
    pool: &PgPool,
    job: Uuid,
    claim: &StackOperationClaim,
    commit: &str,
) -> Result<(), StackError> {
    let written = sqlx::query(
        "WITH owner AS (
            SELECT id,currentstackreleaseid FROM stacks
            WHERE id=$1 AND currentstackreleaseid=$2 AND rowversion=$3 AND controlstate='Processing'
            FOR SHARE
         )
         UPDATE stackwebhookdeployqueue q SET resolvedcommitsha=$5 FROM owner s
         WHERE q.id=$4 AND q.stackid=s.id AND q.expectedstackreleaseid=s.currentstackreleaseid
           AND q.status='Processing'",
    )
    .bind(claim.stack_id)
    .bind(claim.release_id)
    .bind(claim.row_version)
    .bind(job)
    .bind(commit)
    .execute(pool)
    .await
    .map_err(storage)?;
    if written.rows_affected() != 1 {
        return Err(StackError::Conflict(
            "The webhook Apply was superseded.".into(),
        ));
    }
    Ok(())
}

pub(super) async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    claim: &StackOperationClaim,
    failure: Option<&str>,
) -> Result<(), StackError> {
    if failure.is_some() {
        // Failed execution is already recorded as a Stack activity. Never blindly
        // retry an unknown outcome; reconciliation calls this once it is known.
        // A receipt during execution must still check the branch, but inherits
        // the failed revision's budget until the check actually finds another head.
        sqlx::query("UPDATE stackwebhookdeployqueue next SET attempts=q.attempts,resolvedcommitsha=q.resolvedcommitsha,
            availableat=now()+make_interval(secs => 5 * power(2,q.attempts-1)::integer),lasterror=$3
            FROM stackwebhookdeployqueue q WHERE q.stackid=$1 AND q.expectedstackreleaseid=$2 AND q.status='Processing'
            AND next.stackid=q.stackid AND next.expectedstackreleaseid=q.expectedstackreleaseid
            AND next.expectedspecfingerprint=q.expectedspecfingerprint AND next.status='Queued'
            AND next.dispatchedcommitsha IS NULL AND q.resolvedcommitsha IS NOT NULL")
            .bind(claim.stack_id).bind(claim.release_id).bind(failure).execute(&mut **tx).await.map_err(storage)?;
        sqlx::query("UPDATE stackwebhookdeployqueue q SET status='Queued',startedat=NULL,availableat=now()+make_interval(secs => 5 * power(2,attempts-1)::integer),lasterror=$3 WHERE stackid=$1 AND expectedstackreleaseid=$2 AND status='Processing' AND attempts<3 AND NOT EXISTS(SELECT 1 FROM stackwebhookdeployqueue next WHERE next.stackid=q.stackid AND next.status='Queued')")
            .bind(claim.stack_id).bind(claim.release_id).bind(failure).execute(&mut **tx).await.map_err(storage)?;
    }
    sqlx::query("DELETE FROM stackwebhookdeployqueue WHERE stackid=$1 AND expectedstackreleaseid=$2 AND status='Processing'")
        .bind(claim.stack_id).bind(claim.release_id).execute(&mut **tx).await.map_err(storage)?;
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(citadel_runtime::RuntimeSignal::StackWebhooks.channel())
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    Ok(())
}

pub(super) async fn settle_redundant(
    key: Protector<'_>,
    pool: &PgPool,
    job: Uuid,
    head: &str,
    expected_version: i64,
) -> Result<bool, StackError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    // Enqueue and the Apply claim lock the Stack before its queue rows; keep that order.
    let locked = sqlx::query(
        "SELECT s.id FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
         WHERE s.id=(SELECT stackid FROM stackwebhookdeployqueue WHERE id=$1)
         FOR NO KEY UPDATE OF s,r",
    )
    .bind(job)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?;
    if locked.is_none() {
        return Ok(false);
    }
    let Some(row) = sqlx::query(
        "SELECT q.expectedspecfingerprint,s.healthappliedspec,s.healthappliedplatformid,r.platformid
         FROM stackwebhookdeployqueue q
         JOIN stacks s ON s.id=q.stackid
         JOIN stackreleases r ON r.id=s.currentstackreleaseid
         WHERE q.id=$1 AND q.status='Checking' AND (q.dispatchedcommitsha IS NULL OR q.comparepaths)
           AND q.expectedstackreleaseid=s.currentstackreleaseid AND s.controlstate='Idle'
           AND lower(s.lastappliedgitcommitsha)=lower($2) AND s.rowversion=$3
         FOR UPDATE OF q",
    )
    .bind(job)
    .bind(head)
    .bind(expected_version)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?
    else {
        return Ok(false);
    };
    // The applied commit is recorded with the configuration of that successful full Apply.
    if !matches_applied(
        key,
        &row,
        row.try_get("expectedspecfingerprint").map_err(storage)?,
    )? {
        return Ok(false);
    }
    sqlx::query("DELETE FROM stackwebhookdeployqueue WHERE id=$1")
        .bind(job)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    tx.commit().await.map_err(storage)?;
    Ok(true)
}

/// The webhook worker owns the active check. A Checking row survives worker
/// restart and cannot be replaced by enqueue while external Git work runs.
pub(super) async fn reserve(
    key: Protector<'_>,
    pool: &PgPool,
    job: Uuid,
) -> Result<Option<i64>, StackError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    let stack = sqlx::query(
        "SELECT s.id,s.rowversion,s.controlstate,s.currentstackreleaseid,r.spec,p.status AS platformstatus
         FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
         JOIN platforms p ON p.id=r.platformid
         WHERE s.id=(SELECT stackid FROM stackwebhookdeployqueue WHERE id=$1)
         FOR NO KEY UPDATE OF s,r",
    )
    .bind(job)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?;
    let Some(stack) = stack else { return Ok(None) };
    let spec = read_spec(key, stack.try_get("spec").map_err(storage)?)?;
    let row = sqlx::query(
        "SELECT expectedstackreleaseid,expectedspecfingerprint,dispatchedcommitsha,resolvedcommitsha,comparepaths
         FROM stackwebhookdeployqueue WHERE id=$1 AND status IN ('Queued','Checking') AND availableat<=now() FOR UPDATE",
    )
    .bind(job)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?;
    let Some(row) = row else { return Ok(None) };
    if !can_queue_stack_webhook(&spec)
        || row.get::<Uuid, _>("expectedstackreleaseid")
            != stack.get::<Uuid, _>("currentstackreleaseid")
        || row.get::<String, _>("expectedspecfingerprint") != stack_webhook_fingerprint(&spec)?
    {
        return Err(StackError::NotFound);
    }
    if stack.get::<String, _>("platformstatus") != "Online"
        || stack.get::<String, _>("controlstate") != "Idle"
    {
        return Ok(None);
    }
    if row
        .get::<Option<String>, _>("dispatchedcommitsha")
        .is_none()
        || (row.get::<bool, _>("comparepaths")
            && row.get::<Option<String>, _>("resolvedcommitsha").is_none())
    {
        sqlx::query("UPDATE stackwebhookdeployqueue SET status='Checking' WHERE id=$1")
            .bind(job)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
    }
    tx.commit().await.map_err(storage)?;
    Ok(Some(stack.get("rowversion")))
}

pub(super) async fn defer(pool: &PgPool, job: Uuid, error: &str) -> Result<(), StackError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    // Enqueue and Apply acquire Stack/Release before editing queue rows.
    sqlx::query("SELECT s.id FROM stacks s WHERE s.id=(SELECT stackid FROM stackwebhookdeployqueue WHERE id=$1) FOR NO KEY UPDATE")
        .bind(job).fetch_optional(&mut *tx).await.map_err(storage)?;
    // A failed lookup observed no revision. Retrying it also covers an
    // identical follow-up that arrived while Git was responding.
    sqlx::query("DELETE FROM stackwebhookdeployqueue pending USING stackwebhookdeployqueue checking
        WHERE checking.id=$1 AND checking.status='Checking' AND pending.status='Queued'
          AND pending.stackid=checking.stackid AND pending.expectedspecfingerprint=checking.expectedspecfingerprint
          AND pending.expectedstackreleaseid=checking.expectedstackreleaseid
          AND pending.resolvedcommitsha IS NULL
          AND lower(pending.dispatchedcommitsha) IS NOT DISTINCT FROM lower(checking.dispatchedcommitsha)
          AND (pending.dispatchedcommitsha IS NULL OR pending.comparepaths=checking.comparepaths)")
        .bind(job).execute(&mut *tx).await.map_err(storage)?;
    let retried = sqlx::query(
        "UPDATE stackwebhookdeployqueue q
         SET status='Queued',attempts=attempts+1,lasterror=$2,
             availableat=now()+make_interval(secs => 5 * power(2,attempts)::integer)
         WHERE id=$1 AND status='Checking' AND attempts<2
           AND NOT EXISTS (SELECT 1 FROM stackwebhookdeployqueue next WHERE next.stackid=q.stackid AND next.status='Queued')",
    )
    .bind(job)
    .bind(error)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    if retried.rows_affected() == 0 {
        let retired = sqlx::query(
            "WITH retired AS (DELETE FROM stackwebhookdeployqueue WHERE id=$1 AND status='Checking' RETURNING stackid,attempts)
             SELECT s.id,s.name,r.platformid FROM retired q JOIN stacks s ON s.id=q.stackid
             JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE q.attempts>=2",
        )
        .bind(job)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?;
        if let Some(retired) = retired {
            super::activity::insert_stack_activity(
                &mut tx,
                retired.get("id"),
                retired.get::<&str, _>("name"),
                retired.get("platformid"),
                ActorId::new(Uuid::from_u128(1)),
                ActivityEventInfo::StackApplied {
                    stack: None,
                    result: citadel_activities::StackResultActivitySnapshot::new(
                        None,
                        Some(
                            "Could not check the configured Git branch after three attempts."
                                .into(),
                        ),
                        None,
                        Default::default(),
                    ),
                },
                ActivityStatus::Failure,
            )
            .await?;
        }
    }
    tx.commit().await.map_err(storage)?;
    Ok(())
}

pub(super) fn ready(
    pool: &PgPool,
    limit: i64,
) -> BoxFuture<'_, Result<Vec<StackWebhookJob>, StackError>> {
    Box::pin(async move {
        sqlx::query("SELECT q.id,q.stackid,q.gitrepositoryid,q.branch,(q.dispatchedcommitsha IS NULL OR (q.comparepaths AND q.resolvedcommitsha IS NULL)) unresolved FROM stackwebhookdeployqueue q JOIN stacks s ON s.id=q.stackid
            JOIN stackreleases r ON r.id=s.currentstackreleaseid
            JOIN platforms p ON p.id=r.platformid AND p.status='Online'
            WHERE (q.status='Checking' OR (q.status='Queued' AND NOT EXISTS (
                SELECT 1 FROM stackwebhookdeployqueue active WHERE active.stackid=q.stackid AND active.status='Checking'
            ))) AND q.availableat<=now() AND s.controlstate='Idle' ORDER BY q.availableat,q.queuedat,q.id LIMIT $1")
            .bind(limit.clamp(1,100)).fetch_all(pool).await.map_err(storage)?.into_iter()
            .map(|row| {
                let unresolved: bool = row.try_get("unresolved").map_err(storage)?;
                Ok(StackWebhookJob {
                    id: row.try_get("id").map_err(storage)?,
                    stack_id: row.try_get("stackid").map_err(storage)?,
                    unresolved_branch: if unresolved {
                        Some((row.try_get("gitrepositoryid").map_err(storage)?, row.try_get("branch").map_err(storage)?))
                    } else {
                        None
                    },
                })
            }).collect()
    })
}
