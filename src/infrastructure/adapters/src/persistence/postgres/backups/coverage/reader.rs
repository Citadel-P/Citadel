//! Authorized, batched coverage inputs. No runtime calls or status decisions.
use super::super::*;
use super::inventory;
use crate::persistence::postgres::backups::scheduling::BackupScheduleAccess;
use citadel_backups::coverage::*;
pub struct PostgresVolumeCoverageReader {
    pool: PgPool,
    access: BackupScheduleAccess,
}
impl PostgresVolumeCoverageReader {
    pub fn new(pool: PgPool, access: BackupScheduleAccess) -> Self {
        Self { pool, access }
    }
}
impl CoverageReader for PostgresVolumeCoverageReader {
    fn snapshot<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        platforms: &'a [Uuid],
        selection: Option<&'a CoverageSelection>,
    ) -> BoxFuture<'a, Result<IndexedCoverage, BackupError>> {
        Box::pin(async move {
            if platforms.is_empty() {
                return Ok(IndexedCoverage::default());
            }
            let rows = policy_rows(&self.pool, actor, administrator, platforms).await?;
            let service_accounts = rows.iter().any(|row| row.get::<bool, _>("service_account"))
                && self.access.service_accounts_enabled().await;
            let mut snapshot = {
                let mut connection = self.pool.acquire().await.map_err(storage)?;
                indexed_inventory(
                    &mut connection,
                    platforms,
                    selection,
                    rows,
                    service_accounts,
                )
                .await?
            };
            if snapshot.policies.is_empty() {
                return Ok(snapshot);
            }
            let targets = selected_targets(&snapshot, selection);
            let mut relevant = std::collections::BTreeSet::new();
            for target in &targets {
                relevant.extend(
                    snapshot
                        .matching_policies(&target.target)
                        .iter()
                        .map(|p| p.id),
                );
            }
            if let Some(selected) = selection {
                for key in workload_keys(selected) {
                    relevant.extend(snapshot.workload_policy_ids(key));
                }
            } else {
                relevant.extend(snapshot.policies.iter().map(|p| p.id));
            }
            let ids = relevant.into_iter().collect::<Vec<_>>();
            let runs = sqlx::query("SELECT latest.* FROM unnest($1::uuid[]) policy_id CROSS JOIN LATERAL (SELECT * FROM backupruns WHERE backuppolicyid=policy_id ORDER BY queuedat DESC,id DESC LIMIT 1) latest")
                .bind(&ids).fetch_all(&self.pool).await.map_err(storage)?.into_iter().map(map_run).collect::<Result<Vec<_>,_>>()?;
            let run_ids = runs.iter().map(|r| r.id).collect::<Vec<_>>();
            let target_platforms: Vec<_> = targets.iter().map(|t| t.target.platform_id).collect();
            let names: Vec<_> = targets.iter().map(|t| t.target.name.as_str()).collect();
            let paths: Vec<_> = targets
                .iter()
                .map(|t| t.target.host_path.as_deref())
                .collect();
            let nodes: Vec<_> = targets
                .iter()
                .map(|t| t.target.docker_node_id.as_deref())
                .collect();
            let items = sqlx::query("SELECT i.* FROM backuprunitems i WHERE backuprunid=ANY($1) AND ($6 OR EXISTS(SELECT 1 FROM unnest($2::uuid[],$3::text[],$4::text[],$5::text[]) t(platformid,name,hostpath,nodeid) WHERE t.platformid=i.platformid AND t.hostpath IS NOT DISTINCT FROM i.hostpath AND t.nodeid IS NOT DISTINCT FROM i.dockernodeid AND (t.hostpath IS NOT NULL OR t.name=i.volumename)))")
                .bind(&run_ids).bind(&target_platforms).bind(&names).bind(&paths).bind(&nodes).bind(selection.is_none())
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(map_run_item)
                .collect::<Result<Vec<_>, _>>()?;
            let mut by_run = std::collections::HashMap::<Uuid, Vec<BackupRunItem>>::new();
            for item in items {
                by_run.entry(item.backup_run_id).or_default().push(item);
            }
            for mut run in runs {
                run.items = by_run.remove(&run.id).unwrap_or_default();
                snapshot.attach_run(run);
            }
            let ids: Vec<_> = snapshot.policies.iter().map(|p| p.id).collect();
            let rows=sqlx::query("SELECT i.platformid,i.volumename,i.hostpath,i.dockernodeid,MAX(COALESCE(i.completedat,r.completedat,r.queuedat)) AS at FROM backuprunitems i JOIN backupruns r ON r.id=i.backuprunid WHERE r.backuppolicyid=ANY($1) AND i.platformid=ANY($2) AND i.status='Succeeded' AND i.resticsnapshotid IS NOT NULL AND r.snapshotavailability='Available' AND ($7 OR EXISTS(SELECT 1 FROM unnest($3::uuid[],$4::text[],$5::text[],$6::text[]) t(platformid,name,hostpath,nodeid) WHERE t.platformid=i.platformid AND t.hostpath IS NOT DISTINCT FROM i.hostpath AND t.nodeid IS NOT DISTINCT FROM i.dockernodeid AND (t.hostpath IS NOT NULL OR t.name=i.volumename))) GROUP BY i.platformid,i.volumename,i.hostpath,i.dockernodeid")
                .bind(&ids).bind(platforms).bind(&target_platforms).bind(&names).bind(&paths).bind(&nodes).bind(selection.is_none()).fetch_all(&self.pool).await.map_err(storage)?;
            for r in rows {
                let host: Option<String> = r.try_get("hostpath").map_err(storage)?;
                snapshot.record_success(
                    StorageTarget {
                        platform_id: r.try_get("platformid").map_err(storage)?,
                        name: host
                            .clone()
                            .unwrap_or(r.try_get("volumename").map_err(storage)?),
                        host_path: host,
                        docker_node_id: r.try_get("dockernodeid").map_err(storage)?,
                    },
                    r.try_get("at").map_err(storage)?,
                );
            }
            Ok(snapshot)
        })
    }
}

pub async fn volume_coverage(
    reader: &PostgresVolumeCoverageReader,
    actor: ActorId,
    administrator: bool,
    platform: Uuid,
    volumes: &[(String, Option<String>)],
    scheduling_available: bool,
) -> Result<Vec<summaries::VolumeBackupCoverage>, BackupError> {
    let targets = volumes
        .iter()
        .map(|(name, node)| ObservedStorage {
            target: StorageTarget {
                platform_id: platform,
                name: name.clone(),
                docker_node_id: node.clone(),
                host_path: None,
            },
            included: false,
        })
        .collect::<Vec<_>>();
    let selection = CoverageSelection {
        volumes: targets.iter().map(|t| t.target.clone()).collect(),
        ..Default::default()
    };
    let snapshot = reader
        .snapshot(actor, administrator, &[platform], Some(&selection))
        .await?;
    Ok(targets
        .iter()
        .map(|target| {
            let mut summary = snapshot.evaluate(
                platform,
                std::slice::from_ref(target),
                None,
                true,
                scheduling_available,
            );
            let v = summary.volumes.remove(0);
            let policies = snapshot.matching_policies(&v.target);
            let latest = policies
                .iter()
                .copied()
                .filter_map(|p| p.latest_run.as_ref())
                .max_by_key(|r| (r.queued_at, r.id));
            summaries::VolumeBackupCoverage {
                platform_id: platform,
                volume_name: v.target.name,
                docker_node_id: v.target.docker_node_id,
                status: v.status.unwrap_or(BackupCoverageStatus::Warning),
                policy_count: v.policy_ids.len() as i32,
                policies: policies
                    .into_iter()
                    .map(|p| summaries::VolumeCoveragePolicy {
                        id: p.id,
                        name: p.name.clone(),
                        enabled: p.enabled,
                        schedule_configured: p.scheduled(),
                    })
                    .collect(),
                reasons: summary.reasons,
                last_run_id: latest.map(|r| r.id),
                last_run_status: latest.map(|r| r.status),
                last_run_at: latest.map(|r| r.completed_at.unwrap_or(r.queued_at)),
                last_successful_run_at: v.last_successful_run_at,
            }
        })
        .collect())
}
impl summaries::VolumeCoverageReader for PostgresVolumeCoverageReader {
    fn volume_coverage<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        platform: Uuid,
        volumes: &'a [(String, Option<String>)],
        scheduling_available: bool,
    ) -> BoxFuture<'a, Result<Vec<summaries::VolumeBackupCoverage>, BackupError>> {
        Box::pin(volume_coverage(
            self,
            actor,
            administrator,
            platform,
            volumes,
            scheduling_available,
        ))
    }
}

fn workload_keys(
    selection: &CoverageSelection,
) -> impl Iterator<
    Item = (
        citadel_backups::policies::read_models::BackupPreviewKind,
        Uuid,
    ),
> + '_ {
    use citadel_backups::policies::read_models::BackupPreviewKind::*;
    [
        (Deployment, &selection.deployments),
        (Stack, &selection.stacks),
        (SwarmService, &selection.services),
    ]
    .into_iter()
    .flat_map(|(kind, ids)| ids.iter().map(move |id| (kind, *id)))
}

fn selected_targets(
    snapshot: &CoverageSnapshot,
    selection: Option<&CoverageSelection>,
) -> Vec<ObservedStorage> {
    let mut targets = std::collections::BTreeMap::new();
    if let Some(selected) = selection {
        for target in &selected.volumes {
            targets.insert(target.clone(), false);
        }
    }
    let workloads = selection.map(|s| workload_keys(s).collect::<std::collections::BTreeSet<_>>());
    let ids = selection.map(|s| {
        s.containers
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
    });
    let keys: std::collections::BTreeSet<_> = selection
        .into_iter()
        .flat_map(|s| {
            s.container_keys
                .iter()
                .map(|(p, node, id)| (*p, node.as_deref(), id.as_str()))
        })
        .collect();
    for workload in &snapshot.workloads {
        if workloads
            .as_ref()
            .is_none_or(|set| set.contains(&(workload.kind, workload.id)))
        {
            for v in &workload.volumes {
                targets.insert(v.target.clone(), v.included);
            }
        }
    }
    for container in &snapshot.containers {
        if ids.as_ref().is_none_or(|set| set.contains(&container.id))
            || keys.contains(&(
                container.platform_id,
                container.docker_node_id.as_deref(),
                container.docker_id.as_str(),
            ))
        {
            for v in &container.volumes {
                targets.insert(v.target.clone(), v.included);
            }
        }
    }
    targets
        .into_iter()
        .map(|(target, included)| ObservedStorage { target, included })
        .collect()
}

// The dashboard needs policy matching but no run history. Share authorization,
// target identity and incomplete-inventory handling with the resource badges.
pub(crate) async fn policy_rows(
    connection: impl sqlx::PgExecutor<'_>,
    actor: ActorId,
    administrator: bool,
    platforms: &[Uuid],
) -> Result<Vec<sqlx::postgres::PgRow>, BackupError> {
    let query = format!(
        r#"{AUTHORIZED_CTE}
                SELECT p.id,p.name,p.enabled,p.cron,p.source, a.type='ServiceAccount' AS service_account, (br.archivedat IS NULL AND br.status='Ready') AS ready
                FROM backuppolicies p JOIN backuprepositories br ON br.id=p.backuprepositoryid JOIN actors a ON a.id=p.runasactorid
                WHERE p.archivedat IS NULL
                AND (
                    COALESCE(p.source->>'platformId',p.source->>'PlatformId')=ANY(SELECT unnest($5::uuid[])::text)
                    OR EXISTS(SELECT 1 FROM deployments d WHERE d.platformid=ANY($5) AND d.id::text=COALESCE(p.source->>'deploymentId',p.source->>'DeploymentId'))
                    OR EXISTS(SELECT 1 FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE r.platformid=ANY($5) AND s.id::text=COALESCE(p.source->>'stackId',p.source->>'StackId'))
                    OR EXISTS(SELECT 1 FROM swarmservices s WHERE s.platformid=ANY($5) AND s.id::text=COALESCE(p.source->>'swarmServiceId',p.source->>'SwarmServiceId'))
                )
                AND ($4 OR (SELECT allowed FROM global_access) OR EXISTS (
                    SELECT 1 FROM actor_scope scope JOIN resourceaccesses access ON access.actorid=scope.actorid
                    WHERE access.resourcetype=$2 AND access.resourceid=p.id AND access.permissionlevel=ANY($3)))"#
    );
    sqlx::query(AssertSqlSafe(query.as_str()))
        .bind(actor.value())
        .bind(ResourceType::BackupPolicy as i32)
        .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
        .bind(administrator)
        .bind(platforms)
        .fetch_all(connection)
        .await
        .map_err(storage)
}

pub(crate) async fn indexed_inventory(
    connection: &mut sqlx::PgConnection,
    platforms: &[Uuid],
    selection: Option<&CoverageSelection>,
    rows: Vec<sqlx::postgres::PgRow>,
    service_accounts: bool,
) -> Result<IndexedCoverage, BackupError> {
    let mut snapshot = CoverageSnapshot::default();
    let mut inventory_selection = selection.cloned().unwrap_or_default();
    for row in rows {
        let source: sqlx::types::Json<spec::BackupSourceSpec> =
            row.try_get("source").map_err(storage)?;
        if let Some((kind, id)) = source_identity(&source.0) {
            inventory_selection.add_workload(kind, id);
        }
        snapshot.policies.push(CoveragePolicy {
            id: row.try_get("id").map_err(storage)?,
            name: row.try_get("name").map_err(storage)?,
            enabled: row.try_get("enabled").map_err(storage)?,
            cron: row.try_get("cron").map_err(storage)?,
            source: source.0,
            service_account_paused: !service_accounts
                && row.try_get::<bool, _>("service_account").map_err(storage)?,
            repository_ready: row.try_get("ready").map_err(storage)?,
            latest_run: None,
        });
    }
    for ids in [
        &mut inventory_selection.deployments,
        &mut inventory_selection.stacks,
        &mut inventory_selection.services,
    ] {
        ids.sort_unstable();
        ids.dedup();
    }
    inventory::read(
        connection,
        platforms,
        selection.map(|_| &inventory_selection),
        &mut snapshot,
    )
    .await?;
    let owners = snapshot
        .workloads
        .iter()
        .map(|w| (w.kind, w.id))
        .collect::<std::collections::BTreeSet<_>>();
    snapshot.policies.retain(|p| match &p.source {
        spec::BackupSourceSpec::DockerVolume { platform_id, .. }
        | spec::BackupSourceSpec::BindMount { platform_id, .. } => platforms.contains(platform_id),
        source => source_identity(source).is_some_and(|key| owners.contains(&key)),
    });
    Ok(snapshot.indexed())
}
