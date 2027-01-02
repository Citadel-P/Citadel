mod upcoming;
use chrono::{DateTime, Utc};
use citadel_instance::{
    InstanceError, ScheduleCatalogPolicy, ScheduleCount, ScheduleDefinition, SchedulePurpose,
    ScheduleReader, ScheduledRun,
};
use futures_util::future::BoxFuture;
use sqlx::{PgPool, Row, postgres::PgRow};
use uuid::Uuid;

use crate::persistence::postgres::backups::scheduling::BackupScheduleAccess;
pub struct PostgresSchedules {
    pool: PgPool,
    access: BackupScheduleAccess,
}
impl PostgresSchedules {
    pub fn new(pool: PgPool, access: BackupScheduleAccess) -> Self {
        Self { pool, access }
    }
}

fn storage(e: sqlx::Error) -> InstanceError {
    InstanceError::Storage(e.to_string())
}
// These projections share one result shape. Filtering and ordering stay inside one
// resource at a time so PostgreSQL can stop at the page limit on its primary key.
// Keep calendar timers armed through temporary pauses. Admission checks the
// live Platform at each tick, while the catalog excludes paused occurrences.
fn projection(
    kind: SchedulePurpose,
    service_accounts: bool,
    catalog: bool,
) -> std::borrow::Cow<'static, str> {
    use SchedulePurpose::*;
    match kind {
        Script => return format!("SELECT id, name, NULL::uuid, enabled AND scheduleenabled, schedulecron,
                          scheduletimezone, NULL::bigint, lastscheduledrunat, NULL::text,
                          CASE WHEN NOT {service_accounts} AND EXISTS
                                    (SELECT FROM actors a WHERE a.id=scripts.runasactorid AND a.type='ServiceAccount')
                               THEN 'Service Account paused. Choose a User or restore Custom access control.'
                               END,
                          {catalog} AND EXISTS (SELECT FROM platforms p WHERE p.id=(scripts.executor->>'agentId')::uuid AND p.status IN ('Disabled','Maintenance')) AS paused,
                          CASE WHEN enabled THEN 'Enabled' ELSE 'Disabled' END AS resourcestatus, timeoutseconds, executor->>'kind'='Automatic' AS automatic,
                          CASE WHEN currentrunid IS NOT NULL THEN
                            (SELECT status FROM scriptruns WHERE id=scripts.currentrunid AND trigger='Schedule'
                             AND status IN ('Queued','Running')) END AS activerunstatus
                   FROM scripts WHERE schedulecron IS NOT NULL").into(),
        // Personal workflows use the shared timer but remain private. Counts,
        // dashboards and catalog pages have no workflow-owner scope.
        Workflow => return format!("SELECT id, definition->>'name', NULL::uuid,
                           COALESCE((definition->>'enabled')::boolean,true),
                           definition->'schedule'->>'cron', definition->'schedule'->>'timeZone',
                           NULL::bigint,lastscheduledrunat,NULL::text,NULL::text,
                           false AS paused,NULL::text AS resourcestatus
                    FROM workflowdefinitions WHERE NOT {catalog} AND definition ? 'schedule'").into(),
        Backup => return format!("SELECT p.id, p.name, NULL::uuid, p.enabled, p.cron, COALESCE(p.timezone,'UTC'),
                          NULL::bigint, p.lastscheduledrunat, NULL::text,
                          CASE WHEN r.archivedat IS NOT NULL THEN 'The backup repository is archived.'
                               WHEN NOT {service_accounts} AND a.type='ServiceAccount' THEN 'Service Account paused. Choose a User or restore Custom access control.' END,
                          {catalog} AND EXISTS (SELECT FROM ({dependencies}) dep WHERE dep.status IN ('Disabled','Maintenance')) AS paused,
                          CASE WHEN p.enabled THEN 'Enabled' ELSE 'Disabled' END AS resourcestatus,
                          CASE WHEN p.currentrunid IS NOT NULL THEN
                            (SELECT status FROM backupruns WHERE id=p.currentrunid AND trigger='Schedule'
                             AND status IN ('Queued','Preparing','Running','ApplyingRetention','Processing')) END AS activerunstatus
                   FROM backuppolicies p JOIN backuprepositories r ON r.id=p.backuprepositoryid
                   JOIN actors a ON a.id=p.runasactorid
                   WHERE p.archivedat IS NULL AND p.cron IS NOT NULL", dependencies=include_str!("../backups/platform_dependencies.sql")).into(),
        Install => "SELECT singleton.id, 'Core and Agent installation'::text, NULL::uuid,
                           COALESCE((a.schedule->>'enabled')::boolean,false),
                           COALESCE(a.schedule->>'cron','0 3 * * *'), COALESCE(a.schedule->>'timeZone','UTC'),
                           NULL::bigint, a.lastscheduledminute, NULL::text, NULL::text, false AS paused, NULL::text AS resourcestatus
                    FROM (VALUES ('00000000-0000-0000-0000-000000000000'::uuid)) singleton(id)
                    LEFT JOIN agentupdatesettings a ON a.id=1",
        Release => "SELECT '00000000-0000-0000-0000-000000000000'::uuid, 'Core release checks'::text, NULL::uuid,
                           COALESCE(s.initializedat IS NOT NULL AND s.updatechecksenabled,false),
                           NULL::text, NULL::text, COALESCE(s.updatecheckintervalhours,6)::bigint*3600,
                           c.lastattempt, NULL::text, NULL::text, false AS paused, NULL::text AS resourcestatus
                    FROM (VALUES (1)) singleton(id)
                    LEFT JOIN instancesetupstates s ON s.id=singleton.id
                    LEFT JOIN instanceupdatechecks c ON c.id=singleton.id",
        Git => "SELECT r.id, r.name, NULL::uuid, r.syncmode='PullInterval', NULL::text, NULL::text,
                       COALESCE(r.syncintervalminutes,5)::bigint*60,
                       (SELECT greatest(min(due),now()) FROM git_schedule_branches b
                        WHERE b.id=r.id HAVING count(*)>0), NULL::text,
                       CASE WHEN r.controlstate<>'Idle' THEN 'Repository synchronization is busy.' END, false AS paused, r.status AS resourcestatus
                FROM gitrepositories r",
        DeploymentImages => "SELECT d.id, d.name, d.platformid, COALESCE(d.spec->>'UpdateBehavior' IN ('Notify','AutoDeploy'),false),
                                    NULL::text, NULL::text, NULL::bigint, NULL::timestamptz, NULL::text,
                                    CASE WHEN p.status IN ('Disabled','Maintenance') THEN NULL WHEN p.status='Offline' THEN 'Platform is offline.'
                                 WHEN p.status IS DISTINCT FROM 'Online' THEN 'Platform availability is unknown.'
                                         WHEN p.platformdescriptor->>'$type' IS DISTINCT FROM 'Docker' THEN 'Requires a standalone Docker platform.'
                                         WHEN d.spec->'Image'->>'$type' IS DISTINCT FROM 'External'
                                           OR (d.adoptedcontainerid IS NOT NULL AND NOT adopted_container_linked(d))
                                           OR (d.adoptedcontainerid IS NULL AND COALESCE(d.spec->'Image'->>'ResolvedDigest','')='')
                                           OR position('@' in COALESCE(d.spec->'Image'->>'ImageTag',''))>0
                                         THEN 'Requires a verifiable external image with a tracked tag.' END, COALESCE(p.status IN ('Disabled','Maintenance'),false) AS paused, d.status AS resourcestatus, p.status IN ('Online','Offline') AS actionable
                             FROM deployments d LEFT JOIN platforms p ON p.id=d.platformid",
        ServiceImages => "SELECT s.id, s.name, s.platformid, COALESCE(s.spec->>'UpdateBehavior' IN ('Notify','AutoDeploy'),false),
                                 NULL::text, NULL::text, NULL::bigint, NULL::timestamptz, NULL::text,
                                 CASE WHEN p.status IN ('Disabled','Maintenance') THEN NULL WHEN p.status='Offline' THEN 'Platform is offline.'
                                 WHEN p.status IS DISTINCT FROM 'Online' THEN 'Platform availability is unknown.'
                                      WHEN p.platformdescriptor->>'$type' IS DISTINCT FROM 'DockerSwarm' THEN 'Requires a Docker Swarm platform.'
                                      WHEN s.spec->'Image'->>'$type' IS DISTINCT FROM 'External'
                                        OR COALESCE(service_monitor_digest(s),'')='' OR s.spec->'Image'->>'ImageTag' IS NULL
                                        OR position('@' in COALESCE(s.spec->'Image'->>'ImageTag',''))>0
                                      THEN 'Requires a verifiable external image with a tracked tag.' END, COALESCE(p.status IN ('Disabled','Maintenance'),false) AS paused, s.health AS resourcestatus, p.status IN ('Online','Offline') AS actionable
                          FROM swarmservices s LEFT JOIN platforms p ON p.id=s.platformid",
        StackImages => "SELECT s.id, s.name, r.platformid, COALESCE(r.spec->>'UpdateBehavior' IN ('Notify','StackAutoDeploy','ServiceAutoDeploy'),false),
                               NULL::text, NULL::text, NULL::bigint, NULL::timestamptz, NULL::text,
                               CASE WHEN p.status IN ('Disabled','Maintenance') THEN NULL WHEN p.status='Offline' THEN 'Platform is offline.'
                                 WHEN p.status IS DISTINCT FROM 'Online' THEN 'Platform availability is unknown.'
                                    WHEN (s.lastappliedspec IS NULL AND s.importreference IS NULL) OR r.status NOT IN ('Healthy','Degraded') THEN 'Waiting for an active workload.'
                                    WHEN s.stacksource='Git' AND s.importreference IS NOT NULL AND NOT stack_import_git_matches(s.importreference,r.spec) THEN 'No reviewed Git revision is available.'
                                    WHEN COALESCE(r.spec->>'RegistryId','') IN ('','00000000-0000-0000-0000-000000000000')
                                    THEN 'A registry is required for image checks.' END, COALESCE(p.status IN ('Disabled','Maintenance'),false) AS paused, COALESCE(r.status,'Unknown') AS resourcestatus,
                               (p.status='Offline' OR (p.status='Online' AND r.status IN ('Healthy','Degraded'))) AS actionable
                        FROM stacks s LEFT JOIN stackreleases r ON r.id=s.currentstackreleaseid
                        LEFT JOIN platforms p ON p.id=r.platformid WHERE s.stacksource IN ('WebEditor','Git','Host')",
        StackGit => "SELECT s.id, s.name, r.platformid, COALESCE(r.spec->>'UpdateBehavior' IN ('Notify','StackAutoDeploy','ServiceAutoDeploy'),false),
                            NULL::text, NULL::text, NULL::bigint, NULL::timestamptz, NULL::text,
                            CASE WHEN COALESCE(r.spec->>'CommitSha','')<>'' THEN 'The stack is pinned to a commit.'
                                 WHEN s.importreference IS NOT NULL AND NOT stack_import_git_matches(s.importreference,r.spec) THEN 'No reviewed Git revision is available.'
                                 WHEN p.status IN ('Disabled','Maintenance') THEN NULL WHEN p.status='Offline' THEN 'Platform is offline.'
                                 WHEN p.status IS DISTINCT FROM 'Online' THEN 'Platform availability is unknown.'
                                 WHEN (s.lastappliedspec IS NULL AND s.importreference IS NULL) OR r.status NOT IN ('Healthy','Degraded') THEN 'Waiting for an active workload.' END, COALESCE(p.status IN ('Disabled','Maintenance'),false) AS paused, COALESCE(r.status,'Unknown') AS resourcestatus,
                            (COALESCE(r.spec->>'CommitSha','')='' AND p.status='Offline') AS actionable
                     FROM stacks s LEFT JOIN stackreleases r ON r.id=s.currentstackreleaseid
                     LEFT JOIN platforms p ON p.id=r.platformid WHERE s.stacksource='Git'",
        PlatformAvailability => "SELECT id,name,id,true,NULL::text,NULL::text,NULL::bigint,nexttransition,NULL::text,NULL::text,false AS paused,status AS resourcestatus FROM platforms WHERE nexttransition IS NOT NULL",
        PlatformSecurity => "SELECT p.id,p.name,p.id,p.workloadpolicy->>'mode'<>'Disabled',NULL::text,NULL::text,900::bigint,
               d.dueat,NULL::text,CASE WHEN p.status IN ('Disabled','Maintenance') THEN NULL WHEN p.status<>'Online' THEN 'Platform is offline.' WHEN d.dueat IS NULL THEN 'No eligible managed workloads.' END,
               COALESCE(p.status IN ('Disabled','Maintenance'),false) AS paused, p.status AS resourcestatus FROM platforms p LEFT JOIN LATERAL
               (SELECT min(dueat) AS dueat FROM workload_security_deadlines WHERE platformid=p.id) d ON true
               WHERE p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone','DockerSwarm')",
        Image => "SELECT i.id, i.name, i.platformid, true, NULL::text, NULL::text, NULL::bigint,
                         (SELECT greatest(d.due,now()) FROM inventory_image_deadlines d WHERE d.id=i.id), i.dockerimageid,
                         CASE WHEN p.status IN ('Disabled','Maintenance') THEN NULL WHEN p.status='Offline' THEN 'Platform is offline.'
                              WHEN p.status='Online' AND p.platformdescriptor->>'$type' NOT IN ('Docker','DockerStandalone')
                              THEN 'Requires a standalone Docker platform.' END,
                         COALESCE(p.status IN ('Disabled','Maintenance'),false) AS paused, CASE WHEN i.containers > 0 THEN 'In use' ELSE 'Unused' END AS resourcestatus
                  FROM images i JOIN platforms p ON p.id=i.platformid WHERE json_array_length(i.tags)>0",
    }.into()
}
fn definition(purpose: SchedulePurpose, row: PgRow) -> Result<ScheduleDefinition, InstanceError> {
    let blocker: Option<String> = row.try_get("blocker").map_err(storage)?;
    let paused = blocker.is_none() && row.try_get::<bool, _>("paused").map_err(storage)?;
    Ok(ScheduleDefinition {
        paused,
        purpose,
        resource_status: row.try_get("resourcestatus").map_err(storage)?,
        needs_attention: row.try_get("needsattention").map_err(storage)?,
        latest_run: match row
            .try_get::<Option<Uuid>, _>("latestrunid")
            .map_err(storage)?
        {
            Some(id) => Some(ScheduledRun {
                queued_at: row.try_get("lastqueued").map_err(storage)?,
                id,
                status: row.try_get("latestrunstatus").map_err(storage)?,
            }),
            None => None,
        },
        active_run_status: match purpose {
            SchedulePurpose::Script | SchedulePurpose::Backup => {
                row.try_get("activerunstatus").map_err(storage)?
            }
            _ => None,
        },
        script_automatic: purpose == SchedulePurpose::Script
            && row.try_get("automatic").map_err(storage)?,
        script_timeout_seconds: if purpose == SchedulePurpose::Script {
            Some(row.try_get("timeoutseconds").map_err(storage)?)
        } else {
            None
        },
        blocker: if paused {
            Some("Platform management is paused.".into())
        } else {
            blocker
        },
        docker_image_id: row.try_get("dockerimageid").map_err(storage)?,
        owner: row.try_get("ownerid").map_err(storage)?,
        name: row.try_get("name").map_err(storage)?,
        platform: row.try_get("platformid").map_err(storage)?,
        enabled: row.try_get("enabled").map_err(storage)?,
        cron: row.try_get("cron").map_err(storage)?,
        zone: row.try_get("zone").map_err(storage)?,
        seconds: purpose
            .fixed_interval()
            .or(row.try_get("seconds").map_err(storage)?),
        anchor: row.try_get("anchor").map_err(storage)?,
    })
}
const COLUMNS: &str =
    "(ownerid,name,platformid,enabled,cron,zone,seconds,anchor,dockerimageid,blocker)";
// Both the group count and the filtered page use this predicate.
fn attention(p: SchedulePurpose, policy: &ScheduleCatalogPolicy) -> String {
    use SchedulePurpose::*;
    if matches!(
        policy.blockers.get(&p),
        Some(citadel_instance::SchedulePolicyBlocker::Blocked(_))
    ) {
        return "enabled".into();
    }
    match p {
        Script => format!(
            "enabled AND (blocker IS NOT NULL OR (automatic AND {}) OR timeoutseconds < 1 OR timeoutseconds > {})",
            policy.automated_operations == Some(false),
            policy.max_script_timeout
        ),
        Backup | Image | PlatformSecurity => "enabled AND blocker IS NOT NULL".into(),
        DeploymentImages | ServiceImages | StackImages | StackGit => {
            "enabled AND blocker IS NOT NULL AND actionable IS TRUE".into()
        }
        Workflow | Git | Release | Install | PlatformAvailability => "false".into(),
    }
}
impl ScheduleReader for PostgresSchedules {
    fn counts<'a>(
        &'a self,
        search: &'a str,
        policy: &'a ScheduleCatalogPolicy,
    ) -> BoxFuture<'a, Result<Vec<ScheduleCount>, InstanceError>> {
        Box::pin(async move {
            // Count the same catalog membership as page(), without decoding definitions or calculating deadlines.
            let filter = if search.is_empty() {
                ""
            } else {
                " WHERE strpos(lower(name),lower($1)) > 0"
            };
            let service_accounts = self.access.service_accounts_enabled().await;
            let branches = SchedulePurpose::ALL.map(|purpose| format!(
                "SELECT '{}' AS purpose, count(*) AS total, count(*) FILTER (WHERE {}) AS attention FROM ({}) AS schedule{COLUMNS}{filter} HAVING count(*) > 0",
                purpose.name(), attention(purpose,policy), projection(purpose, service_accounts, true)
            ));
            let sql = branches.join(" UNION ALL ");
            let mut query =
                sqlx::query_as::<_, (String, i64, i64)>(sqlx::AssertSqlSafe(sql.as_str()));
            if !search.is_empty() {
                query = query.bind(search);
            }
            let rows = query.fetch_all(&self.pool).await.map_err(storage)?;
            Ok(rows
                .into_iter()
                .map(|(purpose, total, attention)| ScheduleCount {
                    purpose: SchedulePurpose::parse(&purpose).expect("catalog purpose"),
                    total,
                    attention,
                })
                .collect())
        })
    }
    fn page<'a>(
        &'a self,
        purposes: &'a [SchedulePurpose],
        search: &'a str,
        offset: i64,
        limit: i64,
        policy: &'a ScheduleCatalogPolicy,
    ) -> BoxFuture<'a, Result<Vec<ScheduleDefinition>, InstanceError>> {
        Box::pin(async move {
            if purposes.is_empty() {
                return Ok(Vec::new());
            }
            let name_filter = if search.is_empty() {
                ""
            } else {
                " AND strpos(lower(name),lower($3)) > 0"
            };
            let mut branches = Vec::new();
            let mut runs = Vec::new();
            let service_accounts = (purposes.contains(&SchedulePurpose::Backup)
                || purposes.contains(&SchedulePurpose::Script))
                && self.access.service_accounts_enabled().await;
            for &p in purposes {
                let blocker = attention(p, policy);
                let filter = if policy.attention_only {
                    blocker.as_str()
                } else {
                    "true"
                };
                let script_fields = if p == SchedulePurpose::Script {
                    "automatic,timeoutseconds"
                } else {
                    "false AS automatic,NULL::integer AS timeoutseconds"
                };
                let status = if matches!(p, SchedulePurpose::Script | SchedulePurpose::Backup) {
                    "activerunstatus"
                } else {
                    "NULL::text"
                };
                let base = projection(p, service_accounts, true);
                let purpose = p.name();
                let purpose_order = p as i32;
                branches.push(format!("SELECT {purpose_order} AS purposeorder, '{purpose}'::text AS purpose, ownerid,name,platformid,enabled,cron,zone,seconds,anchor,dockerimageid,blocker,paused,resourcestatus,
                    ({blocker}) AS needsattention,{script_fields},{status} AS activerunstatus
                    FROM ({base}) AS schedule{COLUMNS} WHERE ({filter}){name_filter}"));
                let source = match p {
                    SchedulePurpose::Script => Some(("scriptruns", "scriptid")),
                    SchedulePurpose::Backup => Some(("backupruns", "backuppolicyid")),
                    _ => None,
                };
                if let Some((table, owner)) = source {
                    runs.push(format!("(SELECT id,status,queuedat FROM {table} WHERE page.purpose='{purpose}' AND {owner}=page.ownerid AND trigger='Schedule'
                        ORDER BY queuedat DESC,id DESC LIMIT 1)"));
                }
            }
            let pages = branches.join(" UNION ALL ");
            let page = format!(
                "SELECT * FROM ({pages}) schedules ORDER BY purposeorder,ownerid LIMIT $1 OFFSET $2"
            );
            // Fetch outcomes only for the visible page. Worker discovery never reads run history.
            let sql = if runs.is_empty() {
                format!(
                    "SELECT page.*, NULL::uuid AS latestrunid, NULL::text AS latestrunstatus FROM ({page}) page ORDER BY purposeorder,ownerid"
                )
            } else {
                let runs = runs.join(" UNION ALL ");
                format!("SELECT page.*, run.id AS latestrunid, run.status AS latestrunstatus, run.queuedat AS lastqueued
                    FROM ({page}) page LEFT JOIN LATERAL ({runs}) run ON true ORDER BY purposeorder,ownerid")
            };
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
                .bind(limit.clamp(1, 200))
                .bind(offset.max(0));
            if !search.is_empty() {
                query = query.bind(search);
            }
            query
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(|row| {
                    let purpose = SchedulePurpose::parse(row.try_get("purpose").map_err(storage)?)
                        .expect("catalog purpose");
                    let mut row = definition(purpose, row)?;
                    row.apply_script_placement(policy.automated_operations);
                    Ok(row)
                })
                .collect()
        })
    }
    fn upcoming<'a>(
        &'a self,
        tags: &'a [String],
        limit: usize,
        now: DateTime<Utc>,
        fixed: std::collections::BTreeMap<SchedulePurpose, DateTime<Utc>>,
        policy: &'a ScheduleCatalogPolicy,
    ) -> BoxFuture<'a, Result<Vec<ScheduleDefinition>, InstanceError>> {
        Box::pin(upcoming::read(self, tags, limit, now, fixed, policy))
    }
    fn discover(
        &self,
        p: SchedulePurpose,
        after: Option<Uuid>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<ScheduleDefinition>, InstanceError>> {
        Box::pin(async move {
            let base = projection(
                p,
                matches!(p, SchedulePurpose::Backup | SchedulePurpose::Script)
                    && self.access.service_accounts_enabled().await,
                false,
            );
            let (op, lower) = after.map_or((">=", Uuid::nil()), |id| (">", id));
            let sql = format!("SELECT *, false AS needsattention, NULL::uuid AS latestrunid, NULL::text AS latestrunstatus
                FROM ({base}) AS schedule{COLUMNS} WHERE ownerid {op} $1 ORDER BY ownerid LIMIT $2");
            sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
                .bind(lower)
                .bind(limit.clamp(1, 129))
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(|row| definition(p, row))
                .collect()
        })
    }
    fn one(
        &self,
        p: SchedulePurpose,
        owner: Uuid,
    ) -> BoxFuture<'_, Result<Option<ScheduleDefinition>, InstanceError>> {
        Box::pin(async move {
            let base = projection(
                p,
                matches!(p, SchedulePurpose::Backup | SchedulePurpose::Script)
                    && self.access.service_accounts_enabled().await,
                false,
            );
            let query = format!(
                "SELECT *, false AS needsattention, NULL::uuid AS latestrunid, NULL::text AS latestrunstatus FROM ({base}) AS schedule{COLUMNS} WHERE ownerid=$1"
            );
            sqlx::query(sqlx::AssertSqlSafe(query.as_str()))
                .bind(owner)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .map(|row| definition(p, row))
                .transpose()
        })
    }
    fn batch_deadline(
        &self,
        purpose: SchedulePurpose,
    ) -> BoxFuture<'_, Result<Option<DateTime<Utc>>, InstanceError>> {
        Box::pin(async move {
            let query = match purpose {
                SchedulePurpose::Git => {
                    "SELECT greatest(due,now()) FROM git_schedule_branches ORDER BY due LIMIT 1"
                }
                SchedulePurpose::PlatformAvailability => {
                    "SELECT greatest(nexttransition,now()) FROM platforms WHERE nexttransition IS NOT NULL ORDER BY nexttransition LIMIT 1"
                }
                SchedulePurpose::PlatformSecurity => {
                    "SELECT greatest(dueat,now()) FROM workload_security_deadlines ORDER BY dueat LIMIT 1"
                }
                SchedulePurpose::Image => {
                    "SELECT greatest(CASE WHEN i.checkregistrygeneration<g.generation THEN '-infinity'::timestamptz ELSE i.nextupdatecheck END,now()) FROM images i JOIN platforms p ON p.id=i.platformid CROSS JOIN imageupdateregistrygeneration g WHERE i.controlstate='Idle' AND json_array_length(i.tags)>0 AND p.status='Online' AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone') ORDER BY i.checkregistrygeneration,i.nextupdatecheck LIMIT 1"
                }
                _ => {
                    return Err(InstanceError::Validation(
                        "Expected a batch schedule".into(),
                    ));
                }
            };
            sqlx::query_scalar(query)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)
        })
    }
}
