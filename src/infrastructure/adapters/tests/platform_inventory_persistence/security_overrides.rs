use super::*;
use citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity;
use citadel_platforms::security::{
    PlatformSecurityRepository, PolicyError, Protection, RuleOverride, WorkloadOverrides,
    WorkloadTarget,
};
use citadel_primitives::ResourceType;

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_activity_filters_overrides_by_optional_platform_and_workload_access() {
    use citadel_activities::{
        ActivityAccess, ActivityEventType, ActivityFilter, ActivityQueryStore, ActivityResourceType,
    };
    use citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore;
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let actor = Uuid::now_v7();
    let viewer = ActivityAccess {
        actor_id: ActorId::new(actor),
        administrator: false,
    };
    let store = PostgresActivityStore::new(pool.clone());
    let platforms = [Uuid::now_v7(), Uuid::now_v7()];
    for platform in platforms {
        seed_platform(&pool, platform, actor, Uuid::now_v7()).await;
    }
    for (kind, event) in [
        (
            ResourceType::Deployment,
            ActivityEventType::DeploymentSecurityOverridesChanged,
        ),
        (
            ResourceType::Stack,
            ActivityEventType::StackSecurityOverridesChanged,
        ),
        (
            ResourceType::SwarmService,
            ActivityEventType::SwarmServiceSecurityOverridesChanged,
        ),
    ] {
        let visible = Uuid::now_v7();
        let info = serde_json::json!({
            "$type": event.as_database_str(), "previous": {}, "current": {}, "reason": "Policy updated"
        }).to_string();
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(gen_random_uuid(),$1,1,$2,$3,0)")
            .bind(actor).bind(visible).bind(kind as i32).execute(&pool).await.unwrap();
        for platform in platforms {
            for workload in [visible, Uuid::now_v7()] {
                sqlx::query("INSERT INTO activityevents(id,createdbyactorid,platformid,resourceid,resourcename,resourcetype,eventtype,info,status)
                    VALUES(gen_random_uuid(),$1,$2,$3,'workload',$4,$5,$6,'Success')")
                    .bind(actor).bind(platform).bind(workload).bind(format!("{kind:?}")).bind(event.as_database_str())
                    .bind(&info)
                    .execute(&pool).await.unwrap();
            }
        }
        for (resource_id, expected) in [(None, 2), (Some(platforms[0]), 1)] {
            let filter = ActivityFilter {
                resource_id,
                resource_type: Some(ActivityResourceType::Platform),
                event_type: Some(event),
                ..Default::default()
            };
            let page = store
                .list_authorized(&viewer, filter.validated().unwrap())
                .await
                .unwrap();
            assert_eq!(page.total_count, expected, "{event:?}");
            assert_eq!(page.items.len() as i64, expected);
            assert!(page.items.iter().all(|row| row.resource_id == Some(visible)
                && row.event_type == event
                && (resource_id.is_none() || row.platform_id == resource_id)));
        }
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn overrides_pin_rules_fence_writes_and_list_only_visible_workloads() {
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
        check_deployment_overrides(&pool, image).await;
    }
}

async fn check_deployment_overrides(pool: &sqlx::PgPool, image: serde_json::Value) {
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
    let settings = WorkloadOverrides {
        protections: [(Protection::NonRoot, RuleOverride::On)].into(),
        ..Default::default()
    };
    assert!(matches!(
        store
            .replace_overrides(target, actor, 0, settings.clone(), String::new(), false)
            .await,
        Err(PolicyError::TeamRequired)
    ));
    // A missing Activity actor makes the write fail. The replacement and
    // revision must roll back together before the two real writers race.
    assert!(
        store
            .replace_overrides(
                target,
                Uuid::now_v7(),
                0,
                settings.clone(),
                String::new(),
                true
            )
            .await
            .is_err()
    );
    let (unchanged, empty) = store
        .workload_policy(platform, target.kind, id)
        .await
        .unwrap();
    assert_eq!(unchanged.revision, 0);
    assert_eq!(empty.count(), 0);
    let save = || store.replace_overrides(target, actor, 0, settings.clone(), String::new(), true);
    let (first, second) = tokio::join!(save(), save());
    assert!(matches!(
        (first, second),
        (Ok(true), Err(PolicyError::Conflict)) | (Err(PolicyError::Conflict), Ok(true))
    ));
    assert!(
        !store
            .replace_overrides(target, actor, 1, settings.clone(), String::new(), true)
            .await
            .unwrap()
    );
    assert!(matches!(
        store
            .replace_overrides(target, actor, 0, Default::default(), "Reset".into(), true)
            .await,
        Err(PolicyError::Conflict)
    ));
    let (base, saved) = store
        .workload_policy(platform, target.kind, id)
        .await
        .unwrap();
    assert_eq!(saved, settings);
    assert_eq!(base.revision, 1);
    assert!(
        saved
            .resolve(&base.policy)
            .unwrap()
            .protections
            .contains(&Protection::NonRoot)
    );
    let (_, rows) = store
        .override_workloads(platform, ActorId::new(actor), true)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id);
    assert_eq!(rows[0].name, format!("Discovery-{id}"));
    assert!(
        store
            .override_workloads(platform, ActorId::new(actor), false)
            .await
            .unwrap()
            .1
            .is_empty()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(gen_random_uuid(),$1,1,$2,1,0)")
        .bind(actor).bind(id).execute(pool).await.unwrap();
    assert_eq!(
        store
            .override_workloads(platform, ActorId::new(actor), false)
            .await
            .unwrap()
            .1
            .len(),
        1
    );
    assert!(matches!(
        store
            .replace_overrides(target, actor, 1, Default::default(), String::new(), false)
            .await,
        Err(PolicyError::Invalid(_))
    ));
    assert!(
        store
            .replace_overrides(
                target,
                actor,
                1,
                Default::default(),
                "Restore platform defaults".into(),
                false
            )
            .await
            .unwrap()
    );
    let events:i64=sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentSecurityOverridesChanged'").bind(id).fetch_one(pool).await.unwrap();
    assert_eq!(events, 2);
    assert!(
        store
            .override_workloads(platform, ActorId::new(actor), true)
            .await
            .unwrap()
            .1
            .is_empty()
    );
    let clone = Uuid::now_v7();
    store
        .replace_overrides(target, actor, 2, settings, String::new(), true)
        .await
        .unwrap();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) SELECT $2,name || '-copy',platformid,spec,'Created',createdbyactorid FROM deployments WHERE id=$1")
        .bind(id).bind(clone).execute(pool).await.unwrap();
    assert_eq!(
        store
            .workload_policy(platform, target.kind, clone)
            .await
            .unwrap()
            .1
            .count(),
        0
    );
    sqlx::query("DELETE FROM deployments WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE deployments SET name=$2 WHERE id=$1")
        .bind(clone)
        .bind(format!("Discovery-{id}"))
        .execute(pool)
        .await
        .unwrap();
    assert!(
        store
            .override_workloads(platform, ActorId::new(actor), true)
            .await
            .unwrap()
            .1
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
    let change = || WorkloadOverrides {
        protections: [(Protection::NonRoot, RuleOverride::On)].into(),
        ..Default::default()
    };
    assert!(
        matches!(
            store
                .replace_overrides(target, actor, 0, change(), String::new(), true)
                .await,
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
            .replace_overrides(swarm_target, actor, 0, change(), String::new(), true)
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
        store
            .replace_overrides(target, actor, 0, change(), String::new(), true)
            .await,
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
    use citadel_adapters::persistence::postgres::platforms::containers::repository::PostgresContainerRepository;
    use citadel_platforms::containers::{
        ContainerAction, ContainerRepository, ContainerSelectionKind,
    };
    let other_platform = Uuid::now_v7();
    seed_platform(&pool, other_platform, actor, Uuid::now_v7()).await;
    let containers = [Uuid::now_v7(), Uuid::now_v7()];
    for (id, host, owner) in [
        (containers[0], other_platform, None),
        (containers[1], platform, Some(deployment)),
    ] {
        sqlx::query("INSERT INTO containers(id,platformid,dockercontainerid,dockerimageid,name,created,updated,state,ports,deploymentid)
            VALUES($1,$2,$3,'image','fixture',1,1,'Exited','[]',$4)")
            .bind(id).bind(host).bind(id.simple().to_string()).bind(owner).execute(&pool).await.unwrap();
    }
    let container_store = PostgresContainerRepository::new(pool.clone());
    let claim = container_store
        .claim_selection(
            ActorId::new(actor),
            true,
            &containers,
            ContainerAction::Start,
            ContainerSelectionKind::Containers,
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .replace_overrides(target, actor, 0, change(), String::new(), true)
            .await,
        Err(PolicyError::ApplyingWorkload)
    ));
    assert!(matches!(
        store
            .replace_policy(platform, 0, actor, policy.clone())
            .await,
        Err(PolicyError::ApplyingWorkload)
    ));
    container_store
        .finish_committed(claim.operation_id)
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
