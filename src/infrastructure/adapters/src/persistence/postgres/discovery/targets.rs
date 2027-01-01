use super::super::authorization::workload_grants;
use super::lookup::storage;
use citadel_discovery::lookup::targets::{Target, TargetKind, TargetQuery};
use citadel_discovery::{LookupCaller, LookupError};
use citadel_primitives::PermissionLevel as Level;
use citadel_primitives::SpecificPermission;
use sqlx::{AssertSqlSafe, PgPool, Row, types::Json};
use uuid::Uuid;

pub(super) async fn read(
    pool: &PgPool,
    caller: &LookupCaller,
    q: &TargetQuery,
) -> Result<Vec<Target>, LookupError> {
    q.validate()?;
    use TargetKind::*;
    // Fragments below are closed over the enum. Only executable targets are
    // exposed, including for ID resolution, before ordering and pagination.
    let (table, grants, levels, condition) = match q.kind {
        Platform => ("platforms", workload_grants!(Platform, 0), 6, "true"),
        ContainerAction => (
            "containers",
            workload_grants!(Platform, 0),
            6,
            "NOT r.issystem AND NOT r.isswarmtask",
        ),
        DeploymentAction => (
            "deployments",
            workload_grants!(Deployment, 1),
            Level::Write as i32,
            "p.platformdescriptor->>'$type'='Docker'",
        ),
        Deployment => (
            "deployments",
            workload_grants!(Deployment, 1),
            7,
            "r.adoptedcontainerid IS NULL",
        ),
        StackAction => (
            "stacks",
            workload_grants!(Stack, 2),
            4,
            "p.platformdescriptor->>'$type'='Docker' AND r.lastappliedspec IS NOT NULL",
        ),
        Script => ("scripts", workload_grants!(Script, 13), 4, "r.enabled"),
        Build => (
            "buildprojects",
            workload_grants!(Build, 18),
            7,
            "r.enabled AND r.archivedat IS NULL",
        ),
        GitSync => (
            "gitrepositories",
            workload_grants!(GitRepository, 4),
            4,
            "true",
        ),
    };
    let scoped = matches!(
        q.kind,
        Deployment | DeploymentAction | StackAction | ContainerAction
    );
    let join = match q.kind {
        StackAction => {
            "JOIN stackreleases sr ON sr.id=r.currentstackreleaseid AND sr.stackid=r.id
                        JOIN platforms p ON p.id=sr.platformid"
        }
        _ if scoped => "JOIN platforms p ON p.id=r.platformid",
        _ => "",
    };
    // Keep latest-run probes in the SELECT projection, after authorization and
    // pagination. The covering indexes order by queuedat and break ties by id.
    let observation = match q.kind {
        Script => "(SELECT ROW(status,finishedat) FROM scriptruns WHERE scriptid=r.id
                    ORDER BY queuedat DESC,id DESC LIMIT 1)",
        Build => "(SELECT ROW(status,completedat) FROM buildruns WHERE buildprojectid=r.id
                   ORDER BY queuedat DESC,id DESC LIMIT 1)",
        GitSync => "(SELECT ROW(status,lastsyncedat) FROM gitrepositoryrefs
                     WHERE gitrepositoryid=r.id AND branch=r.defaultbranch)",
        Platform => "ROW(r.status,NULL::timestamptz)",
        ContainerAction => "ROW(CASE WHEN p.status='Online' AND r.projectionstalesince IS NULL
                                    THEN r.state ELSE 'Unknown' END,NULL::timestamptz)",
        StackAction => "ROW(CASE WHEN p.status='Online' THEN sr.status ELSE 'Unknown' END,NULL::timestamptz)",
        // A paused deployment is stored as Pending. Only refine it when the
        // latest inventory observation confirms the pause.
        Deployment | DeploymentAction => "ROW(CASE WHEN p.status<>'Online' THEN 'Unknown'
            WHEN r.status='Pending' AND (SELECT projectionstalesince IS NULL AND lower(state)='paused'
                FROM containers WHERE deploymentid=r.id AND platformid=r.platformid
                ORDER BY updated DESC,id DESC LIMIT 1) THEN 'Paused'
            ELSE r.status END,NULL::timestamptz)",
    };
    let platform = if scoped {
        "p.id,p.name"
    } else {
        "NULL::uuid,NULL::text"
    };
    let subject = if matches!(q.kind, ContainerAction) {
        "p.id"
    } else {
        "r.id"
    };
    let scope = if scoped {
        "($5::uuid IS NULL OR p.id=$5)"
    } else {
        "$5::uuid IS NULL"
    };
    let apply = if matches!(q.kind, Build | Deployment) {
        SpecificPermission::Apply as i32
    } else {
        0
    };
    let extra = match q.kind {
        GitSync => "r.defaultbranch,NULL::text,NULL::jsonb,NULL::text[]",
        Build => "NULL::text,r.builderkind,NULL::jsonb,NULL::text[]",
        Script if !q.references.is_empty() => {
            "NULL::text,NULL::text,r.contract,ARRAY(SELECT key FROM jsonb_object_keys(r.contract->'inputs') AS key WHERE r.defaultargsjson ? key ORDER BY key)"
        }
        _ => "NULL::text,NULL::text,NULL::jsonb,NULL::text[]",
    };
    let ids: Vec<Uuid> = q.references.iter().filter_map(|s| s.parse().ok()).collect();
    let by_id = !ids.is_empty() && ids.len() == q.references.len();
    let filter = if by_id {
        "r.id=ANY($6::uuid[])"
    } else if q.references.is_empty() {
        "strpos(lower(r.name),lower($6))>0"
    } else if scoped {
        "(r.id::text=ANY($6::text[]) OR r.name=ANY($6) OR r.name||' · '||p.name=ANY($6))"
    } else if matches!(q.kind, GitSync) {
        "(r.id::text=ANY($6::text[]) OR r.name=ANY($6) OR r.name||' · '||r.defaultbranch=ANY($6))"
    } else {
        "(r.id::text=ANY($6::text[]) OR r.name=ANY($6))"
    };
    let sql = format!(
        "{grants}
         SELECT r.id,r.name,{platform},{extra},{observation} FROM {table} r {join}
         CROSS JOIN global_permission g LEFT JOIN resource_permissions d ON d.resourceid={subject}
         WHERE {condition} AND {scope} AND {filter}
           AND ($2 OR ((greatest(g.level_mask,d.level_mask) & $3)<>0
             AND (g.specific_mask | coalesce(d.specific_mask,0)) & $4=$4))
         ORDER BY lower(r.name),r.id LIMIT $7 OFFSET $8"
    );
    let query = sqlx::query(AssertSqlSafe(sql.as_str()))
        .bind(caller.actor_id.value())
        .bind(caller.administrator)
        .bind(levels)
        .bind(apply)
        .bind(q.platform_id);
    let query = if by_id {
        query.bind(ids)
    } else if q.references.is_empty() {
        query.bind(&q.search)
    } else {
        query.bind(&q.references)
    };
    const MAX_MATCHES: usize = TargetQuery::MAX_REFERENCES * 2;
    let limit = if q.references.is_empty() {
        TargetQuery::PAGE + 1
    } else {
        MAX_MATCHES as i64 + 1
    };
    let rows = query
        .bind(limit)
        .bind(i64::from(q.offset))
        .fetch_all(pool)
        .await
        .map_err(storage)?;
    if rows.len() > MAX_MATCHES {
        return Err(LookupError::Validation(
            "Too many matching names. Use resource IDs.".into(),
        ));
    }
    rows.into_iter()
        .map(|r| {
            let (status, status_at) = r
                .try_get::<Option<(String, Option<chrono::DateTime<chrono::Utc>>)>, _>(8)
                .map_err(storage)?
                .unzip();
            Ok(Target {
                status,
                status_at: status_at.flatten(),
                id: r.try_get(0).map_err(storage)?,
                name: r.try_get(1).map_err(storage)?,
                platform_id: r.try_get(2).map_err(storage)?,
                platform_name: r.try_get(3).map_err(storage)?,
                default_branch: r.try_get(4).map_err(storage)?,
                builder_kind: r.try_get(5).map_err(storage)?,
                contract: r
                    .try_get::<Option<Json<citadel_scripts::ScriptContract>>, _>(6)
                    .map_err(storage)?
                    .map(|v| v.0),
                defaults: r
                    .try_get::<Option<Vec<String>>, _>(7)
                    .map_err(storage)?
                    .unwrap_or_default(),
            })
        })
        .collect()
}
