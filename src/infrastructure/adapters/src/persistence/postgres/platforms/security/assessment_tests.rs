use super::record_workload_check;
use citadel_platforms::security::{ExceptionKind, HostRequest, PolicyError};
use citadel_primitives::ResourceType;
use sqlx::{PgPool, types::Json};
use std::collections::BTreeMap;
use uuid::Uuid;

fn scope(service: &str, message: &str) -> super::StackFindingScope {
    super::StackFindingScope {
        service: service.into(),
        message: message.into(),
    }
}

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
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$3,'Local',1,0,1048576,$2,0,'{}','Online',0)")
        .bind(platform).bind(format!("scope-{platform}")).bind(format!("unix:///tmp/{platform}.sock")).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,currentstackreleaseid) VALUES($1,$2,$3,'WebEditor','{}','{}',$4)")
        .bind(stack).bind(format!("scope-{stack}")).bind(actor).bind(release).execute(&pool).await.unwrap();
    let source = serde_json::json!({"$type":"WebEditor", "ComposeFile":"services: {}",
        "BuildImageBindings":[{"ServiceName":"api","BuildProjectId":Uuid::now_v7()}]});
    sqlx::query("INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version) VALUES($1,$2,$3,$5,$4,'Healthy','1')")
        .bind(release).bind(actor).bind(platform).bind(stack).bind(&source).execute(&pool).await.unwrap();
    let started = chrono::Utc::now();
    let findings: Vec<String> = vec!["api finding".into(), "worker finding".into()];
    let services = BTreeMap::from([
        (findings[0].clone(), scope("api", "common remedy")),
        (findings[1].clone(), scope("worker", "common remedy")),
    ]);
    let request = HostRequest {
        metric: ExceptionKind::HostNetwork,
        service: Some("worker".into()),
        access: "Host networking".into(),
        image: "worker".into(),
        fingerprint: "fixture".into(),
        checked_commit: None,
        checked_definition: None,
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
    let [checked] = requests.0.as_slice() else {
        panic!("expected one checked Stack request")
    };
    assert!(checked.checked_definition.is_some());
    let mut request = request;
    request.checked_definition = checked.checked_definition.clone();
    assert_eq!(checked, &request);
    assert!(!complete);
    sqlx::query("UPDATE platforms SET policyrevision=policyrevision+1 WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    use citadel_platforms::security::PlatformSecurityRepository;
    let store = super::PostgresPlatformSecurity(pool.clone());
    let target = citadel_platforms::security::WorkloadTarget {
        platform,
        kind: ResourceType::Stack,
        id: stack,
    };
    sqlx::query("UPDATE stackreleases SET spec=jsonb_set(spec::jsonb,'{BuildImageBindings,0,AppliedAt}',to_jsonb(now())) WHERE id=$1")
        .bind(release).execute(&pool).await.unwrap();
    assert_eq!(
        store.host_requests(target).await.unwrap(),
        vec![request.clone()]
    );
    sqlx::query("UPDATE stackreleases SET spec=jsonb_set(spec::jsonb,'{ComposeFile}',to_jsonb('services: {new: {image: nginx}}'::text)) WHERE id=$1")
        .bind(release).execute(&pool).await.unwrap();
    assert!(store.host_requests(target).await.unwrap().is_empty());
    let old_request = citadel_platforms::security::ExceptionChange::Grant {
        allowance: Box::new(citadel_platforms::security::LimitAllowance {
            metric: request.metric,
            maximum: None,
            host_request: Some(request.clone()),
            service: request.service.clone(),
            expires_at: None,
        }),
        principal: None,
        reason: "Reviewed configuration".into(),
    };
    assert!(matches!(
        store.change_exception(target, actor, 1, old_request).await,
        Err(PolicyError::Invalid(
            "The workload request changed. Review the latest check."
        ))
    ));

    let report = store
        .findings(platform, citadel_primitives::ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(report.unevaluated, 1);
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].resource_id, stack);
    assert_eq!(report.items[0].revision, 0);
    assert_eq!(report.items[0].reasons, ["common remedy"]);

    let api_findings = vec!["new api finding".to_string()];
    let api_scope = BTreeMap::from([(api_findings[0].clone(), scope("api", "new api finding"))]);
    for (offset, service, findings) in [
        (2, "api", api_findings.as_slice()),
        (3, "worker", &[]),
        (4, "api", &[]),
    ] {
        record_workload_check(
            &pool,
            platform,
            ResourceType::Stack,
            stack,
            1,
            started + chrono::Duration::seconds(offset),
            (
                findings,
                &[],
                Some(&[service.into()]),
                (!findings.is_empty()).then_some(&api_scope),
            ),
        )
        .await
        .unwrap();
        let report = store
            .findings(platform, citadel_primitives::ActorId::new(actor), true)
            .await
            .unwrap();
        let Json(requests) = sqlx::query_scalar::<_, Json<Vec<HostRequest>>>(
            "SELECT hostrequests FROM workloadassessments WHERE stackid=$1",
        )
        .bind(stack)
        .fetch_one(&pool)
        .await
        .unwrap();
        if offset == 2 {
            assert_eq!(requests.as_slice(), std::slice::from_ref(&request));
        } else {
            assert!(requests.is_empty());
        }
        match offset {
            2 => {
                assert!(report.items[0].mixed_revisions);
                assert_eq!(report.items[0].revision, 0);
                assert_eq!(
                    report.items[0].reasons,
                    ["common remedy", "new api finding"]
                );
            }
            3 => {
                assert!(!report.items[0].mixed_revisions);
                assert_eq!(report.items[0].revision, 1);
                assert_eq!(report.items[0].reasons, ["new api finding"]);
            }
            _ => assert!(report.items.is_empty()),
        }
    }

    // Existing installations can retain message-keyed evidence until that service is checked.
    sqlx::query("UPDATE workloadassessments SET findings=ARRAY['legacy warning'],findingservices=$2 WHERE stackid=$1")
        .bind(stack).bind(serde_json::json!({"legacy warning": "worker"})).execute(&pool).await.unwrap();
    record_workload_check(
        &pool,
        platform,
        ResourceType::Stack,
        stack,
        1,
        started + chrono::Duration::seconds(5),
        (&[], &[], Some(&["api".into()]), None),
    )
    .await
    .unwrap();
    let report = store
        .findings(platform, citadel_primitives::ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(report.items[0].reasons, ["legacy warning"]);
}
