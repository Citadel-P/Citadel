use super::*;
use citadel_platforms::security::{ExceptionKind, LimitAllowance, WorkloadAdmission};
use citadel_primitives::ResourceType;

const TARGET: &str = "platformid=$2 AND COALESCE(deploymentid,stackid,swarmserviceid)=$3 AND CASE WHEN deploymentid IS NOT NULL THEN 1 WHEN stackid IS NOT NULL THEN 2 ELSE 20 END=$4";
const APPLICABLE: &str = "revokedat IS NULL AND (expiresat IS NULL OR expiresat>now()) AND (principalid IS NULL OR principalid IN (SELECT actorid FROM actor_scope))";
fn allowance(row: &PgRow) -> Result<LimitAllowance, PolicyError> {
    Ok(LimitAllowance {
        metric: match row.try_get::<&str, _>("metric").map_err(storage)? {
            "Cpu" => ExceptionKind::Cpu,
            "Memory" => ExceptionKind::Memory,
            "HostNetwork" => ExceptionKind::HostNetwork,
            "HostDevice" => ExceptionKind::HostDevice,
            "HostPath" => ExceptionKind::HostPath,
            _ => return Err(storage("Invalid limit metric")),
        },
        host_request: row
            .try_get::<Option<Json<_>>, _>("hostrequest")
            .map_err(storage)?
            .map(|v| v.0),
        maximum: row.try_get("maximum").map_err(storage)?,
        service: row.try_get("servicename").map_err(storage)?,
        expires_at: row.try_get("expiresat").map_err(storage)?,
    })
}
#[derive(Default)]
pub(crate) struct ContainerPolicyContext {
    pub owner: Option<ResourceType>,
    pub allowances: Vec<LimitAllowance>,
}

pub(crate) async fn container_policy_contexts(
    pool: &PgPool,
    platform: Uuid,
    actor: Uuid,
    ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, ContainerPolicyContext>, PolicyError> {
    let sql = format!(
        "{} SELECT c.id AS containerid,c.deploymentid IS NOT NULL AS deployment,c.stackid IS NOT NULL AS stack,e.* FROM containers c
        LEFT JOIN workloadlimitexceptions e ON e.platformid=c.platformid
        AND ((e.deploymentid=c.deploymentid AND c.stackid IS NULL)
        OR (e.stackid=c.stackid AND c.deploymentid IS NULL))
        AND e.metric IN ('Cpu','Memory') AND {APPLICABLE}
        WHERE c.platformid=$2 AND c.id=ANY($3)",
        include_str!("../../enabled_actor_scope.sql")
    );
    let rows = sqlx::query(AssertSqlSafe(sql.as_str()))
        .bind(actor)
        .bind(platform)
        .bind(ids)
        .fetch_all(pool)
        .await
        .map_err(storage)?;
    let mut result = std::collections::HashMap::new();
    for row in rows {
        let owner = match (
            row.get::<bool, _>("deployment"),
            row.get::<bool, _>("stack"),
        ) {
            (true, false) => Some(ResourceType::Deployment),
            (false, true) => Some(ResourceType::Stack),
            _ => None,
        };
        let context =
            result
                .entry(row.get("containerid"))
                .or_insert_with(|| ContainerPolicyContext {
                    owner,
                    allowances: Vec::new(),
                });
        if row.get::<Option<Uuid>, _>("id").is_some() {
            context.allowances.push(allowance(&row)?);
        }
    }
    Ok(result)
}

pub(super) async fn list(
    pool: &PgPool,
    target: WorkloadTarget,
    actor: Uuid,
    manage: bool,
) -> Result<Vec<LimitException>, PolicyError> {
    let sql = format!(
        "{} SELECT * FROM workloadlimitexceptions WHERE {TARGET} AND ($5 OR ({APPLICABLE})) ORDER BY (revokedat IS NULL AND (expiresat IS NULL OR expiresat>now())) DESC,createdat DESC,id LIMIT 100",
        include_str!("../../enabled_actor_scope.sql")
    );
    let rows = sqlx::query(AssertSqlSafe(sql.as_str()))
        .bind(actor)
        .bind(target.platform)
        .bind(target.id)
        .bind(target.kind as i32)
        .bind(manage)
        .fetch_all(pool)
        .await
        .map_err(storage)?;
    rows.iter()
        .map(|r| {
            Ok(LimitException {
                id: r.try_get("id").map_err(storage)?,
                allowance: allowance(r)?,
                principal: r.try_get("principalid").map_err(storage)?,
                reason: r.try_get("reason").map_err(storage)?,
                creator: r.try_get("createdby").map_err(storage)?,
                created_at: r.try_get("createdat").map_err(storage)?,
                revoked_at: r.try_get("revokedat").map_err(storage)?,
            })
        })
        .collect()
}

pub(crate) async fn workload_storage_access(
    pool: &PgPool,
    platform: Uuid,
    actor: Uuid,
) -> Result<citadel_platforms::security::WorkloadStorageAccess, PolicyError> {
    use citadel_platforms::security::WorkloadStorageAccess;
    use citadel_primitives::{PermissionLevel, SpecificPermission};
    let (admin, platform_level, volume_level, volume_specifics): (bool, i32, i32, i32) =
        sqlx::query_as(concat!(
            include_str!("../../enabled_actor_scope.sql"),
            r#",
        grants AS (
            SELECT p.resourcetype,p.permissionlevel,p.specificpermissions FROM actor_scope s
            JOIN actorroles ar ON s.actorid=ar.actorid JOIN permissions p ON p.roleid=ar.roleid
            WHERE p.resourcetype IN ($3,$4)
            UNION ALL
            SELECT a.resourcetype,a.permissionlevel,a.specificpermissions FROM actor_scope s
            JOIN resourceaccesses a ON s.actorid=a.actorid
            WHERE a.resourceid=$2 AND a.resourcetype IN ($3,$4)
        )
        SELECT EXISTS(SELECT 1 FROM actor_scope s JOIN actorroles ar USING(actorid)
                      WHERE ar.roleid=$5 AND EXISTS(SELECT 1 FROM users WHERE actorid=$1)),
        COALESCE(max(permissionlevel) FILTER(WHERE resourcetype=$3),0),
        COALESCE(max(permissionlevel) FILTER(WHERE resourcetype=$4),0),
        COALESCE(bit_or(specificpermissions) FILTER(WHERE resourcetype=$4),0) FROM grants"#
        ))
        .bind(actor)
        .bind(platform)
        .bind(ResourceType::Platform as i32)
        .bind(ResourceType::Volume as i32)
        .bind(citadel_identity::ADMIN_ROLE_ID)
        .fetch_one(pool)
        .await
        .map_err(storage)?;
    let readable = admin
        || (PermissionLevel::Read
            .accepted_database_levels()
            .contains(&platform_level)
            && PermissionLevel::Read
                .accepted_database_levels()
                .contains(&volume_level)
            && volume_specifics & SpecificPermission::Download as i32 != 0);
    Ok(WorkloadStorageAccess {
        use_host_binds: admin,
        use_swarm_objects: admin
            || PermissionLevel::Execute
                .accepted_database_levels()
                .contains(&platform_level),
        read_existing: readable,
        write_existing: admin
            || (readable
                && PermissionLevel::Write
                    .accepted_database_levels()
                    .contains(&volume_level)),
    })
}

pub(crate) async fn execution_admission(
    pool: &PgPool,
    platform: Uuid,
    kind: ResourceType,
    id: Uuid,
    actor: Uuid,
) -> Result<(i64, WorkloadAdmission), PolicyError> {
    // One statement snapshot binds the effective bounds to the policy revision.
    let sql = format!(
        "{} SELECT p.policyreviewkey,p.policyrevision,p.workloadpolicy,p.platformdescriptor->'security' AS support,e.id,e.servicename,e.metric,e.maximum,e.hostrequest,e.expiresat FROM platforms p LEFT JOIN LATERAL (SELECT * FROM workloadlimitexceptions WHERE {TARGET} AND {APPLICABLE}) e ON true WHERE p.id=$2",
        include_str!("../../enabled_actor_scope.sql")
    );
    let rows = sqlx::query(AssertSqlSafe(sql.as_str()))
        .bind(actor)
        .bind(platform)
        .bind(id)
        .bind(kind as i32)
        .fetch_all(pool)
        .await
        .map_err(storage)?;
    let first = rows.first().ok_or(PolicyError::NotFound)?;
    let policy = first
        .try_get::<Json<WorkloadPolicy>, _>("workloadpolicy")
        .map_err(storage)?
        .0;
    let support = first
        .try_get::<Option<Json<_>>, _>("support")
        .map_err(storage)?
        .unwrap_or_default()
        .0;
    let mut allowances = Vec::new();
    for row in &rows {
        if row
            .try_get::<Option<Uuid>, _>("id")
            .map_err(storage)?
            .is_some()
        {
            allowances.push(allowance(row)?);
        }
    }
    Ok((
        first.try_get("policyrevision").map_err(storage)?,
        WorkloadAdmission {
            workload_kind: Some(kind),
            stack_storage: None,
            worker_volumes: Vec::new(),
            policy,
            support,
            allowances,
            review_key: first.try_get("policyreviewkey").map_err(storage)?,
            storage: workload_storage_access(pool, platform, actor).await?,
        },
    ))
}

pub(super) async fn change(
    pool: &PgPool,
    target: WorkloadTarget,
    actor: Uuid,
    revision: i64,
    change: ExceptionChange,
) -> Result<(), PolicyError> {
    let membership = match target.kind {
        ResourceType::Deployment => {
            "SELECT id FROM deployments WHERE platformid=$1 AND id=$2 FOR SHARE"
        }
        ResourceType::Stack => {
            "SELECT s.id FROM stacks s JOIN stackreleases r ON r.stackid=s.id AND s.currentstackreleaseid=r.id WHERE r.platformid=$1 AND s.id=$2 FOR SHARE"
        }
        ResourceType::SwarmService => {
            "SELECT id FROM swarmservices WHERE platformid=$1 AND id=$2 FOR SHARE"
        }
        _ => return Err(PolicyError::NotFound),
    };
    let mut tx = pool.begin().await.map_err(storage)?;
    let platform = sqlx::query(
        "SELECT name,workloadpolicy,policyrevision FROM platforms WHERE id=$1 FOR UPDATE",
    )
    .bind(target.platform)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?
    .ok_or(PolicyError::NotFound)?;
    if platform
        .try_get::<i64, _>("policyrevision")
        .map_err(storage)?
        != revision
    {
        return Err(PolicyError::Conflict);
    }
    require_workload_idle(&mut tx, target.platform).await?;
    sqlx::query(membership)
        .bind(target.platform)
        .bind(target.id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?
        .ok_or(PolicyError::NotFound)?;
    let (exception_id, revoked) = match change {
        ExceptionChange::Grant {
            allowance,
            principal,
            reason,
        } => {
            let policy = platform
                .try_get::<Json<WorkloadPolicy>, _>("workloadpolicy")
                .map_err(storage)?
                .0;
            let metric = match allowance.metric {
                ExceptionKind::Cpu | ExceptionKind::Memory => {
                    let (name, base) = if allowance.metric == ExceptionKind::Cpu {
                        ("Cpu", policy.max_nano_cpus)
                    } else {
                        ("Memory", policy.max_memory_bytes)
                    };
                    if !policy.restrict_limits
                        || !matches!((base,allowance.maximum), (Some(base),Some(max)) if max>base)
                        || allowance.host_request.is_some()
                    {
                        return Err(PolicyError::Invalid(
                            "Choose a finite maximum above the enabled Platform ceiling.",
                        ));
                    }
                    name
                }
                ExceptionKind::HostNetwork
                | ExceptionKind::HostDevice
                | ExceptionKind::HostPath => {
                    let request = allowance.host_request.as_ref().ok_or(PolicyError::Invalid(
                        "Select a host access request from the latest workload check.",
                    ))?;
                    let (name, rule) = if allowance.metric == ExceptionKind::HostNetwork {
                        (
                            "HostNetwork",
                            citadel_platforms::security::Protection::HostNamespaces,
                        )
                    } else if allowance.metric == ExceptionKind::HostPath {
                        (
                            "HostPath",
                            citadel_platforms::security::Protection::HostStorage,
                        )
                    } else {
                        (
                            "HostDevice",
                            citadel_platforms::security::Protection::HostDevices,
                        )
                    };
                    if allowance.maximum.is_some()
                        || !policy.protections.contains(&rule)
                        || request.metric != allowance.metric
                        || request.service != allowance.service
                    {
                        return Err(PolicyError::Invalid(
                            "The requested access must match an enabled protection and the selected service.",
                        ));
                    }
                    let definition = super::host_review_definition(&mut *tx, target).await?;
                    let exists = sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM workloadassessments a
                        WHERE a.platformid=$1 AND COALESCE(a.deploymentid,a.stackid,a.swarmserviceid)=$2
                        AND CASE WHEN a.deploymentid IS NOT NULL THEN 1 WHEN a.stackid IS NOT NULL THEN 2 ELSE 20 END=$3
                        AND a.hostrequests @> $4)")
                        .bind(target.platform).bind(target.id).bind(target.kind as i32).bind(Json([request])).fetch_one(&mut *tx).await.map_err(storage)?;
                    if !exists || definition.is_none() || definition != request.checked_definition {
                        return Err(PolicyError::Invalid(
                            "The workload request changed. Review the latest check.",
                        ));
                    }
                    name
                }
            };
            if reason.trim().is_empty()
                || reason.chars().count() > 500
                || allowance
                    .expires_at
                    .is_some_and(|t| t <= chrono::Utc::now())
            {
                return Err(PolicyError::Invalid(
                    "Provide a reason of 1–500 characters and a future expiry if set.",
                ));
            }
            if (target.kind == ResourceType::Stack) != allowance.service.is_some()
                || allowance.service.as_deref().is_some_and(|s| {
                    s.is_empty()
                        || s.len() > 255
                        || !s
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
                })
            {
                return Err(PolicyError::Invalid(
                    "A Stack exception must identify one exact Compose service.",
                ));
            }
            if let Some(selected) = principal {
                let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM actors a WHERE a.id=$1 AND a.isenabled AND (EXISTS(SELECT 1 FROM users u WHERE u.actorid=a.id) OR EXISTS(SELECT 1 FROM teams t WHERE t.actorid=a.id)))").bind(selected).fetch_one(&mut *tx).await.map_err(storage)?;
                if !exists {
                    return Err(PolicyError::Invalid("Select an enabled user or team."));
                }
            }
            let count:i64=sqlx::query_scalar("SELECT count(*) FROM workloadlimitexceptions WHERE platformid=$1 AND COALESCE(deploymentid,stackid,swarmserviceid)=$2 AND revokedat IS NULL AND (expiresat IS NULL OR expiresat>now())").bind(target.platform).bind(target.id).fetch_one(&mut *tx).await.map_err(storage)?;
            if count >= 64 {
                return Err(PolicyError::Invalid(
                    "Revoke an active exception before adding another.",
                ));
            }
            let id = Uuid::now_v7();
            sqlx::query("INSERT INTO workloadlimitexceptions(id,platformid,deploymentid,stackid,swarmserviceid,servicename,metric,maximum,principalid,reason,createdby,expiresat,hostrequest) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)")
                .bind(id).bind(target.platform).bind((target.kind==ResourceType::Deployment).then_some(target.id)).bind((target.kind==ResourceType::Stack).then_some(target.id)).bind((target.kind==ResourceType::SwarmService).then_some(target.id)).bind(allowance.service).bind(metric).bind(allowance.maximum).bind(principal).bind(reason.trim()).bind(actor).bind(allowance.expires_at).bind(allowance.host_request.map(Json)).execute(&mut *tx).await.map_err(storage)?;
            (id, false)
        }
        ExceptionChange::Revoke(id) => {
            let sql = format!(
                "UPDATE workloadlimitexceptions SET revokedat=now() WHERE id=$1 AND {TARGET} AND revokedat IS NULL"
            );
            if sqlx::query(AssertSqlSafe(sql.as_str()))
                .bind(id)
                .bind(target.platform)
                .bind(target.id)
                .bind(target.kind as i32)
                .execute(&mut *tx)
                .await
                .map_err(storage)?
                .rows_affected()
                == 0
            {
                return Err(PolicyError::NotFound);
            }
            (id, true)
        }
    };
    sqlx::query("UPDATE platforms SET policyrevision=policyrevision+1,policychangedat=now(),policychangedby=$2 WHERE id=$1").bind(target.platform).bind(actor).execute(&mut *tx).await.map_err(storage)?;
    let event = ActivityEvent::new_platform_event(
        target.platform,
        platform.try_get("name").map_err(storage)?,
        ActorId::new(actor),
        ActivityEventInfo::PlatformLimitExceptionChanged {
            exception_id,
            revoked,
        },
        chrono::Utc::now(),
    )
    .map_err(storage)?;
    crate::persistence::postgres::activities::store::insert_activity(&mut tx, &event)
        .await
        .map_err(storage)?;
    tx.commit().await.map_err(storage)
}
