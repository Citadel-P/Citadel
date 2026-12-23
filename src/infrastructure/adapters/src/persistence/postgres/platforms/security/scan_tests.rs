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

async fn platform_fixture(descriptor: &str) -> (PgPool, Uuid) {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',1,0,1048576,$2,0,jsonb_build_object('$type',$3::text),'Online',0)").bind(platform).bind(format!("scan-{platform}")).bind(descriptor).execute(&pool).await.unwrap();
    (pool, platform)
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn runtime_checks_preserve_evidence_and_fence_delayed_results() {
    let (pool, platform) = platform_fixture("Docker").await;
    let actor = citadel_identity::SYSTEM_ACTOR_ID;
    let workload = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,spec,status,createdbyactorid,platformid) VALUES($1,$2,'{}','Stopped',$3,$4)").bind(workload).bind(format!("scan-{workload}")).bind(actor).bind(platform).execute(&pool).await.unwrap();
    let store = PostgresPlatformSecurity(pool.clone());
    sqlx::query("DELETE FROM workloadsecuritychecks WHERE id=$1")
        .bind(workload)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.due(platform).await.unwrap().contains(&workload));
    let catalog = PostgresSchedules::new(pool.clone(), Default::default());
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
    let mut incomplete = claim(&pool, &store, platform, workload).await;
    incomplete.progress.issue = Some("The expected runtime was not found.".into());
    store.finish(&incomplete, "Unverified").await.unwrap();
    let partial = scan::summary(&pool, platform, ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(partial.items[0].findings, ["Test finding"]);
    assert_eq!(partial.items[0].completed_at, visible.items[0].completed_at);
    assert_eq!(partial.complete, 0);
    assert_eq!(partial.items[0].attempt_issue, incomplete.progress.issue);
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
    // Evidence can age out even when the policy revision is unchanged.
    let mut expired = claim(&pool, &store, platform, workload).await;
    expired.progress.oldest = Some(chrono::Utc::now() - chrono::Duration::hours(2));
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

#[tokio::test]
#[ignore = "requires a disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn native_scan_tracks_current_projection_and_invalidates_both_owners() {
    let (pool, platform) = platform_fixture("DockerSwarm").await;
    let store = PostgresPlatformSecurity(pool.clone());
    let owner = Uuid::now_v7();
    let other = Uuid::now_v7();
    for (id, name) in [(owner, "original"), (other, "other")] {
        sqlx::query("INSERT INTO swarmservices(id,name,dockername,platformid,createdbyactorid,spec,health,desiredspechash,synchronizationstate,updatedat,dockerserviceid,observeddockerversion,completedat,operationid,operationkind,operationstate,targetdesiredspechash,targetrowversion,preparedat,operationclusterid,operationactorid)
            VALUES($1,$2,$2,$3,$4,'{}','Healthy','hash','InSync',now(),$2,40,now(),gen_random_uuid(),'Apply','Completed','hash',1,now(),'cluster',$4)")
            .bind(id).bind(name).bind(platform).bind(citadel_identity::SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO swarmserviceprojections(platformid,dockerserviceid,name,mode,image,runningtaskcount,desiredtaskcount,updatestate,ports,networkids,secretids,configids,labels,observedat,versionindex,swarmserviceid,ownership)
        VALUES($1,'original','original','Replicated','example',0,0,'','[]','[]','[]','[]','{}',now(),40,$2,'CitadelService')").bind(platform).bind(owner).execute(&pool).await.unwrap();
    let rule = citadel_platforms::security::Protection::NoNewPrivileges;
    sqlx::query("UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{protections}','[]'), policyrevision=policyrevision+1 WHERE id=$1")
        .bind(platform).execute(&pool).await.unwrap();
    sqlx::query(r#"INSERT INTO workloadsecurityoverrides(id,platformid,swarmserviceid,settings) VALUES($1,$2,$1,'{"protections":{"NoNewPrivileges":"On"}}')"#)
        .bind(owner).bind(platform).execute(&pool).await.unwrap();
    for version in 40..=42_i64 {
        if version > 40 {
            sqlx::query("UPDATE swarmserviceprojections SET versionindex=$2 WHERE platformid=$1")
                .bind(platform)
                .bind(version)
                .execute(&pool)
                .await
                .unwrap();
            let pending: bool = sqlx::query_scalar(
                "SELECT outcome='Pending' AND validuntil IS NULL AND generation>acknowledged FROM workloadsecuritychecks WHERE id=$1",
            ).bind(owner).fetch_one(&pool).await.unwrap();
            assert!(pending);
        }
        let mut work = claim(&pool, &store, platform, owner).await;
        assert!(work.policy.protections.contains(&rule));
        assert_eq!(work.targets.len(), 1);
        assert_eq!(work.targets[0].version, Some(version));
        work.progress.oldest = Some(chrono::Utc::now());
        if version == 41 {
            work.progress.reasons.insert("Test finding".into());
        }
        store.finish(&work, "Complete").await.unwrap();
        let findings: Vec<String> = sqlx::query_scalar(
            "SELECT findings FROM workloadsecuritychecks WHERE id=$1 AND outcome='Complete' AND generation=acknowledged",
        ).bind(owner).fetch_one(&pool).await.unwrap();
        assert_eq!(
            findings,
            work.progress.reasons.into_iter().collect::<Vec<_>>()
        );
    }
    let history: i64 =
        sqlx::query_scalar("SELECT observeddockerversion FROM swarmservices WHERE id=$1")
            .bind(owner)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(history, 40);
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1")
        .bind(owner)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(events, 2);
    for change in [
        "UPDATE swarmserviceprojections SET isstale=true WHERE platformid=$1",
        "UPDATE swarmserviceprojections SET isstale=false,ownership='OwnershipConflict' WHERE platformid=$1",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(change))
            .bind(platform)
            .execute(&pool)
            .await
            .unwrap();
        let missing = claim(&pool, &store, platform, owner).await;
        assert!(missing.targets.is_empty());
        store.finish(&missing, "Unverified").await.unwrap();
    }
    let generations = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT generation FROM workloadsecuritychecks WHERE platformid=$1 ORDER BY id",
        )
        .bind(platform)
        .fetch_all(&pool)
    };
    let before = generations().await.unwrap();
    sqlx::query("UPDATE swarmserviceprojections SET ownership='CitadelService',swarmserviceid=$2 WHERE platformid=$1").bind(platform).bind(other).execute(&pool).await.unwrap();
    assert_eq!(
        generations().await.unwrap(),
        before.iter().map(|g| g + 1).collect::<Vec<_>>()
    );
    for id in [owner, other] {
        let missing = claim(&pool, &store, platform, id).await;
        assert_eq!(missing.policy.protections.contains(&rule), id == owner);
        assert!(missing.targets.is_empty());
        store.finish(&missing, "Unverified").await.unwrap();
    }
    let before_delete = claim(&pool, &store, platform, other).await;
    sqlx::query("DELETE FROM swarmserviceprojections WHERE platformid=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let absent = claim(&pool, &store, platform, other).await;
    assert!(absent.targets.is_empty());
    assert_eq!(absent.generation, before_delete.generation + 1);
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn publication_follows_policy_and_override_writers_lock_order() {
    let (pool, platform) = platform_fixture("Docker").await;
    let workload = Uuid::now_v7();
    let actor = citadel_identity::SYSTEM_ACTOR_ID;
    sqlx::query("INSERT INTO deployments(id,name,spec,status,createdbyactorid,platformid) VALUES($1,$4,'{}','Stopped',$2,$3)").bind(workload).bind(actor).bind(platform).bind(format!("lock-order-{workload}")).execute(&pool).await.unwrap();
    let store = PostgresPlatformSecurity(pool.clone());
    for overridden in [false, true] {
        let mut work = claim(&pool, &store, platform, workload).await;
        work.progress.oldest = Some(chrono::Utc::now());
        work.progress
            .reasons
            .insert(format!("Changed finding {overridden}"));
        let mut writer = pool.begin().await.unwrap();
        let pid: i32 =
            sqlx::query_scalar("SELECT pg_backend_pid() FROM platforms WHERE id=$1 FOR UPDATE")
                .bind(platform)
                .fetch_one(&mut *writer)
                .await
                .unwrap();
        let publisher = PostgresPlatformSecurity(pool.clone());
        let publishing = tokio::spawn(async move { publisher.finish(&work, "Complete").await });
        // Wait until publication is blocked behind the writer before invalidating check rows.
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(pid)
            .fetch_one(&pool)
            .await
            .unwrap()
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("publication waiting on the Platform");
        if overridden {
            sqlx::query("INSERT INTO workloadsecurityoverrides(id,platformid,deploymentid,settings) VALUES($1,$2,$1,jsonb_build_object('protections',jsonb_build_object('NonRoot','On')))")
                .bind(workload).bind(platform).execute(&mut *writer).await.unwrap();
        }
        sqlx::query("UPDATE platforms SET policyrevision=policyrevision+1 WHERE id=$1")
            .bind(platform)
            .execute(&mut *writer)
            .await
            .unwrap();
        writer.commit().await.unwrap();
        publishing.await.unwrap().unwrap();
        let mut fresh = claim(&pool, &store, platform, workload).await;
        assert_eq!(
            fresh
                .policy
                .protections
                .contains(&citadel_platforms::security::Protection::NonRoot),
            overridden
        );
        fresh.progress.oldest = Some(chrono::Utc::now());
        fresh
            .progress
            .reasons
            .insert(format!("Current finding {overridden}"));
        store.finish(&fresh, "Complete").await.unwrap();
    }
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1")
        .bind(workload)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(events, 2);
}
