use super::*;
use crate::persistence::postgres::authorization::authorized_run_history_query;

impl PostgresBuildRepository {
    pub(super) fn enqueue_run<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        trigger: &'a str,
        expected_version: Option<i64>,
        source: Option<(&'a str, Option<&'a str>)>,
        workflow: Option<(Uuid, i32)>,
    ) -> BoxFuture<'a, Result<BuildRun, BuildError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let project = sqlx::query("SELECT project.*,repo.name AS gitrepositoryname,repo.associationversion AS gitversion,platform.name AS platformname,platform.address AS platformaddress,registry.name AS registryname,registry.registryhost AS registryhost,registry.associationversion AS registryversion FROM buildprojects project JOIN gitrepositories repo ON repo.id=project.gitrepositoryid LEFT JOIN platforms platform ON platform.id=project.platformid LEFT JOIN registries registry ON registry.id=project.registryid WHERE project.id=$1 AND project.archivedat IS NULL FOR UPDATE OF project")
                .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(BuildError::NotFound)?;
            if expected_version.is_some_and(|version| {
                project.try_get::<i64, _>("rowversion").ok() != Some(version)
            }) {
                return Err(BuildError::Conflict(
                    "Build Project configuration changed.".into(),
                ));
            }
            let (branch, commit) = source.unzip();
            let branch = branch
                .map(str::to_owned)
                .unwrap_or(project.try_get::<String, _>("branch").map_err(storage)?);
            if !project.try_get::<bool, _>("enabled").map_err(storage)? {
                return Err(BuildError::Conflict(
                    "Build Project is disabled.".to_owned(),
                ));
            }
            if project
                .try_get::<String, _>("controlstate")
                .map_err(storage)?
                != "Idle"
            {
                return Err(BuildError::Conflict(
                    "Another Build Run is already active.".to_owned(),
                ));
            }
            let run_id = Uuid::now_v7();
            if let Some(step) = workflow
                && !super::super::workflows::link_child::<citadel_builds::permissions::QueueBuildRun>(
                    &mut tx, actor, step, id, expected_version.ok_or(BuildError::Forbidden)?,
                    &run_id.to_string(), None,
                ).await.map_err(storage)?
            {
                return Err(BuildError::Conflict("Workflow step no longer active.".into()));
            }
            let pin = if let Some((workflow_id, index)) = workflow {
                // A direct dependency on a successful sync of this same branch
                // pins the observed commit. Parallel steps and other branches
                // still synchronize the Build Project's own source normally.
                sqlx::query_as::<_,(i64,String)>(
                    "SELECT c.gitassociationversion,c.gitcommitsha
                     FROM workflowstepclaims c JOIN workflowruns w ON w.id=c.runid
                     WHERE c.runid=$1 AND c.nodeindex<$2 AND c.kind='GitSync'
                       AND c.outcome='Succeeded' AND c.targetid=$3 AND c.gitbranch=$4
                       AND w.plan->'steps'->c.nodeindex->>'status'='Succeeded'
                       AND CASE WHEN w.plan->'definition' ? 'graph'
                           THEN w.plan->'definition'->'graph'->$2::int->'needs' ? (w.plan->'steps'->c.nodeindex->>'id')
                           ELSE c.nodeindex=$2-1 END")
                    .bind(workflow_id).bind(index).bind(project.try_get::<Uuid,_>("gitrepositoryid").map_err(storage)?)
                    .bind(&branch).fetch_optional(&mut *tx).await.map_err(storage)?
            } else {
                None
            };
            let git_version: i64 = project.try_get("gitversion").map_err(storage)?;
            if pin
                .as_ref()
                .is_some_and(|(version, _)| *version != git_version)
            {
                return Err(BuildError::Conflict(
                    "Git source changed after synchronization.".into(),
                ));
            }
            let commit = pin
                .as_ref()
                .map(|(_, sha)| sha.as_str())
                .or(commit.flatten());
            let platform = serde_json::json!({"gitAssociationVersion":git_version,"id":project.try_get::<Option<Uuid>,_>("platformid").map_err(storage)?,"name":project.try_get::<Option<String>,_>("platformname").map_err(storage)?,"address":project.try_get::<Option<String>,_>("platformaddress").map_err(storage)?,"builderKind":project.try_get::<String,_>("builderkind").map_err(storage)?,"buildAgentPoolId":project.try_get::<Option<Uuid>,_>("buildagentpoolid").map_err(storage)?});
            let registry = if project
                .try_get::<bool, _>("pushtoregistry")
                .map_err(storage)?
            {
                serde_json::json!({"associationVersion":project.try_get::<i64,_>("registryversion").map_err(storage)?,"id":project.try_get::<Uuid,_>("registryid").map_err(storage)?,"name":project.try_get::<String,_>("registryname").map_err(storage)?,"registryHost":project.try_get::<String,_>("registryhost").map_err(storage)?})
            } else {
                serde_json::Value::Null
            };
            let image_repository = if registry.is_null() {
                format!("citadel/build-{id}")
            } else {
                project
                    .try_get::<String, _>("imagerepository")
                    .map_err(storage)?
            };
            let build_secrets: serde_json::Value =
                project.try_get("buildsecrets").map_err(storage)?;
            let secret_ids = build_secrets
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.get("secretId").and_then(|id| id.as_str()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            sqlx::query("INSERT INTO buildruns(id,buildprojectid,projectnamesnapshot,gitrepositoryid,gitrepositorynamesnapshot,branch,resolvedcommitsha,contextpath,dockerfilepath,target,buildargssnapshot,buildsecretidssnapshot,platformsnapshot,registrysnapshot,imagerepository,tagtemplatessnapshot,imagereferences,trigger,triggersourceid,status,timeoutseconds,triggeredbyactorid) VALUES($1,$2,$3,$4,$5,$6,$19,$7,$8,$9,$10,$11,$12,$13,$14,$15,'[]'::jsonb,$16,CASE WHEN $16='Webhook' THEN $2 ELSE $20 END,'Queued',$17,$18)")
                .bind(run_id).bind(id).bind(project.try_get::<String,_>("name").map_err(storage)?).bind(project.try_get::<Uuid,_>("gitrepositoryid").map_err(storage)?)
                .bind(project.try_get::<String,_>("gitrepositoryname").map_err(storage)?).bind(branch)
                .bind(project.try_get::<String,_>("contextpath").map_err(storage)?).bind(project.try_get::<String,_>("dockerfilepath").map_err(storage)?)
                .bind(project.try_get::<Option<String>,_>("target").map_err(storage)?).bind(project.try_get::<serde_json::Value,_>("buildargs").map_err(storage)?)
                .bind(serde_json::to_value(secret_ids).map_err(storage)?).bind(platform).bind(registry).bind(image_repository)
                .bind(project.try_get::<serde_json::Value,_>("tagtemplates").map_err(storage)?).bind(trigger).bind(project.try_get::<i32,_>("timeoutseconds").map_err(storage)?).bind(actor.value()).bind(commit).bind(workflow.map(|step|step.0))
                .execute(&mut *tx).await.map_err(database)?;
            sqlx::query("SELECT pg_notify('citadel_build_work','')")
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            // Preserve BuildKit IDs with their secret references, never secret values.
            sqlx::query("UPDATE buildruns SET buildsecretssnapshot=$2 WHERE id=$1")
                .bind(run_id)
                .bind(build_secrets)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            sqlx::query("UPDATE buildprojects SET controlstate='Queued',currentrunid=$2,rowversion=rowversion+1,updatedat=CURRENT_TIMESTAMP WHERE id=$1").bind(id).bind(run_id).execute(&mut *tx).await.map_err(storage)?;
            record_run_transition(&mut tx, run_id).await?;
            let query = format!("SELECT {RUN_COLUMNS} FROM buildruns WHERE id=$1");
            let run = sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(run_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)
                .and_then(map_run)?;
            tx.commit().await.map_err(storage)?;
            Ok(run)
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn enqueue_impl<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        trigger: &'a str,
    ) -> BoxFuture<'a, Result<BuildRun, BuildError>> {
        self.enqueue_run(actor, id, trigger, None, None, None)
    }
}

impl PostgresBuildRepository {
    pub(super) fn enqueue_webhook_impl<'a>(
        &'a self,
        current: &'a BuildProject,
        branch: &'a str,
        commit: Option<&'a str>,
    ) -> BoxFuture<'a, Result<BuildRun, BuildError>> {
        self.enqueue_run(
            ActorId::new(Uuid::from_u128(1)),
            current.id,
            "Webhook",
            Some(current.row_version),
            Some((branch, commit)),
            None,
        )
    }
}

impl PostgresBuildRepository {
    pub(super) fn claim_next_impl<'a>(
        &'a self,
        stale_before: DateTime<Utc>,
    ) -> BoxFuture<'a, Result<BuildClaimOutcome, BuildError>> {
        Box::pin(async move {
            // Only due queue entries and overdue executions need a claim transaction.
            // Recheck under the lock below; subsequent admissions and missed wakes
            // remain covered by the worker notification and fallback.
            let due: bool = sqlx::query_scalar(include_str!("claim_due.sql"))
                .bind(stale_before)
                .fetch_one(&self.pool)
                .await
                .map_err(storage)?;
            if !due {
                return Ok(BuildClaimOutcome::default());
            }
            let mut tx = self.pool.begin().await.map_err(storage)?;

            // Serialize only the short claim transaction, not Build execution.
            // Otherwise concurrent workers can both observe a free pool slot.
            let owns_claim = sqlx::query_scalar::<_, bool>(
                "SELECT pg_try_advisory_xact_lock(hashtext('citadel-build-claim'))",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?;
            if !owns_claim {
                return Ok(BuildClaimOutcome::default());
            }
            let mut change = recover(&mut tx, stale_before).await?;
            let expired: Vec<(Uuid, Uuid)> = sqlx::query_as("UPDATE buildruns SET status='Failed',completedat=CURRENT_TIMESTAMP,errorcode='build.queue_timeout',errormessage='Build waited in the queue for 24 hours.' WHERE id IN(SELECT id FROM buildruns WHERE status='Queued' AND queuedat+INTERVAL '24 hours'<=CURRENT_TIMESTAMP ORDER BY queuedat,id LIMIT 64 FOR UPDATE SKIP LOCKED) RETURNING id,buildprojectid")
                .fetch_all(&mut *tx).await.map_err(storage)?;
            for (run, project) in expired {
                BuildChange::include_project(&mut change, project);
                sqlx::query("UPDATE buildprojects SET controlstate='Idle',currentrunid=NULL,controlstartedat=NULL,rowversion=rowversion+1 WHERE id=$1 AND currentrunid=$2")
                    .bind(project).bind(run).execute(&mut *tx).await.map_err(storage)?;
                record_run_transition(&mut tx, run).await?;
            }
            // One undispatched preparation/probe per configured target. A refused target shares
            // its cooldown across queued projects; retries yield to untouched work.
            // Daemon reservations still own actual execution/alias capacity.
            let Some(row) = sqlx::query("SELECT run.id,run.buildprojectid FROM buildruns run JOIN buildprojects project ON project.id=run.buildprojectid WHERE run.status='Queued' AND (run.nextattemptat IS NULL OR run.nextattemptat<=CURRENT_TIMESTAMP) AND project.currentrunid=run.id AND NOT EXISTS(SELECT 1 FROM buildruns probe WHERE COALESCE(probe.platformsnapshot->>'buildAgentPoolId',probe.platformsnapshot->>'id')=COALESCE(run.platformsnapshot->>'buildAgentPoolId',run.platformsnapshot->>'id') AND ((probe.status='Preparing' AND NOT EXISTS(SELECT 1 FROM buildexecutorreservations dispatched WHERE dispatched.runid=probe.id AND dispatched.attemptid=probe.attemptid AND dispatched.dispatchstarted)) OR (probe.status='Queued' AND probe.nextattemptat>CURRENT_TIMESTAMP))) AND NOT EXISTS(SELECT 1 FROM buildexecutorreservations reservation JOIN buildruns previous ON previous.id=reservation.runid WHERE previous.buildprojectid=run.buildprojectid) AND ((run.platformsnapshot->>'buildAgentPoolId')::uuid IS NULL OR (SELECT count(*) FROM buildruns active JOIN buildprojects other ON other.id=active.buildprojectid WHERE (active.platformsnapshot->>'buildAgentPoolId')::uuid=(run.platformsnapshot->>'buildAgentPoolId')::uuid AND (active.status IN ('Preparing','Running') OR EXISTS(SELECT 1 FROM buildexecutorreservations reservation WHERE reservation.runid=active.id))) < COALESCE((SELECT maxactivebuilders FROM buildagentpools WHERE id=(run.platformsnapshot->>'buildAgentPoolId')::uuid),1)) ORDER BY COALESCE(run.nextattemptat,run.queuedat),run.queuedat,run.id FOR UPDATE OF run,project SKIP LOCKED LIMIT 1").fetch_optional(&mut *tx).await.map_err(storage)? else {
                tx.commit().await.map_err(storage)?;
                return Ok(BuildClaimOutcome { claim: None, change });
            };
            let run_id: Uuid = row.try_get("id").map_err(storage)?;
            let project_id: Uuid = row.try_get("buildprojectid").map_err(storage)?;
            let attempt_id = Uuid::now_v7();
            sqlx::query("UPDATE buildruns SET status='Preparing',startedat=CURRENT_TIMESTAMP,attemptid=$2,nextattemptat=NULL,errorcode=NULL,errormessage=NULL WHERE id=$1 AND status='Queued'").bind(run_id).bind(attempt_id).execute(&mut *tx).await.map_err(storage)?;
            sqlx::query("UPDATE buildprojects SET controlstate='Processing',controlstartedat=EXTRACT(EPOCH FROM CURRENT_TIMESTAMP)::bigint,rowversion=rowversion+1 WHERE id=$1 AND currentrunid=$2").bind(project_id).bind(run_id).execute(&mut *tx).await.map_err(storage)?;
            record_run_transition(&mut tx, run_id).await?;
            let mut project = map_project(
                self.protector.as_deref(),
                sqlx::query("SELECT * FROM buildprojects WHERE id=$1")
                    .bind(project_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(storage)?,
            )?;
            // The run plan records the actual trigger. A scheduled definition
            // can also be started manually. Missing provenance must not grant an exemption.
            let row = sqlx::query(
                "SELECT b.*, b.trigger='Workflow' AND EXISTS (
                    SELECT FROM workflowstepclaims c JOIN workflowruns w ON w.id=c.runid
                    WHERE c.kind='Build' AND c.operationid=b.id::text AND c.targetid=b.buildprojectid
                      AND w.id=b.triggersourceid AND w.actorid=b.triggeredbyactorid
                      AND w.plan ? 'definition'
                      AND (NOT (w.plan ? 'trigger') OR (
                          w.plan->>'trigger'='Schedule'
                          AND jsonb_typeof(w.plan->'definition'->'schedule')='object'
                          AND NOT (w.plan->'definition' ? 'event')
                          AND COALESCE(w.plan->'definition'->>'enabled','true')='true'
                      ))
                 ) AS community_workflow FROM buildruns b WHERE b.id=$1",
            )
            .bind(run_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?;
            let community_workflow = row.try_get("community_workflow").map_err(storage)?;
            let target: serde_json::Value = row.try_get("platformsnapshot").map_err(storage)?;
            project.builder_kind =
                serde_json::from_value(target["builderKind"].clone()).map_err(storage)?;
            project.platform_id = serde_json::from_value(target["id"].clone()).map_err(storage)?;
            project.build_agent_pool_id =
                serde_json::from_value(target["buildAgentPoolId"].clone()).map_err(storage)?;
            project.build_args =
                serde_json::from_value(row.try_get("buildargssnapshot").map_err(storage)?)
                    .map_err(storage)?;
            project.build_secrets =
                serde_json::from_value(row.try_get("buildsecretssnapshot").map_err(storage)?)
                    .map_err(storage)?;
            project.tag_templates =
                serde_json::from_value(row.try_get("tagtemplatessnapshot").map_err(storage)?)
                    .map_err(storage)?;
            let run = map_run(row)?;
            project.push_to_registry = run.registry_id.is_some();
            project.registry_id = run.registry_id;
            project.image_repository = run.image_repository.clone();
            tx.commit().await.map_err(storage)?;
            BuildChange::include_project(&mut change, project.id);
            Ok(BuildClaimOutcome {
                claim: Some(BuildClaim {
                    community_workflow,
                    git_association_version: target["gitAssociationVersion"]
                        .as_i64()
                        .ok_or_else(|| BuildError::Storage("Missing Git association.".into()))?,
                    attempt_id,
                    project,
                    run,
                }),
                change,
            })
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn finish_impl<'a>(
        &'a self,
        claim: &'a BuildClaim,
        result: &'a BuildExecutionResult,
        observation: Option<&'a citadel_alerts::AlertObservation>,
    ) -> BoxFuture<'a, Result<bool, BuildError>> {
        Box::pin(async move {
            let _persistence =
                citadel_runtime::runtime_metrics::RuntimeWork::BuildResultPersistence.start();
            if result.status == citadel_builds::BuildRunStatus::Queued {
                return self.defer_impl(claim, result).await;
            }
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let affected = sqlx::query("UPDATE buildruns SET status=$2,completedat=CURRENT_TIMESTAMP,exitcode=$3,imagedigest=$4,imagereferences=$5,errorcode=$6,errormessage=$7,resolvedcommitsha=COALESCE($8,resolvedcommitsha) WHERE id=$1 AND attemptid=$9 AND status IN ('Preparing','Running') AND EXISTS(SELECT 1 FROM buildprojects project WHERE project.id=buildruns.buildprojectid AND project.currentrunid=buildruns.id)")
                .bind(claim.run.id).bind(result.status.as_str()).bind(result.exit_code).bind(result.image_digest.as_deref()).bind(serde_json::to_value(&result.image_references).map_err(storage)?).bind(result.error_code.as_deref()).bind(result.error_message.as_deref()).bind(result.resolved_commit_sha.as_deref()).bind(claim.attempt_id).execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if affected == 1 {
                admission::settle_reservation(
                    &mut tx,
                    claim,
                    result.status == citadel_builds::BuildRunStatus::Succeeded,
                )
                .await?;
                if let Some(observation) = observation {
                    crate::persistence::postgres::alerts::observations::enqueue(
                        &mut tx,
                        observation,
                    )
                    .await
                    .map_err(storage)?;
                }
                if result.status == citadel_builds::BuildRunStatus::Succeeded
                    && claim.run.registry_id.is_some()
                    && result
                        .image_references
                        .first()
                        .is_some_and(|reference| !reference.trim().is_empty())
                {
                    crate::persistence::postgres::builds::completion::enqueue(
                        &mut tx,
                        claim.project.id,
                        claim.run.id,
                    )
                    .await?;
                }
                record_run_transition(&mut tx, claim.run.id).await?;
                for log in &result.logs {
                    sqlx::query("INSERT INTO buildrunlogs(id,buildrunid,createdat,message,stream) VALUES($1,$2,CURRENT_TIMESTAMP,$3,$4)").bind(Uuid::now_v7()).bind(claim.run.id).bind(&log.message).bind(&log.stream).execute(&mut *tx).await.map_err(storage)?;
                }
                sqlx::query("UPDATE buildprojects SET controlstate='Idle',currentrunid=NULL,controlstartedat=NULL,rowversion=rowversion+1,updatedat=CURRENT_TIMESTAMP WHERE id=$1 AND currentrunid=$2").bind(claim.project.id).bind(claim.run.id).execute(&mut *tx).await.map_err(storage)?;
                sqlx::query(
                    "WITH retained AS (SELECT id FROM buildruns WHERE buildprojectid=$1 AND status IN ('Succeeded','Failed','TimedOut','Cancelled','Interrupted') ORDER BY completedat DESC NULLS LAST,id DESC LIMIT $2) DELETE FROM buildruns b WHERE buildprojectid=$1 AND status IN ('Succeeded','Failed','TimedOut','Cancelled','Interrupted') AND id NOT IN (SELECT id FROM retained) AND NOT EXISTS(SELECT 1 FROM buildexecutorreservations reservation WHERE reservation.runid=b.id) AND NOT EXISTS(SELECT 1 FROM buildcompletionqueue q WHERE q.buildrunid=b.id) AND NOT EXISTS(SELECT 1 FROM buildspecassignments ref WHERE ref.referenceid=b.id)
                     AND NOT EXISTS (SELECT FROM workflowstepclaims step JOIN workflowruns w ON w.id=step.runid
                                     WHERE step.kind='Build' AND step.operationid=b.id::text AND w.finishedat IS NULL)",
                )
                .bind(claim.project.id)
                .bind(i64::from(claim.project.retention_run_count.max(1)))
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(affected == 1)
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn list_runs_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        project_id: Option<Uuid>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<BuildRun>, BuildError>> {
        Box::pin(async move {
            let query = authorized_run_history_query(
                "buildruns",
                "buildprojectid",
                RUN_COLUMNS,
                project_id.is_some(),
            );
            sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(actor.value())
                .bind(ResourceType::Build as i32)
                .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
                .bind(project_id)
                .bind(administrator)
                .bind(i64::try_from(limit.clamp(1, 100)).unwrap_or(100))
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(map_run)
                .collect()
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn get_run_impl<'a>(
        &'a self,
        id: Uuid,
    ) -> BoxFuture<'a, Result<BuildRun, BuildError>> {
        Box::pin(async move { get_run(&self.pool, id).await })
    }
}

impl PostgresBuildRepository {
    pub(super) fn logs_impl<'a>(
        &'a self,
        id: Uuid,
    ) -> BoxFuture<'a, Result<Vec<citadel_builds::BuildLogEntry>, BuildError>> {
        Box::pin(async move {
            if !exists_run(&self.pool, id).await? {
                return Err(BuildError::NotFound);
            }
            sqlx::query(
                "SELECT id,buildrunid,createdat,stream,message FROM buildrunlogs WHERE buildrunid=$1 ORDER BY createdat,id",
            )
            .bind(id)
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?
            .into_iter()
            .map(|row| {
                Ok(citadel_builds::BuildLogEntry {
                    id: row.try_get("id").map_err(storage)?,
                    build_run_id: row.try_get("buildrunid").map_err(storage)?,
                    created_at: row.try_get("createdat").map_err(storage)?,
                    stream: row.try_get("stream").map_err(storage)?,
                    message: row.try_get("message").map_err(storage)?,
                })
            })
            .collect()
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn cancel_queued_impl<'a>(
        &'a self,
        id: Uuid,
    ) -> BoxFuture<'a, Result<bool, BuildError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let row=sqlx::query("UPDATE buildruns SET status='Cancelled',completedat=CURRENT_TIMESTAMP,errorcode='build.cancelled',errormessage='Build run cancelled.' WHERE id=$1 AND status='Queued' RETURNING buildprojectid").bind(id).fetch_optional(&mut *tx).await.map_err(storage)?;
            if let Some(row) = row {
                let project: Uuid = row.try_get("buildprojectid").map_err(storage)?;
                record_run_transition(&mut tx, id).await?;
                sqlx::query("UPDATE buildprojects SET controlstate='Idle',currentrunid=NULL,controlstartedat=NULL,rowversion=rowversion+1 WHERE id=$1 AND currentrunid=$2").bind(project).bind(id).execute(&mut *tx).await.map_err(storage)?;
                tx.commit().await.map_err(storage)?;
                Ok(true)
            } else {
                tx.rollback().await.map_err(storage)?;
                Ok(false)
            }
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn append_log_impl<'a>(
        &'a self,
        run_id: Uuid,
        attempt_id: Uuid,
        log: &'a citadel_builds::BuildLog,
    ) -> BoxFuture<'a, Result<citadel_builds::BuildLogEntry, BuildError>> {
        Box::pin(async move {
            Ok(self
                .append_logs_impl(run_id, attempt_id, std::slice::from_ref(log))
                .await?
                .remove(0))
        })
    }
    pub(super) fn append_logs_impl<'a>(
        &'a self,
        run_id: Uuid,
        attempt_id: Uuid,
        logs: &'a [citadel_builds::BuildLog],
    ) -> BoxFuture<'a, Result<Vec<citadel_builds::BuildLogEntry>, BuildError>> {
        Box::pin(async move {
            if logs.is_empty() {
                return Ok(Vec::new());
            }
            if logs.len() > 128
                || logs
                    .iter()
                    .map(|log| log.message.len().saturating_add(128))
                    .sum::<usize>()
                    > 64 * 1024
            {
                return Err(BuildError::Validation(
                    "Build log batch exceeds its byte or row limit.".into(),
                ));
            }
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let active: Option<Uuid> = sqlx::query_scalar("SELECT id FROM buildruns WHERE id=$1 AND attemptid=$2 AND status IN ('Preparing','Running') AND EXISTS(SELECT 1 FROM buildprojects project WHERE project.id=buildruns.buildprojectid AND project.currentrunid=buildruns.id) FOR UPDATE")
                .bind(run_id).bind(attempt_id).fetch_optional(&mut *tx).await.map_err(storage)?;
            if active.is_none() {
                return Err(BuildError::Conflict(
                    "Build Run is no longer active.".into(),
                ));
            }
            let now = Utc::now();
            let entries: Vec<_> = logs
                .iter()
                .map(|log| citadel_builds::BuildLogEntry {
                    id: Uuid::now_v7(),
                    build_run_id: run_id,
                    created_at: now,
                    stream: log.stream.clone(),
                    message: log.message.clone(),
                })
                .collect();
            let ids: Vec<_> = entries.iter().map(|entry| entry.id).collect();
            let streams: Vec<_> = entries.iter().map(|entry| entry.stream.as_str()).collect();
            let messages: Vec<_> = entries.iter().map(|entry| entry.message.as_str()).collect();
            sqlx::query("INSERT INTO buildrunlogs(id,buildrunid,createdat,stream,message) SELECT id,$1,$2,stream,message FROM UNNEST($3::uuid[],$4::text[],$5::text[]) AS batch(id,stream,message)")
                .bind(run_id).bind(now).bind(&ids).bind(&streams).bind(&messages)
                .execute(&mut *tx).await.map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            Ok(entries)
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn run_project_id_impl(&self, id: Uuid) -> BoxFuture<'_, Result<Uuid, BuildError>> {
        Box::pin(async move {
            sqlx::query_scalar("SELECT buildprojectid FROM buildruns WHERE id=$1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .ok_or(BuildError::NotFound)
        })
    }
}
