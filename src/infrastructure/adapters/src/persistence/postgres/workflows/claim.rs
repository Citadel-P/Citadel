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
    action: Option<citadel_stacks::StackAction>,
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
    let kind = match required.resource_type {
        citadel_primitives::ResourceType::Stack if action.is_some() => "StackAction",
        citadel_primitives::ResourceType::Script => "Script",
        citadel_primitives::ResourceType::GitRepository => "GitSync",
        citadel_primitives::ResourceType::Build => "Build",
        citadel_primitives::ResourceType::Deployment => "Deployment",
        _ => return Ok(false),
    };
    link_authorized(
        tx,
        actor,
        (run, index),
        (kind, target, None),
        revision,
        operation,
        action.map(citadel_stacks::StackAction::as_str),
    )
    .await
}

async fn link_authorized(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    (run, index): (Uuid, i32),
    (kind, target, platform): (&str, Uuid, Option<Uuid>),
    revision: i64,
    operation: &str,
    action: Option<&str>,
) -> Result<bool, String> {
    let linked = sqlx::query(
        "UPDATE workflowruns SET children=children || jsonb_build_object(nodeindex::text,$6::text),
        rowversion=rowversion+1,nextcheck=clock_timestamp()
        WHERE id=$1 AND actorid=$2 AND stage=$3 AND nodeindex=$4 AND status='Running'
        AND NOT cancelrequested AND NOT (children ? nodeindex::text)
        AND plan->'definition'->'nodes'->nodeindex->>'kind'=stage
        AND plan->'definition'->'nodes'->nodeindex->>(CASE stage WHEN 'ContainerAction' THEN 'containerId' WHEN 'DeploymentAction' THEN 'deploymentId' WHEN 'StackAction' THEN 'stackId' WHEN 'GitSync' THEN 'gitRepositoryId' WHEN 'Build' THEN 'buildProjectId' ELSE lower(stage)||'Id' END)=$5::uuid::text
        AND plan->'definition'->'nodes'->nodeindex->>'action' IS NOT DISTINCT FROM $8
        AND plan->'definition'->'nodes'->nodeindex->>'platformId' IS NOT DISTINCT FROM $9::uuid::text
        AND plan->'revisions'->>nodeindex::text=$7::bigint::text
        AND (plan->'steps'->nodeindex->>'withinHealthWindow'='false' OR healthyat IS NOT NULL OR healthafter IS NULL OR healthafter+interval '5 minutes'>clock_timestamp())",
    )
    .bind(run)
    .bind(actor.value())
    .bind(kind)
    .bind(index)
    .bind(target)
    .bind(operation)
    .bind(revision)
    .bind(action).bind(platform)
    .execute(&mut **tx)
    .await.map_err(|e|e.to_string())?;
    if linked.rows_affected() != 1 {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO workflowstepclaims(runid,nodeindex,operationid,targetid,revision,kind)
        SELECT id,nodeindex,$2,$3,$4,stage FROM workflowruns WHERE id=$1",
    )
    .bind(run)
    .bind(operation)
    .bind(target)
    .bind(revision)
    .execute(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    Ok(true)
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
        "SELECT w.id, child.nodeindex, w.plan
         FROM workflowstepclaims child JOIN workflowruns w ON w.id=child.runid
         WHERE w.finishedat IS NULL AND child.operationid = $1::uuid::text AND child.kind='Script' AND child.targetid=$2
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

/// Native claim and completion each increment the target's version once.
/// An unrelated write leaves the next pin stale, even if the operation succeeded.
pub(crate) async fn settle_state(
    tx: &mut Transaction<'_, Postgres>,
    kind: citadel_workflows::Step,
    target: Uuid,
    actor: Uuid,
    operation: &str,
    outcome: citadel_workflows::Outcome,
) -> Result<(), sqlx::Error> {
    use citadel_workflows::{Outcome, Plan, Step};
    use sqlx::types::Json;
    let Some((id, index, pin)) = sqlx::query_as::<_, (Uuid, i32, i64)>(
        "UPDATE workflowstepclaims SET outcome=$3,finishedat=clock_timestamp()
         WHERE kind=$4 AND operationid=$1 AND targetid=$2 AND finishedat IS NULL
         RETURNING runid,nodeindex,revision",
    )
    .bind(operation)
    .bind(target)
    .bind(outcome.as_str())
    .bind(kind.as_str())
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    let Some((Json(mut plan), version)) = sqlx::query_as::<_, (Json<Plan>, i64)>(
        "SELECT w.plan,CASE WHEN $6='ContainerAction' THEN 0::bigint WHEN $6='StackAction' THEN (SELECT rowversion FROM stacks WHERE id=$2)
                 ELSE (SELECT rowversion FROM deployments WHERE id=$2) END
         FROM workflowruns w WHERE w.id=$1 AND w.actorid=$3
           AND w.children->>($4::text)=$5 AND w.finishedat IS NULL FOR UPDATE OF w",
    )
    .bind(id)
    .bind(target)
    .bind(actor)
    .bind(index.to_string())
    .bind(operation)
    .bind(kind.as_str())
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    if matches!(
        kind,
        Step::StackAction | Step::DeploymentAction | Step::Deployment
    ) && outcome != Outcome::Unconfirmed
        && pin.checked_add(2) == Some(version)
    {
        plan.advance_target_revision(index, version, 2);
    }
    sqlx::query(
        "UPDATE workflowruns SET plan=jsonb_set(plan,'{revisions}',$2), rowversion=rowversion+1,
        nextcheck=clock_timestamp() WHERE id=$1 RETURNING pg_notify('citadel_workflow_work','')",
    )
    .bind(id)
    .bind(Json(&plan.revisions))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Native admission holds the authorization fence and the selected rows.
pub(crate) async fn link_lifecycle(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    admin: bool,
    step: citadel_platforms::containers::WorkflowSelection,
    target: Uuid,
    operation: Uuid,
    action: citadel_platforms::containers::ContainerAction,
) -> Result<bool, String> {
    use citadel_stacks::StackAction;
    if admin
        && !sqlx::query_scalar::<_, bool>(ENABLED_HUMAN_ADMINISTRATOR)
            .bind(actor.value())
            .bind(citadel_identity::ADMIN_ROLE_ID)
            .fetch_one(&mut **tx)
            .await
            .map_err(|e| e.to_string())?
    {
        return Ok(false);
    }
    let kind = if let Some(platform) = step.platform_id {
        // Never let an inventory action race a workflow managing its parent.
        let valid = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM containers c WHERE c.id=$1 AND c.platformid=$2
             AND NOT EXISTS(SELECT FROM workflowrunreferences r WHERE r.runid=$3
                AND ((r.resourcetype=1 AND r.resourceid=c.deploymentid)
                  OR (r.resourcetype=2 AND r.resourceid=c.stackid))))",
        )
        .bind(target)
        .bind(platform)
        .bind(step.run)
        .fetch_one(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;
        if !valid || step.revision != 0 {
            return Ok(false);
        }
        "ContainerAction"
    } else {
        let current =
            sqlx::query_scalar::<_, i64>("SELECT rowversion FROM deployments WHERE id=$1")
                .bind(target)
                .fetch_one(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
        if current != step.revision {
            return Ok(false);
        }
        "DeploymentAction"
    };
    let Some(action) = StackAction::ALL
        .iter()
        .copied()
        .find(|candidate| citadel_workflows::container_command(*candidate) == action)
    else {
        return Ok(false);
    };
    link_authorized(
        tx,
        actor,
        (step.run, step.index),
        (kind, target, step.platform_id),
        step.revision,
        &operation.to_string(),
        Some(action.as_str()),
    )
    .await
}

pub(crate) async fn settle_lifecycle(
    tx: &mut Transaction<'_, Postgres>,
    operation: Uuid,
    observed: Option<&str>,
    rejected: bool,
) -> Result<(), sqlx::Error> {
    use citadel_workflows::{Outcome, Step};
    let operation = operation.to_string();
    let Some((kind, target, actor, action)) = sqlx::query_as::<_, (String, Uuid, Uuid, String)>(
        "SELECT c.kind,c.targetid,w.actorid,w.plan->'definition'->'nodes'->c.nodeindex->>'action'
         FROM workflowstepclaims c JOIN workflowruns w ON w.id=c.runid
         WHERE c.operationid=$1 AND c.kind IN ('DeploymentAction','ContainerAction') AND c.outcome IS NULL",
    )
    .bind(&operation)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    let kind = if kind == "DeploymentAction" {
        Step::DeploymentAction
    } else {
        Step::ContainerAction
    };
    let outcome = match (action.parse::<citadel_stacks::StackAction>(), observed) {
        (_, _) if rejected => Outcome::Failed,
        (Err(_), _) | (_, None) => Outcome::Unconfirmed,
        (Ok(action), state)
            if citadel_workflows::container_command(action).matches_observation(state) =>
        {
            Outcome::Succeeded
        }
        _ => Outcome::Failed,
    };
    settle_state(tx, kind, target, actor, &operation, outcome).await
}
