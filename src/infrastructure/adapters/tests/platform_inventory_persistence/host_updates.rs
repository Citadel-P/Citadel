use super::*;
use chrono::Duration;
use citadel_adapters::persistence::postgres::alerts::PostgresAlertRepository;
use citadel_platforms::host_updates::HostUpdates;
use citadel_platforms::jobs::{ResourceInventory, ResourceSnapshot};

const SECURITY: &str = "PlatformHostSecurityUpdatesAvailable";
const STALE: &str = "PlatformHostUpdateChecksStale";

async fn evaluate(alerts: &PostgresAlertRepository) {
    let owner = Uuid::now_v7();
    while alerts.process_pending_observation(owner).await.unwrap() {}
}

async fn open_hosts(pool: &sqlx::PgPool, platform: Uuid, kind: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT info->>'DockerNodeId' FROM alertevents WHERE resourceid=$1 AND type=$2 AND resolvedat IS NULL ORDER BY 1")
        .bind(platform).bind(kind).fetch_all(pool).await.unwrap()
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn host_alerts_use_fresh_results_and_isolate_swarm_nodes() {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    let platform = Uuid::now_v7();
    seed_platform(&pool, platform, Uuid::now_v7(), Uuid::now_v7()).await;
    let store = PostgresInventoryProjectionStore::new(pool.clone());
    let alerts = PostgresAlertRepository::new(pool.clone());
    let mut inventory = snapshot(platform, false);
    let swarm = inventory.swarm.as_mut().unwrap();
    let mut worker = swarm.nodes[0].clone();
    worker.id = "node-2".into();
    worker.hostname = "worker-2".into();
    worker.role = "worker".into();
    worker.is_leader = false;
    swarm.nodes.push(worker);
    store.persist(&inventory).await.unwrap();
    let monitored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM hostupdatealertstates WHERE platformid=$1")
            .bind(platform)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        monitored, 0,
        "hosts without PackageKit should never go stale"
    );

    let disabled: bool = sqlx::query_scalar("SELECT status='Disabled' AND severity='Warning' FROM alertrules WHERE type=$1 AND createdbyactorid=$2")
        .bind(STALE).bind(Uuid::from_u128(1)).fetch_one(&pool).await.unwrap();
    assert!(disabled);
    // Enable monitoring only for this fixture's Platform.
    sqlx::query("INSERT INTO alertrules(id,name,type,severity,status,limitedto,quiethours,createdbyactorid) VALUES($1,'test stale host',$2,'Warning','Enabled',$3,'[]',$4)")
        .bind(Uuid::now_v7()).bind(STALE).bind(json!([{"resourceId":platform}])).bind(Uuid::from_u128(1)).execute(&pool).await.unwrap();
    let start = Utc::now() - Duration::minutes(1);
    let report = |count, offset, unavailable| {
        let checked = start + Duration::seconds(offset);
        let mut info = inventory.info.clone();
        info.host_updates = Some(HostUpdates {
            queried_at: Some(checked),
            refreshed_at: Some(checked),
            security_count: Some(count),
            total: count,
            unavailable,
            ..Default::default()
        });
        ResourceSnapshot {
            platform_id: platform,
            observed_at: Utc::now(),
            inventory: ResourceInventory::HostUpdates(Box::new(info)),
        }
    };
    store.persist_resource(&report(2, 0, false)).await.unwrap();
    // An independent node already has its own persisted PackageKit result.
    sqlx::query("INSERT INTO hostupdatealertstates(platformid,nodeid,queriedat,refreshedat,securitycount) VALUES($1,'node-2',$2,$2,3)")
        .bind(platform).bind(start).execute(&pool).await.unwrap();
    evaluate(&alerts).await;
    assert_eq!(
        open_hosts(&pool, platform, SECURITY).await,
        ["node-1", "node-2"]
    );

    store.persist_resource(&report(0, 1, true)).await.unwrap();
    store.persist_resource(&report(0, -1, false)).await.unwrap();
    let retained: serde_json::Value = sqlx::query_scalar(
        "SELECT platformdescriptor::jsonb->'hostUpdates' FROM platforms WHERE id=$1",
    )
    .bind(platform)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(retained["total"], 2);
    assert_eq!(retained["unavailable"], true);
    evaluate(&alerts).await;
    assert_eq!(
        open_hosts(&pool, platform, SECURITY).await,
        ["node-1", "node-2"]
    );

    sqlx::query("UPDATE hostupdatealertstates SET refreshedat=now()-interval '12 hours',dueat=now() WHERE platformid=$1 AND nodeid='node-1'")
        .bind(platform).execute(&pool).await.unwrap();
    evaluate(&alerts).await;
    assert_eq!(open_hosts(&pool, platform, STALE).await, ["node-1"]);
    assert_eq!(
        open_hosts(&pool, platform, SECURITY).await,
        ["node-1", "node-2"]
    );

    store.persist_resource(&report(0, 2, false)).await.unwrap();
    evaluate(&alerts).await;
    assert!(open_hosts(&pool, platform, STALE).await.is_empty());
    let notes: Vec<String> = sqlx::query_scalar("SELECT resolutionnote FROM alertevents WHERE resourceid=$1 AND resolvedat IS NOT NULL AND info->>'DockerNodeId'='node-1'")
        .bind(platform).fetch_all(&pool).await.unwrap();
    assert!(
        notes
            .iter()
            .any(|note| note.contains("zero pending security updates"))
    );
    assert!(
        notes
            .iter()
            .any(|note| note.contains("within the last 12 hours"))
    );
    assert_eq!(open_hosts(&pool, platform, SECURITY).await, ["node-2"]);

    store.mark_swarm_stale(platform, Utc::now()).await.unwrap();
    for count in [0_i64, 3] {
        // This is a new, authenticated sample from a node whose last manager view is stale.
        sqlx::query("UPDATE hostupdatealertstates SET securitycount=$2,dueat=now() WHERE platformid=$1 AND nodeid='node-2'")
            .bind(platform).bind(count).execute(&pool).await.unwrap();
        evaluate(&alerts).await;
        assert_eq!(
            open_hosts(&pool, platform, SECURITY)
                .await
                .contains(&"node-2".into()),
            count > 0
        );
    }
    sqlx::query("UPDATE hostupdatealertstates SET refreshedat=now()-interval '12 hours',dueat=now() WHERE platformid=$1 AND nodeid='node-2'")
        .bind(platform).execute(&pool).await.unwrap();
    evaluate(&alerts).await;
    assert_eq!(open_hosts(&pool, platform, STALE).await, ["node-2"]);
    assert_eq!(open_hosts(&pool, platform, SECURITY).await, ["node-2"]);
    inventory.observed_at = Utc::now();
    inventory
        .swarm
        .as_mut()
        .unwrap()
        .nodes
        .retain(|node| node.id != "node-2");
    store.persist(&inventory).await.unwrap();
    assert!(open_hosts(&pool, platform, SECURITY).await.is_empty());
    assert!(open_hosts(&pool, platform, STALE).await.is_empty());
    let remaining: Vec<String> =
        sqlx::query_scalar("SELECT nodeid FROM hostupdatealertstates WHERE platformid=$1")
            .bind(platform)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, ["node-1"]);
    let reason: String = sqlx::query_scalar("SELECT resolutionnote FROM alertevents WHERE resourceid=$1 AND info->>'DockerNodeId'='node-2' AND type=$2 ORDER BY createdat DESC LIMIT 1")
        .bind(platform).bind(SECURITY).fetch_one(&pool).await.unwrap();
    assert_eq!(reason, "Node removed from Swarm.");
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn standalone_checks_recover_without_a_new_incident_on_replay() {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let platform = Uuid::now_v7();
    seed_platform(&pool, platform, Uuid::now_v7(), Uuid::now_v7()).await;
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let store = PostgresInventoryProjectionStore::new(pool.clone());
    let alerts = PostgresAlertRepository::new(pool.clone());
    let mut info = snapshot(platform, false).info;
    info.swarm = None;
    let now = Utc::now();
    for (count, checked) in [
        (1, now - Duration::minutes(1)),
        (1, now - Duration::minutes(1)),
        (0, now),
    ] {
        info.host_updates = Some(HostUpdates {
            queried_at: Some(checked),
            refreshed_at: Some(checked),
            security_count: Some(count),
            total: count,
            ..Default::default()
        });
        store
            .persist_resource(&ResourceSnapshot {
                platform_id: platform,
                observed_at: now,
                inventory: ResourceInventory::Platform(Box::new(info.clone())),
            })
            .await
            .unwrap();
        evaluate(&alerts).await;
        assert_eq!(
            open_hosts(&pool, platform, SECURITY).await.len(),
            usize::from(count > 0)
        );
    }
    let incidents: i64 =
        sqlx::query_scalar("SELECT count(*) FROM alertevents WHERE resourceid=$1 AND type=$2")
            .bind(platform)
            .bind(SECURITY)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(incidents, 1);
}
