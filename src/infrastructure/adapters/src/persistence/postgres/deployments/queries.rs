use super::*;
use citadel_primitives::AuthorizedResource;
use citadel_primitives::file_binding::FileBinding;
use sqlx::types::Json;

impl PostgresDeploymentRepository {
    pub(super) fn list_authorized_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        filter: &'a DeploymentFilter,
    ) -> BoxFuture<
        'a,
        Result<Vec<AuthorizedResource<citadel_deployments::Deployment>>, DeploymentError>,
    > {
        Box::pin(async move {
            const FILTER: &str = r#"WHERE ($2 OR GREATEST(COALESCE(g.level_mask, 0), COALESCE(r.level_mask, 0)) = ANY($5))
  AND ($3::uuid IS NULL OR d.platformid = $3)
  AND ($6::uuid[] IS NULL OR d.id=ANY($6))
  AND ($7::text[] IS NULL OR d.id IN (SELECT c.deploymentid FROM containers c WHERE c.platformid=$3 AND c.dockercontainerid=ANY($7))
       OR EXISTS (SELECT 1 FROM unnest($7) changed(id)
          WHERE NOT EXISTS (SELECT 1 FROM containers c WHERE c.platformid=$3 AND c.dockercontainerid=changed.id)
          AND NOT EXISTS (SELECT 1 FROM swarmtaskprojections t WHERE t.platformid=$3 AND t.dockercontainerid=changed.id)))
  AND NOT EXISTS (
      SELECT 1 FROM unnest($4::text[]) requested(name)
      WHERE NOT EXISTS (
          SELECT 1 FROM resourcetags filter_link
          JOIN tags filter_tag ON filter_tag.id = filter_link.tagid
          WHERE filter_link.resourcetype = 'Deployment'
            AND filter_link.resourceid = d.id
            AND filter_tag.normalizedname=lower(requested.name)))"#;
            const ORDER: &str = "d.createdat DESC, d.name, d.id";
            // Lists need binding metadata, never the sealed upload.
            const LIST_SPEC: &str =
                r#"jsonb_set(d.spec, '{Sops,Sealed}', '""'::jsonb, false) AS spec"#;
            // Bound authorized keys before projecting activity, tags and runtime observations.
            let query = if filter.limit.is_some() {
                format!(
                    r#"{AUTHORIZED_CTES}, page AS MATERIALIZED (
                    SELECT d.id FROM deployments d
                    LEFT JOIN global_permission g ON TRUE
                    LEFT JOIN resource_permissions r ON r.resourceid=d.id
                    {FILTER} ORDER BY {ORDER} LIMIT $8
                )
                SELECT item.* FROM page CROSS JOIN LATERAL (
                    SELECT {LIST_SPEC}, {PROJECTION} WHERE d.id=page.id LIMIT 1
                ) item ORDER BY item.createdat DESC,item.name,item.id"#
                )
            } else {
                format!(
                    "{AUTHORIZED_CTES} SELECT {LIST_SPEC}, {PROJECTION} {FILTER} ORDER BY {ORDER} LIMIT $8"
                )
            };
            sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(actor_id.value())
                .bind(administrator)
                .bind(filter.platform_id)
                .bind(&filter.tags)
                .bind(ReadDeployment::REQUIREMENT.level.accepted_database_levels())
                .bind(filter.resource_ids.as_deref())
                .bind(filter.container_ids.as_deref())
                .bind(filter.limit)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(map_deployment)
                .collect()
        })
    }

    pub(super) fn running_terminal_container_impl(
        &self,
        actor_id: ActorId,
        administrator: bool,
        deployment_id: Uuid,
    ) -> BoxFuture<'_, Result<Option<String>, DeploymentError>> {
        Box::pin(async move {
            let query = format!(
                r#"{AUTHORIZED_CTES}
                SELECT c.dockercontainerid FROM deployments d
                JOIN containers c ON c.deploymentid = d.id AND c.platformid = d.platformid
                LEFT JOIN global_permission g ON TRUE
                LEFT JOIN resource_permissions r ON r.resourceid = d.id
                WHERE d.id = $3 AND lower(c.state) = 'running'
                  AND ($2 OR GREATEST(COALESCE(g.level_mask,0),COALESCE(r.level_mask,0)) = ANY($4))
                ORDER BY c.name, c.id LIMIT 1"#
            );
            sqlx::query_scalar(AssertSqlSafe(query.as_str()))
                .bind(actor_id.value())
                .bind(administrator)
                .bind(deployment_id)
                .bind(ReadDeployment::REQUIREMENT.level.accepted_database_levels())
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)
        })
    }

    pub(super) fn get_authorized_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_deployments::Deployment>, DeploymentError>>
    {
        Box::pin(async move { get_authorized(&self.pool, actor_id, administrator, id).await })
    }

    pub(super) fn duplicate_draft_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'a, Result<DeploymentDuplicateDraft, DeploymentError>> {
        Box::pin(async move {
            let source = get_authorized(&self.pool, actor_id, administrator, id)
                .await?
                .resource;
            let name =
                available_duplicate_name(&self.pool, &source.name, source.platform_id).await?;
            let mut warnings: Vec<_> = has_likely_host_bind(source.spec.volumes.as_deref())
                .then(|| DuplicateWarning {
                    code: "HOST_BIND_MOUNT".to_owned(),
                    message: "This deployment contains host paths that may not exist on another platform.".to_owned(),
                    field_path: Some("spec.volumes".to_owned()),
                })
                .into_iter()
                .collect();
            if source.spec.sops.is_some() {
                warnings.push(DuplicateWarning {
                    code: "SOPS_FILE_OMITTED".into(),
                    message: "After creating the copy, upload the encrypted environment file and connect its age credential.".into(),
                    field_path: Some("spec.sops".into()),
                });
            }
            Ok(DeploymentDuplicateDraft {
                draft: DeploymentDraft {
                    name,
                    platform_id: source.platform_id,
                    description: source.description,
                    spec: source.spec.for_duplicate(),
                    tag_ids: source.tags.iter().map(|tag| tag.id).collect(),
                    duplicate_source: DuplicateSource {
                        resource_type: "Deployment".to_owned(),
                        resource_id: source.id,
                        resource_name: source.name,
                    },
                },
                warnings,
            })
        })
    }
}
pub(super) const AUTHORIZED_CTES: &str =
    super::super::authorization::workload_grants!(Deployment, 1);

pub(super) const PROJECTION: &str = r#"
d.id, d.name, d.description, d.platformid, d.createdat, d.createdbyactorid,
       d.status, d.controlstate, d.rowversion, d.adoptedcontainerid,
       workload_binding_status('Deployment',d.id,d.lastappliedbindings) AS binding_status,
       (COALESCE(d.spec->'ConfigFiles','[]'::jsonb) IS DISTINCT FROM d.lastappliedconfigfiles) AS files_pending,
       -- A failed first Start can leave a linked container without an applied definition.
       (d.lastappliedspec IS NULL OR (d.adoptedcontainerid IS NOT NULL AND c.dockercontainerid IS DISTINCT FROM d.adoptedcontainerid)
         OR COALESCE(d.adoptedname,c.name,d.name) <> d.name OR
         -- A successful check verifies a later switch from Local to tracking the
         -- original Docker tag. Editing the image invalidates that comparison.
         CASE WHEN d.adoptedcontainerid IS NOT NULL AND d.spec->'Image'->>'$type'='External'
                AND d.autoupdatestate_currentdigest IS NOT NULL
           THEN (d.spec - '{UpdateBehavior,ConfigFiles,Image}'::text[]) <>
                (d.lastappliedspec - '{UpdateBehavior,ConfigFiles,Image}'::text[])
           ELSE (d.spec - '{UpdateBehavior,ConfigFiles}'::text[] #- '{Image,ResolvedDigest}' #- '{Image,RedeployOnBuild}') <>
                (d.lastappliedspec - '{UpdateBehavior,ConfigFiles}'::text[] #- '{Image,ResolvedDigest}' #- '{Image,RedeployOnBuild}')
         END) AS spec_pending,
       CASE WHEN d.autoupdatestate_lastcheckedat = '-infinity'::timestamptz
            THEN TIMESTAMPTZ '0001-01-01 00:00:00+00'
            ELSE d.autoupdatestate_lastcheckedat END AS autoupdatestate_lastcheckedat,
       d.autoupdatestate_status,
       d.autoupdatestate_currentdigest, d.autoupdatestate_remotedigest,
       d.autoupdatestate_lasterror,
       CASE WHEN d.autoupdatestate_status='UpdateAvailable' AND d.spec->'Image'->>'$type'='External' AND
           CASE WHEN d.adoptedcontainerid IS NOT NULL THEN
                    c.dockercontainerid=d.adoptedcontainerid AND c.dockerimageid<>'' AND c.projectionstalesince IS NULL
                ELSE lower(split_part(d.spec->'Image'->>'ResolvedDigest','@',-1))=
                     lower(split_part(d.autoupdatestate_currentdigest,'@',-1)) END
           THEN d.autoupdatestate_imagedetails END AS autoupdatestate_imagedetails,
       p.status AS platform_status, p.name AS platform_name,
       CASE WHEN c.id IS NULL THEN '[]'::jsonb ELSE jsonb_build_array(jsonb_build_object('containerId',c.id,'dockerContainerId',c.dockercontainerid,'platformId',c.platformid,'nodeId',c.dockernodeid,'name',c.name,'service','','state',c.state,'available',(c.id IS NOT NULL AND c.projectionstalesince IS NULL AND (c.dockernodeid IS NULL OR EXISTS(SELECT 1 FROM swarmnoderuntimeprojectionstates ns WHERE ns.platformid=c.platformid AND ns.dockernodeid=c.dockernodeid AND NOT ns.isstale))),'stopRequestedAt',c.healthstoprequestedat,'observation',c.health)) END health_members,
       c.id AS container_id, c.dockercontainerid, c.dockerimageid,
       CASE WHEN c.projectionstalesince IS NULL AND c.state IN ('Running','Paused') THEN c.ports END published_ports,
       i.id AS image_id, i.name AS image_name,
       COALESCE(tags.value, '[]'::jsonb) AS tags,
       activity.value AS latest_activity,
       GREATEST(COALESCE(g.level_mask, 0), COALESCE(r.level_mask, 0)) AS permission_level,
       $2 AS permission_administrator,
       (COALESCE(g.specific_mask, 0) | COALESCE(r.specific_mask, 0)) AS permission_specific
FROM deployments d
JOIN platforms p ON p.id = d.platformid
LEFT JOIN global_permission g ON TRUE
LEFT JOIN resource_permissions r ON r.resourceid = d.id
LEFT JOIN LATERAL (
    SELECT container.*
    FROM containers container
    WHERE container.deploymentid = d.id AND container.platformid = d.platformid
    ORDER BY container.updated DESC, container.id DESC
    LIMIT 1
) c ON TRUE
LEFT JOIN images i ON i.id = COALESCE(
    c.imageid,
    CASE WHEN d.spec -> 'Image' ->> '$type' = 'Local'
              AND d.spec -> 'Image' ->> 'ImageId' ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
         THEN CAST(d.spec -> 'Image' ->> 'ImageId' AS uuid) END)
LEFT JOIN LATERAL (
    SELECT jsonb_agg(jsonb_build_object('id', tag.id, 'name', tag.name, 'color', tag.color)
                     ORDER BY tag.name, tag.id) AS value
    FROM resourcetags link
    JOIN tags tag ON tag.id = link.tagid
    WHERE link.resourcetype = 'Deployment' AND link.resourceid = d.id
) tags ON TRUE
LEFT JOIN LATERAL (
    SELECT jsonb_build_object(
        'id', event.id, 'resourceType', event.resourcetype, 'eventType', event.eventtype,
        'status', event.status, 'info', event.info::jsonb, 'createdAt', event.createdat) AS value
    FROM activityevents event
    WHERE event.resourceid = d.id AND event.resourcetype = 'Deployment'
      AND event.eventtype NOT IN ('DeploymentUpdated', 'DeploymentRenamed')
    ORDER BY event.createdat DESC, event.id DESC
    LIMIT 1
) activity ON TRUE
"#;

pub(super) async fn get_authorized(
    pool: &PgPool,
    actor_id: ActorId,
    administrator: bool,
    id: Uuid,
) -> Result<AuthorizedResource<citadel_deployments::Deployment>, DeploymentError> {
    // Read the authorized spec and its immutable revisions in one statement snapshot.
    // List projections must never fetch file contents.
    let query = format!(
        r#"{AUTHORIZED_CTES}
SELECT item.*, ARRAY(
    SELECT ROW(f.content, f.bindings)
    FROM jsonb_array_elements(item.spec->'ConfigFiles') WITH ORDINALITY AS file(entry, position)
    JOIN workloadconfigfiles f ON f.deploymentid=item.id AND f.id=(file.entry->>'revision')::uuid
    ORDER BY file.position
) AS revisions
FROM (
    SELECT d.spec, {PROJECTION}
    WHERE d.id=$3 AND ($2 OR GREATEST(COALESCE(g.level_mask,0),COALESCE(r.level_mask,0)) = ANY($4))
    LIMIT 1
) item"#
    );
    let row = sqlx::query(AssertSqlSafe(query.as_str()))
        .bind(actor_id.value())
        .bind(administrator)
        .bind(id)
        .bind(ReadDeployment::REQUIREMENT.level.accepted_database_levels())
        .fetch_optional(pool)
        .await
        .map_err(storage)?
        .ok_or(DeploymentError::NotFound)?;
    let revisions: Vec<(String, Json<Vec<FileBinding>>)> =
        row.try_get("revisions").map_err(storage)?;
    let mut result = map_deployment(row)?;
    if let Some(files) = &mut result.resource.spec.config_files {
        if revisions.len() != files.len() {
            return Err(storage(
                "Unknown configuration file revision for this workload.",
            ));
        }
        for (file, (content, Json(bindings))) in files.iter_mut().zip(revisions) {
            file.content = Some(content);
            file.bindings = (!bindings.is_empty()).then_some(bindings);
        }
    }
    Ok(result)
}

pub(super) async fn available_duplicate_name(
    pool: &PgPool,
    source: &str,
    platform_id: Uuid,
) -> Result<String, DeploymentError> {
    for attempt in 1..=100 {
        let suffix = if attempt == 1 {
            "copy".to_owned()
        } else {
            format!("copy-{attempt}")
        };
        let candidate = duplicate_name(source, &suffix);
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM deployments WHERE platformid=$1 AND name=$2)",
        )
        .bind(platform_id)
        .bind(&candidate)
        .fetch_one(pool)
        .await
        .map_err(storage)?;
        if !exists {
            return Ok(candidate);
        }
    }
    Ok(duplicate_name(
        source,
        &Uuid::now_v7().simple().to_string()[..8],
    ))
}

pub(super) fn duplicate_name(source: &str, suffix: &str) -> String {
    let suffix = format!("-{suffix}");
    let maximum = 64_usize.saturating_sub(suffix.len()).max(1);
    let mut source = source.chars().take(maximum).collect::<String>();
    source = source.trim_end_matches(['-', '_']).to_owned();
    if source.is_empty() {
        source = "resource".to_owned();
    }
    format!("{source}{suffix}")
}

pub(super) fn has_likely_host_bind(volumes: Option<&[String]>) -> bool {
    volumes.is_some_and(|volumes| {
        volumes.iter().any(|volume| {
            let volume = volume.trim();
            volume.starts_with('/')
                || volume
                    .split_once(':')
                    .is_some_and(|(source, _)| source.starts_with('.') || source.starts_with('~'))
        })
    })
}
