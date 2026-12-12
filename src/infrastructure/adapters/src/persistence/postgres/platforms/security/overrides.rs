use super::*;
use citadel_platforms::security::WorkloadOverrides;

pub(super) fn settings(row: &PgRow) -> Result<WorkloadOverrides, PolicyError> {
    Ok(row
        .try_get::<Option<Json<WorkloadOverrides>>, _>("settings")
        .map_err(storage)?
        .map(|v| v.0)
        .unwrap_or_default())
}

pub(super) async fn replace(
    pool: &PgPool,
    target: WorkloadTarget,
    actor: Uuid,
    revision: i64,
    next: WorkloadOverrides,
    reason: String,
    can_edit: bool,
) -> Result<bool, PolicyError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    let platform = sqlx::query("SELECT workloadpolicy,policyrevision,platformdescriptor,cpucount,memtotal FROM platforms WHERE id=$1 FOR NO KEY UPDATE")
        .bind(target.platform).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(PolicyError::NotFound)?;
    if platform.get::<i64, _>("policyrevision") != revision {
        return Err(PolicyError::Conflict);
    }
    let membership = match target.kind {
        ResourceType::Deployment => {
            "SELECT name FROM deployments WHERE platformid=$1 AND id=$2 FOR SHARE"
        }
        ResourceType::Stack => {
            "SELECT s.name FROM stacks s JOIN stackreleases r ON r.stackid=s.id AND s.currentstackreleaseid=r.id WHERE r.platformid=$1 AND s.id=$2 FOR SHARE"
        }
        ResourceType::SwarmService => {
            "SELECT name FROM swarmservices WHERE platformid=$1 AND id=$2 FOR SHARE"
        }
        _ => return Err(PolicyError::NotFound),
    };
    let name: String = sqlx::query_scalar(membership)
        .bind(target.platform)
        .bind(target.id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?
        .ok_or(PolicyError::NotFound)?;
    let saved = sqlx::query_scalar::<_, Json<WorkloadOverrides>>(
        "SELECT settings FROM workloadsecurityoverrides WHERE platformid=$1 AND id=$2",
    )
    .bind(target.platform)
    .bind(target.id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?
    .map(|v| v.0)
    .unwrap_or_default();
    if !can_edit && !next.only_removes_from(&saved) {
        return Err(PolicyError::TeamRequired);
    }
    let baseline = platform
        .try_get::<Json<WorkloadPolicy>, _>("workloadpolicy")
        .map_err(storage)?
        .0;
    next.validate_change(&saved, &baseline, standalone_capacity(&platform)?, &reason)?;
    if saved == next {
        return Ok(false);
    }
    require_workload_idle(&mut tx, target.platform).await?;
    if next.count() == 0 {
        sqlx::query("DELETE FROM workloadsecurityoverrides WHERE id=$1 AND platformid=$2")
            .bind(target.id)
            .bind(target.platform)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
    } else {
        let written = sqlx::query("INSERT INTO workloadsecurityoverrides(id,platformid,deploymentid,stackid,swarmserviceid,settings) VALUES($1,$2,$3,$4,$5,$6)
            ON CONFLICT(id) DO UPDATE SET settings=EXCLUDED.settings WHERE workloadsecurityoverrides.platformid=EXCLUDED.platformid")
            .bind(target.id).bind(target.platform).bind((target.kind==ResourceType::Deployment).then_some(target.id))
            .bind((target.kind==ResourceType::Stack).then_some(target.id)).bind((target.kind==ResourceType::SwarmService).then_some(target.id))
            .bind(Json(&next)).execute(&mut *tx).await.map_err(storage)?;
        if written.rows_affected() != 1 {
            return Err(PolicyError::Conflict);
        }
    }
    record_change(
        &mut tx,
        target,
        name,
        ActorId::new(actor),
        (&baseline, &saved),
        (&baseline, &next),
        reason.trim().to_owned(),
    )
    .await?;
    tx.commit().await.map_err(storage)?;
    Ok(true)
}

// Both platforms are locked before the Stack. A rollback is also a move when
// its selected release belongs to a different platform.
pub(crate) async fn reset_moved_stack(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    name: String,
    from: Uuid,
    to: Uuid,
    caller: citadel_stacks::StackCaller,
    administrator: bool,
) -> Result<(), citadel_stacks::StackError> {
    use citadel_stacks::StackError;
    let stack_storage = |e: sqlx::Error| StackError::Storage(e.to_string());
    let saved = sqlx::query_scalar::<_, Json<WorkloadOverrides>>(
        "SELECT settings FROM workloadsecurityoverrides WHERE stackid=$1 AND platformid=$2",
    )
    .bind(id)
    .bind(from)
    .fetch_optional(&mut **tx)
    .await
    .map_err(stack_storage)?;
    let Some(Json(saved)) = saved else {
        return Ok(());
    };
    if !administrator {
        use crate::persistence::postgres::authorization::{
            EFFECTIVE_RESOURCE_PERMISSION, workload_permission,
        };
        let citadel_stacks::StackCaller::SecurityDelegate(actor) = caller else {
            return Err(StackError::Forbidden);
        };
        let (level, specifics) = sqlx::query_as(EFFECTIVE_RESOURCE_PERMISSION)
            .bind(actor.value())
            .bind(ResourceType::Platform as i32)
            .bind(from)
            .fetch_one(&mut **tx)
            .await
            .map_err(stack_storage)?;
        let grant = workload_permission(false, level, specifics).map_err(StackError::Storage)?;
        if !grant.allows(citadel_identity::permissions::MANAGE_PLATFORM_SECURITY) {
            return Err(StackError::Forbidden);
        }
    }
    require_workload_idle(tx, from)
        .await
        .map_err(|error| match error {
            PolicyError::ApplyingWorkload => StackError::Conflict(error.to_string()),
            _ => StackError::Storage(error.to_string()),
        })?;
    sqlx::query("DELETE FROM workloadsecurityoverrides WHERE stackid=$1 AND platformid=$2")
        .bind(id)
        .bind(from)
        .execute(&mut **tx)
        .await
        .map_err(stack_storage)?;
    let (Json(old),Json(new)) = sqlx::query_as::<_,(Json<WorkloadPolicy>,Json<WorkloadPolicy>)>(
        "SELECT a.workloadpolicy,b.workloadpolicy FROM platforms a,platforms b WHERE a.id=$1 AND b.id=$2")
        .bind(from).bind(to).fetch_one(&mut **tx).await.map_err(stack_storage)?;
    record_change(
        tx,
        WorkloadTarget {
            platform: from,
            kind: ResourceType::Stack,
            id,
        },
        name,
        caller.actor(),
        (&old, &saved),
        (&new, &Default::default()),
        format!("Moved to Platform {to}."),
    )
    .await
    .map_err(|e| StackError::Storage(e.to_string()))
}

async fn record_change(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    target: WorkloadTarget,
    name: String,
    actor: ActorId,
    (old_base, saved): (&WorkloadPolicy, &WorkloadOverrides),
    (new_base, next): (&WorkloadPolicy, &WorkloadOverrides),
    reason: String,
) -> Result<(), PolicyError> {
    sqlx::query("UPDATE platforms SET policyrevision=policyrevision+1,policychangedat=now(),policychangedby=$2 WHERE id=$1")
        .bind(target.platform).bind(actor.value()).execute(&mut **tx).await.map_err(storage)?;
    let mut keys = std::collections::BTreeSet::new();
    for rule in saved.protections.keys().chain(next.protections.keys()) {
        if saved.protections.get(rule) != next.protections.get(rule) {
            keys.insert(format!("{rule:?}"));
        }
    }
    if saved.memory != next.memory {
        keys.insert("memory".into());
    }
    if saved.cpu != next.cpu {
        keys.insert("cpu".into());
    }
    let previous = serde_json::json!({"overrides":saved,"effective":saved.resolve(old_base)?,"changedKeys":keys});
    let current = serde_json::json!({"overrides":next,"effective":next.resolve(new_base)?,"changedKeys":keys});
    let at = chrono::Utc::now();
    use citadel_activities::ActivityStatus;
    let event = match target.kind {
        ResourceType::Deployment => ActivityEvent::new_deployment_event(
            target.id,
            name,
            target.platform,
            actor,
            ActivityEventInfo::DeploymentSecurityOverridesChanged {
                previous,
                current,
                reason,
            },
            at,
        ),
        ResourceType::Stack => ActivityEvent::new_stack_event(
            target.id,
            name,
            target.platform,
            actor,
            ActivityEventInfo::StackSecurityOverridesChanged {
                previous,
                current,
                reason,
            },
            ActivityStatus::Success,
            at,
        ),
        ResourceType::SwarmService => ActivityEvent::new_swarm_service_event(
            target.id,
            name,
            target.platform,
            actor,
            ActivityEventInfo::SwarmServiceSecurityOverridesChanged {
                previous,
                current,
                reason,
            },
            ActivityStatus::Success,
            at,
        ),
        _ => return Err(PolicyError::NotFound),
    }
    .map_err(storage)?;
    crate::persistence::postgres::activities::store::insert_activity(tx, &event)
        .await
        .map_err(storage)?;
    Ok(())
}
