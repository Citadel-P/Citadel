use super::*;

impl PostgresBackupPersistence {
    pub(super) fn create_repository_impl<'a>(
        &'a self,
        actor: ActorId,
        input: &'a BackupRepositoryConfiguration,
    ) -> BoxFuture<'a, Result<BackupRepository, BackupError>> {
        Box::pin(async move {
            let id = Uuid::now_v7();
            let kind = input.spec.kind();
            let mut tx = self.pool.begin().await.map_err(storage)?;
            validate_filesystem_platform(&mut tx, &input.spec).await?;
            for secret in input.secret_ids() {
                crate::persistence::postgres::bindings::access::authorize_and_grant(
                    &mut tx,
                    secret,
                    "BackupRepository",
                    id,
                    Some(actor),
                )
                .await
                .map_err(|error| BackupError::Validation(error.to_string()))?;
            }
            sqlx::query("INSERT INTO backuprepositories(id,name,normalizedname,type,spec,passwordsecretid,status,createdbyactorid) VALUES($1,$2,$3,$4,$5,$6,'Unknown',$7)").bind(id).bind(&input.name).bind(input.name.to_uppercase()).bind(kind).bind(sqlx::types::Json(&input.spec)).bind(input.password_secret_id).bind(actor.value()).execute(&mut *tx).await.map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            self.get_repository(id).await
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn list_repositories_impl(
        &self,
        actor: ActorId,
        administrator: bool,
        owner: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<BackupRepository>, BackupError>> {
        Box::pin(async move {
            let scope = if owner.is_some() {
                "AND repository.id=$5"
            } else {
                ""
            };
            let query = format!(
                r#"{AUTHORIZED_CTE}
SELECT repository.* FROM backuprepositories repository
WHERE repository.archivedat IS NULL {scope}
  AND ((SELECT $4::boolean) OR (SELECT allowed FROM global_access) OR EXISTS (
      SELECT 1 FROM actor_scope scope
      JOIN resourceaccesses access ON access.actorid=scope.actorid
      WHERE access.resourcetype=$2 AND access.resourceid=repository.id
        AND access.permissionlevel = ANY($3)
  ))
ORDER BY repository.name,repository.id"#
            );
            let mut query = sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(actor.value())
                .bind(ResourceType::BackupRepository as i32)
                .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
                .bind(administrator);
            if let Some(owner) = owner {
                query = query.bind(owner);
            }
            query
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(map_repository)
                .collect()
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn get_repository_impl(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Result<BackupRepository, BackupError>> {
        Box::pin(async move {
            sqlx::query("SELECT * FROM backuprepositories WHERE id=$1 AND archivedat IS NULL")
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .ok_or(BackupError::NotFound)
                .and_then(map_repository)
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn update_repository_impl<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        patch: &'a Value,
    ) -> BoxFuture<'a, Result<BackupRepository, BackupError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let current = sqlx::query(
                "SELECT * FROM backuprepositories WHERE id=$1 AND archivedat IS NULL FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(BackupError::NotFound)
            .and_then(map_repository)?;
            let input = repository_patch::apply(&current, patch)?;
            for secret in input.secret_ids() {
                crate::persistence::postgres::bindings::access::authorize_and_grant(
                    &mut tx,
                    secret,
                    "BackupRepository",
                    id,
                    None,
                )
                .await
                .map_err(|error| BackupError::Validation(error.to_string()))?;
            }
            if input.spec != current.spec {
                validate_filesystem_platform(&mut tx, &input.spec).await?;
                let active: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM backuprepositoryleases WHERE backuprepositoryid=$1)")
                    .bind(id).fetch_one(&mut *tx).await.map_err(storage)?;
                if active {
                    return Err(BackupError::Conflict(
                        "Backup Repository has an active operation.".into(),
                    ));
                }
            }
            let row = sqlx::query("UPDATE backuprepositories SET spec=$2,type=$3,name=$4,normalizedname=$5,updatedat=CURRENT_TIMESTAMP,rowversion=rowversion+1 WHERE id=$1 RETURNING *")
                .bind(id).bind(sqlx::types::Json(&input.spec)).bind(input.spec.kind())
                .bind(&input.name).bind(input.name.to_uppercase())
                .fetch_one(&mut *tx).await.map_err(|error| {
                    if error.as_database_error().is_some_and(|error| error.is_unique_violation() && error.constraint() == Some("ix_backuprepositories_normalizedname")) {
                        BackupError::Conflict("A Backup Repository with this name already exists.".into())
                    } else { storage(error) }
                })?;
            let repository = map_repository(row)?;
            crate::persistence::postgres::bindings::lifecycle::retain_consumers(
                &mut tx,
                actor,
                "BackupRepository",
                id,
                &repository.spec.secret_ids(repository.password_secret_id),
            )
            .await
            .map_err(storage)?;
            coverage::changes::publish(&mut tx, None, Some(id)).await?;
            tx.commit().await.map_err(storage)?;
            Ok(repository)
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn archive_repository_impl(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Result<(), BackupError>> {
        Box::pin(async move {
            let n=sqlx::query("UPDATE backuprepositories SET archivedat=CURRENT_TIMESTAMP,updatedat=CURRENT_TIMESTAMP,rowversion=rowversion+1 WHERE id=$1 AND archivedat IS NULL AND controlstate='Idle' AND NOT EXISTS(SELECT 1 FROM backuppolicies WHERE backuprepositoryid=$1 AND archivedat IS NULL)").bind(id).execute(&self.pool).await.map_err(storage)?.rows_affected();
            if n == 0 {
                Err(BackupError::Conflict(
                    "Backup Repository is active, missing, or still referenced.".into(),
                ))
            } else {
                Ok(())
            }
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn record_repository_operation_impl<'a>(
        &'a self,
        id: Uuid,
        result: BackupRepositoryOperation<'a>,
    ) -> BoxFuture<'a, Result<(BackupRepository, BackupRepositoryValidation), BackupError>> {
        Box::pin(async move {
            let BackupRepositoryOperation {
                operation_id,
                operation,
                location,
                platform_id,
                succeeded,
                message,
            } = result;
            let status = if succeeded {
                citadel_backups::BackupRepositoryValidationStatus::Ready
            } else {
                citadel_backups::BackupRepositoryValidationStatus::Unavailable
            };
            let now = Utc::now();
            let mut tx = self.pool.begin().await.map_err(storage)?;
            // Lock in the same order as acquisition. A stale executor must not
            // update readiness or clear the control state of a newer operation.
            sqlx::query(
                "SELECT id FROM backuprepositories WHERE id=$1 AND archivedat IS NULL FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(BackupError::NotFound)?;
            let owns_lease: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM backuprepositoryleases WHERE backuprepositoryid=$1 AND ownerrunid=$2 AND operationtype=$3 AND expiresat>CURRENT_TIMESTAMP)")
                .bind(id).bind(operation_id).bind(operation).fetch_one(&mut *tx).await.map_err(storage)?;
            if !owns_lease {
                return Err(BackupError::Conflict(
                    "Backup Repository operation lease is no longer owned.".into(),
                ));
            }
            let changed = sqlx::query("UPDATE backuprepositories SET status=$2,lastcheckedat=CASE WHEN $3 IN('Validate','Initialize','Check') THEN $5 ELSE lastcheckedat END,lastprunedat=CASE WHEN $3='Prune' AND $4 THEN $5 ELSE lastprunedat END,updatedat=$5,rowversion=rowversion+1,controlstate='Idle',currentrunid=NULL,controlstartedat=NULL WHERE id=$1 AND archivedat IS NULL")
                .bind(id).bind(status.as_str()).bind(operation).bind(succeeded).bind(now).execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if changed == 0 {
                return Err(BackupError::NotFound);
            }
            let existing: Option<Uuid> = sqlx::query_scalar("SELECT id FROM backuprepositoryvalidations WHERE backuprepositoryid=$1 AND location=$2 AND (($3::uuid IS NULL AND platformid IS NULL) OR platformid=$3) FOR UPDATE")
                .bind(id).bind(location).bind(platform_id).fetch_optional(&mut *tx).await.map_err(storage)?;
            let validation_id = existing.unwrap_or_else(Uuid::now_v7);
            let error_code = (!succeeded).then_some("backup.repository_unavailable");
            if existing.is_some() {
                sqlx::query("UPDATE backuprepositoryvalidations SET status=$2,lastvalidatedat=$3,lasterrorcode=$4,lasterrormessage=$5 WHERE id=$1")
                    .bind(validation_id).bind(status.as_str()).bind(now).bind(error_code).bind(message).execute(&mut *tx).await.map_err(storage)?;
            } else {
                sqlx::query("INSERT INTO backuprepositoryvalidations(id,backuprepositoryid,location,platformid,status,lastvalidatedat,lasterrorcode,lasterrormessage) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                    .bind(validation_id).bind(id).bind(location).bind(platform_id).bind(status.as_str()).bind(now).bind(error_code).bind(message).execute(&mut *tx).await.map_err(storage)?;
            }
            coverage::changes::publish(&mut tx, None, Some(id)).await?;
            tx.commit().await.map_err(storage)?;
            if !succeeded {
                tracing::warn!(%id, %operation, error=message.unwrap_or("unknown"), "Backup Repository operation failed");
            }
            Ok((
                self.get_repository(id).await?,
                BackupRepositoryValidation {
                    id: validation_id,
                    backup_repository_id: id,
                    location: location.to_owned(),
                    platform_id,
                    status,
                    last_validated_at: now,
                    last_error_code: error_code.map(str::to_owned),
                    last_error_message: message.map(str::to_owned),
                },
            ))
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn acquire_repository_operation_impl(
        &self,
        repository_id: Uuid,
        operation_id: Uuid,
        operation: &str,
        expires_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<bool, BackupError>> {
        let operation = operation.to_owned();
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            // All location changes and operation claims take the same row lock.
            sqlx::query(
                "SELECT id FROM backuprepositories WHERE id=$1 AND archivedat IS NULL FOR UPDATE",
            )
            .bind(repository_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(BackupError::NotFound)?;
            if operation == "Prune" {
                let pinned: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM resourcecopyrestores cr JOIN resourcecopies cp ON cp.id=cr.copyid JOIN backuprestoreruns rr ON rr.id=cr.restoreid WHERE rr.backuprepositoryid=$1 AND cp.status IN ('Restoring','Cancelling'))")
                    .bind(repository_id).fetch_one(&mut *tx).await.map_err(storage)?;
                if pinned {
                    return Ok(false);
                }
            }
            let affected = sqlx::query("INSERT INTO backuprepositoryleases(backuprepositoryid,ownerrunid,operationtype,createdat,expiresat,attemptid) VALUES($1,$2,$3,CURRENT_TIMESTAMP,$4,$2) ON CONFLICT(backuprepositoryid) DO NOTHING")
                .bind(repository_id)
                .bind(operation_id)
                .bind(operation)
                .bind(expires_at)
                .execute(&mut *tx)
                .await
                .map_err(storage)?
                .rows_affected();
            tx.commit().await.map_err(storage)?;
            Ok(affected == 1)
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn release_repository_operation_impl(
        &self,
        repository_id: Uuid,
        operation_id: Uuid,
    ) -> BoxFuture<'_, Result<(), BackupError>> {
        Box::pin(async move {
            sqlx::query(
                "DELETE FROM backuprepositoryleases WHERE backuprepositoryid=$1 AND ownerrunid=$2 AND cleanupconfirmed AND NOT coreworkactive AND NOT EXISTS(SELECT 1 FROM dataexecutorreservations WHERE ownerid=$2)",
            )
            .bind(repository_id)
            .bind(operation_id)
            .execute(&self.pool)
            .await
            .map_err(storage)?;
            Ok(())
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn commit_repository_credentials_impl<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        operation_id: Uuid,
        row_version: i64,
        credentials: &'a BackupRepositoryCredentials,
    ) -> BoxFuture<'a, Result<BackupRepository, BackupError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let mut current = sqlx::query(
                "SELECT * FROM backuprepositories WHERE id=$1 AND archivedat IS NULL FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(BackupError::NotFound)
            .and_then(map_repository)?;
            let owned: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM backuprepositoryleases WHERE backuprepositoryid=$1 AND ownerrunid=$2 AND expiresat>CURRENT_TIMESTAMP)")
                .bind(id).bind(operation_id).fetch_one(&mut *tx).await.map_err(storage)?;
            if !owned || current.row_version != row_version {
                return Err(BackupError::Conflict(
                    "Repository changed or validation expired. Retry the credential update.".into(),
                ));
            }
            for secret in [
                Some(credentials.access_key_secret_id),
                Some(credentials.secret_key_secret_id),
                credentials.session_token_secret_id,
            ]
            .into_iter()
            .flatten()
            {
                crate::persistence::postgres::bindings::access::authorize_and_grant(
                    &mut tx,
                    secret,
                    "BackupRepository",
                    id,
                    None,
                )
                .await
                .map_err(|error| BackupError::Validation(error.to_string()))?;
            }
            credentials.apply(&mut current.spec)?;
            let row = sqlx::query("UPDATE backuprepositories SET spec=$2,updatedat=CURRENT_TIMESTAMP,rowversion=rowversion+1 WHERE id=$1 RETURNING *")
                .bind(id).bind(sqlx::types::Json(&current.spec)).fetch_one(&mut *tx).await.map_err(storage)?;
            let repository = map_repository(row)?;
            crate::persistence::postgres::bindings::lifecycle::retain_consumers(
                &mut tx,
                actor,
                "BackupRepository",
                id,
                &repository.spec.secret_ids(repository.password_secret_id),
            )
            .await
            .map_err(storage)?;
            coverage::changes::publish(&mut tx, None, Some(id)).await?;
            tx.commit().await.map_err(storage)?;
            Ok(repository)
        })
    }
}

// Filesystem destinations are supported by Core and Local Docker only. Check
// before persisting, so a saved repository is not doomed to fail initialization.
async fn validate_filesystem_platform(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    spec: &citadel_backups::spec::BackupRepositorySpec,
) -> Result<(), BackupError> {
    if let citadel_backups::spec::BackupRepositorySpec::FileSystem {
        location: citadel_backups::spec::BackupExecutionLocation::Platform,
        platform_id,
        ..
    } = spec
    {
        let id = platform_id
            .ok_or_else(|| BackupError::Validation("Repository Platform is required.".into()))?;
        let kind: Option<String> = sqlx::query_scalar(
            "SELECT platformdescriptor->>'$type' FROM platforms WHERE id=$1 FOR SHARE",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?;
        match kind.as_deref() {
            Some("Docker") => {}
            Some(_) => return Err(BackupError::Validation("Filesystem Backup Repositories require a standalone Docker platform. Use an S3-compatible repository for Docker Swarm backups.".into())),
            None => return Err(BackupError::Validation("The selected Platform was not found.".into())),
        }
    }
    Ok(())
}
