use super::super::*;
use super::{network_usage, targets};
use crate::persistence::postgres::authorization::AUTHORIZED_CTE;

#[derive(Clone)]
pub struct PostgresPlatformReader {
    pool: PgPool,
    compose_networks: std::sync::Arc<super::compose_networks::ComposeNetworks>,
    history: std::sync::Arc<crate::persistence::postgres::platforms::history_admission::Admission>,
}

impl PostgresPlatformReader {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        let history = std::sync::Arc::new(
            crate::persistence::postgres::platforms::history_admission::Admission::new(
                &pool,
                citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
            ),
        );
        Self {
            pool,
            history,
            compose_networks: Default::default(),
        }
    }
    pub fn with_admission(
        pool: PgPool,
        history: std::sync::Arc<
            crate::persistence::postgres::platforms::history_admission::Admission,
        >,
    ) -> Self {
        Self {
            pool,
            history,
            compose_networks: Default::default(),
        }
    }
}

impl PlatformReader for PostgresPlatformReader {
    fn network_containers<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        platform: Uuid,
        container: Option<Uuid>,
    ) -> BoxFuture<
        'a,
        Result<Vec<citadel_platforms::network_usage::NetworkContainer>, AuthorizedReadError>,
    > {
        Box::pin(network_usage::containers(
            &self.pool,
            actor,
            administrator,
            platform,
            container,
        ))
    }

    fn removable_orphan_networks<'a>(
        &'a self,
        platform: Uuid,
        scope: citadel_platforms::network_usage::NetworkUsageScope<'a>,
    ) -> BoxFuture<'a, Result<std::collections::BTreeSet<String>, AuthorizedReadError>> {
        Box::pin(network_usage::removable_orphans(
            &self.pool,
            &self.compose_networks,
            platform,
            scope,
        ))
    }

    fn network_usage<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        platform: Uuid,
        networks: &'a [citadel_platforms::network_usage::NetworkUsageQuery],
        scope: citadel_platforms::network_usage::NetworkUsageScope<'a>,
    ) -> BoxFuture<
        'a,
        Result<citadel_platforms::network_usage::NetworkUsageReport, AuthorizedReadError>,
    > {
        Box::pin(network_usage::read(
            &self.pool,
            &self.compose_networks,
            actor,
            administrator,
            platform,
            networks,
            scope,
        ))
    }

    fn container_health_history(
        &self,
        container: Uuid,
        window: citadel_platforms::StatsWindow,
        now: i64,
    ) -> BoxFuture<
        '_,
        Result<
            Vec<citadel_platforms::container_health::ContainerHealthTransition>,
            AuthorizedReadError,
        >,
    > {
        Box::pin(super::health_history::read(
            &self.pool,
            &self.history,
            container,
            window,
            now,
        ))
    }
    fn container_owners<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        containers: &'a [Uuid],
    ) -> BoxFuture<'a, Result<citadel_platforms::read_models::ContainerOwners, AuthorizedReadError>>
    {
        Box::pin(async move {
            let mut result = citadel_platforms::read_models::ContainerOwners::default();
            for batch in containers.chunks(500) {
                let rows = sqlx::query(concat!(
                    include_str!("../../enabled_actor_scope.sql"),
                    include_str!("../workload_read_grants.sql"),
                    include_str!("container_owner_names.sql")
                ))
                .bind(actor.value())
                .bind(administrator)
                .bind(batch)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?;
                for row in rows {
                    let id = row.try_get("id").map_err(storage)?;
                    if let Some(names) = row.try_get("names").map_err(storage)? {
                        result.names.insert(id, names);
                    }
                    if let Some(stack) = row.try_get("project_stack").map_err(storage)? {
                        result.project_stacks.insert(id, stack);
                    }
                    if row.try_get("importable").map_err(storage)? {
                        result.importable.insert(id);
                    }
                }
            }
            Ok(result)
        })
    }

    fn platform_kind<'a>(
        &'a self,
        id: Uuid,
    ) -> BoxFuture<'a, Result<Option<citadel_platforms::PlatformKind>, AuthorizedReadError>> {
        Box::pin(targets::platform_kind(&self.pool, id))
    }

    fn has_swarm_nodes<'a>(
        &'a self,
        platform: Uuid,
    ) -> BoxFuture<'a, Result<bool, AuthorizedReadError>> {
        Box::pin(targets::has_swarm_nodes(&self.pool, platform))
    }

    fn deployment_container_ids<'a>(
        &'a self,
        deployment: Uuid,
    ) -> BoxFuture<'a, Result<Vec<Uuid>, AuthorizedReadError>> {
        Box::pin(targets::deployment_container_ids(&self.pool, deployment))
    }

    fn stack_container_id<'a>(
        &'a self,
        stack: Uuid,
        reference: &'a str,
    ) -> BoxFuture<'a, Result<Option<Uuid>, AuthorizedReadError>> {
        Box::pin(targets::stack_container_id(&self.pool, stack, reference))
    }

    fn image_identity<'a>(
        &'a self,
        platform: Uuid,
        image: Uuid,
    ) -> BoxFuture<'a, Result<Option<citadel_platforms::ImageIdentity>, AuthorizedReadError>> {
        Box::pin(targets::image_identity(&self.pool, platform, image))
    }

    fn image_registry_id<'a>(
        &'a self,
        platform: Uuid,
        docker_image: &'a str,
    ) -> BoxFuture<'a, Result<Option<Uuid>, AuthorizedReadError>> {
        Box::pin(targets::image_registry_id(
            &self.pool,
            platform,
            docker_image,
        ))
    }

    fn container_identity(
        &self,
        container: Uuid,
    ) -> BoxFuture<'_, Result<Option<citadel_platforms::ContainerIdentity>, AuthorizedReadError>>
    {
        Box::pin(async move {
            sqlx::query("SELECT id,platformid,deploymentid,verified_stack_owner(c) AS stackid,dockercontainerid,dockernodeid FROM containers c WHERE id=$1")
                .bind(container)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .map(|r| Ok(citadel_platforms::ContainerIdentity {
                    id: r.try_get("id").map_err(storage)?,
                    platform_id: r.try_get("platformid").map_err(storage)?,
                    deployment_id: r.try_get("deploymentid").map_err(storage)?,
                    stack_id: r.try_get("stackid").map_err(storage)?,
                    container_id: r.try_get("dockercontainerid").map_err(storage)?,
                    docker_node_id: r.try_get("dockernodeid").map_err(storage)?,
                }))
                .transpose()
        })
    }

    fn container_identities(
        &self,
        platform: Uuid,
    ) -> BoxFuture<'_, Result<Vec<citadel_platforms::ContainerIdentity>, AuthorizedReadError>> {
        Box::pin(async move {
            sqlx::query(
                "SELECT id,platformid,deploymentid,verified_stack_owner(c) AS stackid,dockercontainerid,dockernodeid FROM containers c WHERE platformid=$1",
            )
            .bind(platform)
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?
            .into_iter()
            .map(|r| {
                Ok(citadel_platforms::ContainerIdentity {
                    id: r.try_get("id").map_err(storage)?,
                    platform_id: r.try_get("platformid").map_err(storage)?,
                    deployment_id: r.try_get("deploymentid").map_err(storage)?,
                    stack_id: r.try_get("stackid").map_err(storage)?,
                    container_id: r.try_get("dockercontainerid").map_err(storage)?,
                    docker_node_id: r.try_get("dockernodeid").map_err(storage)?,
                })
            })
            .collect()
        })
    }
    fn platform_telemetry(
        &self,
        platform: Uuid,
    ) -> BoxFuture<
        '_,
        Result<Option<citadel_platforms::PlatformTelemetryContext>, AuthorizedReadError>,
    > {
        Box::pin(async move {
            let Some(row) = sqlx::query("SELECT cpucount::bigint cpucount,memtotal,networkcount,volumecount,imagecount::bigint imagecount,platformdescriptor FROM platforms WHERE id=$1")
                .bind(platform)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
            else {
                return Ok(None);
            };
            Ok(Some(citadel_platforms::PlatformTelemetryContext {
                cpu_count: row.try_get("cpucount").map_err(storage)?,
                mem_total: row.try_get("memtotal").map_err(storage)?,
                network_count: row.try_get("networkcount").map_err(storage)?,
                volume_count: row.try_get("volumecount").map_err(storage)?,
                image_count: row.try_get("imagecount").map_err(storage)?,
                descriptor: row.try_get("platformdescriptor").map_err(storage)?,
            }))
        })
    }

    fn swarm_summary(
        &self,
        platform: Uuid,
    ) -> BoxFuture<'_, Result<citadel_platforms::swarm_overview::SwarmSummary, AuthorizedReadError>>
    {
        Box::pin(async move {
            let row = sqlx::query(include_str!("swarm_summary.sql"))
                .bind(platform)
                .fetch_one(&self.pool)
                .await
                .map_err(storage)?;
            Ok(citadel_platforms::swarm_overview::SwarmSummary {
                is_stale: row.try_get("isstale").map_err(storage)?,
                node_count: row.try_get("nodecount").map_err(storage)?,
                manager_count: row.try_get("managercount").map_err(storage)?,
                reachable_managers: row.try_get("reachablemanagers").map_err(storage)?,
                has_leader: row.try_get("hasleader").map_err(storage)?,
                managers_stale: row.try_get("managersstale").map_err(storage)?,
                service_counts: WorkloadStatusCounts {
                    total: row.try_get("total").map_err(storage)?,
                    healthy: row.try_get("healthy").map_err(storage)?,
                    degraded: row.try_get("degraded").map_err(storage)?,
                    failed: row.try_get("failed").map_err(storage)?,
                    stopped: row.try_get("stopped").map_err(storage)?,
                    unknown: row.try_get("unknown").map_err(storage)?,
                    ..Default::default()
                },
                running_tasks: row.try_get("runningtasks").map_err(storage)?,
                desired_tasks: row.try_get("desiredtasks").map_err(storage)?,
                network_count: row.try_get("networkcount").map_err(storage)?,
                local_network_count: row.try_get("localnetworkcount").map_err(storage)?,
                volume_count: row.try_get("volumecount").map_err(storage)?,
                image_count: row.try_get("imagecount").map_err(storage)?,
            })
        })
    }
    fn list_authorized<'a>(
        &'a self,
        actor_id: ActorId,
        is_administrator: bool,
        tags: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<PlatformDetails>, AuthorizedReadError>> {
        Box::pin(async move {
            let tag_filter = if tags.is_empty() {
                ""
            } else {
                r#"
AND NOT EXISTS (
    SELECT 1 FROM unnest($5::text[]) requested(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM resourcetags link
        JOIN tags tag ON tag.id = link.tagid
        WHERE link.resourcetype = 'Platform'
          AND link.resourceid = p.id
          AND tag.normalizedname=lower(requested.name)
    )
)
"#
            };
            let query = format!(
                r#"
{AUTHORIZED_CTE}
{PLATFORM_SELECT}
WHERE ((SELECT $4::boolean) OR (SELECT allowed FROM global_access) OR EXISTS (
    SELECT 1 FROM actor_scope scope
    JOIN resourceaccesses access ON access.actorid = scope.actorid
    WHERE access.resourcetype = $2
      AND access.resourceid = p.id
      AND (access.permissionlevel & $3) <> 0
))
{tag_filter}
ORDER BY p.name, p.id
"#
            );
            let mut query = sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(actor_id.value())
                .bind(PLATFORM_RESOURCE_TYPE)
                .bind(READ_PERMISSION_MASK)
                .bind(is_administrator);
            if !tags.is_empty() {
                query = query.bind(tags);
            }
            query
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(map_platform)
                .collect()
        })
    }

    fn get_matching_platform<'a>(
        &'a self,
        id: Uuid,
        tags: &'a [String],
    ) -> BoxFuture<'a, Result<Option<PlatformDetails>, AuthorizedReadError>> {
        Box::pin(async move {
            let predicate = if tags.is_empty() {
                ""
            } else {
                crate::persistence::postgres::authorization::OWNER_TAG_FILTER
            };
            let sql = format!("{PLATFORM_SELECT} WHERE p.id = $1{predicate}");
            let mut query = sqlx::query(AssertSqlSafe(sql.as_str())).bind(id);
            if !tags.is_empty() {
                query = query.bind("Platform").bind(tags);
            }
            query
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .map(map_platform)
                .transpose()
        })
    }

    fn permissions_for_platforms<'a>(
        &'a self,
        actor_id: ActorId,
        platform_ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<BTreeMap<Uuid, EffectivePlatformPermission>, AuthorizedReadError>>
    {
        Box::pin(async move {
            if platform_ids.is_empty() {
                return Ok(BTreeMap::new());
            }
            let grants =
                crate::persistence::postgres::identity::authorization_cache::AuthorizationCache::attach(&self.pool)
                    .resources(
                        &self.pool,
                        actor_id,
                        citadel_primitives::ResourceType::Platform,
                        platform_ids,
                    )
                    .await
                    .map_err(|error| AuthorizedReadError::Storage(error.to_string()))?;
            Ok(grants
                .into_iter()
                .map(|(id, grant)| {
                    let (level_mask, specific_mask) = grant.map_or((0, 0), |grant| {
                        (grant.level as i32, grant.specifics.bits() as i32)
                    });
                    (
                        id,
                        EffectivePlatformPermission {
                            level_mask,
                            specific_mask,
                        },
                    )
                })
                .collect())
        })
    }

    fn list_containers(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<ContainerDetails>, AuthorizedReadError>> {
        Box::pin(async move {
            sqlx::query(AssertSqlSafe(format!("{CONTAINER_SELECT} WHERE container.platformid=$1 ORDER BY container.name,container.id")))
                .bind(platform_id)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(map_container)
                .collect()
        })
    }

    fn containers_by_runtime_ids<'a>(
        &'a self,
        platform_id: Uuid,
        docker_ids: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<ContainerDetails>, AuthorizedReadError>> {
        Box::pin(async move {
            sqlx::query(AssertSqlSafe(format!("{CONTAINER_SELECT} WHERE container.platformid=$1 AND container.dockercontainerid=ANY($2) ORDER BY container.id")))
                .bind(platform_id).bind(docker_ids).fetch_all(&self.pool).await.map_err(storage)?
                .into_iter().map(map_container).collect()
        })
    }

    fn get_container(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Option<ContainerDetails>, AuthorizedReadError>> {
        Box::pin(async move {
            sqlx::query(AssertSqlSafe(format!(
                "{CONTAINER_SELECT} WHERE container.id=$1"
            )))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(storage)?
            .map(map_container)
            .transpose()
        })
    }

    fn resolve_container_reference<'a>(
        &'a self,
        reference: &'a str,
    ) -> BoxFuture<'a, Result<Option<Uuid>, AuthorizedReadError>> {
        Box::pin(async move {
            if let Ok(id) = Uuid::parse_str(reference) {
                return Ok(Some(id));
            }
            if !matches!(reference.len(), 12 | 64)
                || !reference.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Ok(None);
            }
            let ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT id FROM containers WHERE dockercontainerid LIKE $1 || '%' LIMIT 2",
            )
            .bind(reference.to_ascii_lowercase())
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?;
            // Docker IDs are daemon-local. Never choose an arbitrary Platform or node.
            Ok(if ids.len() == 1 { Some(ids[0]) } else { None })
        })
    }

    fn list_stack_containers(
        &self,
        stack_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<ContainerDetails>, AuthorizedReadError>> {
        Box::pin(async move {
            sqlx::query(AssertSqlSafe(format!(
                "{CONTAINER_SELECT} WHERE container.stackid=$1 AND verified_stack_owner(container)=$1 ORDER BY container.name,container.id"
            )))
            .bind(stack_id)
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?
            .into_iter()
            .map(map_container)
            .collect()
        })
    }

    fn list_images(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<ImageDetails>, AuthorizedReadError>> {
        Box::pin(async move {
            sqlx::query(
                r#"
SELECT image.id, image.tags::jsonb AS tags, image.name, image.dockerimageid,
       image.size, image.containers, image.platformid, image.createdat,
       image.controlstate, image.updatedat, image.registryid,
       NULL::text AS contentidentity, NULL::text AS dockernodeid,
       NULL::text AS nodehostname, platform.status IS DISTINCT FROM 'Online' AS isstale,
       CASE WHEN platform.status IS DISTINCT FROM 'Online' THEN 'Platform is offline or unavailable.' END AS stalereason,
       NULL::jsonb AS repodigests
FROM images image
JOIN platforms platform ON platform.id=image.platformid
WHERE image.platformid = $1
UNION ALL
SELECT image.id, image.resource->'repo_tags',
       COALESCE(image.resource->'repo_tags'->>0, image.dockerimageid), image.dockerimageid,
       (image.resource->>'size')::double precision,
       LEAST(GREATEST((image.resource->>'containers')::bigint, 0), 2147483647)::integer,
       image.platformid, to_timestamp((image.resource->>'created')::bigint),
       'Idle', image.observedat, NULL::uuid,
       image.contentidentity, image.dockernodeid, node.hostname, image.isstale,
       CASE WHEN image.isstale THEN 'Node Agent is disconnected or unavailable.' END,
       image.resource->'repo_digests'
FROM swarmnodeimageprojections image
LEFT JOIN swarmnodeprojections node
  ON node.platformid=image.platformid AND node.dockernodeid=image.dockernodeid
WHERE image.platformid=$1
ORDER BY name, id
"#,
            )
            .bind(platform_id)
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?
            .into_iter()
            .map(map_image)
            .collect()
        })
    }

    fn list_swarm_nodes(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<SwarmNodeSummary>, AuthorizedReadError>> {
        Box::pin(list_swarm_nodes(&self.pool, platform_id, None))
    }

    fn list_node_volumes(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<NodeResourceProjection<RuntimeVolumeSummary>>, AuthorizedReadError>>
    {
        Box::pin(async move {
            sqlx::query("SELECT resource.resource,resource.dockernodeid,resource.isstale,node.hostname FROM swarmnodevolumeprojections resource LEFT JOIN swarmnodeprojections node ON node.platformid=resource.platformid AND node.dockernodeid=resource.dockernodeid WHERE resource.platformid=$1 ORDER BY resource.volumename,resource.dockernodeid")
                .bind(platform_id).fetch_all(&self.pool).await.map_err(storage)?
                .into_iter().map(map_node_resource).collect()
        })
    }

    fn list_node_networks(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<
        '_,
        Result<Vec<NodeResourceProjection<RuntimeNetworkSummary>>, AuthorizedReadError>,
    > {
        Box::pin(async move {
            sqlx::query("SELECT resource.resource,resource.dockernodeid,resource.isstale,node.hostname FROM swarmnodenetworkprojections resource LEFT JOIN swarmnodeprojections node ON node.platformid=resource.platformid AND node.dockernodeid=resource.dockernodeid WHERE resource.platformid=$1 ORDER BY resource.dockernetworkid,resource.dockernodeid")
                .bind(platform_id).fetch_all(&self.pool).await.map_err(storage)?
                .into_iter().map(map_node_resource).collect()
        })
    }

    fn get_swarm_node<'a>(
        &'a self,
        platform_id: Uuid,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<SwarmNodeSummary>, AuthorizedReadError>> {
        Box::pin(async move {
            Ok(list_swarm_nodes(&self.pool, platform_id, Some(id))
                .await?
                .pop())
        })
    }

    fn list_swarm_services(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<SwarmServiceSummary>, AuthorizedReadError>> {
        Box::pin(list_swarm_services(&self.pool, platform_id, None))
    }

    fn get_swarm_service<'a>(
        &'a self,
        platform_id: Uuid,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<SwarmServiceSummary>, AuthorizedReadError>> {
        Box::pin(async move {
            Ok(list_swarm_services(&self.pool, platform_id, Some(id))
                .await?
                .pop())
        })
    }

    fn list_swarm_tasks<'a>(
        &'a self,
        platform_id: Uuid,
        service_id: Option<&'a str>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<SwarmTaskSummary>, AuthorizedReadError>> {
        Box::pin(list_swarm_tasks(
            &self.pool,
            platform_id,
            None,
            service_id,
            Some(limit),
        ))
    }

    fn get_swarm_task<'a>(
        &'a self,
        platform_id: Uuid,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<SwarmTaskSummary>, AuthorizedReadError>> {
        Box::pin(async move {
            Ok(
                list_swarm_tasks(&self.pool, platform_id, Some(id), None, Some(1))
                    .await?
                    .pop(),
            )
        })
    }

    fn list_swarm_configs(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<SwarmConfigSummary>, AuthorizedReadError>> {
        Box::pin(list_swarm_configs(&self.pool, platform_id, None))
    }

    fn get_swarm_config<'a>(
        &'a self,
        platform_id: Uuid,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<SwarmConfigSummary>, AuthorizedReadError>> {
        Box::pin(async move {
            Ok(list_swarm_configs(&self.pool, platform_id, Some(id))
                .await?
                .pop())
        })
    }

    fn list_swarm_networks(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<SwarmNetworkSummary>, AuthorizedReadError>> {
        Box::pin(list_swarm_networks(&self.pool, platform_id, None))
    }

    fn get_swarm_network<'a>(
        &'a self,
        platform_id: Uuid,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<SwarmNetworkSummary>, AuthorizedReadError>> {
        Box::pin(async move {
            Ok(list_swarm_networks(&self.pool, platform_id, Some(id))
                .await?
                .pop())
        })
    }

    fn list_swarm_secrets(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<SwarmSecretSummary>, AuthorizedReadError>> {
        Box::pin(list_swarm_secrets(&self.pool, platform_id, None))
    }

    fn get_swarm_secret<'a>(
        &'a self,
        platform_id: Uuid,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<SwarmSecretSummary>, AuthorizedReadError>> {
        Box::pin(async move {
            Ok(list_swarm_secrets(&self.pool, platform_id, Some(id))
                .await?
                .pop())
        })
    }
}
