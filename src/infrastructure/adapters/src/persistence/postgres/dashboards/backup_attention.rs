use super::super::backups::coverage;
use chrono::{DateTime, Utc};
use citadel_backups::{
    BackupCoverageStatus, coverage::CoverageSelection, policies::read_models::BackupPreviewKind,
};
use citadel_dashboards::{DashboardError, DashboardViewer};
use citadel_primitives::{ResourceType, schedule::CronSchedule};
use sqlx::{PgConnection, Row};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct BackupAttention {
    pub unprotected: CoverageSelection,
    pub policies: Vec<Uuid>,
    pub due: Vec<DateTime<Utc>>,
}

/// Calculate time-zone-aware schedule deadlines and match shared storage before
/// the main query counts, ranks or pages owners. Keep the same database snapshot.
pub(super) async fn read(
    connection: &mut PgConnection,
    scope: &str,
    viewer: DashboardViewer,
    tags: &[String],
    service_accounts: bool,
) -> Result<BackupAttention, DashboardError> {
    let sql = format!(
        r#"{scope}
        SELECT o.kind,o.id,o.platform_id,p.cron,coalesce(p.timezone,'UTC') AS zone,
            greatest(p.updatedat,p.lastscheduledrunat) AS anchor
        FROM owners o JOIN backuppolicies p ON o.kind='BackupPolicy' AND o.id=p.id
        JOIN actors a ON a.id=p.runasactorid
        JOIN backuprepositories r ON r.id=p.backuprepositoryid AND r.archivedat IS NULL
        WHERE p.enabled AND p.controlstate='Idle' AND p.cron IS NOT NULL
            AND ($4 OR a.type<>'ServiceAccount')
        UNION ALL
        SELECT kind,id,platform_id,NULL,NULL,NULL FROM owners
        WHERE kind IN ('Deployment','Stack','SwarmService')
          AND ($2 OR $5 IN (SELECT permission FROM global_grants))
          AND ((kind='Deployment' AND id IN (
                    SELECT deploymentid FROM containers WHERE deploymentid IS NOT NULL AND mounts IS NOT NULL
               )) OR (kind IN ('Stack','SwarmService') AND platform_id IN (
                    SELECT platformid FROM containers WHERE mounts->0 IS NOT NULL
               )))
    "#
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(viewer.actor.value())
        .bind(viewer.administrator)
        .bind(tags)
        .bind(service_accounts)
        .bind(ResourceType::BackupPolicy as i32)
        .fetch_all(&mut *connection)
        .await
        .map_err(|e| DashboardError::Storage(e.to_string()))?;
    let mut result = BackupAttention::default();
    let mut selection = CoverageSelection::default();
    let mut platforms = BTreeSet::new();
    let mut owners = Vec::new();
    for row in rows {
        let id = row.get("id");
        let kind = match row.get::<&str, _>("kind") {
            "BackupPolicy" => {
                if let Ok(schedule) = CronSchedule::parse(row.get("cron"), row.get("zone"))
                    && let Some(due) = schedule.next_after(row.get("anchor"))
                {
                    result.policies.push(id);
                    result.due.push(due);
                }
                continue;
            }
            "Deployment" => BackupPreviewKind::Deployment,
            "Stack" => BackupPreviewKind::Stack,
            "SwarmService" => BackupPreviewKind::SwarmService,
            _ => continue,
        };
        let platform = row.get::<Uuid, _>("platform_id");
        selection.add_workload(kind, id);
        owners.push((kind, id, platform));
        platforms.insert(platform);
    }
    if !platforms.is_empty() {
        let platforms: Vec<_> = platforms.into_iter().collect();
        let policies = coverage::policy_rows(
            &mut *connection,
            viewer.actor,
            viewer.administrator,
            &platforms,
        )
        .await
        .map_err(|e| DashboardError::Storage(e.to_string()))?;
        let snapshot = coverage::indexed_inventory(
            connection,
            &platforms,
            Some(&selection),
            policies,
            service_accounts,
        )
        .await
        .map_err(|e| DashboardError::Storage(e.to_string()))?;
        // Policy-owned peers may be loaded for shared mounts, but only selected
        // owners with complete observations can appear in the dashboard.
        for (kind, id, platform) in owners {
            let Some(workload) = snapshot.workload(kind, id, platform) else {
                continue;
            };
            if !workload.complete || workload.volumes.is_empty() {
                continue;
            }
            let summary =
                snapshot.evaluate(platform, &workload.volumes, Some((kind, id)), true, true);
            if summary
                .volumes
                .iter()
                .any(|v| v.status == Some(BackupCoverageStatus::Unprotected))
            {
                result.unprotected.add_workload(kind, id);
            }
        }
    }
    Ok(result)
}
