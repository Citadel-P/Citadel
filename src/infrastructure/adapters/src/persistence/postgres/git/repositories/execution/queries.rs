use super::*;
use crate::persistence::postgres::protected_fields::open_webhook;
use citadel_primitives::WebhookConfig;

pub(super) enum Request<'a> {
    Manual,
    Webhook(&'a WebhookConfig),
    Apply,
    Build(i64),
    Workflow { revision: i64, step: (Uuid, i32) },
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn enqueue<'a>(
        &'a self,
        actor_id: ActorId,
        id: Uuid,
        branch: Option<&'a str>,
        request: Request<'a>,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        Box::pin(async move {
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            let row = sqlx::query(
                "SELECT rowversion,defaultbranch,webhook,associationversion,controlstate FROM gitrepositories WHERE id=$1 FOR NO KEY UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(storage)?
            .ok_or(GitRepositoryExecutionError::NotFound)?;
            let trigger = match request {
                Request::Manual => "Manual",
                Request::Webhook(_) => "Webhook",
                Request::Apply | Request::Build(_) | Request::Workflow { .. } => "Apply",
            };
            let build_version = if let Request::Build(version) = request {
                Some(version)
            } else {
                None
            };
            if let Some(version) = build_version
                && row
                    .try_get::<i64, _>("associationversion")
                    .map_err(storage)?
                    != version
            {
                return Err(GitRepositoryExecutionError::Conflict);
            }
            if let Request::Webhook(expected) = request {
                let value = row.try_get::<Option<sqlx::types::Json<Option<citadel_primitives::WebhookConfig>>>, _>("webhook").map_err(storage)?.and_then(|v| v.0);
                let value = open_webhook(self.protector.as_deref(), value).map_err(storage)?;
                if value.as_ref() != Some(expected) {
                    return Err(GitRepositoryExecutionError::Conflict);
                }
            }
            let branch = branch
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(row.try_get("defaultbranch").map_err(storage)?);
            // Hook side effects may have happened before failure or shutdown. Only an
            // explicit repository Sync may retry that branch after operator review.
            if trigger != "Manual" || actor_id.value() == citadel_identity::SYSTEM_ACTOR_ID {
                let needs_review: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM gitrepositoryrefs reference JOIN gitrepositories repository ON repository.id=reference.gitrepositoryid WHERE repository.id=$1 AND reference.branch=$2 AND reference.status='Degraded' AND (COALESCE(jsonb_array_length(repository.onclone::jsonb->'commands'),0)>0 OR COALESCE(jsonb_array_length(repository.onpull::jsonb->'commands'),0)>0))",
                ).bind(id).bind(branch).fetch_one(&mut *transaction).await.map_err(storage)?;
                if needs_review {
                    return Err(GitRepositoryExecutionError::Validation("Review repository hook side effects and run Sync manually before retrying this branch.".into()));
                }
            }
            if let Request::Workflow { revision, step } = request {
                // A workflow needs its own post-admission observation, never a
                // pre-existing in-flight fetch or a future read of the ref.
                if row.try_get::<i64, _>("rowversion").map_err(storage)? != revision
                    || row.try_get::<&str, _>("controlstate").map_err(storage)? != "Idle"
                    || !crate::persistence::postgres::workflows::link_child::<
                        citadel_git::permissions::ExecuteGitRepository,
                    >(
                        &mut transaction,
                        actor_id,
                        step,
                        id,
                        revision,
                        &Uuid::now_v7().to_string(),
                        None,
                    )
                    .await
                    .map_err(storage)?
                {
                    return Err(GitRepositoryExecutionError::Conflict);
                }
                sqlx::query("UPDATE workflowstepclaims SET gitbranch=$3,gitassociationversion=$4 WHERE runid=$1 AND nodeindex=$2")
                    .bind(step.0).bind(step.1).bind(branch).bind(row.try_get::<i64,_>("associationversion").map_err(storage)?)
                    .execute(&mut *transaction).await.map_err(storage)?;
            }
            let currently_syncing = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM gitrepositoryrefs WHERE gitrepositoryid=$1 AND branch=$2 AND status='Syncing')",
            )
            .bind(id)
            .bind(branch)
            .fetch_one(&mut *transaction)
            .await
            .map_err(storage)?;
            if currently_syncing {
                let rerun = row.try_get::<&str, _>("controlstate").map_err(storage)? == "Queued";
                sqlx::query(
                    "UPDATE gitrepositoryrefs SET synctrigger=$3,buildassociationversion=$4
                    WHERE gitrepositoryid=$1 AND branch=$2
                      AND NOT ($5 AND $4::bigint IS NOT NULL AND buildassociationversion IS NULL)",
                )
                .bind(id)
                .bind(branch)
                .bind(trigger)
                .bind(build_version)
                .bind(rerun)
                .execute(&mut *transaction)
                .await
                .map_err(storage)?;
                sqlx::query(
                    "UPDATE gitrepositories SET status='Pending', controlstate='Queued', controltriggeredby=$2, rowversion=rowversion+1 WHERE id=$1",
                )
                .bind(id)
                .bind(actor_id.value())
                .execute(&mut *transaction)
                .await
                .map_err(storage)?;
            } else {
                upsert_pending_ref(&mut transaction, id, branch, trigger, build_version).await?;
                sqlx::query(
                    "UPDATE gitrepositories SET status='Pending', controlstate=CASE WHEN controlstate='Processing' THEN 'Processing' ELSE 'Queued' END, controltriggeredby=$2, rowversion=rowversion+1 WHERE id=$1",
                )
                .bind(id)
                .bind(actor_id.value())
                .execute(&mut *transaction)
                .await
                .map_err(storage)?;
            }
            sqlx::query("SELECT pg_notify('citadel_git_work','')")
                .execute(&mut *transaction)
                .await
                .map_err(storage)?;
            transaction.commit().await.map_err(storage)
        })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn get_source_impl<'a>(
        &'a self,
        id: Uuid,
    ) -> BoxFuture<'a, Result<GitRepositorySource, GitRepositoryExecutionError>> {
        Box::pin(async move { get_source(&self.pool, id).await })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn enqueue_apply_impl<'a>(
        &'a self,
        actor_id: ActorId,
        id: Uuid,
        branch: &'a str,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        self.enqueue(actor_id, id, Some(branch), Request::Apply)
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn get_ref_impl<'a>(
        &'a self,
        id: Uuid,
        branch: &'a str,
    ) -> BoxFuture<'a, Result<Option<GitRepositoryRef>, GitRepositoryExecutionError>> {
        Box::pin(async move {
            let _read = citadel_runtime::runtime_metrics::RuntimeWork::GitSyncStateRead.start();
            sqlx::query("SELECT * FROM gitrepositoryrefs WHERE gitrepositoryid=$1 AND branch=$2")
                .bind(id)
                .bind(branch)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .map(map_ref)
                .transpose()
        })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn list_refs_impl<'a>(
        &'a self,
        id: Uuid,
    ) -> BoxFuture<'a, Result<Vec<GitRepositoryRef>, GitRepositoryExecutionError>> {
        Box::pin(async move {
            if !repository_exists(&self.pool, id).await? {
                return Err(GitRepositoryExecutionError::NotFound);
            }
            sqlx::query(
                "SELECT * FROM gitrepositoryrefs WHERE gitrepositoryid=$1 ORDER BY branch, id",
            )
            .bind(id)
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?
            .into_iter()
            .map(map_ref)
            .collect()
        })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn resolve_reference_impl<'a>(
        &'a self,
        id: Uuid,
        revision: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, GitRepositoryExecutionError>> {
        Box::pin(async move {
            let source = get_source(&self.pool, id).await?;
            if let Some(revision) = revision.filter(|value| !value.trim().is_empty())
                && is_object_id(revision)
            {
                return Ok(revision.to_ascii_lowercase());
            }
            let branch = revision.unwrap_or(&source.default_branch);
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT resolvedcommitsha FROM gitrepositoryrefs WHERE gitrepositoryid=$1 AND branch=$2 AND status='Healthy'",
            )
            .bind(id)
            .bind(branch)
            .fetch_optional(&self.pool)
            .await
            .map_err(storage)?
            .flatten()
            .ok_or(GitRepositoryExecutionError::NotSynchronized)
        })
    }
}

impl PostgresGitRepositoryExecutionPersistence {
    pub(super) fn get_webhook_impl<'a>(
        &'a self,
        id: Uuid,
    ) -> BoxFuture<'a, Result<Option<WebhookConfig>, GitRepositoryExecutionError>> {
        Box::pin(async move {
            let value = sqlx::query_scalar::<
                _,
                Option<sqlx::types::Json<Option<citadel_primitives::WebhookConfig>>>,
            >("SELECT webhook FROM gitrepositories WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(storage)?
            .ok_or(GitRepositoryExecutionError::NotFound)?;
            open_webhook(self.protector.as_deref(), value.and_then(|v| v.0)).map_err(storage)
        })
    }
}
