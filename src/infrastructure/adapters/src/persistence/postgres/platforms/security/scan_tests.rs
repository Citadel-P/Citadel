use super::{PostgresPlatformSecurity, scan};
use crate::persistence::postgres::instance::PostgresSchedules;
use citadel_instance::{SchedulePurpose, ScheduleReader};
use citadel_platforms::security::scan::{ScanClaim, ScanStore};
use citadel_primitives::ActorId;
use sqlx::PgPool;
use uuid::Uuid;

async fn claim(
    pool: &PgPool,
    store: &PostgresPlatformSecurity,
    platform: Uuid,
    workload: Uuid,
) -> ScanClaim {
    sqlx::query("UPDATE workloadsecuritychecks SET dueat=now() WHERE id=$1")
        .bind(workload)
        .execute(pool)
        .await
        .unwrap();
    store
        .claim(platform, workload)
        .await
        .unwrap()
        .expect("eligible workload")
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn runtime_checks_preserve_evidence_and_fence_delayed_results() {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let platform = Uuid::now_v7();
    let workload = Uuid::now_v7();
    let actor = citadel_identity::SYSTEM_ACTOR_ID;
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',1,0,1048576,$2,0,'{\"$type\":\"Docker\"}','Online',0)").bind(platform).bind(format!("scan-{platform}")).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO deployments(id,name,spec,status,createdbyactorid,platformid) VALUES($1,$2,'{}','Stopped',$3,$4)").bind(workload).bind(format!("scan-{workload}")).bind(actor).bind(platform).execute(&pool).await.unwrap();
    let store = PostgresPlatformSecurity(pool.clone());
    sqlx::query("DELETE FROM workloadsecuritychecks WHERE id=$1")
        .bind(workload)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.due(platform).await.unwrap().contains(&workload));
    let catalog = PostgresSchedules(pool.clone());
    let schedule = catalog
        .one(SchedulePurpose::PlatformSecurity, platform)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(schedule.seconds, Some(900));
    assert!(schedule.next_time(chrono::Utc::now()).is_some());
    let mut missing = store.claim(platform, workload).await.unwrap().unwrap();
    missing.progress.oldest = Some(chrono::Utc::now());
    missing.progress.reasons.insert("Test finding".to_owned());
    store.finish(&missing, "Complete").await.unwrap();
    let visible = scan::summary(&pool, platform, ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(
        (visible.total, visible.complete, visible.deviations),
        (1, 1, 1)
    );
    let hidden = scan::summary(&pool, platform, ActorId::new(Uuid::now_v7()), false)
        .await
        .unwrap();
    assert_eq!((hidden.total, hidden.items.len()), (0, 0));
    let incomplete = claim(&pool, &store, platform, workload).await;
    store.finish(&incomplete, "Unverified").await.unwrap();
    let partial = scan::summary(&pool, platform, ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(partial.items[0].findings, ["Test finding"]);
    assert_eq!(partial.items[0].completed_at, visible.items[0].completed_at);
    assert_eq!(partial.complete, 0);
    let mut obsolete = claim(&pool, &store, platform, workload).await;
    obsolete.progress.oldest = Some(chrono::Utc::now());
    sqlx::query("UPDATE platforms SET policyrevision=policyrevision+1 WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    store.finish(&obsolete, "Complete").await.unwrap();
    assert_eq!(
        scan::summary(&pool, platform, ActorId::new(actor), true)
            .await
            .unwrap()
            .items[0]
            .findings,
        ["Test finding"]
    );
    // Expiration alone does not advance the policy revision.
    let mut expired = claim(&pool, &store, platform, workload).await;
    expired.progress.oldest = Some(chrono::Utc::now());
    expired.expires = Some(chrono::Utc::now() - chrono::Duration::seconds(1));
    store.finish(&expired, "Complete").await.unwrap();
    let retained = scan::summary(&pool, platform, ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(retained.items[0].findings, ["Test finding"]);
    assert_eq!(
        retained.items[0].completed_at,
        visible.items[0].completed_at
    );
    assert_eq!(retained.complete, 0);
    assert!(scan::request(&pool, platform).await.unwrap());
    let generation =
        sqlx::query_scalar::<_, i64>("SELECT generation FROM workloadsecuritychecks WHERE id=$1")
            .bind(workload)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(scan::request(&pool, platform).await.unwrap());
    let mut clean = claim(&pool, &store, platform, workload).await;
    assert_eq!(clean.generation, generation);
    clean.progress.oldest = Some(chrono::Utc::now());
    store.finish(&clean, "Complete").await.unwrap();
    let mut again = claim(&pool, &store, platform, workload).await;
    again.progress.oldest = Some(chrono::Utc::now());
    store.finish(&again, "Complete").await.unwrap();
    let changes =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM activityevents WHERE resourceid=$1")
            .bind(workload)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(changes, 2);
    sqlx::query("UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{mode}',to_jsonb('Disabled'::text)),policyrevision=policyrevision+1 WHERE id=$1").bind(platform).execute(&pool).await.unwrap();
    assert!(!scan::request(&pool, platform).await.unwrap());
    let schedule = catalog
        .one(SchedulePurpose::PlatformSecurity, platform)
        .await
        .unwrap()
        .unwrap();
    assert!(!schedule.enabled);
    assert!(schedule.next_time(chrono::Utc::now()).is_none());
    assert!(store.due(platform).await.unwrap().is_empty());
    sqlx::query("DELETE FROM deployments WHERE id=$1")
        .bind(workload)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        scan::summary(&pool, platform, ActorId::new(actor), true)
            .await
            .unwrap()
            .items
            .is_empty()
    );
}
