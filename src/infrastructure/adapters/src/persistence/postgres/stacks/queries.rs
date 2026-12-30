use super::*;
use citadel_primitives::AuthorizedResource;

pub(super) const AUTHORIZED_CTES: &str = super::super::authorization::workload_grants!(Stack, 2);

macro_rules! stack_projection {
    ($release_fields:literal, $with_activity:literal) => { concat!(
    r#"
SELECT s.id,s.name,s.description,s.stacksource,s.stackupdatestate,s.driftpolicy,
       s.createdat,s.createdbyactorid,s.controlstate,s.currentstackreleaseid,s.rowversion,s.lastappliedgitcommitsha,
       workload_binding_status('Stack',s.id,s.lastappliedbindings) AS binding_status,
       (h.problem IS NOT NULL OR COALESCE(cardinality(h.changedfiles),0)>0 OR s.mixedfiles OR (s.importreference IS NULL AND r.spec->>'FileSetId' IS DISTINCT FROM s.lastappliedfilesetid::text)) files_pending,
       s.lastappliedspec IS NOT NULL AS has_applied,
       (r.spec ? 'Sops' AND r.spec #>> '{Sops,CredentialId}' IS NULL) AS needs_sops_credential,
       CASE WHEN stack_import_git_matches(s.importreference,r.spec)
       THEN s.importreference ELSE s.importreference - 'git' END AS importreference,
       r.spec->>'ProjectName' desired_project,
       CASE WHEN s.lastappliedspec IS NOT NULL THEN COALESCE(s.lastappliedspec->>'ProjectName', (
           SELECT min(n.namespace) FROM stackswarmnamespacereservations n
           WHERE n.stackid=s.id AND n.platformid=r.platformid AND n.applyingreleaseid IS NULL
           HAVING count(*)=1
       )) END applied_project,
       -- Only a successful full Apply acknowledges the saved definition.
       -- Inventory may report healthy services even after a failed or scoped Apply.
       CASE WHEN s.importreference IS NOT NULL
            THEN s.importreference->>'definition' IS DISTINCT FROM stack_import_definition(r.spec)
            ELSE (s.lastappliedspec IS NULL OR
         (r.spec - '{UpdateBehavior,Webhook,WatchPaths,FileSetId,ProjectName,BuildImageBindings}'::text[]) <>
         (s.lastappliedspec - '{UpdateBehavior,Webhook,WatchPaths,FileSetId,ProjectName,BuildImageBindings}'::text[])
         -- Compare build selections independently of service-only provenance updates.
         OR ARRAY(SELECT ARRAY[b->>'ServiceName',b->>'BuildProjectId']
                  FROM jsonb_array_elements(r.spec->'BuildImageBindings') b ORDER BY 1)
         <> ARRAY(SELECT ARRAY[b->>'ServiceName',b->>'BuildProjectId']
                  FROM jsonb_array_elements(s.lastappliedspec->'BuildImageBindings') b ORDER BY 1)
       ) END AS spec_pending,
       EXISTS(SELECT 1 FROM resourcecopies c WHERE c.destinationid=s.id AND c.status='Succeeded') has_copied_storage,
       r.platformid,r.status release_status,r.version,"#,
    $release_fields,
    r#",
       p.status platform_status,p.name platform_name,p.platformdescriptor,
       CASE WHEN s.healthappliedplatformid=r.platformid AND r.status<>'Created'
         AND p.platformdescriptor->>'$type' IS DISTINCT FROM 'DockerSwarm' AND s.healthappliedspec->>'$type'='WebEditor' THEN s.healthappliedspec END health_applied_spec,
       COALESCE((SELECT jsonb_agg(jsonb_build_object('service',sp.dockerserviceid,'mode',sp.mode,'desired',sp.desiredtaskcount,'running',sp.runningtaskcount,'stale',sp.isstale,'updateState',sp.updatestate,'ownership',sp.ownership,'stackServiceCount',sp.labels->>'com.citadel.stack-service-count','releaseId',sp.labels->>'com.citadel.release-id'))
        FROM swarmserviceprojections sp WHERE sp.platformid=r.platformid AND sp.stackid=s.id), '[]'::jsonb) health_services,
       CASE WHEN p.platformdescriptor->>'$type'='DockerSwarm' THEN COALESCE(("#,
    include_str!("../swarm_health_members.sql"),
    include_str!("../swarm_health_tasks.sql"),
    r#"task.platformid=r.platformid AND EXISTS(SELECT 1 FROM swarmserviceprojections sp WHERE sp.platformid=task.platformid AND sp.dockerserviceid=task.dockerserviceid AND sp.stackid=s.id AND sp.ownership<>'OwnershipConflict')
"#,
    include_str!("../swarm_health_container.sql"),
    r#"), '[]'::jsonb)
        ELSE COALESCE((SELECT jsonb_agg(jsonb_build_object('containerId',c.id,'dockerContainerId',c.dockercontainerid,'platformId',c.platformid,'nodeId',c.dockernodeid,'name',c.name,'service',COALESCE(c.composeservicename,''),'state',c.state,'available',(c.id IS NOT NULL AND c.projectionstalesince IS NULL AND (c.dockernodeid IS NULL OR EXISTS(SELECT 1 FROM swarmnoderuntimeprojectionstates ns WHERE ns.platformid=c.platformid AND ns.dockernodeid=c.dockernodeid AND NOT ns.isstale))),'stopRequestedAt',c.healthstoprequestedat,'observation',c.health) ORDER BY c.id) FROM containers c
        WHERE c.platformid=r.platformid AND c.stackid=s.id AND NOT c.isswarmtask), '[]'::jsonb) END health_members,

       COALESCE(tags.value,'[]'::jsonb) tags,
       activity.value latest_activity,
       $2::boolean permission_administrator, GREATEST(COALESCE(g.level_mask,0),COALESCE(rp.level_mask,0)) permission_level,
       (COALESCE(g.specific_mask,0)|COALESCE(rp.specific_mask,0)) permission_specific
FROM stacks s
JOIN stackreleases r ON r.id=s.currentstackreleaseid
JOIN platforms p ON p.id=r.platformid
LEFT JOIN stackhostsources h ON h.stackid=s.id
LEFT JOIN global_permission g ON TRUE
LEFT JOIN resource_permissions rp ON rp.resourceid=s.id
LEFT JOIN LATERAL (
  SELECT jsonb_agg(jsonb_build_object('id',t.id,'name',t.name,'color',t.color) ORDER BY t.name,t.id) value
  FROM resourcetags rt JOIN tags t ON t.id=rt.tagid
  WHERE rt.resourcetype='Stack' AND rt.resourceid=s.id
) tags ON TRUE
LEFT JOIN LATERAL (
  SELECT jsonb_build_object('id',a.id,'resourceType',a.resourcetype,'eventType',a.eventtype,
    'status',a.status,'info',a.info::jsonb,'createdAt',a.createdat) value
  FROM activityevents a WHERE "#, $with_activity, r#" AND a.resourceid=s.id AND a.resourcetype='Stack'
    AND a.eventtype NOT IN ('StackUpdated','StackRenamed')
  ORDER BY a.createdat DESC,a.id DESC LIMIT 1
) activity ON TRUE
"#
) };
}
pub(super) const PROJECTION: &str = stack_projection!(
    r#"CASE WHEN h.stackid IS NOT NULL THEN r.spec || jsonb_build_object('SourceProblem',h.problem,
      'NeedsContainerReview',EXISTS(SELECT FROM containers c WHERE c.platformid=r.platformid AND c.stack=h.project
          AND c.stackid IS DISTINCT FROM s.id),
      'ChangedFiles',h.changedfiles,'Applied',s.lastappliedspec IS NOT NULL) ELSE r.spec END spec,r.source,r.resourcebindings,NULL::jsonb catalog_git,
    CASE WHEN s.stacksource='Git' AND s.lastappliedspec <> r.spec
         THEN jsonb_build_object('ProjectName',r.spec->'ProjectName') || (s.lastappliedspec - 'Webhook') END git_drift_spec,
    CASE WHEN r.status='Created' AND s.stacksource<>'Host' THEN NULL
    WHEN p.platformdescriptor->>'$type'='DockerSwarm' AND EXISTS (
        SELECT 1 FROM swarmserviceprojections sp WHERE sp.platformid=r.platformid AND sp.stackid=s.id
    ) THEN (
        SELECT jsonb_agg(jsonb_build_object('service',sp.name,'swarm',sp.ports) ORDER BY sp.name)
        FROM swarmserviceprojections sp WHERE sp.platformid=r.platformid AND sp.stackid=s.id
          AND NOT sp.isstale AND sp.ownership='CitadelStack' AND sp.ports <> '[]'::jsonb
    ) ELSE (
        SELECT jsonb_agg(jsonb_build_object('service',COALESCE(NULLIF(c.composeservicename,''),c.name),'container',c.ports)
            ORDER BY c.composeservicename,c.id)
        FROM containers c WHERE c.platformid=r.platformid AND c.stackid=s.id AND NOT c.isswarmtask
          AND c.projectionstalesince IS NULL AND c.state IN ('Running','Paused')
          AND (c.dockernodeid IS NULL OR EXISTS (SELECT 1 FROM swarmnoderuntimeprojectionstates ns
              WHERE ns.platformid=c.platformid AND ns.dockernodeid=c.dockernodeid AND NOT ns.isstale))
    ) END published_ports"#,
    true
);
const CATALOG: &str = stack_projection!(
    r#"NULL::jsonb spec,NULL::jsonb source,NULL::jsonb resourcebindings,NULL::jsonb published_ports,NULL::jsonb git_drift_spec,
    CASE WHEN s.stacksource='Git' THEN jsonb_build_object(
        'gitRepositoryName',r.source->>'GitRepositoryName',
        'branch',CASE WHEN s.importreference IS NOT NULL THEN r.spec->>'Branch' ELSE r.source->>'Branch' END,
        'isPinned',COALESCE(btrim(r.spec->>'CommitSha'),'')<>'',
        'hasMatchingAppliedCommit',COALESCE(r.source->>'SourceType'='Git'
          AND pg_input_is_valid(r.source->>'GitRepositoryId','uuid') AND pg_input_is_valid(r.spec->>'GitRepoId','uuid')
          AND translate(lower(r.source->>'GitRepositoryId'),'{}-','')=translate(lower(r.spec->>'GitRepoId'),'{}-','')
          AND r.source->>'Branch'=r.spec->>'Branch' AND btrim(r.source->>'ResolvedCommitSha')<>'', false))
    END catalog_git"#,
    false
);
impl PostgresStackRepository {
    pub(super) fn list_authorized_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        filter: &'a StackFilter,
    ) -> BoxFuture<'a, Result<Vec<AuthorizedResource<citadel_stacks::Stack>>, StackError>> {
        Box::pin(async move {
            const FILTER: &str = r#"WHERE ($2 OR GREATEST(COALESCE(g.level_mask,0),COALESCE(rp.level_mask,0)) >= 1)
  AND ($3::uuid IS NULL OR r.platformid=$3)
  AND ($5::uuid[] IS NULL OR s.id=ANY($5))
  AND ($6::text[] IS NULL OR s.id IN (SELECT c.stackid FROM containers c WHERE c.platformid=$3 AND c.dockercontainerid=ANY($6)
     UNION ALL SELECT sp.stackid FROM swarmtaskprojections t JOIN swarmserviceprojections sp USING(platformid,dockerserviceid)
       WHERE t.platformid=$3 AND t.dockercontainerid=ANY($6))
       OR EXISTS (SELECT 1 FROM unnest($6) changed(id)
          WHERE NOT EXISTS (SELECT 1 FROM containers c WHERE c.platformid=$3 AND c.dockercontainerid=changed.id)
          AND NOT EXISTS (SELECT 1 FROM swarmtaskprojections t WHERE t.platformid=$3 AND t.dockercontainerid=changed.id)))
  AND NOT EXISTS (SELECT 1 FROM unnest($4::text[]) requested(name) WHERE NOT EXISTS (
    SELECT 1 FROM resourcetags link JOIN tags tag ON tag.id=link.tagid
    WHERE link.resourcetype='Stack' AND link.resourceid=s.id
      AND tag.normalizedname=lower(requested.name)))"#;
            const ORDER: &str = "s.createdat DESC, s.name, s.id";
            // Bound authorized keys before projecting activity, tags and runtime observations.
            let projection = if filter.catalog { CATALOG } else { PROJECTION };
            let sql = if filter.limit.is_some() {
                format!(
                    r#"{AUTHORIZED_CTES}, page AS MATERIALIZED (
                    SELECT s.id FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
                    LEFT JOIN global_permission g ON TRUE
                    LEFT JOIN resource_permissions rp ON rp.resourceid=s.id
                    {FILTER} ORDER BY {ORDER} LIMIT $7
                )
                SELECT item.* FROM page CROSS JOIN LATERAL (
                    {projection} WHERE s.id=page.id LIMIT 1
                ) item ORDER BY item.createdat DESC,item.name,item.id"#
                )
            } else {
                format!("{AUTHORIZED_CTES}{projection} {FILTER} ORDER BY {ORDER} LIMIT $7")
            };
            sqlx::query(AssertSqlSafe(sql))
                .bind(actor.value())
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
                .map(|row| map_stack(self.protector.as_deref(), row))
                .collect()
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn get_authorized_impl(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        Box::pin(async move {
            get_authorized(
                self.protector.as_deref(),
                &self.pool,
                actor,
                administrator,
                id,
            )
            .await
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn releases_impl(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<StackRelease>, StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor,
                administrator,
                id,
                policy::ViewStackReleases::REQUIREMENT,
            )
            .await?;
            // The current release row doubles as the editable draft. Only a
            // successful full Apply records the deployed spec for this version.
            let rows = sqlx::query(AssertSqlSafe(format!(
                r#"{RELEASE_HISTORY}
                SELECT r.*, p.status platform_status, p.name platform_name,
                       a.type actor_type, COALESCE(u.name,sa.name,t.name,'Unknown') actor_name
                FROM history r JOIN platforms p ON p.id=r.platformid
                JOIN actors a ON a.id=r.createdbyactorid
                LEFT JOIN users u ON u.actorid=a.id
                LEFT JOIN serviceaccounts sa ON sa.actorid=a.id
                LEFT JOIN teams t ON t.actorid=a.id
                ORDER BY r.is_current DESC,r.createdat DESC,r.id DESC"#
            )))
            .bind(id)
            .fetch_all(&mut *tx)
            .await
            .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            rows.into_iter()
                .map(|row| map_release(self.protector.as_deref(), row))
                .collect()
        })
    }
}

pub(super) async fn get_authorized(
    key: Protector<'_>,
    pool: &PgPool,
    actor: ActorId,
    administrator: bool,
    id: Uuid,
) -> Result<AuthorizedResource<citadel_stacks::Stack>, StackError> {
    let sql = format!(
        r#"{AUTHORIZED_CTES}{PROJECTION} WHERE s.id=$3 AND ($2 OR GREATEST(COALESCE(g.level_mask,0),COALESCE(rp.level_mask,0)) >= {READ})"#
    );
    sqlx::query(AssertSqlSafe(sql))
        .bind(actor.value())
        .bind(administrator)
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(storage)?
        .map(|row| map_stack(key, row))
        .transpose()?
        .ok_or(StackError::NotFound)
}
pub(super) async fn ensure_name_available(
    tx: &mut Transaction<'_, Postgres>,
    name: &str,
    exclude: Option<Uuid>,
) -> Result<(), StackError> {
    let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM stacks WHERE lower(name)=lower($1) AND ($2::uuid IS NULL OR id<>$2))").bind(name).bind(exclude).fetch_one(&mut **tx).await.map_err(storage)?;
    if exists {
        Err(StackError::Conflict(
            "A Stack with this name already exists.".to_owned(),
        ))
    } else {
        Ok(())
    }
}

pub(super) const RELEASE_HISTORY: &str = r#"WITH history AS (
                    SELECT DISTINCT ON (r.version)
                        r.id, r.stackid, r.version, r.status, r.source, r.resourcebindings,
                        r.createdat, r.createdbyactorid, r.id=current.id AS is_current,
                        CASE WHEN r.id=current.id THEN s.healthappliedspec ELSE r.spec END AS spec,
                        CASE WHEN r.id=current.id THEN s.healthappliedplatformid ELSE r.platformid END AS platformid
                    FROM stacks s
                    JOIN stackreleases current ON current.id=s.currentstackreleaseid
                    JOIN stackreleases r ON r.stackid=s.id
                    WHERE s.id=$1 AND (
                        (r.id=current.id AND s.healthappliedspec IS NOT NULL)
                        OR (r.version<>current.version AND r.status='Healthy'
                            AND (s.stacksource<>'Host' OR r.spec->>'Applied'='true'))
                    )
                    ORDER BY r.version,r.createdat,r.id
                )"#;
