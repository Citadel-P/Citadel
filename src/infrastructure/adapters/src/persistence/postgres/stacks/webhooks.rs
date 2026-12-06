use super::*;
use citadel_stacks::{StackWebhookJob, can_queue_stack_webhook, stack_webhook_fingerprint};

impl PostgresStackRepository {
    pub(super) async fn enqueue_stack_webhook(
        &self,
        expected: &citadel_stacks::Stack,
        commit: Option<&str>,
    ) -> Result<citadel_stacks::StackWebhookOutcome, StackError> {
        if commit.is_some_and(|sha| {
            !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return Err(StackError::Validation(
                "Webhook commit must be a full commit ID.".into(),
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
        let row = sqlx::query("SELECT s.currentstackreleaseid,s.lastappliedgitcommitsha,r.spec,r.status FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 FOR NO KEY UPDATE OF s,r")
            .bind(expected.id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
        let spec = StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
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
        if row.try_get::<&str, _>("status").map_err(storage)? != "Applying"
            && commit
                .zip(applied_commit.as_deref())
                .is_some_and(|(commit, applied)| commit.eq_ignore_ascii_case(applied))
        {
            tx.commit().await.map_err(storage)?;
            return Ok(citadel_stacks::StackWebhookOutcome::AlreadyApplied);
        }
        let StackSpec::Git {
            git_repo_id,
            branch,
            ..
        } = &spec
        else {
            return Err(StackError::NotFound);
        };
        // A delivery without a revision may refer to a newer branch head. It always
        // replaces queued work, so a branch check already in progress can settle only
        // the row it observed and never a later receipt.
        let duplicate: bool = sqlx::query_scalar(
            "SELECT EXISTS(
            SELECT 1 FROM stackwebhookdeployqueue
            WHERE stackid=$1 AND expectedspecfingerprint=$2 AND status IN ('Queued','Processing')
              AND $3::text IS NOT NULL AND lower(dispatchedcommitsha)=lower($3))",
        )
        .bind(expected.id)
        .bind(&fingerprint)
        .bind(commit)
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
            sqlx::query("INSERT INTO stackwebhookdeployqueue(id,stackid,gitrepositoryid,expectedstackreleaseid,expectedspecfingerprint,branch,dispatchedcommitsha,attempts,queuedat,availableat,status) VALUES($1,$2,$3,$4,$5,$6,$7,0,now(),now(),'Queued')")
                .bind(Uuid::now_v7()).bind(expected.id).bind(git_repo_id).bind(expected.current_stack_release_id)
                .bind(fingerprint).bind(branch).bind(commit).execute(&mut *tx).await.map_err(storage)?;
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
) -> Result<(), StackError> {
    let row = sqlx::query("SELECT * FROM stackwebhookdeployqueue WHERE id=$1 AND stackid=$2 AND status='Queued' AND availableat<=now() FOR UPDATE")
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
    if row.try_get::<i32, _>("attempts").map_err(storage)? == 0
        && let Some(commit) = row
            .try_get::<Option<String>, _>("dispatchedcommitsha")
            .map_err(storage)?
        && applied_git_commit.is_some_and(|applied| applied.eq_ignore_ascii_case(&commit))
    {
        return Err(StackError::NotFound);
    }
    sqlx::query("UPDATE stackwebhookdeployqueue SET status='Processing',startedat=now(),attempts=attempts+1,resolvedcommitsha=NULL WHERE id=$1")
        .bind(id).execute(&mut **tx).await.map_err(storage)?;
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
    pool: &PgPool,
    job: Uuid,
    head: &str,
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
         WHERE q.id=$1 AND q.status='Queued' AND q.dispatchedcommitsha IS NULL
           AND q.resolvedcommitsha IS NULL
           AND q.expectedstackreleaseid=s.currentstackreleaseid AND s.controlstate='Idle'
           AND lower(s.lastappliedgitcommitsha)=lower($2)
         FOR UPDATE OF q",
    )
    .bind(job)
    .bind(head)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?
    else {
        return Ok(false);
    };
    // The applied commit is recorded with the configuration of that successful full Apply.
    let applied: Option<serde_json::Value> = row.try_get("healthappliedspec").map_err(storage)?;
    let same_configuration = match applied {
        Some(applied) => {
            stack_webhook_fingerprint(&StackSpec::from_storage_value(applied)?)?
                == row
                    .try_get::<String, _>("expectedspecfingerprint")
                    .map_err(storage)?
                && row
                    .try_get::<Option<Uuid>, _>("healthappliedplatformid")
                    .map_err(storage)?
                    == Some(row.try_get::<Uuid, _>("platformid").map_err(storage)?)
        }
        None => false,
    };
    if !same_configuration {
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

pub(super) async fn defer(pool: &PgPool, job: Uuid, error: &str) -> Result<(), StackError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    sqlx::query(
        "UPDATE stackwebhookdeployqueue
         SET attempts=attempts+1,lasterror=$2,
             availableat=now()+make_interval(secs => 5 * power(2,attempts)::integer)
         WHERE id=$1 AND status='Queued' AND dispatchedcommitsha IS NULL AND resolvedcommitsha IS NULL",
    )
    .bind(job)
    .bind(error)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    sqlx::query(
        "DELETE FROM stackwebhookdeployqueue WHERE id=$1 AND status='Queued' AND attempts>=3",
    )
    .bind(job)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    tx.commit().await.map_err(storage)?;
    Ok(())
}

pub(super) fn ready(
    pool: &PgPool,
    limit: i64,
) -> BoxFuture<'_, Result<Vec<StackWebhookJob>, StackError>> {
    Box::pin(async move {
        sqlx::query("SELECT q.id,q.stackid,q.gitrepositoryid,q.branch,q.dispatchedcommitsha IS NULL AND q.resolvedcommitsha IS NULL unresolved FROM stackwebhookdeployqueue q JOIN stacks s ON s.id=q.stackid WHERE q.status='Queued' AND q.availableat<=now() AND s.controlstate='Idle' ORDER BY q.availableat,q.queuedat,q.id LIMIT $1")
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
