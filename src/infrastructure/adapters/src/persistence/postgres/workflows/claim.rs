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
        AND (healthyat IS NOT NULL OR healthafter IS NULL OR healthafter+interval '5 minutes'>clock_timestamp())",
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
