use super::runs::{PostgresWorkflows, storage};
use chrono::{DateTime, Utc};
use citadel_primitives::ActorId;
use citadel_workflows::{
    Definition, PendingTrigger, ResultOf, TriggerRefusal, WorkflowError as Error, WorkflowTriggers,
};
use sqlx::{Postgres, Row, Transaction, types::Json};
use uuid::Uuid;

impl WorkflowTriggers for PostgresWorkflows {
    fn schedule(&self, id: Uuid, minute: DateTime<Utc>) -> ResultOf<'_, bool> {
        Box::pin(async move {
            let mut tx = self.0.begin().await.map_err(storage)?;
            // A timer may be stale. Check the current schedule and its watermark
            // under the same lock as definition edits and workflow admission.
            let definition = sqlx::query_scalar::<_, Json<Definition>>(
                "SELECT definition FROM workflowdefinitions WHERE id=$1
                   AND definition ? 'schedule' AND COALESCE((definition->>'enabled')::boolean,true)
                   AND (lastscheduledrunat IS NULL OR lastscheduledrunat < $2)
                   AND date_trunc('minute',clock_timestamp())=$2 FOR UPDATE",
            )
            .bind(id)
            .bind(minute)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?;
            let Some(Json(d)) = definition else {
                return Ok(false);
            };
            let Some(schedule) = &d.schedule else {
                return Ok(false);
            };
            if !schedule.calendar()?.is_due(minute) {
                return Ok(false);
            }
            // Waiting for the definition lock can cross a minute boundary.
            let consumed = sqlx::query(
                "UPDATE workflowdefinitions SET lastscheduledrunat=$2
                WHERE id=$1 AND date_trunc('minute',clock_timestamp())=$2",
            )
            .bind(id)
            .bind(minute)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
            if consumed.rows_affected() != 1 {
                return Ok(false);
            }
            let queued = sqlx::query("INSERT INTO workflowpending(definitionid,revision,scheduledminute)
                SELECT $1,$2,$3 WHERE NOT EXISTS(
                  SELECT FROM workflowruns WHERE finishedat IS NULL AND plan->'definition'->>'id'=$1::uuid::text)
                ON CONFLICT DO NOTHING")
                .bind(id).bind(d.version).bind(minute).execute(&mut *tx).await.map_err(storage)?.rows_affected()==1;
            if queued {
                sqlx::query("SELECT pg_notify('citadel_workflow_work','')")
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(queued)
        })
    }

    fn claim_trigger(&self) -> ResultOf<'_, Option<PendingTrigger>> {
        Box::pin(async move {
            // The Core lease owns dispatch. Requeue before decoding the
            // snapshot or checking permissions, so one broken request cannot
            // starve other owners. The request id is stable across retries.
            let row = sqlx::query(
                "WITH claimed AS (
                    UPDATE workflowpending SET queuedat=clock_timestamp()+interval '5 seconds'
                    WHERE requestid=(SELECT requestid FROM workflowpending
                        WHERE queuedat<=now() ORDER BY queuedat,requestid
                        LIMIT 1 FOR UPDATE SKIP LOCKED)
                    RETURNING *
                )
                SELECT p.requestid, p.revision, p.scheduledminute IS NOT NULL AS scheduled,
                  d.actorid, d.definition, d.triggerrejectedat IS NOT NULL AS has_rejection,
                  s.rowversion AS stackversion, b.rowversion AS policyversion
                FROM claimed p JOIN workflowdefinitions d ON d.id=p.definitionid
                LEFT JOIN stacks s ON s.id=(d.definition->'targets'->>'stack')::uuid
                LEFT JOIN backuppolicies b ON b.id=(d.definition->'targets'->>'policy')::uuid",
            )
            .fetch_optional(&self.0)
            .await
            .map_err(storage)?;
            row.map(|row| {
                Ok(PendingTrigger {
                    request: row.try_get("requestid").map_err(storage)?,
                    actor: ActorId::new(row.try_get("actorid").map_err(storage)?),
                    revision: row.try_get("revision").map_err(storage)?,
                    scheduled: row.try_get("scheduled").map_err(storage)?,
                    has_rejection: row.try_get("has_rejection").map_err(storage)?,
                    definition: row
                        .try_get::<Json<Definition>, _>("definition")
                        .map_err(storage)?
                        .0,
                    stack_version: row.try_get("stackversion").map_err(storage)?,
                    policy_version: row.try_get("policyversion").map_err(storage)?,
                })
            })
            .transpose()
        })
    }

    fn reject_trigger(
        &self,
        request: Uuid,
        revision: i64,
        reason: TriggerRefusal,
    ) -> ResultOf<'_, bool> {
        Box::pin(async move {
            // Match the definition-before-pending lock order used by edits
            // and admission. Only a committed deletion can set the diagnostic.
            let recorded = sqlx::query(
                "WITH locked AS (
                    SELECT d.id FROM workflowdefinitions d
                    JOIN workflowpending p ON p.definitionid=d.id AND p.revision=d.rowversion
                    WHERE p.requestid=$1 AND p.revision=$2 AND NOT (d.definition ? 'deleted')
                    FOR UPDATE OF d
                 ), rejected AS (
                    DELETE FROM workflowpending p USING locked
                    WHERE p.definitionid=locked.id AND p.requestid=$1 AND p.revision=$2
                    RETURNING p.definitionid
                 )
                 UPDATE workflowdefinitions d SET triggerrejectedat=clock_timestamp(),triggerrejection=$3
                 FROM rejected WHERE d.id=rejected.definitionid AND d.rowversion=$2"
            )
            .bind(request)
            .bind(revision)
            .bind(reason.as_str())
            .execute(&self.0)
            .await
            .map_err(storage)?;
            Ok(recorded.rows_affected() == 1)
        })
    }
}

/// Called after locking the exact saved definition, in the run insert transaction.
pub(super) async fn consume(
    tx: &mut Transaction<'_, Postgres>,
    d: &Definition,
    id: Uuid,
    kind: &str,
) -> Result<(), Error> {
    let scheduled = match (kind, &d.schedule, &d.event) {
        ("Schedule", Some(_), None) => true,
        ("Event", None, Some(_)) => false,
        _ => return Err(Error::Changed),
    };
    // A pre-upgrade occurrence may refer to a recovered Script that was
    // recorded as failed before the source trigger excluded unknown outcomes.
    if d.enabled == Some(false) || sqlx::query("DELETE FROM workflowpending
        WHERE requestid=$1 AND definitionid=$2 AND revision=$3 AND (scheduledminute IS NOT NULL)=$4
          AND NOT EXISTS (SELECT FROM scriptruns WHERE id=workflowpending.sourcerunid AND outcomeuncertain)")
        .bind(id).bind(d.id).bind(d.version).bind(scheduled)
        .execute(&mut **tx).await.map_err(storage)?.rows_affected()!=1 {
        return Err(Error::Changed);
    }
    // A failed insert rolls this back with the pending request. Manual
    // starts never come through here and do not clear automation failures.
    sqlx::query(
        "UPDATE workflowdefinitions SET triggerrejectedat=NULL,triggerrejection=NULL
                 WHERE id=$1 AND triggerrejectedat IS NOT NULL",
    )
    .bind(d.id)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    Ok(())
}
