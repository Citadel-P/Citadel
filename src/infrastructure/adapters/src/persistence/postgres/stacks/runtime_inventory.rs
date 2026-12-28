use citadel_stacks::{StackError, StackRuntimeService, StackRuntimeSnapshot};
use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub(crate) async fn storage_continuity(
    pool: &PgPool,
    claim: &citadel_stacks::StackOperationClaim,
) -> Result<citadel_platforms::security::StackStorageContinuity, StackError> {
    let (container_ids, sqlx::types::Json(service_mounts)) = sqlx::query_as(
        "SELECT s.lastappliedcontainers,s.appliedservicemounts FROM stacks s
         JOIN stackreleases r ON r.id=s.currentstackreleaseid AND r.stackid=s.id
         WHERE s.id=$1 AND r.id=$2 AND r.platformid=$3 AND s.rowversion=$4
           AND s.controlstate='Processing' AND r.status='Applying'",
    )
    .bind(claim.stack_id)
    .bind(claim.release_id)
    .bind(claim.platform_id)
    .bind(claim.row_version)
    .fetch_optional(pool)
    .await
    .map_err(storage)?
    .ok_or_else(|| StackError::Conflict("The Stack apply claim is no longer current.".into()))?;
    Ok(citadel_platforms::security::StackStorageContinuity {
        stack_id: claim.stack_id,
        container_ids,
        service_mounts,
    })
}

pub(crate) async fn swarm_snapshot(
    pool: &PgPool,
    platform_id: Uuid,
    project: &str,
) -> Result<StackRuntimeSnapshot, StackError> {
    let rows = sqlx::query("SELECT dockerserviceid,name,versionindex,desiredtaskcount,runningtaskcount,updatestate,updatemessage FROM swarmserviceprojections WHERE platformid=$1 AND dockerstacknamespace=$2 AND NOT isstale ORDER BY dockerserviceid")
                    .bind(platform_id).bind(project).fetch_all(pool).await.map_err(storage)?;
    Ok(StackRuntimeSnapshot {
        containers: Vec::new(),
        services: rows
            .into_iter()
            .map(|row| {
                Ok(StackRuntimeService {
                    docker_service_id: row.try_get("dockerserviceid").map_err(storage)?,
                    name: row.try_get("name").map_err(storage)?,
                    version_index: row.try_get("versionindex").map_err(storage)?,
                    desired_tasks: row.try_get("desiredtaskcount").map_err(storage)?,
                    running_tasks: row.try_get("runningtaskcount").map_err(storage)?,
                    update_state: row.try_get("updatestate").map_err(storage)?,
                    update_message: row.try_get("updatemessage").map_err(storage)?,
                })
            })
            .collect::<Result<_, StackError>>()?,
    })
}

#[derive(Default, sqlx::FromRow)]
pub(crate) struct ProjectEvidence {
    pub host: bool,
    pub former_owner: Option<Uuid>,
    pub containers: Vec<String>,
    pub services: Vec<String>,
    pub networks: Vec<String>,
}

pub(crate) async fn project_evidence(
    pool: &PgPool,
    stack: Uuid,
    platform: Uuid,
    project: &str,
) -> Result<ProjectEvidence, StackError> {
    let evidence = sqlx::query_as("SELECT EXISTS(SELECT FROM stackhostsources WHERE stackid=$1) AS host,
        importedownerid AS former_owner, importedcontainers AS containers, importedservices AS services, verifiednetworks AS networks
        FROM stackswarmnamespacereservations WHERE stackid=$1 AND platformid=$2 AND namespace=$3
          AND NOT EXISTS (SELECT 1 FROM stacks WHERE id=importedownerid)")
        .bind(stack).bind(platform).bind(project).fetch_optional(pool).await.map_err(storage)?;
    Ok(evidence.unwrap_or_default())
}

pub(crate) async fn retain_applied_project(
    pool: &PgPool,
    claim: &citadel_stacks::StackOperationClaim,
) -> Result<(), StackError> {
    sqlx::query("WITH owner AS (
            SELECT id FROM stacks WHERE id=$1 AND currentstackreleaseid=$4 AND controlstate='Processing' AND rowversion=$5 FOR SHARE
        ) UPDATE stackswarmnamespacereservations SET applyingreleaseid=NULL FROM owner
        WHERE stackid=owner.id AND platformid=$2 AND namespace=$3 AND applyingreleaseid=$4")
        .bind(claim.stack_id).bind(claim.platform_id).bind(&claim.project_name).bind(claim.release_id)
        .bind(claim.row_version).execute(pool).await.map_err(|error| StackError::Runtime(format!("Could not retain the deployed Docker project: {error}")))?;
    Ok(())
}

pub(crate) async fn remember_project_networks(
    pool: &PgPool,
    stack: Uuid,
    platform: Uuid,
    project: &str,
    networks: &[String],
) -> Result<(), StackError> {
    sqlx::query("UPDATE stackswarmnamespacereservations SET verifiednetworks=$4 WHERE stackid=$1 AND platformid=$2 AND namespace=$3")
        .bind(stack).bind(platform).bind(project).bind(networks).execute(pool).await.map_err(storage)?;
    Ok(())
}

/// Bind a pre-upgrade import to its former owner only when the entire live
/// project still matches the immutable IDs captured by the migration.
pub(crate) async fn confirm_imported_owner(
    pool: &PgPool,
    stack: Uuid,
    platform: Uuid,
    project: &str,
    owner: Uuid,
    evidence: &ProjectEvidence,
) -> Result<(), StackError> {
    let count = sqlx::query(
        "UPDATE stackswarmnamespacereservations SET importedownerid=$4
        WHERE stackid=$1 AND platformid=$2 AND namespace=$3
          AND (importedownerid IS NULL OR importedownerid=$4)
          AND importedcontainers=$5 AND importedservices=$6
          AND NOT EXISTS (SELECT 1 FROM stacks WHERE id=$4)",
    )
    .bind(stack)
    .bind(platform)
    .bind(project)
    .bind(owner)
    .bind(&evidence.containers)
    .bind(&evidence.services)
    .execute(pool)
    .await
    .map_err(storage)?
    .rows_affected();
    if count != 1 {
        return Err(StackError::Conflict(
            "The imported project's ownership changed.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn compose_state_container_ids(
    pool: &PgPool,
    platform_id: Uuid,
    stack_id: Uuid,
    project: &str,
) -> Result<Vec<String>, StackError> {
    let (ids, owned): (Vec<String>, bool) = sqlx::query_as(
        "SELECT COALESCE(array_agg(dockercontainerid ORDER BY dockercontainerid), '{}'),
                COALESCE(bool_and((stackid=$2) IS TRUE AND deploymentid IS NULL AND NOT issystem), true)
         FROM containers WHERE platformid=$1 AND stack=$3 AND NOT isswarmtask",
    )
    .bind(platform_id)
    .bind(stack_id)
    .bind(project)
    .fetch_one(pool)
    .await
    .map_err(storage)?;
    if !owned {
        return Err(StackError::Conflict(
            "The Compose project includes containers outside this Stack. Review project ownership and adopt external containers before operating them.".into(),
        ));
    }
    Ok(ids)
}

pub(crate) async fn import_platform(
    pool: &PgPool,
    platform_id: Uuid,
) -> Result<(String, Value), StackError> {
    let row = sqlx::query(
        "SELECT name,platformdescriptor FROM platforms WHERE id=$1 AND status='Online'",
    )
    .bind(platform_id)
    .fetch_optional(pool)
    .await
    .map_err(storage)?
    .ok_or(StackError::NotFound)?;
    Ok((
        row.try_get("name").map_err(storage)?,
        row.try_get("platformdescriptor").map_err(storage)?,
    ))
}

pub(crate) struct ImportService {
    pub docker_id: String,
    pub name: String,
    pub image: String,
    pub desired_tasks: i32,
    pub running_tasks: i32,
    pub update_state: String,
    pub labels: Value,
    pub ownership: String,
    pub stack_id: Option<Uuid>,
    pub service_id: Option<Uuid>,
}
pub(crate) async fn import_services(
    pool: &PgPool,
    platform_id: Uuid,
    project_name: &str,
) -> Result<Vec<ImportService>, StackError> {
    let rows = sqlx::query("SELECT dockerserviceid,name,image,desiredtaskcount,runningtaskcount,updatestate,labels,ownership,stackid,swarmserviceid FROM swarmserviceprojections WHERE platformid=$1 AND dockerstacknamespace=$2 AND NOT isstale ORDER BY name")
                    .bind(platform_id).bind(project_name).fetch_all(pool).await.map_err(storage)?;
    rows.into_iter()
        .map(|row| {
            Ok(ImportService {
                docker_id: row.try_get("dockerserviceid").map_err(storage)?,
                name: row.try_get("name").map_err(storage)?,
                image: row.try_get("image").map_err(storage)?,
                desired_tasks: row.try_get("desiredtaskcount").map_err(storage)?,
                running_tasks: row.try_get("runningtaskcount").map_err(storage)?,
                update_state: row.try_get("updatestate").map_err(storage)?,
                labels: row.try_get("labels").map_err(storage)?,
                ownership: row.try_get("ownership").map_err(storage)?,
                stack_id: row.try_get("stackid").map_err(storage)?,
                service_id: row.try_get("swarmserviceid").map_err(storage)?,
            })
        })
        .collect()
}

pub(crate) async fn stack_exists(pool: &PgPool, id: Uuid) -> Result<bool, StackError> {
    sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM stacks WHERE id=$1)")
        .bind(id)
        .fetch_one(pool)
        .await
        .map_err(storage)
}

pub(crate) async fn validate_import_containers(
    pool: &PgPool,
    platform_id: Uuid,
    project: &str,
    expected: std::collections::BTreeSet<String>,
    allowed_owner: Option<Uuid>,
) -> Result<(), StackError> {
    let rows = sqlx::query("SELECT dockercontainerid,issystem,isswarmtask,deploymentid,stackid,controlstate FROM containers WHERE platformid=$1 AND stack=$2")
            .bind(platform_id).bind(project).fetch_all(pool).await.map_err(storage)?;
    let persisted = rows
        .iter()
        .map(|r| r.try_get::<String, _>("dockercontainerid").map_err(storage))
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    if persisted != expected {
        return Err(StackError::Conflict(
            "Compose project membership changed. Refresh the Platform and retry.".into(),
        ));
    }
    for row in &rows {
        if row.try_get::<bool, _>("issystem").map_err(storage)?
            || row.try_get::<bool, _>("isswarmtask").map_err(storage)?
            || row
                .try_get::<Option<Uuid>, _>("deploymentid")
                .map_err(storage)?
                .is_some()
            || row
                .try_get::<Option<Uuid>, _>("stackid")
                .map_err(storage)?
                .is_some_and(|id| Some(id) != allowed_owner)
            || row
                .try_get::<Option<String>, _>("controlstate")
                .map_err(storage)?
                .as_deref()
                == Some("Processing")
        {
            return Err(StackError::Conflict(
                "Compose project contains system, managed or processing containers.".into(),
            ));
        }
    }
    Ok(())
}

fn storage(error: sqlx::Error) -> StackError {
    StackError::Storage(error.to_string())
}
