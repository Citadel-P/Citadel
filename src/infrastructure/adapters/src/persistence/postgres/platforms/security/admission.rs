use super::*;
use citadel_platforms::security::{WorkloadAdmission, WorkloadOverrides};

#[derive(Default)]
pub(crate) struct ContainerPolicyContext {
    pub owner: Option<ResourceType>,
    pub settings: WorkloadOverrides,
}

pub(crate) async fn container_policy_contexts(
    pool: &PgPool,
    platform: Uuid,
    ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, ContainerPolicyContext>, PolicyError> {
    let rows = sqlx::query("SELECT c.id,c.deploymentid,verified_stack_owner(c) AS stackid,o.settings FROM containers c
        LEFT JOIN workloadsecurityoverrides o ON o.platformid=c.platformid AND
        ((o.deploymentid=c.deploymentid AND c.stackid IS NULL) OR (o.stackid=verified_stack_owner(c) AND c.deploymentid IS NULL))
        WHERE c.platformid=$1 AND c.id=ANY($2)")
        .bind(platform).bind(ids).fetch_all(pool).await.map_err(storage)?;
    rows.iter()
        .map(|row| {
            let owner = match (
                row.get::<Option<Uuid>, _>("deploymentid"),
                row.get::<Option<Uuid>, _>("stackid"),
            ) {
                (Some(_), None) => Some(ResourceType::Deployment),
                (None, Some(_)) => Some(ResourceType::Stack),
                (None, None) => None,
                _ => return Err(storage("Ambiguous container ownership")),
            };
            Ok((
                row.get("id"),
                ContainerPolicyContext {
                    owner,
                    settings: overrides::settings(row)?,
                },
            ))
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
    let row = sqlx::query("SELECT p.policyrevision,p.workloadpolicy,p.platformdescriptor->'security' AS support,o.settings
        FROM platforms p LEFT JOIN workloadsecurityoverrides o ON o.platformid=p.id AND o.id=$2
        AND CASE WHEN o.deploymentid IS NOT NULL THEN 1 WHEN o.stackid IS NOT NULL THEN 2 ELSE 20 END=$3 WHERE p.id=$1")
        .bind(platform).bind(id).bind(kind as i32).fetch_optional(pool).await.map_err(storage)?.ok_or(PolicyError::NotFound)?;
    Ok((
        row.get("policyrevision"),
        WorkloadAdmission {
            workload_kind: Some(kind),
            policy: overrides::settings(&row)?.resolve(
                &row.try_get::<Json<WorkloadPolicy>, _>("workloadpolicy")
                    .map_err(storage)?
                    .0,
            )?,
            support: row
                .try_get::<Option<Json<_>>, _>("support")
                .map_err(storage)?
                .unwrap_or_default()
                .0,
            storage: workload_storage_access(pool, platform, actor).await?,
            ..Default::default()
        },
    ))
}
