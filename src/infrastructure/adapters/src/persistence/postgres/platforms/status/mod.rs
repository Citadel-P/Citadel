//! Shared container event and reconciliation rules.
use citadel_activities::{ActivityEvent, ActivityEventInfo, ActivityStatus};
use citadel_deployments::DeploymentStatus;
use citadel_platforms::jobs::{ProjectionChange, ProjectionKind, ProjectionWrite};
use citadel_primitives::ActorId;
use citadel_stacks::StackReleaseStatus;
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

mod lifecycle;
pub(crate) use lifecycle::set_health;
pub use lifecycle::{platform_offline, platform_online};
mod state_delta;
pub use state_delta::container_state_deltas_committed;
pub(crate) use state_delta::{container_state_deltas_in, reconcile_state_deployments};

type Result<T> = std::result::Result<T, sqlx::Error>;
#[derive(Default)]
pub(crate) struct RemovedBindings {
    affected_deployments: Option<Vec<Uuid>>,
    affected_stacks: Option<Vec<Uuid>>,
    stacks: Vec<Uuid>,
    allow_degraded_while_processing: bool,
}

#[derive(Default)]
pub(crate) struct ContainerEventChange {
    pub changed: bool,
    pub accepted: bool,
    pub identity: Option<Uuid>,
    pub deployments: Vec<Uuid>,
    pub stack: Option<Uuid>,
    pub operation_id: Option<Uuid>,
}

impl ContainerEventChange {
    pub(super) fn projection(&self) -> ProjectionChange {
        if !self.accepted {
            ProjectionChange::Unavailable
        } else if self.changed
            && let Some(id) = self.stack
        {
            ProjectionChange::ChangedWithStack(id)
        } else {
            ProjectionChange::committed(self.changed)
        }
    }
}

pub(crate) async fn removed_bindings(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
    node: Option<&str>,
    incoming: &[String],
    observed: i64,
) -> Result<RemovedBindings> {
    let rows = sqlx::query("SELECT deploymentid,stackid,isswarmtask FROM containers WHERE platformid=$1 AND dockernodeid IS NOT DISTINCT FROM $2 AND NOT(dockercontainerid=ANY($3)) AND COALESCE(projectionobservedat,0)<=$4")
        .bind(platform).bind(node).bind(incoming).bind(observed).fetch_all(&mut **tx).await?;
    let mut removed = RemovedBindings::default();
    for row in rows {
        if !row.try_get::<bool, _>("isswarmtask")?
            && let Some(id) = row.try_get::<Option<Uuid>, _>("stackid")?
        {
            removed.stacks.push(id);
        }
    }
    Ok(removed)
}

pub use citadel_platforms::jobs::observations::ContainerEvent;

/// Apply an observed state to one persisted runtime identity. No full inventory scan.
/// `None` represents a confirmed daemon deletion, never a failed inspection.
pub async fn container_event(
    pool: &PgPool,
    platform: Uuid,
    node: Option<&str>,
    docker_id: &str,
    state: Option<&str>,
    name: Option<&str>,
    observed: i64,
) -> Result<bool> {
    Ok(
        container_event_committed(pool, platform, node, docker_id, state, name, observed)
            .await?
            .changed(),
    )
}
pub async fn container_event_committed(
    pool: &PgPool,
    platform: Uuid,
    node: Option<&str>,
    docker_id: &str,
    state: Option<&str>,
    name: Option<&str>,
    observed: i64,
) -> Result<ProjectionChange> {
    container_event_committed_at(
        pool,
        ContainerEvent {
            platform,
            node,
            docker_id,
            state,
            name,
            observed,
        },
        observed.saturating_mul(1000),
    )
    .await
}

pub async fn container_event_committed_at(
    pool: &PgPool,
    event: ContainerEvent<'_>,
    observed_millis: i64,
) -> Result<ProjectionChange> {
    let ContainerEvent {
        platform,
        node,
        docker_id,
        state,
        ..
    } = event;
    let write = ProjectionWrite::begin(platform, node, ProjectionKind::Containers).await;
    let mut tx = pool.begin().await?;
    let changed = container_event_in(
        &mut tx,
        event,
        super::runtime_index::hint(pool, platform, node, docker_id),
    )
    .await?;
    tx.commit().await?;
    if changed.identity.is_some() || !changed.accepted {
        super::runtime_index::committed_identity(
            pool,
            platform,
            node,
            docker_id,
            if state.is_none() && changed.changed {
                None
            } else {
                changed.identity
            },
        );
    }
    write.committed();
    if changed.changed
        && state.is_none()
        && let (Some(operation), Some(id)) = (changed.operation_id, changed.identity)
    {
        super::containers::coordination::committed(
            pool,
            operation,
            &citadel_platforms::containers::ContainerTarget {
                id,
                platform_id: platform,
                node_id: node.map(str::to_owned),
                docker_id: docker_id.into(),
            },
            None,
            observed_millis,
        );
    }
    if changed.changed {
        reconcile_deployments(pool, platform, Some(&changed.deployments), true).await?;
    }
    Ok(changed.projection())
}
pub(crate) async fn container_event_in(
    tx: &mut Transaction<'_, Postgres>,
    event: ContainerEvent<'_>,
    hint: Option<Uuid>,
) -> Result<ContainerEventChange> {
    let ContainerEvent {
        platform,
        node,
        docker_id,
        state,
        name,
        observed,
    } = event;
    // Use the same lock order as inventory and health synchronization.
    if paused_in(tx, platform).await? {
        return Ok(ContainerEventChange::default());
    }
    let mut row=sqlx::query("SELECT id,deploymentid,stackid,isswarmtask,controlstate,containeroperationid,state,name,projectionobservedat,projectionstalesince,projectionstalereason FROM containers WHERE platformid=$1 AND dockernodeid IS NOT DISTINCT FROM $2 AND dockercontainerid=$3 AND ($4::uuid IS NULL OR id=$4) FOR UPDATE")
        .bind(platform).bind(node).bind(docker_id).bind(hint).fetch_optional(&mut **tx).await?;
    if row.is_none() && hint.is_some() {
        citadel_runtime::runtime_metrics::RuntimeWork::RuntimeIdentityFallback.units(1);
        // Hints may lag another process or a missed invalidation. Never let a
        // cached UUID bypass the daemon/node identity check or hide a real row.
        row = sqlx::query("SELECT id,deploymentid,stackid,isswarmtask,controlstate,containeroperationid,state,name,projectionobservedat,projectionstalesince,projectionstalereason FROM containers WHERE platformid=$1 AND dockernodeid IS NOT DISTINCT FROM $2 AND dockercontainerid=$3 FOR UPDATE")
            .bind(platform).bind(node).bind(docker_id).fetch_optional(&mut **tx).await?;
    }
    let Some(row) = row else {
        return Ok(ContainerEventChange::default());
    };
    if row
        .try_get::<Option<i64>, _>("projectionobservedat")?
        .unwrap_or(0)
        > observed
    {
        return Ok(ContainerEventChange {
            accepted: true,
            identity: Some(row.try_get("id")?),
            ..Default::default()
        });
    }
    if let Some(state) = state {
        let same = row
            .try_get::<String, _>("state")?
            .eq_ignore_ascii_case(state)
            && name.is_none_or(|name| row.get::<String, _>("name") == name.trim_start_matches('/'))
            && row
                .try_get::<Option<i64>, _>("projectionstalesince")?
                .is_none()
            && row
                .try_get::<Option<String>, _>("projectionstalereason")?
                .is_none();
        if same {
            sqlx::query("UPDATE containers SET projectionobservedat=$2 WHERE id=$1 AND COALESCE(projectionobservedat,0)<$2")
                .bind(row.get::<Uuid,_>("id")).bind(observed).execute(&mut **tx).await?;
            return Ok(ContainerEventChange {
                accepted: true,
                identity: Some(row.try_get("id")?),
                ..Default::default()
            });
        }
    }
    let id: Uuid = row.try_get("id")?;
    let mut removed = RemovedBindings {
        allow_degraded_while_processing: row.try_get::<String, _>("controlstate")? == "Processing",
        affected_deployments: Some(
            row.try_get::<Option<Uuid>, _>("deploymentid")?
                .into_iter()
                .collect(),
        ),
        affected_stacks: Some(if row.try_get::<bool, _>("isswarmtask")? {
            vec![]
        } else {
            row.try_get::<Option<Uuid>, _>("stackid")?
                .into_iter()
                .collect()
        }),
        ..Default::default()
    };
    if let Some(state) = state {
        sqlx::query("UPDATE containers SET state=initcap($2),
        healthstoprequestedat=CASE WHEN lower($2) IN ('running','paused','restarting')
            AND controlstate='Idle' AND lower(state) IN ('created','exited')
            THEN NULL ELSE healthstoprequestedat END,name=COALESCE($3,name),updated=$4,projectionobservedat=$4,projectionstalesince=NULL,projectionstalereason=NULL,rowversion=rowversion+1 WHERE id=$1")
            .bind(id).bind(state).bind(name.map(|s|s.trim_start_matches('/'))).bind(observed).execute(&mut **tx).await?;
    } else {
        if !row.try_get::<bool, _>("isswarmtask")? {
            removed
                .stacks
                .extend(row.try_get::<Option<Uuid>, _>("stackid")?);
        }
        sqlx::query("DELETE FROM containers WHERE id=$1")
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    container_effects(tx, platform, node, state, &row, removed).await
}

async fn container_effects(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
    node: Option<&str>,
    state: Option<&str>,
    row: &sqlx::postgres::PgRow,
    removed: RemovedBindings,
) -> Result<ContainerEventChange> {
    let owned = row.get::<String, _>("controlstate") == "Processing"
        && row.get::<Option<Uuid>, _>("containeroperationid").is_some();
    if owned {
        return Ok(ContainerEventChange {
            changed: true,
            accepted: true,
            identity: Some(row.get("id")),
            stack: row.try_get("stackid")?,
            deployments: vec![],
            operation_id: row.get("containeroperationid"),
        });
    }
    if state.is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "exited" | "paused"))
        && let Some(stack) = row.try_get::<Option<Uuid>, _>("stackid")?
    {
        sqlx::query("SELECT pg_notify('citadel_stack_drift', $1)")
            .bind(stack.to_string())
            .execute(&mut **tx)
            .await?;
    }
    if row.try_get::<bool, _>("isswarmtask")?
        && state.is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "exited" | "dead"))
    {
        sqlx::query("SELECT pg_notify('citadel_swarm_prune', $1)")
            .bind(platform.to_string())
            .execute(&mut **tx)
            .await?;
    }
    reconcile(tx, platform, node, &removed, true).await?;
    Ok(ContainerEventChange {
        changed: true,
        accepted: true,
        identity: Some(row.try_get("id")?),
        stack: row.try_get("stackid")?,
        deployments: removed.affected_deployments.unwrap_or_default(),
        operation_id: None,
    })
}

pub(crate) async fn paused_in(tx: &mut Transaction<'_, Postgres>, platform: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT status IN ('Disabled','Maintenance') FROM platforms WHERE id=$1 FOR NO KEY UPDATE",
    )
    .bind(platform)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(true))
}

pub(crate) async fn platform_offline_in(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
) -> Result<()> {
    if paused_in(tx, platform).await? {
        return Ok(());
    }
    platform_status(tx, platform, citadel_primitives::PlatformStatus::Offline).await?;
    sqlx::query("UPDATE containers SET state='Offline',rowversion=rowversion+1 WHERE platformid=$1 AND dockernodeid IS NULL AND state<>'Offline'")
        .bind(platform).execute(&mut **tx).await?;
    reconcile(tx, platform, None, &RemovedBindings::default(), false).await?;
    Ok(())
}

pub(crate) async fn reconcile(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
    node: Option<&str>,
    removed: &RemovedBindings,
    activities: bool,
) -> Result<bool> {
    if removed.affected_stacks.as_ref().is_some_and(Vec::is_empty) && removed.stacks.is_empty() {
        return Ok(false);
    }
    sqlx::query("SAVEPOINT stack_sync")
        .execute(&mut **tx)
        .await?;
    let changed = match reconcile_stacks(tx, platform, node, removed, activities).await {
        Ok(changed) => changed,
        Err(error) => {
            sqlx::query("ROLLBACK TO SAVEPOINT stack_sync")
                .execute(&mut **tx)
                .await?;
            tracing::warn!(%error,%platform,"Stack synchronization failed; periodic reconciliation will retry");
            false
        }
    };
    sqlx::query("RELEASE SAVEPOINT stack_sync")
        .execute(&mut **tx)
        .await?;
    Ok(changed)
}

/// Read committed observations after inventory has released its locks. Each
/// deployment gets a short transaction; no container or platform lock is held.
/// The lifecycle recovery sweep repeats this after a crash between the two commits.
pub async fn reconcile_deployments(
    pool: &PgPool,
    platform: Uuid,
    ids: Option<&[Uuid]>,
    activities: bool,
) -> Result<usize> {
    if ids.is_some_and(<[Uuid]>::is_empty) {
        return Ok(0);
    }
    let deployments: Vec<Uuid> = if ids.is_none() && !activities {
        // Catch-up also runs on unchanged inventory. Acquire parent locks only for
        // possible transitions, then re-read the winning container under that lock.
        let rows: Vec<(Uuid, String, Option<String>, bool)> = sqlx::query_as(
            "SELECT d.id, d.status, latest.state, d.lastappliedspec IS NOT NULL FROM deployments d
             LEFT JOIN LATERAL (SELECT state FROM containers WHERE deploymentid=d.id
                                ORDER BY updated DESC,id DESC LIMIT 1) latest ON TRUE
             WHERE d.platformid=$1 AND d.controlstate='Idle' AND d.status <> 'Applying'
             ORDER BY d.id",
        )
        .bind(platform)
        .fetch_all(pool)
        .await?;
        rows.into_iter()
            .filter_map(|(id, old, state, has_applied)| {
                let next = observed_deployment_status(state.as_deref(), &old, false, has_applied);
                (next.as_str() != old).then_some(id)
            })
            .collect()
    } else {
        sqlx::query_scalar("SELECT id FROM deployments WHERE platformid=$1 AND ($2::uuid[] IS NULL OR id=ANY($2)) AND controlstate='Idle' ORDER BY id")
            .bind(platform).bind(ids).fetch_all(pool).await?
    };
    let mut changed = 0;
    for id in deployments {
        let _parent =
            citadel_runtime::runtime_metrics::RuntimeWork::ContainerParentReconcileDeployment
                .start();
        match reconcile_deployment(pool, platform, id, activities).await {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%error, deployment_id=%id, "Deployment synchronization failed; periodic reconciliation will retry")
            }
        }
    }
    Ok(changed)
}

async fn reconcile_deployment(
    pool: &PgPool,
    platform: Uuid,
    id: Uuid,
    activities: bool,
) -> Result<bool> {
    let mut tx = pool.begin().await?;
    let query = if activities {
        "SELECT id,name,status,controlstate,controltriggeredby,lastappliedspec IS NOT NULL AS has_applied FROM deployments WHERE id=$1 FOR NO KEY UPDATE"
    } else {
        "SELECT id,name,status,controlstate,controltriggeredby,lastappliedspec IS NOT NULL AS has_applied FROM deployments WHERE id=$1 FOR NO KEY UPDATE SKIP LOCKED"
    };
    let row = sqlx::query(query).bind(id).fetch_optional(&mut *tx).await?;
    let Some(row) = row else { return Ok(false) };
    let old = row
        .try_get::<&str, _>("status")?
        .parse::<DeploymentStatus>()
        .map_err(sqlx::Error::Protocol)?;
    if row.try_get::<String, _>("controlstate")? != "Idle" || old == DeploymentStatus::Applying {
        return Ok(false);
    }
    // A separate statement after acquiring the resource lock avoids using
    // observations captured before waiting for an Apply completion.
    let container: Option<(String, String)> = sqlx::query_as("SELECT state,dockercontainerid FROM containers WHERE deploymentid=$1 ORDER BY updated DESC,id DESC LIMIT 1")
        .bind(id).fetch_optional(&mut *tx).await?;
    // Redeploy can link a replacement before inventory prunes the old row
    // or its delayed deletion event arrives. Prefer the surviving runtime.
    let next = observed_deployment_status(
        container.as_ref().map(|(state, _)| state.as_str()),
        old.as_str(),
        activities,
        row.try_get("has_applied")?,
    );
    if next == old {
        return Ok(false);
    }
    sqlx::query("UPDATE deployments SET status=$2,applystoprequestedat=CASE WHEN $2 IN ('Healthy','Pending') THEN NULL ELSE applystoprequestedat END,rowversion=rowversion+1 WHERE id=$1")
        .bind(id)
        .bind(next.as_str())
        .execute(&mut *tx)
        .await?;
    if activities {
        let ids = container.into_iter().map(|(_, id)| id).collect();
        let info = match next {
            DeploymentStatus::Healthy => {
                Some(ActivityEventInfo::DeploymentStarted { container_ids: ids })
            }
            DeploymentStatus::Stopped => {
                Some(ActivityEventInfo::DeploymentStopped { container_ids: ids })
            }
            DeploymentStatus::Pending => {
                Some(ActivityEventInfo::DeploymentPaused { container_ids: ids })
            }
            DeploymentStatus::Degraded => Some(ActivityEventInfo::DeploymentDegraded {
                reason: "The associated container is missing or unavailable.".into(),
            }),
            _ => None,
        };
        if let Some(info) = info {
            activity(&mut tx, &row, platform, info, false).await?;
        }
    }
    tx.commit().await?;
    Ok(true)
}

async fn reconcile_stacks(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
    node: Option<&str>,
    removed: &RemovedBindings,
    activities: bool,
) -> Result<bool> {
    // Inventory owns observation rows here. Never wait for a resource lock:
    // the next inventory sweep reconciles busy Stacks after their operation.
    // Swarm service/task health is owned by Swarm reconciliation, not Compose rules.
    // Before its first Apply, a Compose import on a Swarm manager still owns
    // standalone containers. A new draft without imported members stays Created.
    let stacks = sqlx::query(
        "SELECT s.id,s.name,s.controlstate,s.controltriggeredby,r.id releaseid,r.status,p.status platformstatus,
                s.importreference IS NOT NULL AS imported
         FROM stacks s
         JOIN stackreleases r ON r.id=s.currentstackreleaseid
         JOIN platforms p ON p.id=r.platformid
         WHERE r.platformid=$1 AND (
             (lower(COALESCE(p.platformdescriptor->>'$type','')) <> 'dockerswarm'
                 AND (r.status<>'Created' OR $5))
             OR (s.lastappliedspec IS NULL AND EXISTS (
                 SELECT 1 FROM stackswarmnamespacereservations n
                 WHERE n.stackid=s.id AND n.platformid=r.platformid AND cardinality(n.importedcontainers)>0
                     AND n.applyingreleaseid IS NULL)))
           AND (EXISTS(SELECT 1 FROM containers c WHERE c.stackid=s.id AND NOT c.isswarmtask
                      AND c.dockernodeid IS NOT DISTINCT FROM $2) OR s.id=ANY($3) OR $2::text IS NULL)
           AND ($4::uuid[] IS NULL OR s.id=ANY($4))
         ORDER BY s.id FOR NO KEY UPDATE OF s,r SKIP LOCKED",
    )
        .bind(platform).bind(node).bind(&removed.stacks).bind(&removed.affected_stacks).bind(activities).fetch_all(&mut **tx).await?;
    let mut changed = false;
    for row in stacks {
        let _parent =
            citadel_runtime::runtime_metrics::RuntimeWork::ContainerParentReconcileStack.start();
        let old = row
            .try_get::<&str, _>("status")?
            .parse::<StackReleaseStatus>()
            .map_err(sqlx::Error::Protocol)?;
        // Pending also describes a restarting container on an idle Stack.
        let processing = row.try_get::<&str, _>("controlstate")? == "Processing";
        if old == StackReleaseStatus::Applying
            || (processing
                && (old == StackReleaseStatus::Pending
                    || row
                        .try_get::<Option<Uuid>, _>("controltriggeredby")?
                        .is_some()))
        {
            continue;
        }
        let id: Uuid = row.try_get("id")?;
        if !activities && processing {
            changed = true;
            sqlx::query("UPDATE stacks SET controlstate='Idle',controlstartedat=NULL,controltriggeredby=NULL,rowversion=rowversion+1 WHERE id=$1")
                .bind(id).execute(&mut **tx).await?;
            continue;
        }
        let containers:Vec<(String,String)>=sqlx::query_as("SELECT dockercontainerid,CASE WHEN projectionstalesince IS NULL THEN lower(state) ELSE 'unknown' END FROM containers WHERE stackid=$1 AND NOT isswarmtask ORDER BY dockercontainerid")
            .bind(id).fetch_all(&mut **tx).await?;
        let next = if row.try_get::<String, _>("platformstatus")? != "Online"
            || removed.stacks.contains(&id)
        {
            StackReleaseStatus::Degraded
        } else {
            stack_status(
                &containers
                    .iter()
                    .map(|(_, s)| s.as_str())
                    .collect::<Vec<_>>(),
                row.try_get::<bool, _>("imported")?
                    && !processing
                    && old != StackReleaseStatus::Failed,
            )
        };
        if old == next
            || (old == StackReleaseStatus::Failed
                && next == StackReleaseStatus::Pending
                && containers.iter().any(|(_, state)| state == "created"))
            || (activities
                && processing
                && (next == StackReleaseStatus::Pending
                    || (next == StackReleaseStatus::Degraded
                        && !removed.allow_degraded_while_processing)))
        {
            continue;
        }
        changed = true;
        sqlx::query("UPDATE stackreleases SET status=$2 WHERE id=$1")
            .bind(row.try_get::<Uuid, _>("releaseid")?)
            .bind(next.as_str())
            .execute(&mut **tx)
            .await?;
        sqlx::query("UPDATE stacks SET rowversion=rowversion+1,controlstate=CASE WHEN $2 THEN 'Idle' ELSE controlstate END,controlstartedat=CASE WHEN $2 THEN NULL ELSE controlstartedat END,controltriggeredby=CASE WHEN $2 THEN NULL ELSE controltriggeredby END WHERE id=$1")
            .bind(id).bind(activities)
            .execute(&mut **tx)
            .await?;
        if activities {
            let ids = containers.into_iter().map(|(id, _)| id).collect();
            let info = match next {
                StackReleaseStatus::Healthy => {
                    Some(ActivityEventInfo::StackStarted { container_ids: ids })
                }
                StackReleaseStatus::Stopped => {
                    Some(ActivityEventInfo::StackStopped { container_ids: ids })
                }
                StackReleaseStatus::Paused => {
                    Some(ActivityEventInfo::StackPaused { container_ids: ids })
                }
                StackReleaseStatus::Degraded => Some(ActivityEventInfo::StackDegraded {
                    reason:
                        "One or more associated containers are missing or not running normally."
                            .into(),
                }),
                _ => None,
            };
            if let Some(info) = info {
                activity(tx, &row, platform, info, true).await?;
            }
        }
    }
    Ok(changed)
}
pub(super) async fn activity(
    tx: &mut Transaction<'_, Postgres>,
    row: &sqlx::postgres::PgRow,
    platform: Uuid,
    info: ActivityEventInfo,
    stack: bool,
) -> Result<()> {
    let actor = row
        .try_get::<Option<Uuid>, _>("controltriggeredby")?
        .unwrap_or(citadel_identity::SYSTEM_ACTOR_ID);
    let constructor = if stack {
        ActivityEvent::new_stack_event
    } else {
        ActivityEvent::new_deployment_result_event
    };
    let status = match &info {
        ActivityEventInfo::DeploymentPolicyEvaluated { .. }
        | ActivityEventInfo::StackPolicyEvaluated { .. }
        | ActivityEventInfo::DeploymentDegraded { .. }
        | ActivityEventInfo::StackDegraded { .. } => ActivityStatus::Warning,
        ActivityEventInfo::DeploymentOperationRejected { .. }
        | ActivityEventInfo::StackOperationRejected { .. } => ActivityStatus::Failure,
        _ => ActivityStatus::Success,
    };
    let event = constructor(
        row.try_get("id")?,
        row.try_get("name")?,
        platform,
        ActorId::new(actor),
        info,
        status,
        chrono::Utc::now(),
    )
    .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    crate::persistence::postgres::activities::store::insert_activity(tx, &event)
        .await
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))
}
fn observed_deployment_status(
    state: Option<&str>,
    old: &str,
    activities: bool,
    has_applied: bool,
) -> DeploymentStatus {
    match state {
        Some(state) => deployment_status(state, old),
        None if !activities && old == DeploymentStatus::Created.as_str() => {
            DeploymentStatus::Created
        }
        // Docker can reject the first Apply before creating any container.
        // An empty inventory then confirms the failure, not a lost runtime.
        None if !has_applied && old == DeploymentStatus::Failed.as_str() => {
            DeploymentStatus::Failed
        }
        None => DeploymentStatus::Degraded,
    }
}

pub(super) fn deployment_status(state: &str, old: &str) -> DeploymentStatus {
    match state.to_ascii_lowercase().as_str() {
        "running" => DeploymentStatus::Healthy,
        "exited" => DeploymentStatus::Stopped,
        "paused" | "restarting" => DeploymentStatus::Pending,
        // Created alone cannot distinguish a stopped replacement from a failed
        // initial Apply. A rejected Start leaves the previous state unchanged.
        "created" if old == DeploymentStatus::Stopped.as_str() => DeploymentStatus::Stopped,
        "created" if old == DeploymentStatus::Failed.as_str() => DeploymentStatus::Failed,
        "created" => DeploymentStatus::Created,
        "dead" | "offline" => DeploymentStatus::Degraded,
        _ => DeploymentStatus::Failed,
    }
}
pub(crate) fn stack_status(states: &[&str], imported: bool) -> StackReleaseStatus {
    // Compose create can leave an imported project indefinitely unstarted.
    // During an Apply, created containers may still be starting.
    if states.is_empty() || states.contains(&"offline") {
        StackReleaseStatus::Degraded
    } else if states.iter().all(|s| *s == "running") {
        StackReleaseStatus::Healthy
    } else if states.iter().all(|s| *s == "paused") {
        StackReleaseStatus::Paused
    } else if states
        .iter()
        .all(|s| matches!(*s, "exited" | "stopped") || (imported && *s == "created"))
    {
        StackReleaseStatus::Stopped
    } else if states
        .iter()
        .any(|s| matches!(*s, "restarting" | "removing") || (!imported && *s == "created"))
    {
        StackReleaseStatus::Pending
    } else if states.iter().all(|s| *s == "dead") {
        StackReleaseStatus::Failed
    } else if states.iter().all(|s| *s == "unknown") {
        StackReleaseStatus::Unknown
    } else {
        StackReleaseStatus::Degraded
    }
}

/// Persist exactly one connection activity with the confirmed transition.
pub(crate) async fn platform_status(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    status: citadel_primitives::PlatformStatus,
) -> Result<bool> {
    use citadel_activities::PlatformActivitySnapshot;
    let row = sqlx::query("SELECT id,name,address,description,status,connectortype,networkcount,volumecount,imagecount::bigint imagecount,cpucount::bigint cpucount,memtotal,serverversion,agentversion,platformdescriptor FROM platforms WHERE id=$1 FOR NO KEY UPDATE")
        .bind(id).fetch_optional(&mut **tx).await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let previous_status: String = row.try_get("status")?;
    if matches!(previous_status.as_str(), "Disabled" | "Maintenance")
        || previous_status == status.as_str()
    {
        return Ok(false);
    }
    use crate::persistence::postgres::connection_events::{
        self, ConnectionResource, ConnectionState,
    };
    connection_events::publish(
        tx,
        ConnectionResource::Platform,
        id,
        if status == citadel_primitives::PlatformStatus::Online {
            ConnectionState::Online
        } else {
            ConnectionState::Offline
        },
    )
    .await?;
    sqlx::query("UPDATE platforms SET status=$2 WHERE id=$1")
        .bind(id)
        .bind(status.as_str())
        .execute(&mut **tx)
        .await?;
    let platform = PlatformActivitySnapshot {
        id,
        name: row.try_get("name")?,
        address: row.try_get("address")?,
        description: row.try_get("description")?,
        status: status.to_string(),
        connector_type: row.try_get("connectortype")?,
        network_count: row.try_get("networkcount")?,
        volume_count: row.try_get("volumecount")?,
        image_count: row.try_get("imagecount")?,
        cpu_count: row.try_get("cpucount")?,
        mem_total: row.try_get("memtotal")?,
        server_version: row.try_get("serverversion")?,
        agent_version: row.try_get("agentversion")?,
        platform_descriptor: row.try_get("platformdescriptor")?,
    };
    let name = platform.name.clone();
    let info = if status == citadel_primitives::PlatformStatus::Online {
        ActivityEventInfo::PlatformConnected {
            platform,
            previous_status,
        }
    } else {
        ActivityEventInfo::PlatformDisconnected {
            platform,
            previous_status,
        }
    };
    let event = ActivityEvent::new_platform_event(
        id,
        name,
        ActorId::new(citadel_identity::SYSTEM_ACTOR_ID),
        info,
        chrono::Utc::now(),
    )
    .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    crate::persistence::postgres::activities::store::insert_activity(tx, &event)
        .await
        .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    Ok(true)
}

pub async fn container_observation(
    pool: &PgPool,
    platform: Uuid,
    node: Option<&str>,
    container: &citadel_platforms::RuntimeContainerSummary,
    observed: i64,
) -> Result<bool> {
    Ok(
        container_observation_committed(pool, platform, node, container, observed)
            .await?
            .changed(),
    )
}
pub async fn container_observation_committed(
    pool: &PgPool,
    platform: Uuid,
    node: Option<&str>,
    container: &citadel_platforms::RuntimeContainerSummary,
    observed: i64,
) -> Result<ProjectionChange> {
    persist_container_event_observation(pool, platform, node, container, observed, false).await
}
pub(crate) async fn persist_container_event_observation(
    pool: &PgPool,
    platform: Uuid,
    node: Option<&str>,
    container: &citadel_platforms::RuntimeContainerSummary,
    observed: i64,
    configuration_changed: bool,
) -> Result<ProjectionChange> {
    let write = ProjectionWrite::begin(platform, node, ProjectionKind::Containers).await;
    let mut tx = pool.begin().await?;
    let changed = container_observation_in(
        &mut tx,
        platform,
        node,
        container,
        observed,
        configuration_changed,
    )
    .await?;
    tx.commit().await?;
    if let Some(id) = changed.identity {
        super::runtime_index::committed_identity(pool, platform, node, &container.id, Some(id));
    }
    write.committed();
    if changed.changed {
        reconcile_deployments(pool, platform, Some(&changed.deployments), true).await?;
    }
    Ok(changed.projection())
}

/// One authoritative metadata/state upsert shared by Local, Direct and Edge.
pub(crate) async fn container_observation_in(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
    node: Option<&str>,
    container: &citadel_platforms::RuntimeContainerSummary,
    observed: i64,
    configuration_changed: bool,
) -> Result<ContainerEventChange> {
    // A delayed Agent event cannot renew an older inspection just because it
    // arrived after a newer lifecycle event or inventory observation.
    let observed = container
        .health
        .as_ref()
        .map_or(observed, |health| observed.min(health.observed_at / 1000));
    let changed =
        crate::persistence::postgres::platforms::inventory::store::persist_container_observation(
            tx, platform, node, container, observed,
        )
        .await
        .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    if configuration_changed {
        // An update can change limits in place while leaving the projected summary identical.
        sqlx::query("SELECT refresh_workload_security_check(coalesce(deploymentid,stackid)) FROM containers WHERE platformid=$1 AND dockernodeid IS NOT DISTINCT FROM $2 AND dockercontainerid=$3 AND projectionobservedat=$4 AND NOT issystem AND NOT isswarmtask")
            .bind(platform).bind(node).bind(&container.id).bind(observed).execute(&mut **tx).await?;
    }
    if !changed {
        return Ok(ContainerEventChange {
            accepted: true,
            ..Default::default()
        });
    }
    let row = sqlx::query("SELECT id,deploymentid,stackid,isswarmtask,controlstate,containeroperationid FROM containers WHERE platformid=$1 AND dockernodeid IS NOT DISTINCT FROM $2 AND dockercontainerid=$3")
        .bind(platform).bind(node).bind(&container.id).fetch_one(&mut **tx).await?;
    let removed = RemovedBindings {
        allow_degraded_while_processing: row.try_get::<String, _>("controlstate")? == "Processing",
        affected_deployments: Some(
            row.try_get::<Option<Uuid>, _>("deploymentid")?
                .into_iter()
                .collect(),
        ),
        affected_stacks: Some(if row.try_get::<bool, _>("isswarmtask")? {
            vec![]
        } else {
            row.try_get::<Option<Uuid>, _>("stackid")?
                .into_iter()
                .collect()
        }),
        ..Default::default()
    };
    container_effects(tx, platform, node, Some(&container.state), &row, removed).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deployment_states_map_runtime_observations_without_changing_precedence() {
        for (state, expected) in [
            ("running", DeploymentStatus::Healthy),
            ("RUNNING", DeploymentStatus::Healthy),
            ("exited", DeploymentStatus::Stopped),
            ("paused", DeploymentStatus::Pending),
            ("restarting", DeploymentStatus::Pending),
            ("created", DeploymentStatus::Created),
            ("dead", DeploymentStatus::Degraded),
            ("offline", DeploymentStatus::Degraded),
            ("unexpected", DeploymentStatus::Failed),
        ] {
            assert_eq!(
                deployment_status(state, DeploymentStatus::Unknown.as_str()),
                expected
            );
        }
    }
    #[test]
    fn stack_states_follow_dotnet_precedence() {
        for (states, expected) in [
            (vec![], "Degraded"),
            (vec!["running", "running"], "Healthy"),
            (vec!["paused", "paused"], "Paused"),
            (vec!["exited", "offline"], "Degraded"),
            (vec!["exited"], "Stopped"),
            (vec!["stopped", "exited"], "Stopped"),
            (vec!["offline"], "Degraded"),
            (vec!["running", "restarting"], "Pending"),
            (vec!["dead", "created"], "Pending"),
            (vec!["removing"], "Pending"),
            (vec!["dead", "dead"], "Failed"),
            (vec!["unknown"], "Unknown"),
            (vec!["running", "exited"], "Degraded"),
        ] {
            assert_eq!(stack_status(&states, false).as_str(), expected);
        }
    }
    #[test]
    fn unstarted_compose_imports_are_not_pending_operations() {
        use StackReleaseStatus::{Degraded, Pending, Stopped};
        assert_eq!(stack_status(&["created"], false), Pending);
        assert_eq!(stack_status(&["created"], true), Stopped);
        assert_eq!(stack_status(&["created", "exited"], true), Stopped);
        assert_eq!(stack_status(&["created", "running"], true), Degraded);
        assert_eq!(stack_status(&["created", "restarting"], true), Pending);
        assert_eq!(stack_status(&["created", "removing"], true), Pending);
    }
    #[test]
    fn status_activities_keep_dotnet_wire_names() {
        for (info, kind) in [
            (
                ActivityEventInfo::DeploymentStarted {
                    container_ids: vec!["container".into()],
                },
                "DeploymentStarted",
            ),
            (
                ActivityEventInfo::DeploymentStopped {
                    container_ids: vec!["container".into()],
                },
                "DeploymentStopped",
            ),
            (
                ActivityEventInfo::DeploymentPaused {
                    container_ids: vec!["container".into()],
                },
                "DeploymentPaused",
            ),
            (
                ActivityEventInfo::DeploymentDegraded {
                    reason: "missing".into(),
                },
                "DeploymentDegraded",
            ),
            (
                ActivityEventInfo::StackDegraded {
                    reason: "missing".into(),
                },
                "StackDegraded",
            ),
        ] {
            let json = serde_json::to_value(&info).unwrap();
            assert_eq!(json["$type"], kind);
            assert!(json.get("ContainerIds").is_some() || json.get("Reason").is_some());
        }
    }
}
