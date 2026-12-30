use super::*;
use citadel_primitives::AuthorizedResource;

pub(super) const AUTHORIZED_CTES: &str =
    super::super::authorization::workload_grants!(SwarmService, 20);

// Only a detail read needs the sealed upload. For adoption detection we
// only need to know whether Docker has acknowledged a full Apply.
const CATALOG_SPEC: &str = r#"jsonb_set(s.spec, '{Sops,Sealed}', '""'::jsonb, false) AS spec"#;
const PROJECTION: &str = concat!(
    r#"
       s.id, s.platformid, s.name, s.description, s.dockername, s.dockerserviceid,
       s.desiredspechash, s.lastapplieddesiredspechash, s.adopteddesiredspechash,
       s.lastappliedruntimehash, CASE WHEN s.lastappliedspec IS NOT NULL THEN true END AS lastappliedspec,
       s.operationid, s.operationkind, s.operationstate, s.preparedat, s.attemptedat, s.completedat,
       s.resultcode, s.resultmessage, s.warnings, s.synchronizationstate, s.controlstate,
       s.autoupdatestate_currentdigest, s.autoupdatestate_remotedigest, s.autoupdatestate_status,
       s.autoupdatestate_lasterror, s.autoupdatestate_imagedetails,
       s.rowversion, s.createdat, s.createdbyactorid, s.updatedat,
       service_monitor_digest(s) AS monitor_digest,
       projection.image AS service_image,
       registry.registryhost, registry.configuration->>'nameSpace' AS registry_namespace,
       workload_binding_status('SwarmService',s.id,s.lastappliedbindings) AS binding_status,
       COALESCE(("#,
    include_str!("../swarm_health_members.sql"),
    include_str!("../swarm_health_tasks.sql"),
    r#"task.platformid=s.platformid AND task.dockerserviceid=s.dockerserviceid
 AND EXISTS(SELECT 1 FROM swarmserviceprojections owned WHERE owned.platformid=task.platformid AND owned.dockerserviceid=task.dockerserviceid AND owned.swarmserviceid=s.id AND owned.ownership<>'OwnershipConflict')
"#,
    include_str!("../swarm_health_container.sql"),
    r#"), '[]'::jsonb) health_members,
       projection.ownership projection_ownership, projection.mode health_mode, COALESCE(projection.isstale,TRUE) health_stale,
       p.name platform_name, p.status platform_status,
       projection.runningtaskcount, projection.desiredtaskcount,
       CASE WHEN NOT projection.isstale AND projection.swarmserviceid=s.id
          AND projection.ownership='CitadelService' THEN projection.ports END published_ports,
       projection.updatestate projection_update_state, projection.updatemessage,
       projection.liveruntimehash, projection.isstale,
       COALESCE(tags.value,'[]'::jsonb) tags,
       COALESCE(tasks.value,'[]'::jsonb) tasks,
       CASE WHEN s.autoupdatestate_lastcheckedat='-infinity'::timestamptz
            THEN TIMESTAMPTZ '0001-01-01 00:00:00+00'
            ELSE s.autoupdatestate_lastcheckedat
       END effective_last_checked_at,
"#,
    include_str!("effective_health.sql"),
    r#" effective_health,
       CASE
         WHEN s.dockerserviceid IS NULL THEN s.synchronizationstate
         WHEN projection.dockerserviceid IS NULL OR projection.isstale THEN 'RuntimeMissing'
         WHEN projection.ownership IS DISTINCT FROM 'CitadelService'
           OR projection.swarmserviceid IS DISTINCT FROM s.id THEN 'OwnershipConflict'
         WHEN s.lastappliedruntimehash IS DISTINCT FROM projection.liveruntimehash THEN 'Drifted'
         WHEN s.lastapplieddesiredspechash IS DISTINCT FROM s.desiredspechash THEN 'DesiredChangesPending'
         ELSE 'InSync'
       END effective_synchronization_state,
       $2::boolean permission_administrator, GREATEST(COALESCE(g.level_mask,0),COALESCE(r.level_mask,0)) permission_level,
       (COALESCE(g.specific_mask,0)|COALESCE(r.specific_mask,0)) permission_specific
FROM swarmservices s
JOIN platforms p ON p.id=s.platformid
LEFT JOIN global_permission g ON TRUE
LEFT JOIN resource_permissions r ON r.resourceid=s.id
LEFT JOIN swarmserviceprojections projection
  ON projection.platformid=s.platformid AND projection.dockerserviceid=s.dockerserviceid
LEFT JOIN registries registry ON s.lastappliedspec IS NULL AND s.dockerserviceid IS NOT NULL
  AND registry.id=CASE WHEN pg_input_is_valid(s.spec#>>'{Image,RegistryId}', 'uuid')
                    THEN (s.spec#>>'{Image,RegistryId}')::uuid END AND registry.status<>'Disabled'
LEFT JOIN LATERAL (
    SELECT jsonb_agg(jsonb_build_object('id',tag.id,'name',tag.name,'color',tag.color) ORDER BY tag.name,tag.id) value
    FROM resourcetags link JOIN tags tag ON tag.id=link.tagid
    WHERE link.resourcetype='SwarmService' AND link.resourceid=s.id
) tags ON TRUE
LEFT JOIN LATERAL (
    SELECT jsonb_agg(jsonb_build_object(
        'id', task.dockertaskid,
        'name', task.name,
        'serviceId', task.dockerserviceid,
        'serviceName', task.servicename,
        'nodeId', task.dockernodeid,
        'nodeHostname', task.nodehostname,
        'containerId', task.dockercontainerid,
        'image', task.image,
        'desiredState', task.desiredstate,
        'state', task.state,
        'statusMessage', task.statusmessage,
        'error', task.error,
        'slot', task.slot,
        'versionIndex', task.versionindex,
        'createdAt', task.dockercreatedat,
        'updatedAt', task.dockerupdatedat,
        'statusTimestamp', task.statustimestamp,
        'ports', task.ports
    ) ORDER BY task.slot NULLS LAST, task.name, task.dockertaskid) value
    FROM swarmtaskprojections task
    WHERE task.platformid=s.platformid
      AND task.dockerserviceid=s.dockerserviceid
      AND NOT task.isstale
) tasks ON TRUE
"#
);
impl PostgresSwarmServiceRepository {
    pub(super) fn duplicate_draft_impl(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<citadel_swarm_services::SwarmServiceDuplicateDraft, SwarmServiceError>>
    {
        Box::pin(async move {
            let source = get_authorized(
                self.protector.as_deref(),
                &self.pool,
                actor,
                administrator,
                id,
            )
            .await?
            .resource;
            let name =
                available_service_name(&self.pool, source.platform_id, &source.name, true).await?;
            let mut warnings = Vec::new();
            if source.spec.sops.is_some() {
                warnings.push("After creating the copy, upload the encrypted environment file and connect its age credential.".into());
            }
            let spec = source.spec.for_duplicate();
            Ok(citadel_swarm_services::SwarmServiceDuplicateDraft {
                name,
                source_name: source.name,
                platform_id: source.platform_id,
                description: source.description,
                spec,
                tag_ids: source.tags.into_iter().map(|t| t.id).collect(),
                warnings,
            })
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn list_authorized_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        filter: &'a SwarmServiceFilter,
    ) -> BoxFuture<
        'a,
        Result<Vec<AuthorizedResource<citadel_swarm_services::SwarmService>>, SwarmServiceError>,
    > {
        Box::pin(async move {
            const FILTER: &str = r#"WHERE ($2 OR GREATEST(COALESCE(g.level_mask,0),COALESCE(r.level_mask,0)) >= 1)
  AND ($3::uuid IS NULL OR s.platformid=$3)
  AND ($5::uuid[] IS NULL OR s.id=ANY($5))
  AND ($6::text[] IS NULL OR s.dockerserviceid IN (SELECT t.dockerserviceid FROM swarmtaskprojections t WHERE t.platformid=$3 AND t.dockercontainerid=ANY($6))
       OR EXISTS (SELECT 1 FROM unnest($6) changed(id)
          WHERE NOT EXISTS (SELECT 1 FROM containers c WHERE c.platformid=$3 AND c.dockercontainerid=changed.id)
          AND NOT EXISTS (SELECT 1 FROM swarmtaskprojections t WHERE t.platformid=$3 AND t.dockercontainerid=changed.id)))
  AND NOT EXISTS (SELECT 1 FROM unnest($4::text[]) requested(name) WHERE NOT EXISTS (
      SELECT 1 FROM resourcetags filter_link JOIN tags filter_tag ON filter_tag.id=filter_link.tagid
      WHERE filter_link.resourcetype='SwarmService' AND filter_link.resourceid=s.id
        AND filter_tag.normalizedname=lower(requested.name)))"#;
            const ORDER: &str = "s.createdat DESC, s.name, s.id";
            // Bound authorized keys before projecting activity, tags and runtime observations.
            let query = if filter.limit.is_some() {
                format!(
                    r#"{AUTHORIZED_CTES}, page AS MATERIALIZED (
                    SELECT s.id FROM swarmservices s
                    LEFT JOIN global_permission g ON TRUE
                    LEFT JOIN resource_permissions r ON r.resourceid=s.id
                    {FILTER} ORDER BY {ORDER} LIMIT $7
                )
                SELECT item.* FROM page CROSS JOIN LATERAL (
                    SELECT {CATALOG_SPEC}, {PROJECTION} WHERE s.id=page.id LIMIT 1
                ) item ORDER BY item.createdat DESC,item.name,item.id"#
                )
            } else {
                format!(
                    "{AUTHORIZED_CTES} SELECT {CATALOG_SPEC}, {PROJECTION} {FILTER} ORDER BY {ORDER} LIMIT $7"
                )
            };
            sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(actor_id.value())
                .bind(administrator)
                .bind(filter.platform_id)
                .bind(&filter.tags)
                .bind(filter.resource_ids.as_deref())
                .bind(filter.container_ids.as_deref())
                .bind(filter.limit)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(|row| map_service(self.protector.as_deref(), row))
                .collect()
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn get_authorized_impl(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<
        '_,
        Result<AuthorizedResource<citadel_swarm_services::SwarmService>, SwarmServiceError>,
    > {
        Box::pin(async move {
            get_authorized(
                self.protector.as_deref(),
                &self.pool,
                actor_id,
                administrator,
                id,
            )
            .await
        })
    }
}

pub(super) async fn get_authorized(
    key: Protector<'_>,
    pool: &PgPool,
    actor_id: ActorId,
    administrator: bool,
    id: Uuid,
) -> Result<AuthorizedResource<citadel_swarm_services::SwarmService>, SwarmServiceError> {
    let query = format!(
        "{AUTHORIZED_CTES} SELECT s.spec, {PROJECTION} WHERE s.id=$3 AND ($2 OR GREATEST(COALESCE(g.level_mask,0),COALESCE(r.level_mask,0)) >= 1) LIMIT 1 FOR SHARE OF s"
    );
    let mut conn = pool.begin().await.map_err(storage)?;
    let mut result = sqlx::query(AssertSqlSafe(query.as_str()))
        .bind(actor_id.value())
        .bind(administrator)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(storage)?
        .map(|row| map_service(key, row))
        .transpose()?
        .ok_or(SwarmServiceError::NotFound)?;
    if result.resource.spec.config_files.is_some() {
        super::super::config_files::Owner::Service(id)
            .load(&mut conn, &mut result.resource.spec.config_files)
            .await
            .map_err(SwarmServiceError::Storage)?;
    }
    conn.commit().await.map_err(storage)?;
    Ok(result)
}

pub(super) async fn available_service_name(
    pool: &PgPool,
    platform: Uuid,
    name: &str,
    duplicate: bool,
) -> Result<String, SwarmServiceError> {
    let normalized: String = name
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let base = normalized.trim_matches(['-', '_']);
    let base = if base.is_empty() { "service" } else { base };
    for index in 1..=101 {
        let suffix = match (duplicate, index) {
            (_, 101) => format!("-{}", &Uuid::now_v7().simple().to_string()[24..]),
            (true, 1) => "-copy".into(),
            (true, n) => format!("-copy-{n}"),
            (false, 1) => String::new(),
            (false, n) => format!("-{n}"),
        };
        let prefix = &base[..base.len().min(64 - suffix.len())];
        let candidate = format!("{}{suffix}", prefix.trim_end_matches(['-', '_']));
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM swarmservices WHERE platformid=$1 AND lower(name)=lower($2))")
            .bind(platform).bind(&candidate).fetch_one(pool).await.map_err(storage)?;
        if !exists {
            return Ok(candidate);
        }
    }
    Err(SwarmServiceError::Conflict(
        "Could not allocate a Service name.".into(),
    ))
}
