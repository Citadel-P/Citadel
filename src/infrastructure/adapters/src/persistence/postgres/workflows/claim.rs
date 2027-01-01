use super::super::authorization::{ENABLED_HUMAN_ADMINISTRATOR, effective_workload_permission};
use citadel_primitives::{ActorId, PermissionPolicy};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// Fence the native claim against cancellation, worker retries and stale nodes.
/// A failed link must roll back the entire native admission.
pub(crate) async fn link_child<P: PermissionPolicy>(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    (run, index): (Uuid, i32),
    target: Uuid,
    revision: i64,
    operation: &str,
) -> Result<bool, String> {
    // The worker can wait for capacity or a resource lock after checking
    // permissions. Re-read the current grants inside the claim transaction.
    let admin = sqlx::query_scalar::<_, bool>(ENABLED_HUMAN_ADMINISTRATOR)
        .bind(actor.value())
        .bind(citadel_identity::ADMIN_ROLE_ID)
        .fetch_one(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;
    let required = P::REQUIREMENT;
    if !admin
        && !effective_workload_permission(tx, actor, required.resource_type as i32, Some(target))
            .await?
            .allows(required)
    {
        return Ok(false);
    }
    let linked = sqlx::query(
        "UPDATE workflowruns SET children=children || jsonb_build_object(nodeindex::text,$6::text),
        rowversion=rowversion+1,nextcheck=clock_timestamp()
        WHERE id=$1 AND actorid=$2 AND stage=$3 AND nodeindex=$4 AND status='Running'
        AND NOT cancelrequested AND NOT (children ? nodeindex::text)
        AND plan->'definition'->'nodes'->nodeindex->>'kind'=stage
        AND plan->'definition'->'nodes'->nodeindex->>(lower(stage)||'Id')=$5::uuid::text
        AND plan->'revisions'->>nodeindex::text=$7::bigint::text
        AND (plan->'steps'->nodeindex->>'withinHealthWindow'='false' OR healthyat IS NOT NULL OR healthafter IS NULL OR healthafter+interval '5 minutes'>clock_timestamp())",
    )
    .bind(run)
    .bind(actor.value())
    .bind(match required.resource_type{
        citadel_primitives::ResourceType::Script=>"Script",
        citadel_primitives::ResourceType::Deployment=>"Deployment",
        _=>return Ok(false),
    })
    .bind(index)
    .bind(target)
    .bind(operation)
    .bind(revision)
    .execute(&mut **tx)
    .await.map_err(|e|e.to_string())?;
    Ok(linked.rows_affected() == 1)
}

/// Only the exact native child can advance the revision expected by a
/// later use of this Script. A gap (an edit or an unrelated run) leaves
/// that pin stale, so the next native admission fails closed.
pub(crate) async fn advance_script_revision(
    tx: &mut Transaction<'_, Postgres>,
    script: Uuid,
    child: Uuid,
    version: i64,
) -> Result<(), sqlx::Error> {
    use citadel_workflows::Plan;
    use sqlx::types::Json;

    // Cleanup of a remote executor may release the Script after the workflow
    // has moved on. Match the durable child ID, not just the current cursor.
    let row = sqlx::query_as::<_, (Uuid, i32, Json<Plan>)>(
        "SELECT w.id, child.key::int, w.plan
         FROM workflowruns w
         CROSS JOIN LATERAL jsonb_each_text(w.children) child
         WHERE w.finishedat IS NULL AND child.value = $1::uuid::text
           AND w.actorid = (SELECT triggeredbyactorid FROM scriptruns
                            WHERE id=$1 AND scriptid=$2 AND trigger='Workflow')
         FOR UPDATE OF w",
    )
    .bind(child)
    .bind(script)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((id, index, Json(mut plan))) = row else {
        return Ok(());
    };
    // A native transition can invalidate a worker's in-flight CAS while
    // dispatching a sibling. Release the observation delay with the revision
    // change so a rejected save can retry immediately. Wake on settlement
    // even for a single-use Script, without rewriting unrelated plan fields.
    let revised = plan.advance_script_revision(index, script, version);
    sqlx::query(
        "UPDATE workflowruns SET
            plan=CASE WHEN $3 THEN jsonb_set(plan,'{revisions}',$2) ELSE plan END,
            rowversion=rowversion+1,nextcheck=clock_timestamp()
        WHERE id=$1 AND ($3 OR EXISTS (
            SELECT FROM scriptruns WHERE id=$4 AND finishedat IS NOT NULL))
        RETURNING pg_notify('citadel_workflow_work','')",
    )
    .bind(id)
    .bind(Json(&plan.revisions))
    .bind(revised)
    .bind(child)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
