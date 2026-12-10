use super::*;
use citadel_activities::{ActivityEvent, ActivityEventInfo};
use citadel_platforms::security::{
    HostCapacity, PlatformSecurityRepository, PolicyError, StoredPolicy, WorkloadPolicy,
};
use citadel_primitives::{PermissionLevel, ResourceType};
use sqlx::types::Json;

#[cfg(test)]
mod assessment_tests;
mod exceptions;
mod scan;
#[cfg(test)]
mod scan_tests;
use citadel_platforms::security::{ExceptionChange, LimitException, WorkloadTarget};
pub(crate) use exceptions::{
    container_limit_allowances, execution_admission, workload_storage_access,
};

pub struct PostgresPlatformSecurity(pub PgPool);

fn storage(e: impl std::fmt::Display) -> PolicyError {
    PolicyError::Storage(e.to_string())
}

fn policy_from(row: &PgRow) -> Result<StoredPolicy, PolicyError> {
    Ok(StoredPolicy {
        policy: row
            .try_get::<Json<WorkloadPolicy>, _>("workloadpolicy")
            .map_err(storage)?
            .0,
        revision: row.try_get("policyrevision").map_err(storage)?,
        changed_at: row.try_get("policychangedat").map_err(storage)?,
        changed_by: row.try_get("policychangedby").map_err(storage)?,
    })
}

// Once the durable apply claim is visible, later policy edits are fenced until
// completion. Wait for any edit already in flight before taking the snapshot.
pub(crate) async fn wait_for_prior_policy_write(
    pool: &PgPool,
    platform: Uuid,
) -> Result<(), PolicyError> {
    sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR SHARE")
        .bind(platform)
        .fetch_optional(pool)
        .await
        .map_err(storage)?
        .ok_or(PolicyError::NotFound)?;
    Ok(())
}

async fn require_workload_idle(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    platform: Uuid,
) -> Result<(), PolicyError> {
    let busy: bool = sqlx::query_scalar("SELECT EXISTS (
        SELECT 1 FROM stacks s JOIN stackreleases r ON r.stackid=s.id AND s.currentstackreleaseid=r.id
        WHERE r.platformid=$1 AND s.controlstate='Processing'
        AND r.status IN ('Applying','Pending') UNION ALL SELECT 1 FROM deployments d WHERE d.platformid=$1 AND d.controlstate='Processing' AND d.status='Applying'
        UNION ALL SELECT 1 FROM swarmservices s WHERE s.platformid=$1
            AND s.operationkind IN ('Apply','Scale','ForceUpdate')
            AND s.operationstate IN ('Prepared','PendingAcceptance'))")
        .bind(platform).fetch_one(&mut **tx).await.map_err(storage)?;
    if busy {
        Err(PolicyError::ApplyingWorkload)
    } else {
        Ok(())
    }
}

pub(crate) async fn policy_revision(pool: &PgPool, platform: Uuid) -> Result<i64, PolicyError> {
    sqlx::query_scalar("SELECT policyrevision FROM platforms WHERE id=$1")
        .bind(platform)
        .fetch_one(pool)
        .await
        .map_err(storage)
}

pub(crate) async fn admission_policy(
    pool: &PgPool,
    platform: Uuid,
) -> Result<(StoredPolicy, citadel_platforms::DockerSecurityObservation), PolicyError> {
    let row = sqlx::query("SELECT workloadpolicy,policyrevision,policychangedat,policychangedby,platformdescriptor->'security' AS support FROM platforms WHERE id=$1")
        .bind(platform).fetch_optional(pool).await.map_err(storage)?.ok_or(PolicyError::NotFound)?;
    let support = row
        .try_get::<Option<Json<citadel_platforms::DockerSecurityObservation>>, _>("support")
        .map_err(storage)?
        .unwrap_or_default()
        .0;
    Ok((policy_from(&row)?, support))
}

#[derive(serde::Serialize)]
pub(crate) struct StackFindingScope {
    pub service: String,
    pub message: String,
}

pub(crate) async fn clear_host_requests(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kind: citadel_primitives::ResourceType,
    id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH cleared AS (UPDATE workloadassessments SET hostrequests='[]'::jsonb
        WHERE (CASE WHEN $1 THEN stackid ELSE deploymentid END)=$2
          AND hostrequests<>'[]'::jsonb RETURNING platformid)
        SELECT pg_notify('citadel_platform_findings',platformid::text) FROM cleared",
    )
    .bind(kind == citadel_primitives::ResourceType::Stack)
    .bind(id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn host_review_definition<'e>(
    db: impl sqlx::PgExecutor<'e>,
    target: WorkloadTarget,
) -> Result<Option<String>, PolicyError> {
    use citadel_primitives::ResourceType;
    if target.kind == ResourceType::Deployment {
        use sha2::{Digest, Sha256};
        let spec = sqlx::query_scalar("SELECT spec FROM deployments WHERE platformid=$1 AND id=$2")
            .bind(target.platform)
            .bind(target.id)
            .fetch_optional(db)
            .await
            .map_err(storage)?;
        return spec
            .map(|value| {
                let mut spec = citadel_deployments::DeploymentSpec::from_storage_value(value)
                    .map_err(storage)?;
                spec.image = spec.image.without_provenance();
                Ok(Sha256::digest(serde_json::to_vec(&spec).map_err(storage)?)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect())
            })
            .transpose();
    }
    if target.kind != ResourceType::Stack {
        return Ok(None);
    }
    let spec: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT r.spec FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
         WHERE r.platformid=$1 AND s.id=$2",
    )
    .bind(target.platform)
    .bind(target.id)
    .fetch_optional(db)
    .await
    .map_err(storage)?;
    spec.map(|spec| {
        let spec = citadel_stacks::StackSpec::from_storage_value(spec).map_err(storage)?;
        citadel_stacks::stack_webhook_fingerprint(&spec).map_err(storage)
    })
    .transpose()
}

type WorkloadCheckEvidence<'a> = (
    &'a [String],
    &'a [citadel_platforms::security::HostRequest],
    Option<&'a [String]>,
    Option<&'a std::collections::BTreeMap<String, StackFindingScope>>,
);

pub(crate) async fn record_workload_check(
    pool: &PgPool,
    platform: Uuid,
    kind: citadel_primitives::ResourceType,
    id: Uuid,
    revision: i64,
    started: chrono::DateTime<chrono::Utc>,
    evidence: WorkloadCheckEvidence<'_>,
) -> Result<(), PolicyError> {
    use citadel_primitives::ResourceType;
    // Column and table names come only from the fixed resource catalog.
    let (column, table) = match kind {
        ResourceType::Deployment => ("deploymentid", "deployments"),
        ResourceType::Stack => (
            "stackid",
            "(SELECT s.id,r.platformid FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid AND r.stackid=s.id)",
        ),
        ResourceType::SwarmService => ("swarmserviceid", "swarmservices"),
        _ => return Err(PolicyError::Invalid("Unsupported workload.")),
    };
    let (findings, requests, checked_services, services) = evidence;
    let mut requests = requests.to_vec();
    if !requests.is_empty() {
        let definition = host_review_definition(pool, WorkloadTarget { platform, kind, id })
            .await?
            .ok_or(PolicyError::NotFound)?;
        for request in &mut requests {
            request.checked_definition = Some(definition.clone());
        }
    }
    // Stack entries use a service/rule key. Preserve the display text and original
    // revision for unchecked siblings, including legacy message-keyed rows.
    let statement = format!("WITH recorded AS (INSERT INTO workloadassessments(platformid,{column},policyrevision,evaluatedat,findings,hostrequests,complete,findingservices)
        SELECT p.id,w.id,p.policyrevision,$4,$5,$6,$7,$9 FROM platforms p JOIN {table} w ON w.platformid=p.id
        WHERE p.id=$1 AND w.id=$2 AND p.policyrevision=$3
        ON CONFLICT ({column}) DO UPDATE SET platformid=EXCLUDED.platformid,policyrevision=EXCLUDED.policyrevision,
        findingservices=CASE WHEN EXCLUDED.complete OR workloadassessments.platformid<>EXCLUDED.platformid THEN EXCLUDED.findingservices ELSE
        COALESCE((SELECT jsonb_object_agg(old_reason, (CASE WHEN jsonb_typeof(scope)='object' THEN scope ELSE '{{}}'::jsonb END) || jsonb_build_object('service', service, 'revision', COALESCE((scope->>'revision')::bigint, workloadassessments.policyrevision)))
                  FROM unnest(workloadassessments.findings) AS old_reason
                  CROSS JOIN LATERAL (SELECT workloadassessments.findingservices->old_reason AS scope) meta
                  CROSS JOIN LATERAL (SELECT COALESCE(scope->>'service',scope->>0) AS service) owner
                  WHERE (service=ANY($8)) IS NOT TRUE AND NOT (old_reason=ANY(EXCLUDED.findings))),'{{}}'::jsonb) || EXCLUDED.findingservices END,
        evaluatedat=EXCLUDED.evaluatedat,complete=EXCLUDED.complete,findings=CASE WHEN EXCLUDED.complete
        OR workloadassessments.platformid<>EXCLUDED.platformid THEN EXCLUDED.findings ELSE
        ARRAY(SELECT reason FROM unnest(EXCLUDED.findings || ARRAY(SELECT old_reason FROM unnest(workloadassessments.findings) AS old_reason
               CROSS JOIN LATERAL (SELECT workloadassessments.findingservices->old_reason AS scope) meta
               WHERE (COALESCE(scope->>'service',scope->>0)=ANY($8)) IS NOT TRUE)) WITH ORDINALITY AS r(reason,pos)
              GROUP BY reason ORDER BY min(pos) LIMIT 64) END,hostrequests=CASE WHEN EXCLUDED.complete
        OR workloadassessments.platformid<>EXCLUDED.platformid THEN EXCLUDED.hostrequests ELSE
        EXCLUDED.hostrequests || COALESCE((SELECT jsonb_agg(req ORDER BY pos)
          FROM jsonb_array_elements(workloadassessments.hostrequests) WITH ORDINALITY AS old(req,pos)
          WHERE (req->>'service' = ANY($8::text[])) IS NOT TRUE), '[]'::jsonb) END
        WHERE workloadassessments.evaluatedat<=EXCLUDED.evaluatedat RETURNING platformid)
        SELECT pg_notify('citadel_platform_findings',platformid::text) FROM recorded");
    let result = sqlx::query(sqlx::AssertSqlSafe(statement.as_str()))
        .bind(platform)
        .bind(id)
        .bind(revision)
        .bind(started)
        .bind(findings)
        .bind(Json(requests))
        .bind(checked_services.is_none())
        .bind(checked_services.unwrap_or_default())
        .bind(Json(services.unwrap_or(&std::collections::BTreeMap::new())))
        .fetch_optional(pool)
        .await
        .map_err(storage)?;
    if result.is_none() {
        return Err(PolicyError::Conflict);
    }
    Ok(())
}

impl PlatformSecurityRepository for PostgresPlatformSecurity {
    fn exception_workloads(
        &self,
        platform: Uuid,
        actor: ActorId,
        administrator: bool,
    ) -> BoxFuture<
        '_,
        Result<Vec<citadel_platforms::security::WorkloadExceptionSummary>, PolicyError>,
    > {
        Box::pin(async move {
            let rows = sqlx::query(concat!(
                include_str!("../enabled_actor_scope.sql"),
                include_str!("security/exception_workloads.sql")
            ))
            .bind(actor.value())
            .bind(platform)
            .bind(administrator)
            .bind(PermissionLevel::Read.accepted_database_levels())
            .fetch_all(&self.0)
            .await
            .map_err(storage)?;
            rows.iter()
                .map(|row| {
                    Ok(citadel_platforms::security::WorkloadExceptionSummary {
                        id: row.try_get("id").map_err(storage)?,
                        kind: match row.try_get::<i32, _>("kind").map_err(storage)? {
                            1 => ResourceType::Deployment,
                            2 => ResourceType::Stack,
                            20 => ResourceType::SwarmService,
                            _ => return Err(storage("Invalid workload kind")),
                        },
                        name: row.try_get("name").map_err(storage)?,
                        expires_at: row.try_get("expiresat").map_err(storage)?,
                    })
                })
                .collect()
        })
    }

    fn host_requests(
        &self,
        target: WorkloadTarget,
    ) -> BoxFuture<'_, Result<Vec<citadel_platforms::security::HostRequest>, PolicyError>> {
        Box::pin(async move {
            let definition = host_review_definition(&self.0, target).await?;
            let Some(definition) = definition else {
                return Ok(Vec::new());
            };
            let records = sqlx::query_scalar::<_,Json<Vec<citadel_platforms::security::HostRequest>>>(
                "SELECT hostrequests FROM workloadassessments a
                WHERE a.platformid=$1 AND COALESCE(a.deploymentid,a.stackid,a.swarmserviceid)=$2
                  AND CASE WHEN a.deploymentid IS NOT NULL THEN 1 WHEN a.stackid IS NOT NULL THEN 2 ELSE 20 END=$3")
                .bind(target.platform).bind(target.id).bind(target.kind as i32).fetch_optional(&self.0).await.map_err(storage)?;
            Ok(records
                .map(|v| v.0)
                .unwrap_or_default()
                .into_iter()
                .filter(|request| request.checked_definition.as_ref() == Some(&definition))
                .collect())
        })
    }
    fn limit_exceptions(
        &self,
        target: WorkloadTarget,
        actor: Uuid,
        manage: bool,
    ) -> BoxFuture<'_, Result<Vec<LimitException>, PolicyError>> {
        Box::pin(exceptions::list(&self.0, target, actor, manage))
    }
    fn change_exception(
        &self,
        target: WorkloadTarget,
        actor: Uuid,
        revision: i64,
        change: ExceptionChange,
    ) -> BoxFuture<'_, Result<(), PolicyError>> {
        Box::pin(exceptions::change(&self.0, target, actor, revision, change))
    }
    fn host_updates<'a>(
        &'a self,
        platform: Uuid,
        node: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Option<citadel_platforms::host_updates::HostUpdates>, PolicyError>>
    {
        Box::pin(async move {
            let value: Option<Json<citadel_platforms::host_updates::HostUpdates>> = if let Some(
                node,
            ) = node
            {
                sqlx::query_scalar("SELECT r.hostupdates FROM swarmnodeprojections n LEFT JOIN swarmnoderuntimeprojectionstates r USING(platformid,dockernodeid) WHERE n.platformid=$1 AND n.dockernodeid=$2")
                    .bind(platform).bind(node).fetch_optional(&self.0).await.map_err(storage)?.ok_or(PolicyError::NotFound)?
            } else {
                sqlx::query_scalar(
                "SELECT NULLIF(platformdescriptor::jsonb->'hostUpdates','null'::jsonb) FROM platforms WHERE id=$1")
                .bind(platform).fetch_optional(&self.0).await.map_err(storage)?.ok_or(PolicyError::NotFound)?
            };
            Ok(value.map(|v| v.0))
        })
    }

    fn request_scan(&self, platform: Uuid) -> BoxFuture<'_, Result<bool, PolicyError>> {
        Box::pin(scan::request(&self.0, platform))
    }
    fn findings(
        &self,
        platform: Uuid,
        actor: ActorId,
        administrator: bool,
    ) -> BoxFuture<'_, Result<citadel_platforms::security::WorkloadFindings, PolicyError>> {
        Box::pin(async move {
            use citadel_primitives::{PermissionLevel, ResourceType};
            let rows = sqlx::query(concat!(
                include_str!("../enabled_actor_scope.sql"),
                include_str!("assessment_list.sql")
            ))
            .bind(actor.value())
            .bind(platform)
            .bind(administrator)
            .bind(PermissionLevel::Read.accepted_database_levels())
            .fetch_all(&self.0)
            .await
            .map_err(storage)?;
            let affected = rows[0].try_get("affected").map_err(storage)?;
            let unevaluated = rows[0].try_get("unevaluated").map_err(storage)?;
            let mut items = Vec::new();
            for row in rows {
                let Some(resource_id) = row.try_get::<Option<Uuid>, _>("id").map_err(storage)?
                else {
                    continue;
                };
                items.push(citadel_platforms::security::WorkloadFinding {
                    resource_id,
                    resource_type: match row.try_get::<i32, _>("kind").map_err(storage)? {
                        1 => ResourceType::Deployment,
                        20 => ResourceType::SwarmService,
                        2 => ResourceType::Stack,
                        _ => return Err(storage("Invalid workload kind")),
                    },
                    name: row.try_get("name").map_err(storage)?,
                    revision: row.try_get("policyrevision").map_err(storage)?,
                    mixed_revisions: row.try_get("mixed_revisions").map_err(storage)?,
                    evaluated_at: row.try_get("evaluatedat").map_err(storage)?,
                    reasons: row.try_get("findings").map_err(storage)?,
                });
            }
            let runtime = scan::summary(&self.0, platform, actor, administrator).await?;
            Ok(citadel_platforms::security::WorkloadFindings {
                items,
                unevaluated,
                affected,
                runtime,
            })
        })
    }

    fn read_policy(&self, platform: Uuid) -> BoxFuture<'_, Result<StoredPolicy, PolicyError>> {
        Box::pin(async move { admission_policy(&self.0, platform).await.map(|p| p.0) })
    }

    fn workload_policy(
        &self,
        platform: Uuid,
        kind: citadel_primitives::ResourceType,
        workload: Uuid,
    ) -> BoxFuture<'_, Result<StoredPolicy, PolicyError>> {
        use citadel_primitives::ResourceType;
        Box::pin(async move {
            let query = match kind {
                ResourceType::Deployment => {
                    "SELECT p.workloadpolicy,p.policyrevision,p.policychangedat,p.policychangedby FROM platforms p JOIN deployments d ON d.platformid=p.id WHERE p.id=$1 AND d.id=$2"
                }
                ResourceType::SwarmService => {
                    "SELECT p.workloadpolicy,p.policyrevision,p.policychangedat,p.policychangedby FROM platforms p JOIN swarmservices s ON s.platformid=p.id WHERE p.id=$1 AND s.id=$2"
                }
                ResourceType::Stack => {
                    "SELECT p.workloadpolicy,p.policyrevision,p.policychangedat,p.policychangedby FROM platforms p JOIN stackreleases r ON r.platformid=p.id JOIN stacks s ON s.currentstackreleaseid=r.id AND r.stackid=s.id WHERE p.id=$1 AND s.id=$2"
                }
                _ => return Err(PolicyError::NotFound),
            };
            let row = sqlx::query(query)
                .bind(platform)
                .bind(workload)
                .fetch_optional(&self.0)
                .await
                .map_err(storage)?
                .ok_or(PolicyError::NotFound)?;
            policy_from(&row)
        })
    }

    fn replace_policy(
        &self,
        platform: Uuid,
        revision: i64,
        actor: Uuid,
        policy: WorkloadPolicy,
    ) -> BoxFuture<'_, Result<StoredPolicy, PolicyError>> {
        Box::pin(async move {
            policy.validate().map_err(PolicyError::Invalid)?;
            let mut tx = self.0.begin().await.map_err(storage)?;
            let before = sqlx::query("SELECT name,workloadpolicy,policyrevision,policychangedat,policychangedby,cpucount,memtotal,platformdescriptor FROM platforms WHERE id=$1 FOR UPDATE")
                .bind(platform).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(PolicyError::NotFound)?;
            let previous = policy_from(&before)?;
            if previous.revision != revision {
                return Err(PolicyError::Conflict);
            }
            policy
                .validate_ceilings(&previous.policy, standalone_capacity(&before)?)
                .map_err(PolicyError::Invalid)?;
            if previous.policy == policy {
                return Ok(previous);
            }
            require_workload_idle(&mut tx, platform).await?;
            let row = sqlx::query("UPDATE platforms SET workloadpolicy=$2,policyrevision=policyrevision+1,policychangedat=now(),policychangedby=$3 WHERE id=$1 RETURNING workloadpolicy,policyrevision,policychangedat,policychangedby")
                .bind(platform).bind(Json(&policy)).bind(actor).fetch_one(&mut *tx).await.map_err(storage)?;
            let after = policy_from(&row)?;
            let event = ActivityEvent::new_platform_event(
                platform,
                before.try_get("name").map_err(storage)?,
                ActorId::new(actor),
                ActivityEventInfo::PlatformProtectionsChanged {
                    previous: serde_json::to_value(previous.policy).map_err(storage)?,
                    policy: serde_json::to_value(policy).map_err(storage)?,
                },
                chrono::Utc::now(),
            )
            .map_err(storage)?;
            crate::persistence::postgres::activities::store::insert_activity(&mut tx, &event)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            Ok(after)
        })
    }
}

fn standalone_capacity(row: &sqlx::postgres::PgRow) -> Result<HostCapacity, PolicyError> {
    let descriptor: serde_json::Value = row.try_get("platformdescriptor").map_err(storage)?;
    let kind = descriptor
        .get("$type")
        .or_else(|| descriptor.get("type"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Docker");
    if crate::persistence::postgres::platforms::classification::platform_kind(kind)
        .map_err(storage)?
        != citadel_platforms::PlatformKind::Docker
    {
        return Ok(HostCapacity::default());
    }
    let cpus = i64::from(row.try_get::<i32, _>("cpucount").map_err(storage)?);
    let memory: i64 = row.try_get("memtotal").map_err(storage)?;
    Ok(HostCapacity {
        nano_cpus: (cpus > 0).then(|| cpus * 1_000_000_000),
        memory_bytes: (memory > 0).then_some(memory),
    })
}
