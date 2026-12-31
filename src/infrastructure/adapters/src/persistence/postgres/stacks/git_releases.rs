use super::*;

impl PostgresStackRepository {
    pub(super) fn record_apply_source_impl<'a>(
        &'a self,
        claim: &'a mut StackOperationClaim,
        source: &'a StackReleaseSource,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            // Branch resolution happens after the durable claim. Only a previously
            // completed release has a binding snapshot (even an empty one).
            // A failed draft can have the same SHA as an older healthy release.
            let row = sqlx::query(
                "SELECT r.version, s.lastappliedgitcommitsha AS applied,
                        CASE WHEN r.resourcebindings IS NOT NULL THEN
                          COALESCE(r.source->>'ResolvedCommitSha',r.source->>'resolvedCommitSha')
                        END AS previous
                 FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid AND r.stackid=s.id
                 WHERE s.id=$1 AND r.id=$2 AND s.rowversion=$3
                   AND s.controlstate='Processing' AND r.status='Applying'
                 FOR NO KEY UPDATE OF s,r",
            )
            .bind(claim.stack_id)
            .bind(claim.release_id)
            .bind(claim.row_version)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or_else(|| StackError::Conflict("The Stack changed before its source could be recorded.".into()))?;
            let applied: Option<&str> = row.try_get("applied").map_err(storage)?;
            let previous: Option<&str> = row.try_get("previous").map_err(storage)?;
            let mut release = claim.release_id;
            if let (Some(applied), Some(previous)) = (applied, previous)
                && applied.eq_ignore_ascii_case(previous)
                && !previous.eq_ignore_ascii_case(&source.resolved_commit_sha)
            {
                release =
                    advance_git_release(&mut tx, claim, row.try_get("version").map_err(storage)?)
                        .await?;
            }
            sqlx::query("UPDATE stackreleases SET source=$2 WHERE id=$1")
                .bind(release)
                .bind(source.to_storage_value()?)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            claim.release_id = release;
            Ok(())
        })
    }
}

async fn advance_git_release(
    tx: &mut Transaction<'_, Postgres>,
    claim: &StackOperationClaim,
    version: &str,
) -> Result<Uuid, StackError> {
    let next = Uuid::now_v7();
    // Keep the original release ID, bindings, source and Swarm references
    // together. Copy the stored spec, including its encrypted webhook secret.
    sqlx::query("UPDATE stackreleases SET status='Healthy' WHERE id=$1")
        .bind(claim.release_id)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    sqlx::query(
        "INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdbyactorid)
         SELECT $2,stackid,platformid,'Applying',$3,spec,$4 FROM stackreleases WHERE id=$1",
    )
    .bind(claim.release_id)
    .bind(next)
    .bind(next_version(version))
    .bind(claim.actor_id)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$2 WHERE id=$1")
        .bind(claim.stack_id)
        .bind(next)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    sqlx::query(
        "UPDATE operationreceipts SET releaseid=$4
        WHERE targetid=$1 AND claimversion=$2 AND actorid=$3
        AND kind IN ('Stack','Rollback') AND finishedat IS NULL",
    )
    .bind(claim.stack_id)
    .bind(claim.row_version)
    .bind(claim.actor_id)
    .bind(next)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    sqlx::query(
        "UPDATE stackswarmnamespacereservations SET applyingreleaseid=$3
         WHERE stackid=$1 AND applyingreleaseid=$2",
    )
    .bind(claim.stack_id)
    .bind(claim.release_id)
    .bind(next)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    sqlx::query(
        "UPDATE stackwebhookdeployqueue SET expectedstackreleaseid=$3
         WHERE stackid=$1 AND expectedstackreleaseid=$2 AND expectedspecfingerprint=$4
           AND status IN ('Queued','Checking','Processing')",
    )
    .bind(claim.stack_id)
    .bind(claim.release_id)
    .bind(next)
    .bind(citadel_stacks::stack_webhook_fingerprint(&claim.spec)?)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    Ok(next)
}
