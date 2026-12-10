use super::*;
use citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity;
use citadel_platforms::security::{
    ExceptionChange, ExceptionKind, HostRequest, LimitAllowance, PlatformSecurityRepository,
    PolicyError, WorkloadTarget,
};
use citadel_primitives::ResourceType;

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn host_grants_require_reviewed_evidence_and_list_only_visible_active_workloads() {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    for image in [
        json!({"$type": "Build", "BuildProjectId": Uuid::now_v7()}),
        json!({"$type": "External", "RegistryId": Uuid::now_v7(), "ImageTag": "example:stable"}),
    ] {
        check_deployment_host_grant(&pool, image).await;
    }
}

async fn check_deployment_host_grant(pool: &sqlx::PgPool, image: serde_json::Value) {
    let platform = Uuid::now_v7();
    let actor = Uuid::now_v7();
    seed_platform(pool, platform, actor, Uuid::now_v7()).await;
    sqlx::query("UPDATE platforms SET platformdescriptor=$2, workloadpolicy=jsonb_set(workloadpolicy,'{mode}',to_jsonb('Evaluate'::text)) WHERE id=$1")
        .bind(platform).bind(json!({"$type": "Docker"})).execute(pool).await.unwrap();
    let id = Uuid::now_v7();
    let definition = json!({"Image": image, "UpdateBehavior": "Disabled"});
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,controlstate,createdbyactorid) VALUES($1,$5,$2,$4,'Healthy','Idle',$3)")
        .bind(id).bind(platform).bind(actor).bind(&definition).bind(format!("Discovery-{id}")).execute(pool).await.unwrap();
    let store = PostgresPlatformSecurity(pool.clone());
    let target = WorkloadTarget {
        platform,
        kind: ResourceType::Deployment,
        id,
    };
    let mut request = HostRequest {
        metric: ExceptionKind::HostNetwork,
        service: None,
        access: "Host networking".into(),
        image: format!("sha256:{}", "a".repeat(64)),
        fingerprint: "reviewed fingerprint".into(),
        checked_commit: None,
        checked_definition: None,
    };
    let checked =
        citadel_deployments::DeploymentSpec::from_storage_value(definition.clone()).unwrap();
    request.checked_definition = Some(
        sqlx::query_scalar("SELECT encode(sha256($1),'hex')")
            .bind(serde_json::to_vec(&checked).unwrap())
            .fetch_one(pool)
            .await
            .unwrap(),
    );
    let grant = || ExceptionChange::Grant {
        allowance: Box::new(LimitAllowance {
            metric: request.metric,
            maximum: None,
            host_request: Some(request.clone()),
            expires_at: None,
            service: None,
        }),
        reason: "LAN discovery".into(),
        principal: None,
    };
    assert!(matches!(
        store.change_exception(target, actor, 0, grant()).await,
        Err(PolicyError::Invalid(_))
    ));
    sqlx::query("INSERT INTO workloadassessments(platformid,deploymentid,policyrevision,evaluatedat,findings,hostrequests) VALUES ($1,$2,0,now(),ARRAY['Host network'], $3)")
        .bind(platform).bind(id).bind(sqlx::types::Json([&request])).execute(pool).await.unwrap();
    let observed = store
        .findings(platform, ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(observed.unevaluated, 0);
    assert_eq!(observed.items[0].resource_id, id);
    use citadel_adapters::persistence::postgres::deployments::PostgresDeploymentRepository;
    use citadel_deployments::{
        DeploymentImageInfo, DeploymentRepository, RuntimeContainerState, RuntimeDeploymentResult,
    };
    let deployments = PostgresDeploymentRepository::new(pool.clone());
    let actor_id = ActorId::new(actor);
    let mut claim = deployments.claim_apply(actor_id, true, id).await.unwrap();
    if let DeploymentImageInfo::Build { applied_at, .. } = &mut claim.spec.image {
        *applied_at = Some(chrono::Utc::now());
    }
    let result = RuntimeDeploymentResult {
        docker_container_id: format!("container-{id}"),
        docker_image_id: request.image.clone(),
        state: RuntimeContainerState::Running,
    };
    deployments
        .complete_apply(actor_id, &claim, &result, Some(&request.image), &[])
        .await
        .unwrap();
    let definition: serde_json::Value =
        sqlx::query_scalar("SELECT spec FROM deployments WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        store.host_requests(target).await.unwrap(),
        [request.clone()]
    );
    sqlx::query("UPDATE deployments SET spec=spec::jsonb || jsonb_build_object('Command',jsonb_build_array('new')) WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    assert!(store.host_requests(target).await.unwrap().is_empty());
    assert!(matches!(
        store.change_exception(target, actor, 0, grant()).await,
        Err(PolicyError::Invalid(_))
    ));
    sqlx::query("UPDATE deployments SET spec=$2 WHERE id=$1")
        .bind(id)
        .bind(&definition)
        .execute(pool)
        .await
        .unwrap();
    store
        .change_exception(target, actor, 0, grant())
        .await
        .unwrap();
    let after_grant = store
        .findings(platform, ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(after_grant.unevaluated, 1, "the policy revision changed");
    let rows = store
        .exception_workloads(platform, ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id);
    assert_eq!(rows[0].name, format!("Discovery-{id}"));
    assert!(
        store
            .exception_workloads(platform, ActorId::new(actor), false)
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(gen_random_uuid(),$1,1,$2,1,0)")
        .bind(actor).bind(id).execute(pool).await.unwrap();
    assert_eq!(
        store
            .exception_workloads(platform, ActorId::new(actor), false)
            .await
            .unwrap()
            .len(),
        1
    );
    let grants = store.limit_exceptions(target, actor, true).await.unwrap();
    assert_eq!(grants[0].allowance.host_request.as_ref(), Some(&request));
    store
        .change_exception(target, actor, 1, ExceptionChange::Revoke(grants[0].id))
        .await
        .unwrap();
    assert!(
        store
            .exception_workloads(platform, ActorId::new(actor), true)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn ordinary_applying_stack_fences_policy_edits_until_the_release_finishes() {
    use citadel_platforms::security::{PolicyMode, WorkloadPolicy};
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    let (platform, actor, stack, release) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    seed_platform(&pool, platform, actor, Uuid::now_v7()).await;
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,currentstackreleaseid,controlstate,rowversion) VALUES($1,$2,$3,'WebEditor','{}','{}',$4,'Processing',1)")
        .bind(stack).bind(format!("ordinary-{stack}")).bind(actor).bind(release).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version) VALUES($1,$2,$3,'{}',$4,'Applying','1')")
        .bind(release).bind(actor).bind(platform).bind(stack).execute(&pool).await.unwrap();
    let store = PostgresPlatformSecurity(pool.clone());
    let policy = WorkloadPolicy {
        mode: PolicyMode::Evaluate,
        ..Default::default()
    };
    assert!(matches!(
        store
            .replace_policy(platform, 0, actor, policy.clone())
            .await,
        Err(PolicyError::ApplyingWorkload)
    ));
    sqlx::query("UPDATE stackreleases SET status='Pending' WHERE id=$1")
        .bind(release)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store
            .replace_policy(platform, 0, actor, policy.clone())
            .await,
        Err(PolicyError::ApplyingWorkload)
    ));
    let deployment = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,controlstate,createdbyactorid) VALUES($1,'Applying deployment',$2,'{}','Healthy','Idle',$3)")
        .bind(deployment).bind(platform).bind(actor).execute(&pool).await.unwrap();
    let target = WorkloadTarget {
        platform,
        kind: ResourceType::Deployment,
        id: deployment,
    };
    let change = || ExceptionChange::Grant {
        allowance: Box::new(LimitAllowance {
            metric: ExceptionKind::Memory,
            maximum: Some(2048),
            host_request: None,
            service: None,
            expires_at: None,
        }),
        reason: "Pending resize".into(),
        principal: None,
    };
    assert!(
        matches!(
            store.change_exception(target, actor, 0, change()).await,
            Err(PolicyError::ApplyingWorkload)
        ),
        "an unrelated Stack owns the platform revision"
    );
    let swarm_service = Uuid::now_v7();
    sqlx::query("INSERT INTO swarmservices(id,name,dockername,platformid,createdbyactorid,desiredspechash,health,spec,synchronizationstate,updatedat) VALUES($1,$2,$2,$3,$4,'hash','Healthy','{}','InSync',now())")
        .bind(swarm_service).bind(format!("service-{swarm_service}")).bind(platform).bind(actor).execute(&pool).await.unwrap();
    let swarm_target = WorkloadTarget {
        platform,
        kind: ResourceType::SwarmService,
        id: swarm_service,
    };
    assert!(matches!(
        store
            .change_exception(swarm_target, actor, 0, change())
            .await,
        Err(PolicyError::ApplyingWorkload)
    ));
    sqlx::query("UPDATE stackreleases SET status='Healthy' WHERE id=$1")
        .bind(release)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE deployments SET controlstate='Processing',status='Applying' WHERE id=$1")
        .bind(deployment)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store.change_exception(target, actor, 0, change()).await,
        Err(PolicyError::ApplyingWorkload)
    ));
    assert!(matches!(
        store
            .replace_policy(platform, 0, actor, policy.clone())
            .await,
        Err(PolicyError::ApplyingWorkload)
    ));
    sqlx::query("UPDATE deployments SET controlstate='Idle',status='Healthy' WHERE id=$1")
        .bind(deployment)
        .execute(&pool)
        .await
        .unwrap();
    let operation = Uuid::now_v7();
    for state in ["Prepared", "PendingAcceptance"] {
        sqlx::query(
            "UPDATE swarmservices SET operationstate=$2,operationkind='ForceUpdate',
              operationid=$3,targetdesiredspechash=desiredspechash,targetrowversion=rowversion,
              preparedat=now(),operationclusterid='fixture-cluster',operationactorid=$4
              WHERE id=$1",
        )
        .bind(swarm_service)
        .bind(state)
        .bind(operation)
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
        assert!(matches!(
            store
                .replace_policy(platform, 0, actor, policy.clone())
                .await,
            Err(PolicyError::ApplyingWorkload)
        ));
    }
    sqlx::query("UPDATE swarmservices SET operationstate='Accepted' WHERE id=$1")
        .bind(swarm_service)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .replace_policy(platform, 0, actor, policy)
            .await
            .unwrap()
            .revision,
        1
    );
}
