use super::*;

impl PostgresBackupPersistence {
    pub(super) fn enqueue_restore_impl(
        &self,
        request: BackupRestoreRequest,
    ) -> BoxFuture<'_, Result<BackupRestoreRun, BackupError>> {
        let name = request.target_volume_name.trim().to_owned();
        Box::pin(async move {
            if let Some(path) = &request.target_host_path {
                citadel_backups::spec::validate_bind_path(path)?;
                let platform_type = sqlx::query_scalar::<_, String>(
                    "SELECT platformdescriptor->>'$type' FROM platforms WHERE id=$1",
                )
                .bind(request.target_platform_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .ok_or(BackupError::NotFound)?;
                let node = request
                    .target_docker_node_id
                    .as_deref()
                    .filter(|node| !node.trim().is_empty());
                if (platform_type == "DockerSwarm") != node.is_some() {
                    return Err(BackupError::Validation("Bind restore requires an exact Node for Swarm and no Node for standalone Docker.".into()));
                }

                if !name.is_empty() {
                    return Err(BackupError::Validation(
                        "Choose either a target host path or a target volume, not both.".into(),
                    ));
                }
            }
            if name.is_empty() && request.target_host_path.is_none() {
                return Err(BackupError::Validation(
                    "Target Volume name is required.".into(),
                ));
            }
            let source = self.get_run(request.backup_run_id).await?;
            if !matches!(
                source.status,
                citadel_backups::BackupRunStatus::Succeeded
                    | citadel_backups::BackupRunStatus::SucceededWithWarnings
            ) || source.snapshot_availability
                != citadel_backups::BackupSnapshotAvailability::Available
            {
                return Err(BackupError::Conflict(
                    "Backup snapshot is not available for restore.".into(),
                ));
            }
            let selected_item = match (source.items.as_slice(), request.source_backup_run_item_id) {
                ([], None) => None,
                ([item], None) => Some(item),
                (_, Some(id)) => Some(source.items.iter().find(|item| item.id == id).ok_or_else(
                    || {
                        BackupError::Validation(
                            "Source Backup Run Item does not belong to this Backup Run.".into(),
                        )
                    },
                )?),
                (_, None) => {
                    return Err(BackupError::Validation(
                        "A source Backup Run Item is required for a multi-Volume backup.".into(),
                    ));
                }
            };
            if selected_item.is_some_and(|item| {
                item.status != citadel_backups::BackupRunItemStatus::Succeeded
                    || item.restic_snapshot_id.is_none()
            }) {
                return Err(BackupError::Conflict(
                    "The selected Backup Run Item has no available snapshot.".into(),
                ));
            }
            let bind_source = selected_item.map_or_else(
                || {
                    matches!(
                        source.source_snapshot,
                        citadel_backups::spec::BackupSourceSpec::BindMount { .. }
                    )
                },
                |item| item.host_path.is_some(),
            );
            if bind_source != request.target_host_path.is_some() {
                return Err(BackupError::Validation("Bind-mount snapshots restore to host paths; volume snapshots restore to Docker volumes.".into()));
            }
            let id = Uuid::now_v7();
            let mut tx = self.pool.begin().await.map_err(storage)?;
            // Serialize the final availability check and enqueue with backup
            // claims. An active backup can already be expiring its older runs.
            sqlx::query(
                "SELECT id FROM backuprepositories WHERE id=$1 AND archivedat IS NULL FOR UPDATE",
            )
            .bind(source.backup_repository_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(BackupError::NotFound)?;
            let available: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM backupruns src
                    WHERE src.id=$1 AND src.snapshotavailability='Available'
                      AND NOT EXISTS(SELECT 1 FROM backuprepositoryleases l
                        JOIN backupruns active ON active.id=l.ownerrunid
                        WHERE l.backuprepositoryid=src.backuprepositoryid AND l.operationtype='Backup'
                          AND active.backuppolicyid=src.backuppolicyid))"
            ).bind(source.id).fetch_one(&mut *tx).await.map_err(storage)?;
            if !available {
                return Err(BackupError::Conflict(
                    "A backup is in progress or this snapshot has expired. Refresh the run list before restoring.".into(),
                ));
            }
            sqlx::query("INSERT INTO backuprestoreruns(id,backuprunid,backuprepositoryid,sourcebackuprunitemid,targetplatformid,targetdockernodeid,targetvolumename,overwriteexisting,targetvolumecreatedbycitadel,status,triggeredbyactorid,targethostpath) VALUES($1,$2,$3,$4,$5,$6,$7,$8,false,'Queued',$9,$10)").bind(id).bind(request.backup_run_id).bind(source.backup_repository_id).bind(selected_item.map(|item| item.id)).bind(request.target_platform_id).bind(request.target_docker_node_id).bind(name).bind(request.overwrite_existing).bind(request.actor.value()).bind(&request.target_host_path).execute(&mut *tx).await.map_err(storage)?;
            sqlx::query("SELECT pg_notify('citadel_restore_work','')")
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            self.get_restore(id).await
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn claim_restore_impl(
        &self,
        stale_before: DateTime<Utc>,
        scope: citadel_backups::RestoreClaimScope,
    ) -> BoxFuture<'_, Result<Option<RestoreClaim>, BackupError>> {
        Box::pin(async move {
            for _ in 0..16 {
                let (queued, recovery) =
                    super::recovery::claim_work(&self.pool, stale_before, true).await?;
                if !queued && !recovery {
                    return Ok(None);
                }
                let mut tx = self.pool.begin().await.map_err(storage)?;
                if recovery {
                    recover_stale(&mut tx, stale_before).await?;
                }
                let row=sqlx::query("SELECT r.id,r.backuprunid,r.backuprepositoryid,r.sourcebackuprunitemid,r.targetplatformid,r.targetdockernodeid,r.targetvolumename,r.targethostpath FROM backuprestoreruns r JOIN backuprepositories br ON br.id=r.backuprepositoryid WHERE r.status='Queued' AND (NOT $1 OR EXISTS(SELECT 1 FROM resourcecopyrestores cr JOIN resourcecopies cp ON cp.id=cr.copyid WHERE cr.restoreid=r.id AND cp.status='Restoring')) AND (r.nextattemptat IS NULL OR r.nextattemptat<=CURRENT_TIMESTAMP) AND br.archivedat IS NULL AND NOT EXISTS(SELECT 1 FROM backuprepositoryleases l WHERE l.backuprepositoryid=r.backuprepositoryid) ORDER BY COALESCE(r.nextattemptat,r.queuedat),r.queuedat,r.id FOR UPDATE OF r,br SKIP LOCKED LIMIT 1").bind(scope == citadel_backups::RestoreClaimScope::ResourceCopies).fetch_optional(&mut *tx).await.map_err(storage)?;
                let Some(row) = row else {
                    tx.commit().await.map_err(storage)?;
                    return Ok(None);
                };
                let attempt = Uuid::now_v7();
                let id: Uuid = row.try_get("id").map_err(storage)?;
                let source_id: Uuid = row.try_get("backuprunid").map_err(storage)?;
                let source_item_id: Option<Uuid> =
                    row.try_get("sourcebackuprunitemid").map_err(storage)?;
                let repo_id: Uuid = row.try_get("backuprepositoryid").map_err(storage)?;
                let target_platform: Uuid = row.try_get("targetplatformid").map_err(storage)?;
                let target_node: Option<String> =
                    row.try_get("targetdockernodeid").map_err(storage)?;
                let target_volume: String = row.try_get("targetvolumename").map_err(storage)?;
                let target_path: Option<String> = row.try_get("targethostpath").map_err(storage)?;
                let source_key = match target_path {
                    Some(_) => citadel_backups::spec::bind_mount_execution_key(
                        target_platform,
                        target_node.as_deref(),
                    ),
                    None => {
                        docker_volume_key(target_platform, target_node.as_deref(), &target_volume)
                    }
                };
                let leased = sqlx::query("INSERT INTO backuprepositoryleases(backuprepositoryid,ownerrunid,operationtype,createdat,expiresat,attemptid) VALUES($1,$2,'Restore',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP+make_interval(secs=>$4::integer),$3) ON CONFLICT(backuprepositoryid) DO NOTHING").bind(repo_id).bind(id).bind(attempt).bind(self.repository_lease_seconds).execute(&mut *tx).await.map_err(storage)?.rows_affected();
                if leased == 0 {
                    tx.rollback().await.map_err(storage)?;
                    continue;
                }
                let source_leased = sqlx::query("INSERT INTO backupsourceleases(sourcekey,ownerrunid,operationtype,createdat,expiresat,attemptid) VALUES($1,$2,'Restore',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP+make_interval(secs=>$4::integer),$3) ON CONFLICT(sourcekey) DO NOTHING")
                .bind(source_key).bind(id).bind(attempt).bind(self.source_lease_seconds).execute(&mut *tx).await.map_err(storage)?.rows_affected();
                if source_leased == 0 {
                    sqlx::query("DELETE FROM backuprepositoryleases WHERE backuprepositoryid=$1 AND ownerrunid=$2 AND attemptid=$3").bind(repo_id).bind(id).bind(attempt).execute(&mut *tx).await.map_err(storage)?;
                    sqlx::query("UPDATE backuprestoreruns SET nextattemptat=CURRENT_TIMESTAMP+INTERVAL '15 seconds',errorcode='SourceBusy',errormessage='Waiting for target storage to become available.' WHERE id=$1 AND status='Queued'").bind(id).execute(&mut *tx).await.map_err(storage)?;
                    tx.commit().await.map_err(storage)?;
                    continue;
                }
                let claimed = sqlx::query("UPDATE backuprestoreruns SET status='Running',startedat=CURRENT_TIMESTAMP,attemptid=$2 WHERE id=$1 AND status='Queued'").bind(id).bind(attempt).execute(&mut *tx).await.map_err(storage)?.rows_affected();
                if claimed != 1 {
                    return Err(BackupError::Storage(
                        "Backup Restore Run could not be claimed atomically.".into(),
                    ));
                }
                sqlx::query("UPDATE backuprepositories SET controlstate='Processing',currentrunid=$2,controlstartedat=EXTRACT(EPOCH FROM CURRENT_TIMESTAMP)::bigint,updatedat=CURRENT_TIMESTAMP,rowversion=rowversion+1 WHERE id=$1").bind(repo_id).bind(id).execute(&mut *tx).await.map_err(storage)?;
                super::super::resource_copies::changes::restore_changed(&mut tx, id)
                    .await
                    .map_err(storage)?;
                tx.commit().await.map_err(storage)?;
                let source = self.get_run(source_id).await?;
                let source_item = source_item_id
                    .map(|id| {
                        source
                            .items
                            .iter()
                            .find(|item| item.id == id)
                            .cloned()
                            .ok_or_else(|| {
                                BackupError::Storage(
                                    "Restore source Backup Run Item is missing.".into(),
                                )
                            })
                    })
                    .transpose()?;
                return Ok(Some(RestoreClaim {
                    attempt_id: attempt,
                    repository: self.get_repository(repo_id).await?,
                    run: self.get_restore(id).await?,
                    source,
                    source_item,
                }));
            }
            Ok(None)
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn finish_restore_impl<'a>(
        &'a self,
        claim: &'a RestoreClaim,
        result: &'a RestoreExecutionResult,
    ) -> BoxFuture<'a, Result<bool, BackupError>> {
        Box::pin(async move {
            let _persistence =
                citadel_runtime::runtime_metrics::RuntimeWork::RestoreResultPersistence.start();
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let owned: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM backuprestoreruns WHERE id=$1 AND attemptid=$2 AND status='Running')")
                .bind(claim.run.id).bind(claim.attempt_id).fetch_one(&mut *tx).await.map_err(storage)?;
            if !owned {
                return Ok(false);
            }
            let finished = sqlx::query("UPDATE backuprestoreruns SET status=$2,exitcode=$3,errorcode=$4,errormessage=$5,completedat=CURRENT_TIMESTAMP WHERE id=$1 AND status='Running' AND attemptid=$6").bind(claim.run.id).bind(result.status.as_str()).bind(result.exit_code).bind(&result.error_code).bind(&result.error_message).bind(claim.attempt_id).execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if finished == 0 {
                tx.rollback().await.map_err(storage)?;
                return Ok(false);
            }
            write_logs(
                &mut tx,
                "backuprestorerunlogs",
                "backuprestorerunid",
                claim.run.id,
                &result.logs,
            )
            .await?;
            if !matches!(
                result.error_code.as_deref(),
                Some("LeaseLost" | "CleanupPending")
            ) {
                release(&mut tx, claim.repository.id, claim.run.id, None, false).await?;
            }

            super::super::resource_copies::changes::restore_changed(&mut tx, claim.run.id)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            Ok(true)
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn list_restores_impl(
        &self,
        actor: ActorId,
        administrator: bool,
        backup_run_id: Option<Uuid>,
        policy_id: Option<Uuid>,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<BackupRestoreRun>, BackupError>> {
        Box::pin(async move {
            // Parameter presence is known here. A concrete run key lets a
            // prepared plan use the restore-by-backup index on every call.
            let run_filter = if backup_run_id.is_some() {
                "restore.backuprunid=$4"
            } else {
                // Keep the general feed plan for cross-run histories.
                "($4::uuid IS NULL OR restore.backuprunid=$4)"
            };
            let (policy_filter, permission_target) = if policy_id.is_some() {
                ("backup.backuppolicyid=$5", "$5")
            } else {
                ("$5::uuid IS NULL", "backup.backuppolicyid")
            };
            let query = format!(
                r#"{AUTHORIZED_CTE}
SELECT restore.* FROM backuprestoreruns restore
JOIN backupruns backup ON backup.id=restore.backuprunid
WHERE {run_filter} AND {policy_filter}
  AND ($6 OR (SELECT allowed FROM global_access) OR {permission_target} IN (
      SELECT access.resourceid FROM actor_scope scope
      JOIN resourceaccesses access ON access.actorid=scope.actorid
      WHERE access.resourcetype=$2 AND access.permissionlevel = ANY($3)
  ))
ORDER BY restore.queuedat DESC,restore.id DESC LIMIT $7"#
            );
            sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(actor.value())
                .bind(ResourceType::BackupPolicy as i32)
                .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
                .bind(backup_run_id)
                .bind(policy_id)
                .bind(administrator)
                .bind(i64::try_from(limit.clamp(1, 1000)).unwrap_or(1000))
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(map_restore)
                .collect()
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn get_restore_impl(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Result<BackupRestoreRun, BackupError>> {
        Box::pin(async move {
            sqlx::query("SELECT * FROM backuprestoreruns WHERE id=$1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .ok_or(BackupError::NotFound)
                .and_then(map_restore)
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn restore_logs_impl(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<BackupLog>, BackupError>> {
        logs(&self.pool, "backuprestorerunlogs", "backuprestorerunid", id)
    }
}

impl PostgresBackupPersistence {
    pub(super) fn cancel_restore_impl(&self, id: Uuid) -> BoxFuture<'_, Result<bool, BackupError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let row=sqlx::query("UPDATE backuprestoreruns SET status='Cancelled',completedat=CURRENT_TIMESTAMP,errorcode='Cancelled',errormessage='Restore cancelled.' WHERE id=$1 AND status='Queued' RETURNING backuprepositoryid").bind(id).fetch_optional(&mut *tx).await.map_err(storage)?;
            if row.is_some() {
                super::super::resource_copies::changes::restore_changed(&mut tx, id)
                    .await
                    .map_err(storage)?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(row.is_some())
        })
    }
}

impl PostgresBackupPersistence {
    pub(super) fn restore_policy_id_impl(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Uuid, BackupError>> {
        Box::pin(async move {
            sqlx::query_scalar("SELECT r.backuppolicyid FROM backuprestoreruns s JOIN backupruns r ON r.id=s.backuprunid WHERE s.id=$1")
                .bind(id).fetch_optional(&self.pool).await.map_err(storage)?
                .ok_or(BackupError::NotFound)
        })
    }
}
