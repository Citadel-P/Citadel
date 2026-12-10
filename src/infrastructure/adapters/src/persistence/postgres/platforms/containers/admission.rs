//! Commit the observed container's evidence before its claimed lifecycle command is sent.
use super::super::status;
use citadel_activities::ActivityEventInfo;
use citadel_platforms::{
    RuntimeCapabilityError, RuntimeErrorKind,
    containers::{ContainerAction, ContainerPolicyFindings},
};
use sqlx::{PgPool, Row};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(crate) async fn verify_revisions(
    pool: &PgPool,
    revisions: BTreeMap<Uuid, i64>,
) -> Result<(), RuntimeCapabilityError> {
    let (platforms, versions): (Vec<_>, Vec<_>) = revisions.into_iter().unzip();
    let current: bool = sqlx::query_scalar("SELECT NOT EXISTS (
        SELECT 1 FROM unnest($1::uuid[], $2::bigint[]) AS expected(id, revision)
        LEFT JOIN platforms p ON p.id=expected.id WHERE p.policyrevision IS DISTINCT FROM expected.revision)")
        .bind(platforms).bind(versions).fetch_one(pool).await.map_err(|error| {
            tracing::error!(%error, "Could not verify container admission revisions");
            RuntimeCapabilityError::new(RuntimeErrorKind::Unavailable, "Could not verify the current Platform protections.", false)
        })?;
    if !current {
        return Err(RuntimeCapabilityError::new(
            RuntimeErrorKind::Conflict,
            "Platform protections changed during container evaluation. Retry the operation.",
            false,
        ));
    }
    Ok(())
}

pub(crate) async fn record(
    pool: &PgPool,
    operation: Uuid,
    action: ContainerAction,
    checks: &mut [ContainerPolicyFindings],
) -> Result<(), RuntimeCapabilityError> {
    let action = match action {
        ContainerAction::Start => "Start",
        ContainerAction::Restart => "Restart",
        ContainerAction::Unpause => "Resume",
        _ => return Ok(()),
    };
    let ids: Vec<_> = checks.iter().map(|check| check.container_id).collect();
    let mut tx = pool.begin().await.map_err(storage)?;
    let rows = sqlx::query("SELECT c.id AS containerid,c.dockercontainerid,c.platformid,c.composeservicename,p.policyrevision,
        COALESCE(d.id,s.id) AS id,COALESCE(d.name,s.name) AS name,c.controltriggeredby,s.id IS NOT NULL AS stack,
        COALESCE(cardinality(f.findings)>0,false) AS hasfindings
        FROM containers c JOIN platforms p ON p.id=c.platformid
        LEFT JOIN deployments d ON d.id=c.deploymentid AND d.containeroperationid=$1
        LEFT JOIN stacks s ON s.id=c.stackid AND s.containeroperationid=$1
        LEFT JOIN containerpolicyfindings f ON f.containerid=c.id
        WHERE c.containeroperationid=$1 AND c.id=ANY($2) ORDER BY c.platformid,c.id FOR SHARE OF p FOR NO KEY UPDATE OF c")
        .bind(operation).bind(&ids).fetch_all(&mut *tx).await.map_err(storage)?;
    persist(tx, operation, action, checks, rows).await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_stack(
    pool: &PgPool,
    operation: Uuid,
    stack: Uuid,
    actor: Uuid,
    platform: Uuid,
    action: &str,
    decisions: Vec<(String, Vec<String>)>,
    revision: i64,
    evaluated_at: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<ContainerPolicyFindings>, RuntimeCapabilityError> {
    let ids = decisions
        .iter()
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    let mut tx = pool.begin().await.map_err(storage)?;
    let registration = sqlx::query(
        "SELECT s.name,r.spec FROM stacks s
        JOIN stackreleases r ON r.id=s.currentstackreleaseid AND r.stackid=s.id
        WHERE s.id=$1 AND r.platformid=$2 FOR SHARE OF s,r",
    )
    .bind(stack)
    .bind(platform)
    .fetch_one(&mut *tx)
    .await
    .map_err(storage)?;
    let spec =
        citadel_stacks::StackSpec::from_storage_value(registration.get("spec")).map_err(|_| {
            RuntimeCapabilityError::new(
                RuntimeErrorKind::Conflict,
                "The Stack configuration could not be verified.",
                false,
            )
        })?;
    let project =
        spec.common().project_name.clone().unwrap_or_else(|| {
            citadel_stacks::normalize_project_name(registration.get("name"), stack)
        });
    let rows = sqlx::query("SELECT c.id AS containerid,c.dockercontainerid,c.platformid,c.composeservicename,p.policyrevision,
        s.id,s.name,$3::uuid AS controltriggeredby,true AS stack,COALESCE(cardinality(f.findings)>0,false) AS hasfindings
        FROM containers c JOIN platforms p ON p.id=c.platformid JOIN stacks s ON s.id=$2
        JOIN stackreleases r ON r.id=s.currentstackreleaseid AND r.platformid=c.platformid
        LEFT JOIN containerpolicyfindings f ON f.containerid=c.id
        WHERE c.platformid=$1 AND (c.stackid=$2 OR c.stackid IS NULL) AND c.deploymentid IS NULL AND c.stack=$5 AND c.dockercontainerid=ANY($4) AND NOT c.isswarmtask
        ORDER BY c.id FOR SHARE OF p,s FOR NO KEY UPDATE OF c")
        .bind(platform).bind(stack).bind(actor).bind(&ids).bind(project).fetch_all(&mut *tx).await.map_err(storage)?;
    let targets: BTreeMap<String, Uuid> = rows
        .iter()
        .map(|row| (row.get("dockercontainerid"), row.get("containerid")))
        .collect();
    let mut checks = Vec::new();
    for (docker_id, violations) in decisions {
        let container_id = targets.get(&docker_id).ok_or_else(|| {
            RuntimeCapabilityError::new(
                RuntimeErrorKind::Conflict,
                "The Stack container identity changed during evaluation.",
                false,
            )
        })?;
        checks.push(ContainerPolicyFindings {
            workload_id: None,
            workload_name: None,
            docker_id,
            container_id: *container_id,
            platform_id: platform,
            policy_revision: revision,
            evaluated_at,
            service: None,
            violations,
        });
    }
    persist(tx, operation, action, &mut checks, rows).await?;
    checks.retain(|check| !check.violations.is_empty());
    Ok(checks)
}

async fn persist(
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    operation: Uuid,
    action: &str,
    checks: &mut [ContainerPolicyFindings],
    rows: Vec<sqlx::postgres::PgRow>,
) -> Result<(), RuntimeCapabilityError> {
    let rows: BTreeMap<Uuid, _> = rows
        .into_iter()
        .map(|row| (row.get("containerid"), row))
        .collect();
    let mut parents = BTreeMap::new();
    let mut changed = BTreeSet::new();
    for check in checks {
        let row = rows
            .get(&check.container_id)
            .filter(|row| {
                row.get::<i64, _>("policyrevision") == check.policy_revision
                    && row.get::<Uuid, _>("platformid") == check.platform_id
                    && row.get::<String, _>("dockercontainerid") == check.docker_id
            })
            .ok_or_else(|| {
                RuntimeCapabilityError::new(
                    RuntimeErrorKind::Conflict,
                    "The container claim or Platform policy changed during evaluation.",
                    false,
                )
            })?;
        let Some(id) = row.get::<Option<Uuid>, _>("id") else {
            continue;
        };
        let stack: bool = row.get("stack");
        check.workload_id = Some(id);
        check.workload_name = row.get("name");
        check.service = row.get("composeservicename");
        let written = sqlx::query("INSERT INTO containerpolicyfindings(containerid,platformid,deploymentid,stackid,operationid,policyrevision,evaluatedat,findings,dockercontainerid)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(containerid) DO UPDATE SET
            dockercontainerid=EXCLUDED.dockercontainerid,platformid=EXCLUDED.platformid,deploymentid=EXCLUDED.deploymentid,stackid=EXCLUDED.stackid,operationid=EXCLUDED.operationid,
            policyrevision=EXCLUDED.policyrevision,evaluatedat=EXCLUDED.evaluatedat,findings=EXCLUDED.findings WHERE containerpolicyfindings.evaluatedat<=EXCLUDED.evaluatedat")
            .bind(check.container_id).bind(check.platform_id).bind((!stack).then_some(id)).bind(stack.then_some(id))
            .bind(operation).bind(check.policy_revision).bind(check.evaluated_at).bind(&check.violations).bind(&check.docker_id).execute(&mut *tx).await.map_err(storage)?;
        if written.rows_affected() != 0
            && (!check.violations.is_empty() || row.get::<bool, _>("hasfindings"))
        {
            changed.insert(check.platform_id);
        }
        if check.violations.is_empty() {
            continue;
        }
        let (_, findings) = parents
            .entry((stack, id))
            .or_insert_with(|| (row, BTreeSet::new()));
        for violation in &check.violations {
            findings.insert(match &check.service {
                Some(service) => format!("{service} — {violation}"),
                None => violation.clone(),
            });
        }
    }
    for ((stack, _), (row, findings)) in parents {
        let findings = findings.into_iter().collect();
        let action = action.to_owned();
        let revision = row.get("policyrevision");
        let info = if stack {
            ActivityEventInfo::StackPolicyEvaluated {
                outcome: None,
                operation_id: operation,
                action,
                revision,
                findings,
            }
        } else {
            ActivityEventInfo::DeploymentPolicyEvaluated {
                outcome: None,
                operation_id: operation,
                action,
                revision,
                findings,
            }
        };
        status::activity(&mut tx, row, row.get("platformid"), info, stack)
            .await
            .map_err(storage)?;
    }
    for platform in changed {
        sqlx::query("SELECT pg_notify('citadel_platform_findings',$1)")
            .bind(platform.to_string())
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
    }
    tx.commit().await.map_err(storage)
}

fn storage(error: sqlx::Error) -> RuntimeCapabilityError {
    tracing::error!(%error,"Failed to record container policy evaluation");
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Unavailable,
        "Could not record the container policy evaluation.",
        false,
    )
}
