use citadel_activities::ActivityEventInfo;
use citadel_primitives::ActorId;
use citadel_workflows::{Completion, StepOutput};
use citadel_workflows::{
    Outcome, ResultOf, Run, Settlement, Targets, WorkflowError as Error, WorkflowRepository,
};
use sqlx::{PgPool, Row, postgres::PgRow};
use uuid::Uuid;

// A saved workflow can change after a run. Authorize the run against its own
// references, including when projecting the last run in the workflow catalog.
macro_rules! visible_runs {
    ($filter:literal) => {
        concat!(
            include_str!("list.sql"),
            " AND ($2 OR NOT EXISTS (SELECT FROM workflowrunreferences target
                WHERE target.runid=w.id ",
            include_str!("accessible.sql"),
            ")) AND ",
            $filter
        )
    };
}
pub(super) use visible_runs;

pub struct PostgresWorkflows(pub PgPool);

pub(super) fn storage(e: sqlx::Error) -> Error {
    if e.as_database_error()
        .is_some_and(|e| e.is_unique_violation())
    {
        Error::Conflict
    } else {
        Error::Storage(e.to_string())
    }
}

fn read(r: PgRow) -> Result<Run, Error> {
    macro_rules! field {
        ($col:literal) => {
            r.try_get($col).map_err(storage)?
        };
    }
    Ok(Run {
        id: field!("id"),
        plan: r
            .try_get::<Option<sqlx::types::Json<citadel_workflows::Plan>>, _>("plan")
            .map_err(storage)?
            .map(|p| p.0),
        cursor: field!("nodeindex"),
        children: r
            .try_get::<sqlx::types::Json<_>, _>("children")
            .map_err(storage)?
            .0,
        resume_at: field!("resumeat"),
        actor: ActorId::new(field!("actorid")),
        targets: Targets {
            stack: field!("stackid"),
            policy: field!("policyid"),
            rules: citadel_workflows::OutcomeRules {
                success: field!("successruleid"),
                failure: field!("failureruleid"),
                cancellation: field!("cancellationruleid"),
                unconfirmed: field!("unconfirmedruleid"),
            },
        },
        stack_version: field!("stackversion"),
        policy_version: field!("policyversion"),
        version: field!("rowversion"),
        step: r
            .try_get::<&str, _>("stage")
            .map_err(storage)?
            .parse()
            .map_err(Error::Storage)?,
        outcome: r
            .try_get::<&str, _>("status")
            .map_err(storage)?
            .parse()
            .map_err(Error::Storage)?,
        failed_step: r
            .try_get::<Option<&str>, _>("failedstep")
            .map_err(storage)?
            .map(str::parse)
            .transpose()
            .map_err(Error::Storage)?,
        cancel_requested: field!("cancelrequested"),
        backup: field!("backuprunid"),
        snapshots: field!("snapshots"),
        operation: field!("operationid"),
        release: field!("releaseid"),
        health_after: field!("healthafter"),
        healthy_at: field!("healthyat"),
        reason: field!("reason"),
        alert_status: field!("alertstatus"),
        alert_event_id: field!("alerteventid"),
        started_at: field!("startedat"),
        finished_at: field!("finishedat"),
    })
}
impl WorkflowRepository for PostgresWorkflows {
    fn state_status<'a>(
        &'a self,
        actor: ActorId,
        run: Uuid,
        index: i32,
        target: Uuid,
        operation: &'a str,
    ) -> ResultOf<'a, Option<Outcome>> {
        Box::pin(async move {
            let row = sqlx::query_scalar::<_, Option<String>>(
                "SELECT CASE WHEN c.outcome IS NULL AND NOT EXISTS (
                    SELECT FROM stacks s WHERE c.kind='StackAction' AND s.id=c.targetid AND s.controlstate='Processing'
                        AND s.stateoperationid::text=c.operationid AND s.controltriggeredby=w.actorid
                    UNION ALL SELECT FROM containers t
                    WHERE c.kind IN ('DeploymentAction','ContainerAction')
                      AND t.containeroperationid=c.operationid::uuid AND t.controltriggeredby=w.actorid
                      AND ((c.kind='ContainerAction' AND t.id=c.targetid)
                        OR (c.kind='DeploymentAction' AND t.deploymentid=c.targetid))
                ) THEN 'Unconfirmed' ELSE c.outcome END
                FROM workflowstepclaims c JOIN workflowruns w ON w.id=c.runid
                 WHERE c.runid=$1 AND c.nodeindex=$2 AND c.operationid=$3 AND c.targetid=$4
                   AND c.kind IN ('StackAction','DeploymentAction','ContainerAction') AND c.kind=w.plan->'definition'->'nodes'->c.nodeindex->>'kind' AND w.actorid=$5",
            )
            .bind(run)
            .bind(index)
            .bind(operation)
            .bind(target)
            .bind(actor.value())
            .fetch_optional(&self.0)
            .await
            .map_err(storage)?;
            Ok(match row {
                Some(None) => None,
                Some(Some(s)) if s == "Succeeded" => Some(Outcome::Succeeded),
                Some(Some(s)) if s == "Failed" => Some(Outcome::Failed),
                _ => Some(Outcome::Unconfirmed),
            })
        })
    }

    fn lifecycle_revision(&self, id: Uuid, platform: Option<Uuid>) -> ResultOf<'_, i64> {
        Box::pin(async move {
            // Container UUIDs identify immutable inventory entries. Their row versions
            // advance on unrelated observations, so only Deployment definitions are pinned.
            let query = if let Some(platform) = platform {
                sqlx::query_scalar("SELECT 0::bigint FROM containers WHERE id=$1 AND platformid=$2 AND NOT issystem AND NOT isswarmtask").bind(id).bind(platform)
            } else {
                sqlx::query_scalar("SELECT d.rowversion FROM deployments d JOIN platforms p ON p.id=d.platformid WHERE d.id=$1 AND p.platformdescriptor->>'$type'='Docker'").bind(id)
            };
            query.fetch_optional(&self.0).await.map_err(storage)?.ok_or(Error::Invalid("Choose an available Standalone Deployment or a non-system Container outside Swarm tasks."))
        })
    }
    fn git_revision(&self, repository: Uuid) -> ResultOf<'_, i64> {
        Box::pin(async move {
            sqlx::query_scalar("SELECT rowversion FROM gitrepositories WHERE id=$1")
                .bind(repository)
                .fetch_optional(&self.0)
                .await
                .map_err(storage)?
                .ok_or(Error::NotFound)
        })
    }

    fn git_result<'a>(
        &'a self,
        actor: ActorId,
        run: Uuid,
        index: i32,
        repository: Uuid,
        operation: &'a str,
    ) -> ResultOf<'a, Option<Completion>> {
        Box::pin(async move {
            let row = sqlx::query_as::<_, (Option<String>, String, Option<String>, Option<bool>)>(
                "SELECT c.outcome,c.gitbranch,c.gitcommitsha,c.gitchanged FROM workflowstepclaims c
                JOIN workflowruns w ON w.id=c.runid WHERE c.kind='GitSync' AND c.runid=$1
                AND c.nodeindex=$2 AND c.targetid=$3 AND c.operationid=$4 AND w.actorid=$5",
            )
            .bind(run)
            .bind(index)
            .bind(repository)
            .bind(operation)
            .bind(actor.value())
            .fetch_optional(&self.0)
            .await
            .map_err(storage)?;
            Ok(match row {
                Some((None, ..)) => None,
                Some((Some(status), branch, Some(commit_sha), Some(changed)))
                    if status == "Succeeded" =>
                {
                    Some(Completion {
                        outcome: Outcome::Succeeded,
                        output: Some(StepOutput::GitSync {
                            branch,
                            commit_sha,
                            changed,
                        }),
                    })
                }
                Some((Some(status), ..)) if status == "Failed" => {
                    Some(Completion::without_output(Outcome::Failed))
                }
                _ => Some(Completion::without_output(Outcome::Unconfirmed)),
            })
        })
    }

    fn build_result(
        &self,
        actor: ActorId,
        workflow: Uuid,
        project: Uuid,
        run: Uuid,
    ) -> ResultOf<'_, Option<Completion>> {
        Box::pin(async move {
            let row = sqlx::query(
                "SELECT status,completedat IS NOT NULL AS finished,
                    coalesce(errorcode='build.cleanup' OR starts_with(errorcode,'build.cleanup_'), false) AS uncertain,
                    imagereferences,imagedigest,resolvedcommitsha
                FROM buildruns WHERE id=$1 AND buildprojectid=$2 AND triggeredbyactorid=$3
                    AND trigger='Workflow' AND triggersourceid=$4
                    AND EXISTS (SELECT FROM workflowstepclaims c WHERE c.runid=$4
                        AND c.kind='Build' AND c.operationid=$1::uuid::text AND c.targetid=$2)",
            )
            .bind(run)
            .bind(project)
            .bind(actor.value())
            .bind(workflow)
            .fetch_optional(&self.0)
            .await
            .map_err(storage)?;
            let uncertain = Some(Completion::without_output(Outcome::Unconfirmed));
            let Some(row) = row else { return Ok(uncertain) };
            match (
                row.try_get::<&str, _>("status").map_err(storage)?,
                row.try_get::<bool, _>("finished").map_err(storage)?,
                row.try_get::<bool, _>("uncertain").map_err(storage)?,
            ) {
                ("Queued" | "Preparing" | "Running", false, _) => return Ok(None),
                ("Succeeded", true, false) => {}
                ("Failed" | "TimedOut" | "Cancelled" | "Rejected", true, false) => {
                    return Ok(Some(Completion::without_output(Outcome::Failed)));
                }
                _ => return Ok(uncertain),
            }
            Ok(Some(Completion {
                outcome: Outcome::Succeeded,
                output: Some(StepOutput::build(
                    run,
                    row.try_get::<sqlx::types::Json<Vec<String>>, _>("imagereferences")
                        .map_err(storage)?
                        .0,
                    row.try_get("imagedigest").map_err(storage)?,
                    row.try_get("resolvedcommitsha").map_err(storage)?,
                )),
            }))
        })
    }

    fn script_result(
        &self,
        actor: ActorId,
        script: Uuid,
        run: Uuid,
    ) -> ResultOf<'_, Option<Completion>> {
        Box::pin(async move {
            let row = sqlx::query_as::<_, (String, bool, bool, Option<i32>, sqlx::types::Json<citadel_scripts::ScriptValues>)>(
                "SELECT status, finishedat IS NOT NULL, outcomeuncertain OR EXISTS (
                    SELECT FROM scriptexecutorreservations WHERE runid=$1 AND NOT cleanupconfirmed),exitcode,outputs
                 FROM scriptruns WHERE id=$1 AND scriptid=$2 AND triggeredbyactorid=$3 AND trigger='Workflow'"
            ).bind(run).bind(script).bind(actor.value()).fetch_optional(&self.0).await.map_err(storage)?;
            let Some((status, finished, uncertain, exit_code, outputs)) = row else {
                return Ok(Some(Completion::without_output(Outcome::Unconfirmed)));
            };
            let outcome = match (status.as_str(), finished, uncertain) {
                ("Running" | "Queued", false, _) => return Ok(None),
                ("Succeeded", true, false) => Outcome::Succeeded,
                ("Failed" | "TimedOut" | "Cancelled" | "Rejected", true, false) => Outcome::Failed,
                _ => return Ok(Some(Completion::without_output(Outcome::Unconfirmed))),
            };
            Ok(Some(Completion {
                outcome,
                output: Some(StepOutput::Script {
                    outputs: outputs.0,
                    script_run_id: run,
                    exit_code,
                }),
            }))
        })
    }

    fn deployment_result<'a>(
        &'a self,
        actor: ActorId,
        target: Uuid,
        operation: &'a str,
    ) -> ResultOf<'a, Option<Completion>> {
        Box::pin(async move {
            let row=sqlx::query_as::<_,(String,bool,Option<Uuid>)>("SELECT status,finishedat IS NOT NULL,activityid FROM operationreceipts WHERE id=$1 AND actorid=$2 AND targetid=$3 AND kind='Deployment'")
                .bind(operation).bind(actor.value()).bind(target).fetch_optional(&self.0).await.map_err(storage)?;
            Ok(match row {
                Some((s, false, _)) if s == "Running" => None,
                Some((s, true, activity_id)) if s == "Succeeded" => Some(Completion {
                    outcome: Outcome::Succeeded,
                    output: Some(StepOutput::Deployment {
                        deployment_id: target,
                        activity_id,
                    }),
                }),
                Some((s, true, _)) if s == "Failed" => {
                    Some(Completion::without_output(Outcome::Failed))
                }
                _ => Some(Completion::without_output(Outcome::Unconfirmed)),
            })
        })
    }
    fn insert_plan(
        &self,
        id: Uuid,
        actor: ActorId,
        t: Targets,
        sv: i64,
        pv: i64,
        mut plan: Option<citadel_workflows::Plan>,
    ) -> ResultOf<'_, Run> {
        Box::pin(async move {
            if t.stack_pair()?.is_none() && (plan.is_none() || sv != 0 || pv != 0) {
                return Err(Error::Changed);
            }
            let mut tx = self.0.begin().await.map_err(storage)?;
            // Tags belong to the catalog. Compare retries against the exact
            // execution snapshot, which deliberately omits those links.
            if let Some(plan) = &mut plan {
                plan.definition.tag_ids.clear();
            }
            let first = if let Some(plan) = &plan {
                let d = &plan.definition;
                d.validate()?;
                // Serialize starts across revisions, even if an edit changed or
                // removed the Stack. Check active snapshots in the next statement
                // so a waiting start sees the preceding admission after commit.
                if d.targets != t
                    || sqlx::query_scalar::<_, Uuid>(
                        "SELECT id FROM workflowdefinitions
                     WHERE id=$1 AND actorid=$2 AND definition=$3 FOR UPDATE",
                    )
                    .bind(d.id)
                    .bind(actor.value())
                    .bind(sqlx::types::Json(d))
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?
                    .is_none()
                {
                    return Err(Error::Changed);
                }
                if let Some(kind) = &plan.trigger {
                    super::triggers::consume(&mut tx, d, id, kind).await?;
                }
                d.nodes[0].step()
            } else {
                citadel_workflows::Step::Backup
            };
            let inserted=sqlx::query("INSERT INTO workflowruns(id,actorid,stackid,policyid,stackversion,policyversion,stage,
                successruleid,failureruleid,cancellationruleid,unconfirmedruleid,plan,startedat)
                SELECT $1,$2,$3,$4,$5,$6,$11,$7,$8,$9,$10,$12,coalesce($13,clock_timestamp())
                WHERE ($3::uuid IS NULL OR (
                    EXISTS (SELECT FROM stacks WHERE id=$3 AND rowversion=$5)
                    AND EXISTS (SELECT FROM backuppolicies WHERE id=$4 AND rowversion=$6)))
                AND ($12::jsonb IS NULL OR NOT EXISTS (
                    SELECT FROM workflowruns WHERE finishedat IS NULL
                    AND plan->'definition'->>'id' = $12->'definition'->>'id'))
                ON CONFLICT DO NOTHING RETURNING *")
                .bind(id).bind(actor.value()).bind(t.stack).bind(t.policy).bind(sv).bind(pv)
                .bind(t.rules.success).bind(t.rules.failure).bind(t.rules.cancellation).bind(t.rules.unconfirmed).bind(first.as_str()).bind(plan.as_ref().map(sqlx::types::Json))
                .bind(plan.as_ref().and_then(|p|p.steps.first()?.started_at))
                .fetch_optional(&mut *tx).await;
            // A Stack action or a protected backup can reserve the same Stack.
            // A trigger conflict aborts the transaction, unlike ON CONFLICT on
            // the run itself. Roll back before checking for an identical retry.
            let inserted = match inserted {
                Err(error)
                    if error.as_database_error().and_then(|e| e.constraint())
                        == Some("ix_workflowrunreferences_active_stack") =>
                {
                    None
                }
                other => other.map_err(storage)?,
            };
            if let Some(row) = inserted {
                sqlx::query("SELECT pg_notify('citadel_workflow_work','')")
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                tx.commit().await.map_err(storage)?;
                return read(row);
            }
            tx.rollback().await.map_err(storage)?;
            if let Some(run) = self.find(actor, id).await?
                && run.matches_request(t, sv, pv)
                && run.plan.as_ref().map(|p| (&p.definition, &p.trigger))
                    == plan.as_ref().map(|p| (&p.definition, &p.trigger))
            {
                return Ok(run);
            }
            Err(Error::Conflict)
        })
    }
    fn find(&self, actor: ActorId, id: Uuid) -> ResultOf<'_, Option<Run>> {
        Box::pin(async move {
            sqlx::query("SELECT * FROM workflowruns WHERE id=$1 AND actorid=$2")
                .bind(id)
                .bind(actor.value())
                .fetch_optional(&self.0)
                .await
                .map_err(storage)?
                .map(read)
                .transpose()
        })
    }
    fn list(
        &self,
        actor: ActorId,
        admin: bool,
        run_id: Option<Uuid>,
        active_stack_id: Option<Uuid>,
    ) -> ResultOf<'_, Vec<Run>> {
        Box::pin(async move {
            // Keep owner and lookup predicates visible to generic plans. Apply
            // every read check before limiting either branch of recent history.
            let sql = match (run_id, active_stack_id) {
                (None, None) => concat!(
                    include_str!("../enabled_actor_scope.sql"),
                    " SELECT * FROM ((",
                    visible_runs!("w.finishedat IS NULL"),
                    " ORDER BY w.startedat DESC, w.id DESC LIMIT 100) UNION ALL (",
                    visible_runs!("w.finishedat IS NOT NULL"),
                    " ORDER BY w.startedat DESC, w.id DESC LIMIT 100)) recent
                      ORDER BY finishedat IS NULL DESC, startedat DESC, id DESC LIMIT 100"
                ),
                (Some(_), None) => concat!(
                    include_str!("../enabled_actor_scope.sql"),
                    " ",
                    visible_runs!("w.id=$3")
                ),
                (None, Some(_)) => concat!(
                    include_str!("../enabled_actor_scope.sql"),
                    " ",
                    visible_runs!("w.finishedat IS NULL AND EXISTS (SELECT FROM workflowrunreferences ref
                        WHERE ref.activestack AND ref.resourceid=$3 AND ref.runid=w.id)
                        ORDER BY w.startedat DESC, w.id DESC LIMIT 1")
                ),
                (Some(_), Some(_)) => concat!(
                    include_str!("../enabled_actor_scope.sql"),
                    " ",
                    visible_runs!("w.id=$3 AND w.finishedat IS NULL AND EXISTS (SELECT FROM workflowrunreferences ref
                        WHERE ref.activestack AND ref.resourceid=$4 AND ref.runid=w.id)")
                ),
            };
            let mut query = sqlx::query(sql).bind(actor.value()).bind(admin);
            if let Some(id) = run_id {
                query = query.bind(id);
            }
            if let Some(stack) = active_stack_id {
                query = query.bind(stack);
            }
            query
                .fetch_all(&self.0)
                .await
                .map_err(storage)?
                .into_iter()
                .map(read)
                .collect()
        })
    }
    fn summaries(
        &self,
        actor: ActorId,
        admin: bool,
        definition: Option<Uuid>,
    ) -> ResultOf<'_, Vec<Run>> {
        Box::pin(async move {
            // Apply grants and the window before projecting JSON. Never transfer
            // retained outputs, bindings or the backup manifest for the table.
            macro_rules! summaries {
                ($filter:literal) => {
                    concat!(
                        include_str!("../enabled_actor_scope.sql"),
                        " ",
                        include_str!("summaries.sql"),
                        " FROM (",
                        visible_runs!($filter),
                        " ORDER BY w.startedat DESC, w.id DESC LIMIT 100) w ORDER BY startedat DESC, id DESC"
                    )
                };
            }
            let sql = if definition.is_some() {
                summaries!("w.plan IS NOT NULL AND w.plan->'definition'->>'id'=$3")
            } else {
                summaries!("w.finishedat IS NULL")
            };
            let mut query = sqlx::query(sql).bind(actor.value()).bind(admin);
            if let Some(id) = definition {
                query = query.bind(id.to_string());
            }
            query
                .fetch_all(&self.0)
                .await
                .map_err(storage)?
                .into_iter()
                .map(read)
                .collect()
        })
    }

    fn definition_runs(&self, actor: ActorId, admin: bool, id: Uuid) -> ResultOf<'_, Vec<Run>> {
        Box::pin(async move {
            sqlx::query(concat!(
                include_str!("../enabled_actor_scope.sql"),
                " ",
                visible_runs!("w.plan IS NOT NULL AND w.plan->'definition'->>'id'=$3"),
                " ORDER BY w.startedat DESC, w.id DESC LIMIT 100"
            ))
            .bind(actor.value())
            .bind(admin)
            .bind(id.to_string())
            .fetch_all(&self.0)
            .await
            .map_err(storage)?
            .into_iter()
            .map(read)
            .collect()
        })
    }
    fn cancel(&self, actor: ActorId, id: Uuid) -> ResultOf<'_, Run> {
        Box::pin(async move {
            let row=sqlx::query("UPDATE workflowruns SET cancelrequested=true,rowversion=rowversion+1,nextcheck=clock_timestamp()
                WHERE actorid=$1 AND id=$2 AND finishedat IS NULL AND NOT cancelrequested RETURNING *,pg_notify('citadel_workflow_work','')")
                .bind(actor.value()).bind(id).fetch_optional(&self.0).await.map_err(storage)?;
            if let Some(row) = row {
                return read(row);
            }
            self.find(actor, id)
                .await?
                .filter(|r| r.cancel_requested)
                .ok_or(Error::NotCancellable)
        })
    }
    fn next_trigger(&self) -> ResultOf<'_, Option<chrono::DateTime<chrono::Utc>>> {
        Box::pin(async move {
            sqlx::query_scalar("SELECT min(queuedat) FROM workflowpending")
                .fetch_one(&self.0)
                .await
                .map_err(storage)
        })
    }

    fn next_check<'a>(
        &'a self,
        busy: &'a [Uuid],
    ) -> ResultOf<'a, Option<chrono::DateTime<chrono::Utc>>> {
        Box::pin(async move {
            sqlx::query_scalar(
                "SELECT least(
                    (SELECT min(nextcheck) FROM workflowruns WHERE finishedat IS NULL AND id <> ALL($1)),
                    (SELECT min(nextcheck) FROM workflowruns WHERE alertstatus='Pending' AND id <> ALL($1))
                )",
            )
            .bind(busy)
            .fetch_one(&self.0)
            .await
            .map_err(storage)
        })
    }

    fn due<'a>(&'a self, busy: &'a [Uuid]) -> ResultOf<'a, Option<Run>> {
        Box::pin(async move {
            // Reserve one fallback observation per run. A sibling wake-up
            // must not postpone a shorter delay. Child completion, cancellation
            // and new work may move the deadline forward at any time.
            sqlx::query(
                // Keep the predicates separate so each queue can stop at its
                // first indexed entry. Only the earlier candidate is reserved.
                "WITH active AS (
                    SELECT id,nextcheck FROM workflowruns
                    WHERE finishedat IS NULL AND nextcheck<=now() AND id <> ALL($1)
                    ORDER BY nextcheck,id LIMIT 1 FOR UPDATE SKIP LOCKED
                ), pending AS (
                    SELECT id,nextcheck FROM workflowruns
                    WHERE alertstatus='Pending' AND nextcheck<=now() AND id <> ALL($1)
                    ORDER BY nextcheck,id LIMIT 1 FOR UPDATE SKIP LOCKED
                )
                UPDATE workflowruns SET nextcheck=least(clock_timestamp()+interval '5 seconds',
                    (SELECT min((s->>'resumeAt')::timestamptz)
                       FROM jsonb_array_elements(plan->'steps') s
                      WHERE (s->>'resumeAt')::timestamptz > now()))
                WHERE id=(SELECT id FROM (
                    SELECT * FROM active UNION ALL SELECT * FROM pending
                ) candidates ORDER BY nextcheck,id LIMIT 1) RETURNING *",
            )
            .bind(busy)
            .fetch_optional(&self.0)
            .await
            .map_err(storage)?
            .map(read)
            .transpose()
        })
    }
    fn save<'a>(&'a self, r: &'a Run) -> ResultOf<'a, bool> {
        Box::pin(async move {
            // A Stack edit or another Apply can commit between reading probes and
            // recording success without changing the run revision. Lock the Stack
            // only when first accepting health evidence. Later steps retain that
            // result even when the Stack subsequently changes.
            let update=sqlx::query("UPDATE workflowruns w SET stage=$3,status=$4,failedstep=$5,reason=$6,snapshots=$7,
                releaseid=$8,healthafter=$9,healthyat=$10,alertstatus=CASE WHEN $11 THEN 'Pending' ELSE alertstatus END,
                finishedat=CASE WHEN $12 THEN clock_timestamp() END,
                nodeindex=$13,resumeat=$14,
                plan=CASE WHEN $15::jsonb IS NULL THEN plan ELSE jsonb_set(plan,'{steps}',$15) END,
                nextcheck=CASE WHEN $12 THEN clock_timestamp() ELSE coalesce($16,clock_timestamp()) END,
                rowversion=rowversion+1 WHERE id=$1 AND rowversion=$2 AND finishedat IS NULL
                AND ($10::timestamptz IS NULL OR w.healthyat IS NOT NULL OR EXISTS (
                    SELECT FROM stacks s JOIN operationreceipts o ON o.targetid=s.id
                    WHERE s.id=w.stackid AND s.controlstate='Idle' AND s.currentstackreleaseid=$8
                      AND o.id=w.operationid AND o.actorid=w.actorid AND o.kind='Stack'
                      AND o.releaseid=$8 AND o.status='Succeeded' AND o.finishedat=$9
                      AND cardinality(w.deployedcontainers)>0
                      AND s.rowversion=COALESCE(w.healthstackversion,o.claimversion+1)
                    FOR SHARE OF s
                ))")
                .bind(r.id).bind(r.version).bind(r.step.as_str()).bind(r.outcome.as_str()).bind(r.failed_step.map(|s|s.as_str()))
                .bind(&r.reason).bind(&r.snapshots).bind(r.release).bind(r.health_after).bind(r.healthy_at).bind(r.selected_rule().is_some())
                .bind(r.outcome!=Outcome::Running).bind(r.cursor).bind(r.resume_at).bind(r.plan.as_ref().filter(|p|!p.steps.is_empty()).map(|p|sqlx::types::Json(&p.steps)))
                .bind(r.current_state().map_or(r.resume_at,|state|state.next_check));

            // Only the winning terminal transition writes activity. Keep ordinary
            // progress updates on the single-statement path.
            let run_id = r.id;
            let definition = r.plan.as_ref().map(|plan| &plan.definition);
            let revision = definition.map(|d| d.version);
            let info = match r.outcome {
                Outcome::Running => {
                    return Ok(update
                        .execute(&self.0)
                        .await
                        .map_err(storage)?
                        .rows_affected()
                        == 1);
                }
                Outcome::Succeeded => ActivityEventInfo::WorkflowRunSucceeded { run_id, revision },
                Outcome::Failed => ActivityEventInfo::WorkflowRunFailed { run_id, revision },
                Outcome::Cancelled => ActivityEventInfo::WorkflowRunCancelled { run_id, revision },
                Outcome::Unconfirmed => {
                    ActivityEventInfo::WorkflowRunUnconfirmed { run_id, revision }
                }
            };
            let mut tx = self.0.begin().await.map_err(storage)?;
            if update
                .execute(&mut *tx)
                .await
                .map_err(storage)?
                .rows_affected()
                != 1
            {
                return Ok(false);
            }
            super::definitions::record(
                &mut tx,
                r.actor,
                r.activity_resource_id(),
                definition.map_or("Back up and deploy", |d| d.name.as_str()),
                info,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            Ok(true)
        })
    }
    fn settlement<'a>(&'a self, r: &'a Run) -> ResultOf<'a, Option<Settlement>> {
        Box::pin(async move {
            let row = sqlx::query(
                "SELECT o.status,o.releaseid,o.finishedat,
                COALESCE(w.healthstackversion,o.claimversion+1) AS version,w.deployedcontainers
                FROM operationreceipts o JOIN workflowruns w ON w.operationid=o.id
                WHERE w.id=$1 AND w.stackid=$2 AND w.actorid=$3 AND o.id=$4
                  AND o.targetid=w.stackid AND o.actorid=w.actorid AND o.kind='Stack'",
            )
            .bind(r.id)
            .bind(r.targets.stack)
            .bind(r.actor.value())
            .bind(&r.operation)
            .fetch_optional(&self.0)
            .await
            .map_err(storage)?;
            let Some(row) = row else {
                return Err(Error::NotFound);
            };
            let status = row.try_get::<&str, _>("status").map_err(storage)?;
            let finished_at = match (status, row.try_get("finishedat").map_err(storage)?) {
                ("Running", None) => return Ok(None),
                ("Succeeded" | "Failed" | "Warning", Some(at)) => at,
                // Incomplete or ambiguous evidence must stop the run, never
                // leave it polling or permit a failure handler to mutate state.
                _ => return Err(Error::NotFound),
            };
            Ok(Some(Settlement {
                success: status == "Succeeded",
                release: row.try_get("releaseid").map_err(storage)?,
                finished_at,
                version: row.try_get("version").map_err(storage)?,
                containers: row.try_get("deployedcontainers").map_err(storage)?,
            }))
        })
    }
}
