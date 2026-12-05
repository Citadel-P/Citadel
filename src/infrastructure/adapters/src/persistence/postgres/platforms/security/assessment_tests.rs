use super::record_workload_check;
use citadel_platforms::security::{HostRequest, LimitMetric, PolicyError};
use citadel_primitives::ResourceType;
use sqlx::{PgPool, types::Json};
use std::collections::BTreeMap;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires a disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn clean_service_check_preserves_sibling_evidence_and_rejects_delayed_full_check() {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let platform = Uuid::now_v7();
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    let actor = citadel_identity::SYSTEM_ACTOR_ID;
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'unix:///var/run/docker.sock','Local',1,0,1048576,$2,0,'{}','Online',0)")
        .bind(platform).bind(format!("scope-{platform}")).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,currentstackreleaseid) VALUES($1,$2,$3,'WebEditor','{}','{}',$4)")
        .bind(stack).bind(format!("scope-{stack}")).bind(actor).bind(release).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version) VALUES($1,$2,$3,'{}',$4,'Healthy','1')")
        .bind(release).bind(actor).bind(platform).bind(stack).execute(&pool).await.unwrap();
    let started = chrono::Utc::now();
    let findings: Vec<String> = vec!["api finding".into(), "worker finding".into()];
    let services = BTreeMap::from([
        (findings[0].clone(), Some("api".into())),
        (findings[1].clone(), Some("worker".into())),
    ]);
    let request = HostRequest {
        metric: LimitMetric::HostNetwork,
        service: Some("worker".into()),
        access: "Host networking".into(),
        image: "worker".into(),
        fingerprint: "fixture".into(),
    };
    record_workload_check(
        &pool,
        platform,
        ResourceType::Stack,
        stack,
        0,
        started,
        (
            &findings,
            std::slice::from_ref(&request),
            None,
            Some(&services),
        ),
    )
    .await
    .unwrap();
    record_workload_check(
        &pool,
        platform,
        ResourceType::Stack,
        stack,
        0,
        started + chrono::Duration::seconds(1),
        (&[], &[], Some(&["api".into()]), None),
    )
    .await
    .unwrap();
    assert!(matches!(
        record_workload_check(
            &pool,
            platform,
            ResourceType::Stack,
            stack,
            0,
            started,
            (&[], &[], None, None)
        )
        .await,
        Err(PolicyError::Conflict)
    ));
    let (remaining, requests, complete): (Vec<String>, Json<Vec<HostRequest>>, bool) =
        sqlx::query_as(
            "SELECT findings,hostrequests,complete FROM workloadassessments WHERE stackid=$1",
        )
        .bind(stack)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, ["worker finding"]);
    assert_eq!(requests.0, [request]);
    assert!(!complete);
}
