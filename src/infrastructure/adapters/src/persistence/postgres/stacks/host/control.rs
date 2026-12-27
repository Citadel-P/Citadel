//! A lifecycle batch owns the project while each exact Engine ID receives
//! a distinct, single-use permit. No Stack release is created or promoted.
use super::*;
use citadel_stacks::StackAction;
use std::collections::BTreeMap;

fn stale() -> StackError {
    StackError::ProjectIdentityChanged
}

async fn checked_ids(
    tx: &mut Transaction<'_, Postgres>,
    stack: Uuid,
    generation: Uuid,
) -> Result<Vec<(String, String)>, StackError> {
    // Lock matching aliases in the same order used for import and deployment.
    let aliases=sqlx::query_scalar::<_,bool>("SELECT c.containeroperationid IS NULL AND COALESCE(c.controlstate,'Idle')='Idle'
          FROM hoststacklinks l JOIN hoststackmembers m ON m.generation=l.generation
          JOIN platforms p ON COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid
          JOIN containers c ON c.platformid=p.id AND c.dockercontainerid=m.containerid
          WHERE l.stackid=$1 AND l.generation=$2 AND m.retiredat IS NULL AND NOT m.suspended
          ORDER BY c.platformid,c.dockercontainerid FOR UPDATE OF c")
          .bind(stack).bind(generation).fetch_all(&mut **tx).await.map_err(storage)?;
    if aliases.is_empty() || aliases.contains(&false) {
        return Err(stale());
    }
    let rows=sqlx::query_as::<_,(String,String)>("SELECT m.containerid,m.sealedevidence
        FROM hoststackmembers m JOIN hoststacklinks l ON m.generation=l.generation
        JOIN containers c ON c.platformid=l.platformid AND c.dockercontainerid=m.containerid
        WHERE l.stackid=$1 AND l.generation=$2 AND verified_stack_owner(c)=$1 AND m.retiredat IS NULL AND NOT m.suspended
          AND c.containeroperationid IS NULL AND COALESCE(c.controlstate,'Idle')='Idle'
          AND NOT EXISTS(SELECT FROM containers other JOIN platforms p ON other.platformid=p.id
             WHERE other.platformid<>l.platformid AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid
               AND other.dockercontainerid=m.containerid
               AND (other.containeroperationid IS NOT NULL OR other.stackid IS NOT NULL OR other.deploymentid IS NOT NULL OR other.issystem OR other.isswarmtask))
        ORDER BY m.containerid FOR UPDATE OF m,c")
        .bind(stack).bind(generation).fetch_all(&mut **tx).await.map_err(storage)?;
    // A project action must never silently shrink to its surviving IDs
    // when an observation has just fenced an unsafe member.
    let (count, held): (i64, bool) = sqlx::query_as(
        "SELECT count(*), EXISTS(SELECT FROM hoststackholds WHERE generation=$1)
           FROM hoststackmembers WHERE generation=$1 AND retiredat IS NULL",
    )
    .bind(generation)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?;
    if held || rows.is_empty() || rows.len() > 512 || rows.len() as i64 != count {
        return Err(stale());
    }
    Ok(rows)
}

async fn admission(
    store: &PostgresStackRepository,
    target: &Target,
    stack: Uuid,
    caller: SourceCaller,
) -> Result<citadel_platforms::security::WorkloadAdmission, StackError> {
    use crate::persistence::postgres::platforms::security;
    let (revision, policy) = security::execution_admission(
        &store.pool,
        target.platform,
        ResourceType::Stack,
        stack,
        caller.actor.value(),
    )
    .await
    .map_err(storage)?;
    if revision != target.policy_revision {
        return Err(stale());
    }
    Ok(policy)
}

pub(super) async fn claim(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    stack: Uuid,
    target: Target,
    action: StackAction,
    boot: Uuid,
) -> Result<ControlClaim, StackError> {
    let key = store.protector.as_deref();
    let admission = admission(store, &target, stack, caller).await?;
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, SourceAction::Control(stack)).await?;
    let link = target.link.clone().ok_or_else(stale)?;
    let generation = link.generation;
    let desired: Value = sqlx::query_scalar(
        "SELECT desiredselection FROM hoststacklinks WHERE generation=$1 AND stackid=$2",
    )
    .bind(generation)
    .bind(stack)
    .fetch_one(&mut *tx)
    .await
    .map_err(storage)?;
    let StackSpec::Host(selection) = StackSpec::from_storage_value(desired)? else {
        return Err(stale());
    };
    reviews::lock(&mut tx, &target, stack, &selection).await?;
    let mut members = BTreeMap::new();
    let mut binds = Vec::new();
    for (id, sealed) in checked_ids(&mut tx, stack, generation).await? {
        let bytes = Zeroizing::new(open(key, &sealed).map_err(storage)?);
        let (g, daemon, container, instance, mounts): (
            Uuid,
            String,
            String,
            HostInstance,
            Vec<BindEvidence>,
        ) = serde_json::from_str(&bytes).map_err(storage)?;
        if g != generation
            || daemon != target.daemon
            || container != id
            || instance.one_off
            || instance.replica <= 0
            || mounts
                .iter()
                .any(|b| b.service != instance.service || !b.effective)
        {
            return Err(stale());
        }
        for bind in mounts {
            if !binds.contains(&bind) {
                binds.push(bind);
            }
        }
        if members.insert(id, instance).is_some() {
            return Err(stale());
        }
    }
    if boot.is_nil() {
        return Err(stale());
    }
    let batch = ControlBatch {
        admission,
        boot,
        selection,
        link,
        daemon: target.daemon.clone(),
        members,
        binds,
        action,
    };
    let operation = Uuid::now_v7();
    let fence = Uuid::now_v7();
    let bytes =
        Zeroizing::new(serde_json::to_string(&(operation, fence, stack, &batch)).map_err(storage)?);
    sqlx::query("INSERT INTO hoststackattempts(id,generation,operationkey,actorid,credentialid,purpose,claimfence,grantrevision,deploymentrevision,membershiprevision,sealedevidence)
       SELECT $1,generation,$1,$3,$4,'State',$5,grantrevision,deploymentrevision,membershiprevision,$6 FROM hoststacklinks WHERE generation=$2")
        .bind(operation).bind(generation).bind(caller.actor.value()).bind(caller.credential).bind(fence).bind(seal(key,&bytes).map_err(storage)?)
        .execute(&mut *tx).await.map_err(database_error)?;
    tx.commit().await.map_err(storage)?;
    Ok(ControlClaim {
        caller,
        stack,
        target,
        batch,
        operation,
        fence,
    })
}

pub(super) async fn permit(
    store: &PostgresStackRepository,
    claim: &ControlClaim,
    index: usize,
) -> Result<ControlPermit, StackError> {
    if admission(store, &claim.target, claim.stack, claim.caller).await? != claim.batch.admission {
        return Err(stale());
    }
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(
        &mut tx,
        claim.caller,
        &claim.target,
        SourceAction::Control(claim.stack),
    )
    .await?;
    let generation = claim.batch.link.generation;
    let id = claim
        .batch
        .members
        .keys()
        .nth(index)
        .ok_or_else(stale)?
        .clone();
    let ids = checked_ids(&mut tx, claim.stack, generation).await?;
    if ids.iter().map(|(id, _)| id).ne(claim.batch.members.keys()) {
        return Err(stale());
    }
    let permit = Uuid::now_v7();
    let fence = Uuid::now_v7();
    let (expires,proof):(i64,String)=sqlx::query_as("UPDATE hoststackattempts a SET membercursor=membercursor+1,executor=p.connectortype,executorboot=$7,permitid=$4,planid=$6,permitusedat=clock_timestamp(),
       permitexpiresat=clock_timestamp()+interval '30 seconds',dispatchedat=COALESCE(dispatchedat,clock_timestamp()),recovery='Pending'
       FROM hoststacklinks l JOIN platforms p ON p.id=l.platformid WHERE a.id=$1 AND a.claimfence=$2 AND a.generation=$3 AND a.purpose='State'
       AND a.settledat IS NULL AND a.recovery IS DISTINCT FROM 'Blocked'
       AND a.generation=l.generation AND NOT l.requiresreview AND a.membercursor=$5
       AND (a.grantrevision,a.membershiprevision,a.deploymentrevision)=(l.grantrevision,l.membershiprevision,l.deploymentrevision)
       RETURNING floor(extract(epoch from a.permitexpiresat))::bigint,a.sealedevidence")
       .bind(claim.operation).bind(claim.fence).bind(generation).bind(permit).bind(index as i32).bind(fence).bind(claim.batch.boot)
       .fetch_optional(&mut *tx).await.map_err(storage)?.ok_or_else(stale)?;
    if open(store.protector.as_deref(), &proof).map_err(storage)?
        != serde_json::to_string(&(claim.operation, claim.fence, claim.stack, &claim.batch))
            .map_err(storage)?
    {
        return Err(stale());
    }
    tx.commit().await.map_err(storage)?;
    Ok(ControlPermit {
        platform: claim.target.platform,
        batch: claim.batch.clone(),
        id,
        job: permit,
        fence,
        permit,
        expires,
    })
}

pub(super) async fn finish(
    store: &PostgresStackRepository,
    claim: &ControlClaim,
    completed: usize,
    uncertain: bool,
) -> Result<(), StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let generation = claim.batch.link.generation;
    if completed > claim.batch.members.len() {
        return Err(stale());
    }
    let unknown = if uncertain {
        Some(
            claim
                .batch
                .members
                .keys()
                .nth(completed)
                .ok_or_else(stale)?,
        )
    } else {
        None
    };
    let success = completed == claim.batch.members.len() && !uncertain;
    let result=sqlx::query("UPDATE hoststackattempts SET settledat=CASE WHEN NOT $4 THEN clock_timestamp() END,
        recovery=CASE WHEN $4 THEN 'Blocked' ELSE 'Reconciled' END,commandoutcome=CASE WHEN $4 THEN 'Unknown' WHEN $5 THEN 'Succeeded' ELSE 'Failed' END,
        verification=CASE WHEN $4 THEN 'Unknown' WHEN $5 THEN 'Verified' ELSE 'Partial' END,
        reason=$6 WHERE id=$1 AND generation=$2 AND claimfence=$3 AND purpose='State' AND settledat IS NULL AND recovery IS DISTINCT FROM 'Blocked'
          AND membercursor BETWEEN $7 AND $7+1 AND (NOT $4 OR membercursor=$7+1) AND (NOT $5 OR membercursor=$7)")
        .bind(claim.operation).bind(generation).bind(claim.fence).bind(uncertain).bind(success)
        .bind(format!("{} {completed}/{}",claim.batch.action.as_str(),claim.batch.members.len()))
        .bind(completed as i32)
        .execute(&mut *tx).await.map_err(storage)?;
    if result.rows_affected() != 1 {
        return Err(stale());
    }
    // The monitor cannot refresh membership while the command is unresolved.
    // Withdraw access to the one ID whose final verification was lost.
    sqlx::query(
        "UPDATE hoststacklinks SET nextsourcecheck=now(),
        membershiprevision=membershiprevision+CASE WHEN $2 THEN 1 ELSE 0 END WHERE generation=$1",
    )
    .bind(generation)
    .bind(uncertain)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    if let Some(id) = unknown {
        sqlx::query(
            "UPDATE hoststackmembers SET suspended=true,interrupted=false
            WHERE generation=$1 AND containerid=$2 AND retiredat IS NULL",
        )
        .bind(generation)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    }
    authority::record(
        &mut tx,
        claim.caller,
        claim.stack,
        claim.target.platform,
        claim.batch.link.generation,
        if success {
            claim.batch.action.as_str()
        } else if uncertain {
            "ContainerStateUnconfirmed"
        } else {
            "ContainerStateIncomplete"
        },
    )
    .await?;
    tx.commit().await.map_err(storage)
}
