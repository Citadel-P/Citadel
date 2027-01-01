use super::*;
use citadel_primitives::WebhookConfig;

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn enqueue_sync_impl<'a>(
        &'a self,
        actor_id: ActorId,
        id: Uuid,
        branch: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        self.enqueue(actor_id, id, branch, queries::Request::Manual)
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn enqueue_webhook_impl<'a>(
        &'a self,
        actor_id: ActorId,
        id: Uuid,
        branch: &'a str,
        expected: &'a WebhookConfig,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        self.enqueue(
            actor_id,
            id,
            Some(branch),
            queries::Request::Webhook(expected),
        )
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn enqueue_due_impl<'a>(
        &'a self,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<Uuid>, GitRepositoryExecutionError>> {
        Box::pin(async move {
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            let rows = sqlx::query(
                r#"
SELECT repository.id, branch.branch, repository.createdbyactorid
FROM git_schedule_branches branch JOIN gitrepositories repository ON repository.id=branch.id
WHERE repository.xmin=branch.repository_version AND branch.due <= CURRENT_TIMESTAMP AND repository.controlstate='Idle' AND repository.syncmode='PullInterval'
ORDER BY branch.priority,repository.id,branch.branch
FOR NO KEY UPDATE OF repository SKIP LOCKED
LIMIT $1
"#,
            )
            .bind(i64::try_from(limit).unwrap_or(100))
            .fetch_all(&mut *transaction)
            .await
            .map_err(storage)?;
            let mut owners = Vec::with_capacity(rows.len());
            for row in &rows {
                let id: Uuid = row.try_get("id").map_err(storage)?;
                owners.push(id);
                let branch: String = row.try_get("branch").map_err(storage)?;
                let actor_id: Uuid = row.try_get("createdbyactorid").map_err(storage)?;
                upsert_pending_ref(&mut transaction, id, &branch, "Poll", None).await?;
                sqlx::query(
                    "UPDATE gitrepositories SET status='Pending', controlstate='Queued', controltriggeredby=$2, controlstartedat=NULL, rowversion=rowversion+1 WHERE id=$1",
                )
                .bind(id)
                .bind(actor_id)
                .execute(&mut *transaction)
                .await
                .map_err(storage)?;
            }
            if !rows.is_empty() {
                sqlx::query("SELECT pg_notify('citadel_git_work','')")
                    .execute(&mut *transaction)
                    .await
                    .map_err(storage)?;
            }
            transaction.commit().await.map_err(storage)?;
            Ok(owners)
        })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn claim_next_impl<'a>(
        &'a self,
        stale_before: DateTime<Utc>,
    ) -> BoxFuture<'a, Result<Option<GitSyncClaim>, GitRepositoryExecutionError>> {
        Box::pin(async move {
            self.recover_stale(stale_before).await?;
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            let row = sqlx::query(
                r#"
SELECT reference.id AS referenceid, reference.branch, reference.synctrigger, reference.resolvedcommitsha, reference.lasterror,
       repository.id, repository.name, repository.url, repository.defaultbranch,
       repository.associationversion, repository.credentialid, repository.syncmode, repository.syncintervalminutes, repository.onclone, repository.onpull,
       COALESCE(repository.controltriggeredby, repository.createdbyactorid) AS actorid
FROM gitrepositoryrefs reference
JOIN gitrepositories repository ON repository.id=reference.gitrepositoryid
WHERE reference.status='Pending' AND repository.controlstate='Queued'
  AND (reference.buildassociationversion IS NULL OR reference.buildassociationversion=repository.associationversion)
  AND NOT EXISTS (
    SELECT 1 FROM gitrepositoryrefs active
    WHERE active.gitrepositoryid=repository.id AND active.status='Syncing'
  )
ORDER BY reference.lastsyncedat, reference.id
FOR NO KEY UPDATE OF repository, reference SKIP LOCKED
LIMIT 1
"#,
            )
            .fetch_optional(&mut *transaction)
            .await
            .map_err(storage)?;
            let Some(row) = row else {
                transaction.commit().await.map_err(storage)?;
                return Ok(None);
            };
            let reference_id: Uuid = row.try_get("referenceid").map_err(storage)?;
            let repository_id: Uuid = row.try_get("id").map_err(storage)?;
            let started_at = Utc::now();
            let started_at: DateTime<Utc> = sqlx::query_scalar(
                "UPDATE gitrepositoryrefs SET status='Syncing', lastsyncedat=GREATEST($2,lastsyncedat+INTERVAL '1 microsecond') WHERE id=$1 RETURNING lastsyncedat",
            )
            .bind(reference_id)
            .bind(started_at)
            .fetch_one(&mut *transaction)
            .await
            .map_err(storage)?;
            sqlx::query(
                "UPDATE gitrepositories SET controlstate='Processing', status='Pending', controlstartedat=$2, rowversion=rowversion+1 WHERE id=$1",
            )
            .bind(repository_id)
            .bind(started_at.timestamp())
            .execute(&mut *transaction)
            .await
            .map_err(storage)?;
            let claim = GitSyncClaim {
                started_at,
                trigger: row.try_get("synctrigger").map_err(storage)?,
                previous_commit: row.try_get("resolvedcommitsha").map_err(storage)?,
                previous_error: row.try_get("lasterror").map_err(storage)?,
                repository: map_source(&row)?,
                reference_id,
                branch: row.try_get("branch").map_err(storage)?,
                actor_id: ActorId::new(row.try_get("actorid").map_err(storage)?),
            };
            transaction.commit().await.map_err(storage)?;
            Ok(Some(claim))
        })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn complete_impl<'a>(
        &'a self,
        claim: &'a GitSyncClaim,
        result: &'a SyncResult,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        Box::pin(async move { finish_sync(&self.pool, claim, Some(result), None).await })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn fail_impl<'a>(
        &'a self,
        claim: &'a GitSyncClaim,
        message: &'a str,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        Box::pin(async move { finish_sync(&self.pool, claim, None, Some(message)).await })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    // Recovery is bounded independently of claim throughput. A failed recovery
    // is retried, and clones of this repository share the same clock.
    async fn recover_stale(
        &self,
        stale_before: DateTime<Utc>,
    ) -> Result<(), GitRepositoryExecutionError> {
        let mut last = self.last_recovery.lock().await;
        if last.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(60)) {
            return Ok(());
        }
        let mut transaction = self.pool.begin().await.map_err(storage)?;
        let recovered = sqlx::query(
                r#"
WITH candidates AS MATERIALIZED (
  SELECT repository.id, (COALESCE(jsonb_array_length(repository.onclone::jsonb->'commands'),0)>0 OR COALESCE(jsonb_array_length(repository.onpull::jsonb->'commands'),0)>0) AS hooks FROM gitrepositories repository
  WHERE EXISTS (SELECT 1 FROM gitrepositoryrefs reference
                WHERE reference.gitrepositoryid=repository.id AND reference.status='Syncing' AND reference.lastsyncedat<$1)
  ORDER BY repository.id FOR NO KEY UPDATE SKIP LOCKED LIMIT 100
), stale AS (
  UPDATE gitrepositoryrefs reference
  SET status=CASE WHEN candidates.hooks THEN 'Degraded' ELSE 'Pending' END,
      lasterror=CASE WHEN candidates.hooks THEN 'Synchronization interrupted. Review hook side effects and run Sync manually.' ELSE 'Previous synchronization was interrupted.' END
  FROM candidates WHERE reference.gitrepositoryid=candidates.id
    AND reference.status='Syncing' AND reference.lastsyncedat<$1
  RETURNING reference.gitrepositoryid,reference.branch, candidates.hooks
), interrupted AS (
  UPDATE workflowstepclaims c SET outcome='Unconfirmed',finishedat=clock_timestamp()
  FROM stale WHERE stale.hooks AND c.kind='GitSync' AND c.outcome IS NULL
    AND c.targetid=stale.gitrepositoryid AND c.gitbranch=stale.branch
  RETURNING c.runid
), wake AS (
  UPDATE workflowruns SET nextcheck=clock_timestamp(),rowversion=rowversion+1
  WHERE id IN (SELECT runid FROM interrupted) AND finishedat IS NULL
  RETURNING pg_notify('citadel_workflow_work','')
)
UPDATE gitrepositories
SET controlstate=CASE WHEN stale.hooks AND NOT EXISTS (SELECT 1 FROM gitrepositoryrefs pending WHERE pending.gitrepositoryid=gitrepositories.id AND pending.status='Pending') THEN 'Idle' ELSE 'Queued' END,
    status=CASE WHEN stale.hooks THEN 'Degraded' ELSE 'Pending' END, controlstartedat=NULL, rowversion=rowversion+1
FROM stale WHERE gitrepositories.id=stale.gitrepositoryid
"#,
            )
            .bind(stale_before)
            .execute(&mut *transaction)
            .await
            .map_err(storage)?;
        if recovered.rows_affected() > 0 {
            sqlx::query("SELECT pg_notify('citadel_resource_recovery','git')")
                .execute(&mut *transaction)
                .await
                .map_err(storage)?;
        }
        transaction.commit().await.map_err(storage)?;
        *last = Some(tokio::time::Instant::now());
        Ok(())
    }
}
