use std::sync::Arc;
use std::time::Duration;

use citadel_adapters::persistence::postgres::deployments::PostgresDeploymentRepository;
use citadel_adapters::persistence::postgres::deployments::bindings::PostgresDeploymentBindingResolver;
use citadel_adapters::persistence::postgres::platforms::runtime_index::RuntimeIdentityIndex;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_database::MigrationRunner;
use citadel_deployments::{
    CreateDeployment, DeploymentBindingResolverPort, DeploymentError, DeploymentImageInfo,
    DeploymentRepository, DeploymentSpec, RuntimeContainerState, RuntimeDeploymentResult,
    UpdateBehavior,
};
use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_platforms::jobs::{ProjectionKind, ProjectionWrite, SnapshotGeneration};
use citadel_primitives::ActorId;
use serde_json::Value;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn failed_first_apply_survives_inventory_and_rename_until_retry() {
    use citadel_adapters::persistence::postgres::platforms::status::reconcile_deployments;

    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let platform = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO platforms(
               id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
               platformdescriptor,status,volumecount)
           VALUES($1,$2,'Local',1,0,1048576,$2,0,'{"$type":"Docker"}','Online',0)"#,
    )
    .bind(platform)
    .bind(format!("deployment-rename-{platform}"))
    .execute(&pool)
    .await
    .unwrap();
    let deployment = store
        .create(actor, true, &create_input(platform, "nginx"))
        .await
        .unwrap();
    let id = deployment.id;
    let claim = store.claim_apply(actor, true, id).await.unwrap();
    let conflict = "A container already uses this name.";
    store
        .fail_apply(actor, &claim, conflict, None, &[])
        .await
        .unwrap();
    assert_eq!(
        reconcile_deployments(&pool, platform, None, false)
            .await
            .unwrap(),
        0
    );
    let renamed = format!("nginx-01-{platform}");
    store.rename(actor, true, id, &renamed).await.unwrap();
    assert_eq!(
        reconcile_deployments(&pool, platform, Some(&[id]), true)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        deployment_state(&pool, id).await,
        ("Failed".into(), "Idle".into())
    );
    assert_activity(&pool, id, "Failure", Some(conflict)).await;

    let retry = store.claim_apply(actor, true, id).await.unwrap();
    assert_eq!(retry.name, renamed);
    assert!(retry.existing_docker_container_id.is_none());
    let runtime = RuntimeDeploymentResult {
        docker_container_id: format!("runtime-{id}"),
        docker_image_id: "sha256:test".into(),
        state: RuntimeContainerState::Running,
        start_error: None,
    };
    store
        .complete_apply(actor, &retry, &runtime, None, &[])
        .await
        .unwrap();
    let attempts: Vec<(i64,String,Uuid)> = sqlx::query_as(
        "SELECT claimversion,status,activityid FROM operationreceipts WHERE targetid=$1 ORDER BY claimversion")
        .bind(id).fetch_all(&pool).await.unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(
        (attempts[0].0, attempts[0].1.as_str()),
        (claim.row_version, "Failed")
    );
    assert_eq!(
        (attempts[1].0, attempts[1].1.as_str()),
        (retry.row_version, "Succeeded")
    );
    assert_ne!(attempts[0].2, attempts[1].2);
    assert!(
        !store
            .get_authorized(actor, true, id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );
    assert!(
        store
            .rename(actor, true, id, &deployment.name)
            .await
            .unwrap()
            .has_pending_desired_changes
    );
    assert!(
        !store
            .rename(actor, true, id, &renamed)
            .await
            .unwrap()
            .has_pending_desired_changes
    );

    // Losing an applied container still requires the missing-runtime warning.
    sqlx::query("DELETE FROM containers WHERE deploymentid=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        reconcile_deployments(&pool, platform, None, false)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        deployment_state(&pool, id).await,
        ("Degraded".into(), "Idle".into())
    );
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stopped_redeploy_survives_security_edits_recovery_and_inventory_until_start() {
    use citadel_adapters::persistence::postgres::platforms::{
        containers::repository::PostgresContainerRepository, status::reconcile_deployments,
    };
    use citadel_platforms::containers::{
        ContainerAction, ContainerRepository, ContainerSelectionKind,
    };

    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let containers = PostgresContainerRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let platform = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',1,0,1048576,$2,0,'{"$type":"Docker"}','Online',0)"#)
        .bind(platform).bind(format!("stopped-{platform}")).execute(&pool).await.unwrap();
    let id = store
        .create(actor, true, &create_input(platform, "redis"))
        .await
        .unwrap()
        .id;
    let initial = store.claim_apply(actor, true, id).await.unwrap();
    assert_eq!(initial.stop_requested_at, None);
    let mut runtime = RuntimeDeploymentResult {
        docker_container_id: format!("old-{id}"),
        docker_image_id: "sha256:test".into(),
        state: RuntimeContainerState::Running,
        start_error: None,
    };
    store
        .complete_apply(actor, &initial, &runtime, None, &[])
        .await
        .unwrap();
    let stop = containers
        .claim_selection(
            actor,
            true,
            &[id],
            ContainerAction::Stop,
            ContainerSelectionKind::Deployments,
        )
        .await
        .unwrap();
    containers
        .observed(stop.operation_id, &stop.targets[0], Some("Exited"))
        .await
        .unwrap();
    containers
        .finish_committed(stop.operation_id)
        .await
        .unwrap();
    let stopped = store.get_authorized(actor, true, id).await.unwrap();
    assert_eq!(
        stopped.status,
        citadel_deployments::DeploymentStatus::Stopped
    );
    let mut spec = stopped.spec.clone();
    spec.security_spec = Some(citadel_deployments::DeploymentSecuritySpec {
        private_cgroup_namespace: true,
        no_new_privileges: true,
    });
    store
        .update_config(actor, true, id, stopped.row_version, &spec)
        .await
        .unwrap();
    let claim = store.claim_apply(actor, true, id).await.unwrap();
    assert!(claim.stop_requested_at.is_some());
    // Simulate Core restarting after Docker removed the original container.
    sqlx::query("DELETE FROM containers WHERE deploymentid=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let (_, recovered) = store
        .stale_apply_claims(i64::MAX, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|(_, c)| c.id == id)
        .unwrap();
    assert_eq!(recovered.stop_requested_at, claim.stop_requested_at);
    runtime.docker_container_id = format!("new-{id}");
    runtime.state = RuntimeContainerState::Created;
    for _ in 0..2 {
        store
            .complete_apply(actor, &recovered, &runtime, None, &[])
            .await
            .unwrap();
    }
    for activities in [true, false] {
        assert_eq!(
            reconcile_deployments(&pool, platform, None, activities)
                .await
                .unwrap(),
            0
        );
    }
    let saved = store.get_authorized(actor, true, id).await.unwrap();
    assert_eq!(saved.status, citadel_deployments::DeploymentStatus::Stopped);
    assert!(!saved.has_pending_desired_changes);
    assert_eq!(saved.spec.security_spec, spec.security_spec);
    assert_eq!(
        saved.probe_health.status,
        citadel_primitives::health::WorkloadHealthStatus::NotRunning
    );
    assert!(saved.probe_health.attention.is_empty());

    // A preflight failure leaves the previously verified replacement startable.
    let rejected = store.claim_apply(actor, true, id).await.unwrap();
    store
        .fail_apply(actor, &rejected, "image unavailable", None, &[])
        .await
        .unwrap();
    assert_eq!(
        deployment_state(&pool, id).await,
        ("Stopped".into(), "Idle".into())
    );
    assert_activity(&pool, id, "Failure", Some("image unavailable")).await;
    assert_eq!(
        reconcile_deployments(&pool, platform, None, false)
            .await
            .unwrap(),
        0
    );

    // Docker removed the old container but inventory has not seen its removal.
    // The Create response is lost, then inventory discovers a new, unverified row.
    let mut lost = store.claim_apply(actor, true, id).await.unwrap();
    lost.previous_container_removed = true;
    store
        .fail_apply(actor, &lost, "reply lost", None, &[])
        .await
        .unwrap();
    assert_eq!(
        deployment_state(&pool, id).await,
        ("Failed".into(), "Idle".into())
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM containers WHERE deploymentid=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    sqlx::query("INSERT INTO containers(id,created,deploymentid,dockercontainerid,dockerimageid,hascitadelownershiplabels,isswarmtask,issystem,name,platformid,ports,rowversion,state,updated,projectionobservedat)
        VALUES($1,1,$2,'discovered','sha256:test',TRUE,FALSE,FALSE,'redis',$3,'{}'::json,0,'Created',1,1)")
        .bind(Uuid::now_v7()).bind(id).bind(platform).execute(&pool).await.unwrap();
    assert_eq!(
        reconcile_deployments(&pool, platform, None, false)
            .await
            .unwrap(),
        0
    );
    let second = store.claim_apply(actor, true, id).await.unwrap();
    assert_eq!(second.stop_requested_at, claim.stop_requested_at);
    runtime.docker_container_id = format!("again-{id}");
    store
        .complete_apply(actor, &second, &runtime, None, &[])
        .await
        .unwrap();
    let start = containers
        .claim_selection(
            actor,
            true,
            &[id],
            ContainerAction::Start,
            ContainerSelectionKind::Deployments,
        )
        .await
        .unwrap();
    containers
        .observed(start.operation_id, &start.targets[0], Some("Running"))
        .await
        .unwrap();
    containers
        .finish_committed(start.operation_id)
        .await
        .unwrap();
    assert_eq!(
        deployment_state(&pool, id).await,
        ("Healthy".into(), "Idle".into())
    );
    let marker = || {
        sqlx::query_scalar::<_, Option<i64>>(
            "SELECT healthstoprequestedat FROM containers WHERE deploymentid=$1",
        )
        .bind(id)
        .fetch_one(&pool)
    };
    assert_eq!(marker().await.unwrap(), None);

    // A fresh external start supersedes a new Stop, even if the container
    // crashes before the next health inspection. A stale event cannot clear it.
    use citadel_adapters::persistence::postgres::platforms::status::container_state_deltas_committed;
    use citadel_platforms::jobs::{ContainerLifecycleState as State, ContainerStateDelta};
    let now = chrono::Utc::now().timestamp();
    sqlx::query("UPDATE containers SET state='Exited',healthstoprequestedat=$2,projectionobservedat=$3 WHERE deploymentid=$1")
        .bind(id).bind(now * 1000).bind(now).execute(&pool).await.unwrap();
    for (state, observed_at) in [
        (State::Running, now - 1),
        (State::Running, now + 1),
        (State::Exited, now + 2),
    ] {
        container_state_deltas_committed(
            &pool,
            platform,
            None,
            &[ContainerStateDelta {
                docker_id: runtime.docker_container_id.clone(),
                state,
                observed_at,
                observed_at_millis: observed_at * 1000,
            }],
        )
        .await
        .unwrap();
        assert_eq!(
            marker().await.unwrap(),
            (observed_at < now).then_some(now * 1000)
        );
    }
    let retry = store.claim_apply(actor, true, id).await.unwrap();
    assert_eq!(retry.stop_requested_at, None);
    store
        .fail_apply(actor, &retry, "fixture", None, &[])
        .await
        .unwrap();
    pool.close().await;
}

async fn stopped_replacement_fixture() -> (sqlx::PgPool, ActorId, Uuid, Uuid) {
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let platform = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',1,0,1048576,$2,0,'{"$type":"Docker"}','Online',0)"#)
        .bind(platform).bind(format!("replaced-{platform}")).execute(&pool).await.unwrap();
    let id = store
        .create(actor, true, &create_input(platform, "redis"))
        .await
        .unwrap()
        .id;
    sqlx::query("UPDATE deployments SET status='Stopped' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO containers(id,platformid,deploymentid,dockercontainerid,dockerimageid,name,created,updated,state,ports,healthstoprequestedat)
        VALUES($1,$2,$3,'old','image','redis',1,1,'Created','[]',1000)")
        .bind(Uuid::now_v7()).bind(platform).bind(id).execute(&pool).await.unwrap();
    (pool, actor, platform, id)
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stopped_replacement_start_can_be_retried_after_docker_rejection() {
    use citadel_adapters::persistence::postgres::platforms::containers::repository::PostgresContainerRepository;
    use citadel_platforms::containers::{
        ContainerAction, ContainerRepository, ContainerSelectionKind,
    };
    let (pool, actor, _, id) = stopped_replacement_fixture().await;
    let store = PostgresDeploymentRepository::new(pool.clone());
    let preflight = store.claim_apply(actor, true, id).await.unwrap();
    store
        .fail_apply(actor, &preflight, "unavailable image", None, &[])
        .await
        .unwrap();
    let containers = PostgresContainerRepository::new(pool.clone());
    let start = containers
        .claim_selection(
            actor,
            true,
            &[id],
            ContainerAction::Start,
            ContainerSelectionKind::Deployments,
        )
        .await
        .unwrap();
    // Docker rejected Start (e.g. port collision). Recovery still observes Created.
    containers
        .observed(start.operation_id, &start.targets[0], Some("Created"))
        .await
        .unwrap();
    containers
        .finish_committed(start.operation_id)
        .await
        .unwrap();
    assert_eq!(
        deployment_state(&pool, id).await,
        ("Stopped".into(), "Idle".into())
    );
    // An explicit Start superseded Stop. A previous preflight failure must not
    // cause a retry with a corrected port to skip Start again.
    let retry = store.claim_apply(actor, true, id).await.unwrap();
    assert_eq!(retry.stop_requested_at, None);
    store
        .fail_apply(actor, &retry, "fixture", None, &[])
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stopped_replacement_arrives_before_the_old_removal_event() {
    let (pool, actor, platform, id) = stopped_replacement_fixture().await;
    let store = PostgresDeploymentRepository::new(pool.clone());
    let mut claim = store.claim_apply(actor, true, id).await.unwrap();
    claim.previous_container_removed = true;
    sqlx::query("INSERT INTO containers(id,platformid,deploymentid,dockercontainerid,dockerimageid,name,created,updated,state,ports)
        VALUES($1,$2,$3,'new','image','redis',2,2,'Created','[]')")
        .bind(Uuid::now_v7()).bind(platform).bind(id).execute(&pool).await.unwrap();
    let result = RuntimeDeploymentResult {
        docker_container_id: "new".into(),
        docker_image_id: "image".into(),
        state: RuntimeContainerState::Created,
        start_error: None,
    };
    store
        .complete_apply(actor, &claim, &result, None, &[])
        .await
        .unwrap();
    let linked: Vec<String> =
        sqlx::query_scalar("SELECT dockercontainerid FROM containers WHERE deploymentid=$1")
            .bind(id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(linked, ["new"]);

    // A changed identity is not evidence that the new occupant was removed.
    let mut next = store.claim_apply(actor, true, id).await.unwrap();
    next.previous_container_removed = true;
    sqlx::query("UPDATE containers SET dockercontainerid='other' WHERE id=$1")
        .bind(next.existing_container_id)
        .execute(&pool)
        .await
        .unwrap();
    store
        .fail_apply(actor, &next, "reply lost", None, &[])
        .await
        .unwrap();
    let remaining: String =
        sqlx::query_scalar("SELECT dockercontainerid FROM containers WHERE deploymentid=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, "other");
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn apply_completion_does_not_block_unrelated_inventory_on_the_same_platform() {
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'local','Local',1,0,1048576,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform).bind(format!("deployment-concurrency-{platform}")).execute(&pool).await.unwrap();
    let mut resources = Vec::new();
    for name in ["first", "second"] {
        let resource = store
            .create(actor, true, &external_input(platform, name))
            .await
            .unwrap();
        let claim = store.claim_apply(actor, true, resource.id).await.unwrap();
        let runtime = RuntimeDeploymentResult {
            docker_container_id: format!("runtime-{}", resource.id),
            docker_image_id: "sha256:test".into(),
            state: RuntimeContainerState::Running,
            start_error: None,
        };
        store
            .complete_apply(
                actor,
                &claim,
                &runtime,
                Some("example/web@sha256:current"),
                &[],
            )
            .await
            .unwrap();
        resources.push((resource, runtime));
    }
    let (first, _) = &resources[0];
    let (second, runtime) = &resources[1];
    let claim = store.claim_apply(actor, true, second.id).await.unwrap();
    let mut inventory = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR NO KEY UPDATE")
        .bind(platform)
        .fetch_one(&mut *inventory)
        .await
        .unwrap();
    sqlx::query("UPDATE containers SET state='Exited' WHERE deploymentid=$1")
        .bind(first.id)
        .execute(&mut *inventory)
        .await
        .unwrap();

    // Completion must finish while inventory still owns another container on
    // the same platform. A platform-wide gate would time out here.
    tokio::time::timeout(
        Duration::from_secs(5),
        store.complete_apply(actor, &claim, runtime, Some("example/web@sha256:next"), &[]),
    )
    .await
    .unwrap()
    .unwrap();
    inventory.commit().await.unwrap();
    assert_eq!(
        deployment_state(&pool, second.id).await,
        ("Healthy".into(), "Idle".into())
    );
    assert_activity(&pool, second.id, "Success", None).await;
    let digest: Option<String> =
        sqlx::query_scalar("SELECT spec->'Image'->>'ResolvedDigest' FROM deployments WHERE id=$1")
            .bind(second.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(digest.as_deref(), Some("example/web@sha256:next"));
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn apply_claim_completion_failure_and_recovery_are_transactional() {
    let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
        .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let platform_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO platforms(
               id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
               platformdescriptor,status,volumecount)
           VALUES($1,'local','Local',1,0,1048576,$2,0,
                  '{"$type":"Docker"}'::json,'Online',0)"#,
    )
    .bind(platform_id)
    .bind(format!("workload-apply-{}", platform_id.simple()))
    .execute(&pool)
    .await
    .unwrap();

    let index = RuntimeIdentityIndex::attach(pool.clone());
    index.rebuild().await.unwrap();
    let before_apply =
        SnapshotGeneration::capture(platform_id, None, ProjectionKind::Containers).await;
    let images = SnapshotGeneration::capture(platform_id, None, ProjectionKind::Images).await;
    let completed = store
        .create(actor, true, &external_input(platform_id, "completed"))
        .await
        .unwrap();
    let claim = store.claim_apply(actor, true, completed.id).await.unwrap();
    assert!(matches!(
        store.claim_apply(actor, true, completed.id).await,
        Err(DeploymentError::Conflict(_))
    ));
    assert!(matches!(
        store.claim_delete(actor, true, &[completed.id]).await,
        Err(DeploymentError::Conflict(_))
    ));
    let running = RuntimeDeploymentResult {
        docker_container_id: "docker-running".to_owned(),
        docker_image_id: "sha256:running".to_owned(),
        state: RuntimeContainerState::Running,
        start_error: None,
    };
    store
        .complete_apply(
            actor,
            &claim,
            &running,
            Some("example/web@sha256:current"),
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        deployment_state(&pool, completed.id).await,
        ("Healthy".to_owned(), "Idle".to_owned())
    );
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>(
            "SELECT deploymentid FROM containers WHERE dockercontainerid='docker-running'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        completed.id
    );
    assert!(
        !before_apply
            .matches(&ProjectionWrite::begin(platform_id, None, ProjectionKind::Containers).await)
    );
    assert!(
        images.matches(&ProjectionWrite::begin(platform_id, None, ProjectionKind::Images).await)
    );
    let persisted = index.lookup(platform_id, None, "docker-running").unwrap();
    let first = assert_activity(&pool, completed.id, "Success", None).await;
    let applied_spec: Value = sqlx::query_scalar("SELECT spec FROM deployments WHERE id=$1")
        .bind(completed.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        applied_spec
            .pointer("/Image/ResolvedDigest")
            .and_then(Value::as_str),
        Some("example/web@sha256:current")
    );
    assert_eq!(first["Deployment"]["Spec"], applied_spec);
    assert!(first["Result"]["PreviousSpec"].is_null());

    let before: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentApplied'",
    )
    .bind(completed.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    store
        .complete_apply(
            actor,
            &claim,
            &running,
            Some("example/web@sha256:current"),
            &[],
        )
        .await
        .unwrap();
    let after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentApplied'",
    )
    .bind(completed.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        after, before,
        "a repeated completion must not duplicate audit history"
    );
    let mut saved = store
        .get_authorized(actor, true, completed.id)
        .await
        .unwrap();
    assert!(!saved.has_pending_desired_changes);
    // Changing update preferences or clearing resolved image metadata does not
    // change the container. A saved command does, until reverted or applied.
    let mut spec = saved.spec.clone();
    spec.update_behavior = UpdateBehavior::Notify;
    spec.image = spec.image.without_provenance();
    for changed in [false, true, false, true] {
        spec.command = changed.then(|| vec!["sleep".into(), "3600".into()]);
        saved = store
            .update_config(actor, true, completed.id, saved.row_version, &spec)
            .await
            .unwrap();
        assert_eq!(saved.has_pending_desired_changes, changed);
        assert!(!saved.files_pending);
    }
    assert!(
        store
            .get_authorized(actor, true, completed.id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );
    let next_claim = store.claim_apply(actor, true, completed.id).await.unwrap();
    let before_failed =
        SnapshotGeneration::capture(platform_id, None, ProjectionKind::Containers).await;
    assert!(matches!(
        store
            .complete_apply(
                actor,
                &claim,
                &running,
                Some("example/web@sha256:current"),
                &[]
            )
            .await,
        Err(DeploymentError::Conflict(_))
    ));
    assert!(
        before_failed
            .matches(&ProjectionWrite::begin(platform_id, None, ProjectionKind::Containers).await)
    );
    assert_eq!(
        index.lookup(platform_id, None, "docker-running"),
        Some(persisted)
    );
    let running = RuntimeDeploymentResult {
        docker_container_id: "docker-replaced".into(),
        ..running
    };
    store
        .complete_apply(
            actor,
            &next_claim,
            &running,
            Some("example/web@sha256:current"),
            &[],
        )
        .await
        .unwrap();
    let second = assert_activity(&pool, completed.id, "Success", None).await;
    assert_eq!(
        second["Result"]["PreviousSpec"],
        first["Deployment"]["Spec"]
    );
    assert_eq!(
        second["Deployment"]["Spec"]["Command"],
        serde_json::json!(["sleep", "3600"])
    );

    assert!(
        !store
            .get_authorized(actor, true, completed.id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );
    assert_eq!(index.lookup(platform_id, None, "docker-running"), None);
    assert_eq!(
        index.lookup(platform_id, None, "docker-replaced"),
        Some(persisted)
    );
    let before_delete =
        SnapshotGeneration::capture(platform_id, None, ProjectionKind::Containers).await;
    let claims = store
        .claim_delete(actor, true, &[completed.id])
        .await
        .unwrap();
    store.complete_delete(actor, &claims).await.unwrap();
    assert_eq!(index.lookup(platform_id, None, "docker-replaced"), None);
    assert!(
        !before_delete
            .matches(&ProjectionWrite::begin(platform_id, None, ProjectionKind::Containers).await)
    );
    assert!(
        images.matches(&ProjectionWrite::begin(platform_id, None, ProjectionKind::Images).await)
    );

    let failed = store
        .create(actor, true, &create_input(platform_id, "failed"))
        .await
        .unwrap();
    let failed_claim = store.claim_apply(actor, true, failed.id).await.unwrap();
    let exited = RuntimeDeploymentResult {
        docker_container_id: "docker-exited".to_owned(),
        docker_image_id: "sha256:exited".to_owned(),
        state: RuntimeContainerState::Exited,
        start_error: None,
    };
    store
        .fail_apply(actor, &failed_claim, "container exited", Some(&exited), &[])
        .await
        .unwrap();
    assert_eq!(
        deployment_state(&pool, failed.id).await,
        ("Failed".to_owned(), "Idle".to_owned())
    );
    let failure = assert_activity(&pool, failed.id, "Failure", Some("container exited")).await;
    assert_eq!(
        failure["Deployment"]["Spec"],
        failed_claim.spec.to_storage_value().unwrap()
    );
    assert!(failure["Result"]["PreviousSpec"].is_null());

    let retry = store.claim_apply(actor, true, failed.id).await.unwrap();
    let created = RuntimeDeploymentResult {
        docker_container_id: "docker-created".into(),
        state: RuntimeContainerState::Created,
        ..exited
    };
    let conflict = "Deployment failed: Host port 8085 is already in use.";
    store
        .fail_apply(actor, &retry, conflict, Some(&created), &[])
        .await
        .unwrap();
    assert_activity(&pool, failed.id, "Failure", Some(conflict)).await;
    for activities in [false, true] {
        let changed =
            citadel_adapters::persistence::postgres::platforms::status::reconcile_deployments(
                &pool,
                platform_id,
                Some(&[failed.id]),
                activities,
            )
            .await
            .unwrap();
        assert_eq!(changed, 0);
    }
    assert_eq!(
        deployment_state(&pool, failed.id).await,
        ("Failed".to_owned(), "Idle".to_owned())
    );
    let blocked = store.get_authorized(actor, true, failed.id).await.unwrap();
    assert!(blocked.has_pending_desired_changes);
    let mut corrected = blocked.spec.clone();
    corrected.ports = Some(vec!["8086:80".into()]);
    let saved = store
        .update_config(actor, true, failed.id, blocked.row_version, &corrected)
        .await
        .unwrap();
    assert!(saved.has_pending_desired_changes);
    let retry = store.claim_apply(actor, true, failed.id).await.unwrap();
    assert_eq!(
        retry.existing_docker_container_id.as_deref(),
        Some("docker-created")
    );
    store
        .fail_apply(actor, &retry, "interrupted", None, &[])
        .await
        .unwrap();

    let stale = store
        .create(actor, true, &create_input(platform_id, "stale"))
        .await
        .unwrap();
    let stale_claim = store.claim_apply(actor, true, stale.id).await.unwrap();
    sqlx::query("UPDATE deployments SET controlstartedat=1 WHERE id=$1")
        .bind(stale.id)
        .execute(&pool)
        .await
        .unwrap();
    let stale_claims = store.stale_apply_claims(2, 10).await.unwrap();
    assert!(stale_claims.iter().any(|(_, claim)| claim.id == stale.id));
    store
        .fail_apply(actor, &stale_claim, "interrupted", None, &[])
        .await
        .unwrap();

    sqlx::query("DELETE FROM containers WHERE platformid=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM deployments WHERE platformid=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn binding_resolution_uses_resource_precedence_and_keeps_secrets_masked() {
    let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
        .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&database_url)
        .await
        .unwrap();
    let deployment_id = Uuid::now_v7();
    let suffix = deployment_id.simple();
    let variable_name = format!("WORKLOAD_TOKEN_{suffix}");
    let secret_name = format!("WORKLOAD_PASSWORD_{suffix}");
    let secret_id = Uuid::now_v7();
    let global_binding_id = Uuid::now_v7();
    let resource_binding_id = Uuid::now_v7();
    let secret_binding_id = Uuid::now_v7();
    let protector = Arc::new(AesGcmSecretProtector::new(&[37_u8; 32]).unwrap());
    let envelope = protector.protect(b"sensitive-value").unwrap();

    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
    )
    .bind(secret_id)
    .bind(&secret_name)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Deployment',$2)",
    )
    .bind(secret_id)
    .bind(deployment_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2)")
        .bind(secret_id)
        .bind(envelope)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO resourcebindings(id,kind,name,scope,value) VALUES
               ($1,'Variable',$2,'Global','global-value')"#,
    )
    .bind(global_binding_id)
    .bind(&variable_name)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO resourcebindings(id,kind,name,resourceid,scope,value) VALUES
               ($1,'Variable',$2,$3,'Deployment','deployment-value')"#,
    )
    .bind(resource_binding_id)
    .bind(&variable_name)
    .bind(deployment_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO resourcebindings(
               id,kind,name,resourceid,scope,secretdeliverymode,secretid)
           VALUES($1,'Secret',$2,$3,'Deployment','EnvironmentVariable',$4)"#,
    )
    .bind(secret_binding_id)
    .bind(&secret_name)
    .bind(deployment_id)
    .bind(secret_id)
    .execute(&pool)
    .await
    .unwrap();

    let resolver = PostgresDeploymentBindingResolver::new(pool.clone(), protector).unwrap();
    let resolved = resolver
        .resolve(
            deployment_id,
            &[variable_name.clone(), secret_name.clone()],
            &[],
            None,
        )
        .await
        .unwrap();
    let variable = resolved
        .entries
        .iter()
        .find(|entry| entry.name == variable_name)
        .unwrap();
    let secret = resolved
        .entries
        .iter()
        .find(|entry| entry.name == secret_name)
        .unwrap();
    assert_eq!(variable.value.as_str(), "deployment-value");
    assert_eq!(variable.snapshot.value, "deployment-value");
    assert_eq!(secret.value.as_str(), "sensitive-value");
    assert_eq!(secret.snapshot.value, "********");
    let mut link = citadel_primitives::file_binding::FileBinding {
        name: variable_name.to_ascii_lowercase(),
        binding_id: resource_binding_id,
        scope: "Deployment".into(),
        kind: "Variable".into(),
        secret_ref: None,
        destinations: vec![],
    };
    let linked = resolver
        .resolve(
            deployment_id,
            std::slice::from_ref(&variable_name),
            std::slice::from_ref(&link),
            None,
        )
        .await
        .unwrap();
    assert_eq!(linked.entries.len(), 1);
    assert_eq!(linked.entries[0].value.as_str(), "deployment-value");
    link.binding_id = global_binding_id;
    link.scope = "Global".into();
    assert!(
        resolver
            .resolve(deployment_id, &[], std::slice::from_ref(&link), None)
            .await
            .is_err()
    );
    sqlx::query("DELETE FROM resourcebindings WHERE id=$1")
        .bind(resource_binding_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        resolver
            .resolve(deployment_id, &[], std::slice::from_ref(&link), None)
            .await
            .is_ok()
    );
    link.binding_id = Uuid::now_v7();
    assert!(
        resolver
            .resolve(deployment_id, &[], &[link], None)
            .await
            .is_err()
    );

    sqlx::query("DELETE FROM resourcebindings WHERE id=ANY($1::uuid[])")
        .bind([global_binding_id, resource_binding_id, secret_binding_id])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM secretdefinitions WHERE id=$1")
        .bind(secret_id)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn applied_bindings_track_effective_sources_and_survive_failed_redeploys() {
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',1,0,1048576,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform).bind(format!("binding-{platform}")).execute(&pool).await.unwrap();
    let mut input = external_input(platform, "rotation");
    let key = format!("HOST_{}", platform.simple());
    input.spec.environment_variables = Some(vec![
        format!("URL=https://${{{key}}}"),
        "DB=${TOKEN}".into(),
    ]);
    let id = store.create(actor, true, &input).await.unwrap().id;
    let secret = Uuid::now_v7();
    let protector = Arc::new(AesGcmSecretProtector::new(&[37; 32]).unwrap());
    let resolver = PostgresDeploymentBindingResolver::new(pool.clone(), protector.clone()).unwrap();
    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
    )
    .bind(secret)
    .bind(format!("token-{id}"))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Deployment',$2)",
    )
    .bind(secret)
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2)")
        .bind(secret)
        .bind(protector.protect(b"original-token").unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourcebindings(id,name,scope,resourceid,kind,secretid,secretdeliverymode) VALUES($1,'TOKEN','Deployment',$2,'Secret',$3,'EnvironmentVariable')")
        .bind(Uuid::now_v7()).bind(id).bind(secret).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO resourcebindings(id,name,scope,resourceid,kind,value) VALUES($1,$2,'Global',NULL,'Variable','global'),($3,$2,'Deployment',$4,'Variable','scoped'),($5,'UNUSED','Deployment',$4,'Variable','unused')")
        .bind(Uuid::now_v7()).bind(&key).bind(Uuid::now_v7()).bind(id).bind(Uuid::now_v7()).execute(&pool).await.unwrap();
    let names = [key.clone(), "TOKEN".to_owned()];
    let runtime = RuntimeDeploymentResult {
        docker_container_id: format!("runtime-{id}"),
        docker_image_id: "sha256:test".into(),
        state: RuntimeContainerState::Running,
        start_error: None,
    };
    let apply = async || {
        let claim = store.claim_apply(actor, true, id).await.unwrap();
        resolver
            .resolve(id, &names, &[], Some(claim.row_version))
            .await
            .unwrap();
        claim
    };
    let check = async |expected: Option<&str>| {
        let saved = store.get_authorized(actor, true, id).await.unwrap();
        assert_eq!(saved.binding_status.as_deref(), expected);
        assert_eq!(saved.has_pending_desired_changes, expected.is_some());
    };
    let claim = apply().await;
    store
        .complete_apply(actor, &claim, &runtime, None, &[])
        .await
        .unwrap();
    check(None).await;
    let baseline: String =
        sqlx::query_scalar("SELECT lastappliedbindings::text FROM deployments WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!baseline.contains("original-token") && !baseline.contains("scoped"));
    sqlx::query("UPDATE resourcebindings SET value='ignored' WHERE (scope='Global' AND name=$1) OR (resourceid=$2 AND name='UNUSED')")
        .bind(&key).bind(id).execute(&pool).await.unwrap();
    check(None).await;
    sqlx::query("UPDATE resourcebindings SET value='next' WHERE resourceid=$1 AND name=$2")
        .bind(id)
        .bind(&key)
        .execute(&pool)
        .await
        .unwrap();
    check(Some("Changed")).await;
    let claim = apply().await;
    store
        .fail_apply(actor, &claim, "rejected", None, &[])
        .await
        .unwrap();
    check(Some("Changed")).await;
    let claim = apply().await;
    sqlx::query(
        "UPDATE internalsecretvalues SET encryptedvalue=$2,updatedat=now() WHERE secretid=$1",
    )
    .bind(secret)
    .bind(protector.protect(b"rotated-token").unwrap())
    .execute(&pool)
    .await
    .unwrap();
    store
        .complete_apply(actor, &claim, &runtime, None, &[])
        .await
        .unwrap();
    check(Some("Changed")).await;
    let claim = apply().await;
    store
        .complete_apply(actor, &claim, &runtime, None, &[])
        .await
        .unwrap();
    check(None).await;
    sqlx::query("DELETE FROM resourcebindings WHERE resourceid=$1 AND name=$2")
        .bind(id)
        .bind(&key)
        .execute(&pool)
        .await
        .unwrap();
    check(Some("Changed")).await;
    sqlx::query("DELETE FROM secretusegrants WHERE secretid=$1")
        .bind(secret)
        .execute(&pool)
        .await
        .unwrap();
    check(Some("Missing")).await;
    pool.close().await;
}

fn create_input(platform_id: Uuid, prefix: &str) -> CreateDeployment {
    CreateDeployment {
        name: format!("{prefix}-{}", Uuid::now_v7().simple()),
        platform_id,
        description: None,
        spec: DeploymentSpec {
            image: DeploymentImageInfo::Local {
                image_id: "sha256:test".to_owned(),
            },
            update_behavior: UpdateBehavior::Disabled,
            life_cycle_spec: None,
            resource_spec: None,
            security_spec: None,
            labels: None,
            ports: None,
            volumes: None,
            networks: None,
            command: None,
            config_files: None,
            sops: None,
            environment_import: Vec::new(),
            environment_variables: None,
        },
        tag_ids: Vec::new(),
        duplicate_source: None,
    }
}

fn external_input(platform_id: Uuid, prefix: &str) -> CreateDeployment {
    let mut input = create_input(platform_id, prefix);
    input.spec.image = DeploymentImageInfo::External {
        registry_id: Uuid::from_u128(0x100),
        image_tag: "example/web:latest".to_owned(),
        resolved_digest: None,
    };
    input
}

async fn deployment_state(pool: &sqlx::PgPool, id: Uuid) -> (String, String) {
    sqlx::query_as::<_, (String, String)>("SELECT status,controlstate FROM deployments WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn assert_activity(
    pool: &sqlx::PgPool,
    deployment_id: Uuid,
    expected_status: &str,
    expected_message: Option<&str>,
) -> Value {
    let (status, info) = sqlx::query_as::<_, (String, String)>(
        "SELECT status,info FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentApplied' ORDER BY createdat DESC,id DESC LIMIT 1",
    )
    .bind(deployment_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let info: Value = serde_json::from_str(&info).unwrap();
    let detail = PostgresDeploymentRepository::new(pool.clone())
        .get_authorized(ActorId::new(SYSTEM_ACTOR_ID), true, deployment_id)
        .await
        .unwrap();
    let latest = detail.latest_activity.as_ref().unwrap();
    assert_eq!(latest.status.as_database_str(), expected_status);
    assert_eq!(
        latest
            .info
            .pointer("/Result/Message")
            .and_then(Value::as_str),
        expected_message
    );
    assert!(latest.info.get("Result").is_some());
    assert_eq!(status, expected_status);
    assert_eq!(
        info.pointer("/Result/Message").and_then(Value::as_str),
        expected_message
    );
    info
}
