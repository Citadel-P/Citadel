use super::*;
use chrono::Utc;
use citadel_platforms::security::{ExceptionKind, LimitAllowance, scan::*};

impl ScanStore for PostgresPlatformSecurity {
    fn platforms(&self) -> BoxFuture<'_, Result<Vec<Uuid>, PolicyError>> {
        Box::pin(async {
            sqlx::query_scalar("SELECT platformid FROM workload_security_deadlines WHERE dueat<=now() GROUP BY platformid ORDER BY min(dueat),platformid LIMIT 2").fetch_all(&self.0).await.map_err(storage)
        })
    }
    fn due(&self, platform: Uuid) -> BoxFuture<'_, Result<Vec<Uuid>, PolicyError>> {
        Box::pin(async move {
            sqlx::query_scalar("SELECT id FROM workload_security_deadlines WHERE platformid=$1 AND dueat<=now() ORDER BY dueat,id LIMIT 50").bind(platform).fetch_all(&self.0).await.map_err(storage)
        })
    }
    fn notify(&self, platform: Uuid) -> BoxFuture<'_, Result<(), PolicyError>> {
        Box::pin(async move {
            sqlx::query("SELECT pg_notify('citadel_platform_findings',$1)")
                .bind(platform.to_string())
                .execute(&self.0)
                .await
                .map_err(storage)?;
            Ok(())
        })
    }
    fn defer_platform(&self, platform: Uuid) -> BoxFuture<'_, Result<(), PolicyError>> {
        Box::pin(async move {
            sqlx::query("UPDATE workloadsecuritychecks SET dueat=now()+interval '1 minute' WHERE platformid=$1 AND dueat<=now()").bind(platform).execute(&self.0).await.map_err(storage)?;
            Ok(())
        })
    }
    fn claim(
        &self,
        platform: Uuid,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Option<ScanClaim>, PolicyError>> {
        Box::pin(async move {
            let mut tx = self.0.begin().await.map_err(storage)?;
            sqlx::query("INSERT INTO workloadsecuritychecks(id,platformid,deploymentid,stackid,swarmserviceid)
                SELECT id,platformid,CASE WHEN kind=1 THEN id END,CASE WHEN kind=2 THEN id END,CASE WHEN kind=20 THEN id END
                FROM security_workloads WHERE id=$1 AND platformid=$2 ON CONFLICT(id) DO NOTHING")
                .bind(id).bind(platform).execute(&mut *tx).await.map_err(storage)?;
            let attempt = Uuid::now_v7();
            let row=sqlx::query("UPDATE workloadsecuritychecks c SET attempt=$3,lastattemptat=now(),outcome='Running',dueat=now()+interval '1 minute'
            FROM workload_security_deadlines d,platforms p WHERE c.id=$1 AND c.platformid=$2 AND p.id=c.platformid AND d.id=c.id AND d.dueat<=now() AND c.dueat<=now()
            RETURNING c.generation,c.continuation,c.stackid IS NOT NULL AS stack,c.swarmserviceid IS NOT NULL AS native,p.workloadpolicy,p.policyrevision,p.platformdescriptor->>'daemonId' AS daemon,p.platformdescriptor->>'$type'='DockerSwarm' AS swarm").bind(id).bind(platform).bind(attempt).fetch_optional(&mut *tx).await.map_err(storage)?;
            let Some(row) = row else { return Ok(None) };
            let stack: bool = row.get("stack");
            let native: bool = row.get("native");
            let template = native || (stack && row.get::<Option<bool>, _>("swarm") == Some(true));
            let project: Option<String> = if stack {
                sqlx::query_scalar("SELECT min(namespace) FROM stackswarmnamespacereservations WHERE platformid=$1 AND stackid=$2 HAVING count(*)=1 AND bool_and(applyingreleaseid IS NULL)").bind(platform).bind(id).fetch_optional(&mut *tx).await.map_err(storage)?
            } else {
                None
            };
            let query = if native {
                "SELECT p.dockerserviceid AS dockerid,NULL::text AS node,NULL::text AS service,p.versionindex AS version
                 FROM swarmservices s JOIN swarmserviceprojections p ON p.platformid=s.platformid
                     AND p.dockerserviceid=s.dockerserviceid AND p.swarmserviceid=s.id
                 WHERE s.id=$1 AND s.platformid=$2 AND NOT p.isstale AND p.stackid IS NULL
                     AND p.ownership='CitadelService' AND p.versionindex>0"
            } else if template {
                "SELECT dockerserviceid AS dockerid,NULL::text AS node,substring(name FROM length(dockerstacknamespace)+2) AS service,versionindex AS version FROM swarmserviceprojections WHERE stackid=$1 AND platformid=$2 ORDER BY dockerserviceid"
            } else {
                "SELECT dockercontainerid AS dockerid,dockernodeid AS node,CASE WHEN stackid IS NOT NULL THEN composeservicename END AS service,NULL::bigint AS version FROM containers WHERE (deploymentid=$1 OR stackid=$1) AND platformid=$2 AND NOT issystem AND NOT isswarmtask ORDER BY dockercontainerid"
            };
            let stale: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM containers WHERE platformid=$2 AND (deploymentid=$1 OR stackid=$1) AND NOT issystem AND NOT isswarmtask AND projectionstalesince IS NOT NULL) OR EXISTS(SELECT FROM swarmserviceprojections WHERE platformid=$2 AND stackid=$1 AND isstale)").bind(id).bind(platform).fetch_one(&mut *tx).await.map_err(storage)?;
            let targets = sqlx::query(sqlx::AssertSqlSafe(query))
                .bind(id)
                .bind(platform)
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?
                .into_iter()
                .map(|r| ScanTarget {
                    id: r.get("dockerid"),
                    node: r.get("node"),
                    service: r.get("service"),
                    version: r.get("version"),
                })
                .collect();
            let grants=sqlx::query("SELECT metric,maximum,servicename,expiresat FROM workloadlimitexceptions WHERE platformid=$1 AND coalesce(deploymentid,stackid,swarmserviceid)=$2 AND principalid IS NULL AND revokedat IS NULL AND (expiresat IS NULL OR expiresat>now()) AND metric IN ('Memory','Cpu') ORDER BY id").bind(platform).bind(id).fetch_all(&mut *tx).await.map_err(storage)?;
            let allowances: Vec<_> = grants
                .into_iter()
                .map(|r| LimitAllowance {
                    metric: if r.get::<&str, _>("metric") == "Cpu" {
                        ExceptionKind::Cpu
                    } else {
                        ExceptionKind::Memory
                    },
                    maximum: r.get("maximum"),
                    service: r.get("servicename"),
                    expires_at: r.get("expiresat"),
                    host_request: None,
                })
                .collect();
            let host_approvals = sqlx::query_as("SELECT DISTINCT metric,servicename FROM workloadlimitexceptions WHERE platformid=$1 AND coalesce(deploymentid,stackid,swarmserviceid)=$2 AND revokedat IS NULL AND principalid IS NULL AND (expiresat IS NULL OR expiresat>now()) AND metric IN ('HostPath','HostNetwork','HostDevice') ORDER BY metric,servicename")
                .bind(platform).bind(id).fetch_all(&mut *tx).await.map_err(storage)?;
            let expires = allowances.iter().filter_map(|a| a.expires_at).min();
            tx.commit().await.map_err(storage)?;
            Ok(Some(ScanClaim {
                platform,
                id,
                attempt,
                generation: row.get("generation"),
                revision: row.get("policyrevision"),
                policy: row.get::<Json<WorkloadPolicy>, _>("workloadpolicy").0,
                stack,
                template,
                project,
                daemon: row.get("daemon"),
                host_approvals,
                targets: if stale { Vec::new() } else { targets },
                allowances,
                expires,
                progress: row
                    .get::<Option<Json<ScanProgress>>, _>("continuation")
                    .map(|v| v.0)
                    .unwrap_or_default(),
            }))
        })
    }
    fn finish<'a>(
        &'a self,
        w: &'a ScanClaim,
        outcome: &'static str,
    ) -> BoxFuture<'a, Result<(), PolicyError>> {
        Box::pin(async move {
            let mut tx = self.0.begin().await.map_err(storage)?;
            // Policy and exception writers lock the Platform before invalidating check rows.
            let revision: Option<i64> =
                sqlx::query_scalar("SELECT policyrevision FROM platforms WHERE id=$1 FOR SHARE")
                    .bind(w.platform)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?;
            if revision != Some(w.revision) {
                return Ok(());
            }
            let old=sqlx::query("SELECT c.findings,c.truncated,s.name,s.kind FROM workloadsecuritychecks c JOIN platforms p ON p.id=c.platformid JOIN security_workloads s ON s.id=c.id AND s.platformid=p.id WHERE c.id=$1 AND c.attempt=$2 AND c.generation=$3 AND p.policyrevision=$4 AND p.status='Online' AND NOT coalesce(s.busy,false) FOR UPDATE OF c")
            .bind(w.id).bind(w.attempt).bind(w.generation).bind(w.revision).fetch_optional(&mut *tx).await.map_err(storage)?;
            let Some(old) = old else { return Ok(()) };
            let stale = w.expires.is_some_and(|t| t <= Utc::now())
                || w.progress
                    .oldest
                    .is_some_and(|t| t + chrono::Duration::minutes(30) <= Utc::now());
            let outcome = if stale { "Pending" } else { outcome };
            let complete = outcome == "Complete";
            let continuing = outcome == "Continuing";
            let reasons: Vec<_> = w.progress.reasons.iter().cloned().collect();
            sqlx::query("UPDATE workloadsecuritychecks SET attempt=NULL,outcome=$2,attemptissue=$14,manual=manual AND $3,continuation=$4,
            failures=CASE WHEN $2='Unverified' THEN least(failures+1,4) ELSE 0 END,
            dueat=least(now()+ CASE WHEN $2='Complete' THEN interval '15 minutes' WHEN $2 IN ('Pending','Continuing') THEN interval '3 seconds' ELSE make_interval(mins=>(ARRAY[1,2,5,15])[least(failures+1,4)]) END,$9),
            acknowledged=CASE WHEN $5 THEN generation ELSE acknowledged END,
            observedat=CASE WHEN $5 THEN $6 ELSE observedat END,completedat=CASE WHEN $5 THEN now() ELSE completedat END,
            revision=CASE WHEN $5 THEN $7 ELSE revision END,findings=CASE WHEN $5 THEN $8 ELSE findings END,
            validuntil=CASE WHEN $5 THEN least($6::timestamptz+interval '30 minutes',$9) ELSE validuntil END,
            truncated=CASE WHEN $5 THEN $10 ELSE truncated END,bindinghash=CASE WHEN $5 THEN $11 ELSE bindinghash END,securityhash=CASE WHEN $5 THEN $12 ELSE securityhash END,raisedlimits=CASE WHEN $5 THEN $13 ELSE raisedlimits END WHERE id=$1").bind(w.id).bind(outcome).bind(continuing).bind(continuing.then_some(Json(&w.progress))).bind(complete).bind(w.progress.oldest).bind(w.revision).bind(&reasons).bind(w.expires.filter(|t|*t>Utc::now())).bind(w.progress.truncated).bind(&w.progress.membership).bind(&w.progress.fingerprint).bind(w.progress.raised_limits).bind(w.progress.issue.as_deref().filter(|_| outcome == "Unverified")).execute(&mut *tx).await.map_err(storage)?;
            if complete
                && (old.get::<Vec<String>, _>("findings") != reasons
                    || old.get::<bool, _>("truncated") != w.progress.truncated)
            {
                record_change(&mut tx, w, old.get("kind"), old.get("name"), reasons).await?;
            }
            tx.commit().await.map_err(storage)
        })
    }
}

async fn notify(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    platform: Uuid,
) -> Result<(), PolicyError> {
    sqlx::query("SELECT pg_notify('citadel_platform_findings',$1)")
        .bind(platform.to_string())
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    Ok(())
}

pub(super) async fn request(pool: &PgPool, platform: Uuid) -> Result<bool, PolicyError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    let (mode, supported): (String, bool) =
        sqlx::query_as("SELECT workloadpolicy->>'mode',coalesce(platformdescriptor->>'$type' IN ('Docker','DockerStandalone','DockerSwarm'),false) FROM platforms WHERE id=$1 FOR UPDATE")
            .bind(platform)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(PolicyError::NotFound)?;
    if !supported {
        return Err(PolicyError::Invalid(
            "Managed workload checks require a Docker platform.",
        ));
    }
    if mode == "Disabled" {
        return Ok(false);
    }
    sqlx::query("INSERT INTO workloadsecuritychecks(id,platformid,deploymentid,stackid,swarmserviceid)
        SELECT id,platformid,CASE WHEN kind=1 THEN id END,CASE WHEN kind=2 THEN id END,CASE WHEN kind=20 THEN id END
        FROM security_workloads w WHERE platformid=$1 AND NOT coalesce(draft,false) AND NOT EXISTS
        (SELECT FROM workloadsecuritychecks c WHERE c.id=w.id) ON CONFLICT(id) DO NOTHING")
        .bind(platform).execute(&mut *tx).await.map_err(storage)?;
    sqlx::query("UPDATE workloadsecuritychecks c SET manual=true,outcome='Pending',generation=generation+1,continuation=NULL,dueat=least(dueat,now()+interval '3 seconds')
      FROM security_workloads w WHERE w.id=c.id AND c.platformid=$1 AND NOT coalesce(w.draft,false)
      AND c.attempt IS NULL AND NOT EXISTS(SELECT FROM workloadsecuritychecks busy JOIN security_workloads w ON w.id=busy.id WHERE busy.platformid=$1 AND busy.manual AND NOT coalesce(w.draft,false))")
        .bind(platform).execute(&mut *tx).await.map_err(storage)?;
    sqlx::query("SELECT pg_notify('citadel_schedules','PlatformSecurity')")
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    notify(&mut tx, platform).await?;
    tx.commit().await.map_err(storage)?;
    Ok(true)
}

async fn record_change(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    w: &ScanClaim,
    kind: i32,
    name: String,
    findings: Vec<String>,
) -> Result<(), PolicyError> {
    use citadel_activities::{ActivityEvent, ActivityEventInfo as Info, ActivityStatus};
    let actor = ActorId::new(citadel_identity::SYSTEM_ACTOR_ID);
    let status = if findings.is_empty() {
        ActivityStatus::Success
    } else {
        ActivityStatus::Warning
    };
    let revision = w.revision;
    let truncated = w.progress.truncated;
    let event = match kind {
        1 => ActivityEvent::new_deployment_result_event(
            w.id,
            name,
            w.platform,
            actor,
            Info::DeploymentRuntimeFindingsChanged {
                revision,
                findings,
                truncated,
            },
            status,
            Utc::now(),
        ),
        2 => ActivityEvent::new_stack_event(
            w.id,
            name,
            w.platform,
            actor,
            Info::StackRuntimeFindingsChanged {
                revision,
                findings,
                truncated,
            },
            status,
            Utc::now(),
        ),
        20 => ActivityEvent::new_swarm_service_event(
            w.id,
            name,
            w.platform,
            actor,
            Info::SwarmServiceRuntimeFindingsChanged {
                revision,
                findings,
                truncated,
            },
            status,
            Utc::now(),
        ),
        _ => return Err(storage("Invalid workload kind")),
    }
    .map_err(storage)?;
    crate::persistence::postgres::activities::store::insert_activity(tx, &event)
        .await
        .map_err(storage)?;
    Ok(())
}

pub(super) async fn summary(
    pool: &PgPool,
    platform: Uuid,
    actor: ActorId,
    admin: bool,
) -> Result<citadel_platforms::security::RuntimeScanSummary, PolicyError> {
    use citadel_platforms::security::{RuntimeScanFinding, RuntimeScanSummary};
    let rows = sqlx::query(concat!(
        include_str!("../../enabled_actor_scope.sql"),
        include_str!("scan_list.sql")
    ))
    .bind(actor.value())
    .bind(platform)
    .bind(admin)
    .bind(PermissionLevel::Read.accepted_database_levels())
    .fetch_all(pool)
    .await
    .map_err(storage)?;
    let first = &rows[0];
    Ok(RuntimeScanSummary {
        total: first.get("total"),
        drafts: first.get("drafts"),
        unmanaged: first.get("unmanaged"),
        complete: first.get("complete"),
        deviations: first.get("deviations"),
        coverage_valid_until: first.get("coveragevaliduntil"),
        next_at: first.get("deadline"),
        latest: first.get("latest"),
        queued: first.get("queued"),
        running: first.get("running"),
        truncated: rows.len() > 50,
        items: rows
            .iter()
            .take(50)
            .filter_map(|row| {
                Some(RuntimeScanFinding {
                    resource_id: row.get::<Option<Uuid>, _>("id")?,
                    resource_type: match row.get::<i32, _>("kind") {
                        1 => "Deployment",
                        2 => "Stack",
                        _ => "SwarmService",
                    }
                    .into(),
                    name: row.get("name"),
                    template: row.get::<Option<bool>, _>("template").unwrap_or(false),
                    state: row.get("state"),
                    raised_limits: row.get::<Option<bool>, _>("raisedlimits").unwrap_or(false),
                    revision: row.get("revision"),
                    observed_at: row.get("observedat"),
                    last_attempt_at: row.get("lastattemptat"),
                    attempt_issue: row.get("attemptissue"),
                    completed_at: row.get("completedat"),
                    valid_until: row.get("validuntil"),
                    findings: row
                        .get::<Option<Vec<String>>, _>("findings")
                        .unwrap_or_default(),
                    truncated: row.get::<Option<bool>, _>("truncated").unwrap_or(false),
                })
            })
            .collect(),
    })
}
