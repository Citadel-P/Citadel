//! PackageKit outcomes and their stale deadlines share the existing alert worker.
use super::{rule_evaluation::RuleEvaluation, *};
use chrono::Duration;
use citadel_alerts::{AlertType, host_updates::HostUpdateCheck};
use citadel_platforms::host_updates::HostUpdates;

pub(crate) async fn record(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
    node: &str,
    updates: Option<&HostUpdates>,
) -> Result<(), sqlx::Error> {
    let Some(updates) = updates.filter(|u| !u.unavailable && !u.checking) else {
        return Ok(());
    };
    let (Some(queried), Some(refreshed)) = (updates.queried_at, updates.refreshed_at) else {
        return Ok(());
    };
    // Inventory replays the same PackageKit result between checks. Avoid a row
    // lock, a new tuple and a worker wake for an already recorded result.
    let changed = sqlx::query(r#"
        INSERT INTO hostupdatealertstates(platformid,nodeid,queriedat,refreshedat,securitycount)
        SELECT $1,$2,$3,$4,$5 WHERE NOT EXISTS (
            SELECT 1 FROM hostupdatealertstates WHERE platformid=$1 AND nodeid=$2 AND queriedat >= $3
        )
        ON CONFLICT(platformid,nodeid) DO UPDATE SET queriedat=EXCLUDED.queriedat,
            refreshedat=EXCLUDED.refreshedat,securitycount=EXCLUDED.securitycount,dueat=now()
        WHERE hostupdatealertstates.queriedat < EXCLUDED.queriedat
    "#)
    .bind(platform).bind(node).bind(queried).bind(refreshed)
    .bind(updates.security_count.map(i64::from)).execute(&mut **tx).await?;
    if changed.rows_affected() != 0 {
        sqlx::query("SELECT pg_notify('citadel_job_alerts','')")
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Called inside a successful manager inventory transaction, after membership is current.
pub(crate) async fn retire_departed_nodes(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
) -> Result<(), sqlx::Error> {
    let removed: Vec<(Uuid, String)> = sqlx::query_as(
        "DELETE FROM hostupdatealertstates h WHERE platformid=$1 AND nodeid <> ''
         AND NOT EXISTS (SELECT 1 FROM swarmnodeprojections n
                         WHERE n.platformid=h.platformid AND n.dockernodeid=h.nodeid AND NOT n.isstale)
         RETURNING id,nodeid",
    ).bind(platform).fetch_all(&mut **tx).await?;
    if removed.is_empty() {
        return Ok(());
    }
    // Taking the deadline row first fences the alert worker before incident resolution.
    let (ids, nodes): (Vec<_>, Vec<_>) = removed.into_iter().unzip();
    sqlx::query("DELETE FROM alertrulestates WHERE resourceid=ANY($1)")
        .bind(ids)
        .execute(&mut **tx)
        .await?;
    let resolved = sqlx::query("UPDATE alertevents SET resolvedat=now(),updatedat=now(),openincidentkey=NULL,
        resolvedbyactorid='00000000-0000-0000-0000-000000000001',resolutionnote='Node removed from Swarm.'
        WHERE resourceid=$1 AND type IN ('PlatformHostSecurityUpdatesAvailable','PlatformHostUpdateChecksStale')
          AND info->>'DockerNodeId'=ANY($2) AND resolvedat IS NULL")
        .bind(platform).bind(nodes).execute(&mut **tx).await?;
    if resolved.rows_affected() > 0 {
        sqlx::query("SELECT pg_notify('citadel_alert_changes','')")
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

pub(crate) fn manager_node(info: &citadel_platforms::RuntimePlatformInfo) -> &str {
    info.swarm
        .as_ref()
        .filter(|s| s.control_available && s.local_node_state.eq_ignore_ascii_case("active"))
        .map_or("", |s| s.node_id.as_str())
}

impl PostgresAlertRepository {
    pub(super) async fn process_due_host_updates(&self) -> Result<bool, AlertError> {
        let id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM hostupdatealertstates WHERE dueat<=now() ORDER BY dueat,id LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(storage)?;
        let Some(id) = id else {
            return Ok(false);
        };
        // Configuration/entitlements may use the pool. Read them before taking
        // a connection for the host claim, including on single-connection Cores.
        let mut rules = HashMap::new();
        for kind in [
            AlertType::PlatformHostSecurityUpdatesAvailable,
            AlertType::PlatformHostUpdateChecksStale,
        ] {
            rules.insert(kind.as_str(), self.configured_rules(kind.as_str()).await?);
        }
        let custom = rules.values().any(|rules| {
            rules
                .iter()
                .any(|r| r.audit.created_by_actor_id.value() != Uuid::from_u128(1))
        });
        let advanced = !custom || self.entitlements.advanced_alerting().await?;
        let mut tx = self.pool.begin().await.map_err(storage)?;
        let row = sqlx::query(r#"
            SELECT h.*,p.name,n.hostname,now() AS evaluatedat,
                (h.nodeid=COALESCE(p.platformdescriptor->>'nodeID','') OR n.dockernodeid IS NOT NULL) IS TRUE AS currenthost
            FROM hostupdatealertstates h JOIN platforms p ON p.id=h.platformid
            LEFT JOIN swarmnodeprojections n ON n.platformid=h.platformid AND n.dockernodeid=h.nodeid
            WHERE h.id=$1 AND h.dueat<=now() FOR UPDATE OF h SKIP LOCKED"#)
            .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?;
        let Some(row) = row else {
            return Ok(false);
        };
        let now: DateTime<Utc> = row.try_get("evaluatedat").map_err(storage)?;
        let check = HostUpdateCheck {
            platform_id: row.try_get("platformid").map_err(storage)?,
            platform_name: row.try_get("name").map_err(storage)?,
            node_id: row.try_get("nodeid").map_err(storage)?,
            hostname: row.try_get("hostname").map_err(storage)?,
            queried_at: row.try_get("queriedat").map_err(storage)?,
            refreshed_at: row.try_get("refreshedat").map_err(storage)?,
            security_count: row.try_get("securitycount").map_err(storage)?,
        };
        let current: bool = row.try_get("currenthost").map_err(storage)?;
        let mut evaluation = RuleEvaluation::new(&mut tx);
        for observation in check.observations(id, now) {
            if !current
                && observation.alert_type
                    == AlertType::PlatformHostSecurityUpdatesAvailable.as_str()
            {
                continue;
            }
            let (resets, winner) = citadel_alerts::rules::evaluation::select_observation_rules(
                &rules[observation.alert_type.as_str()],
                &observation,
                advanced,
            );
            for rule in resets.into_iter().chain(winner) {
                self.process_rule_in(&mut evaluation, rule, &observation, None, id)
                    .await?;
            }
        }
        let changed = evaluation.changed;
        // A new successful check wakes this row immediately. Revisit ongoing
        // staleness so enabling a rule after the first missed deadline works.
        let deadline = check.stale_at();
        let next = if now >= deadline {
            now + Duration::hours(6)
        } else {
            deadline
        };
        sqlx::query("UPDATE hostupdatealertstates SET dueat=$2 WHERE id=$1")
            .bind(id)
            .bind(next)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        if changed {
            self.changed();
        }
        Ok(true)
    }
}
