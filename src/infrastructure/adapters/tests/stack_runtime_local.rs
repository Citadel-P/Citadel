#![cfg(unix)]

use std::time::Duration;

use citadel_adapters::connectors::routing::stacks::StackRuntimeRouter;
use citadel_database::MigrationRunner;
use citadel_docker::client::DockerClient;
use citadel_stacks::{
    StackApplySource, StackDeletionClaim, StackOperationClaim, StackOrchestrationMode,
    StackRuntime, StackSourceFile, StackSpec, StackSpecCommon, StackUpdateBehavior,
    create_ownership_labels_override,
};
use sqlx::postgres::PgPoolOptions;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[path = "fixtures/container_exec.rs"]
mod container_exec;
#[path = "stack_runtime_local/lifecycle.rs"]
mod lifecycle;
#[path = "stack_runtime_local/upgrade.rs"]
mod upgrade;

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and Docker Compose"]
async fn local_compose_uses_rendered_network_ownership_and_the_web_editor_starter() {
    let starter =
        include_str!("../../../frontend/src/features/stacks/form/standalone-starter.yaml");
    for (flag, external) in [
        ("false", false),
        (r#""false""#, false),
        (r#""${EXTERNAL}""#, false),
        (r#""${EXTERNAL}""#, true),
    ] {
        let f = Fixture::new("Docker").await;
        let name = format!("{}-network", f.project_name);
        if external {
            f.docker
                .create_network(&citadel_docker::client::projection::NetworkCreateRequest {
                    name: name.clone(),
                    ..Default::default()
                })
                .await
                .unwrap();
        }
        let compose = format!(
            "{}\n    profiles: [manual]\n    command: [sh, -c, 'sleep 60']\n    networks: [app]\n  base:\n    image: {}\nnetworks:\n  app:\n    name: {name}\n    external: {flag}\n",
            starter.replace("image: hello-world", &format!("image: {}", f.image)),
            f.image
        );
        let mut source = f.source();
        source.files[1].content = create_ownership_labels_override(
            std::slice::from_ref(&compose),
            f.stack_id,
            f.release_id,
            false,
            None,
        )
        .unwrap()
        .into_bytes();
        source.files[0].content = compose.into_bytes();
        let mut claim = f.claim();
        claim.service_names = vec!["hello_world".into()];
        let applied = f
            .runtime
            .apply(
                &claim,
                &source,
                &[format!("EXTERNAL={external}")],
                &f.cancellation,
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            applied.status,
            citadel_stacks::StackReleaseStatus::Healthy,
            "{:?}",
            applied.messages
        );
        let network = f.docker.inspect_network(&name).await.unwrap();
        assert_eq!(
            network.labels.get("com.citadel.stack-id"),
            (!external).then(|| f.stack_id.to_string()).as_ref()
        );
        f.runtime
            .delete(
                &StackDeletionClaim {
                    stack_id: f.stack_id,
                    platform_id: f.platform_id,
                    platform_offline: false,
                    project_name: f.project_name.clone(),
                    platform_type: citadel_platforms::PlatformKind::Docker,
                },
                &f.cancellation,
            )
            .await
            .unwrap();
        assert_eq!(
            f.docker
                .list_networks()
                .await
                .unwrap()
                .iter()
                .any(|n| n.name == name),
            external
        );
        if external {
            f.docker.delete_network(&network.id).await.unwrap();
        }
        f.dispose().await;
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and Docker Compose"]
async fn local_compose_private_apply_records_clean_checks_and_clears_previous_findings() {
    use citadel_platforms::security::{PolicyMode, WorkloadPolicy};
    let f = Fixture::new("Docker").await;
    sqlx::query("UPDATE platforms SET workloadpolicy=$2 WHERE id=$1")
        .bind(f.platform_id)
        .bind(sqlx::types::Json(WorkloadPolicy {
            mode: PolicyMode::Evaluate,
            ..Default::default()
        }))
        .execute(&f.pool)
        .await
        .unwrap();
    for warn in [false, true, false] {
        let mut source = f.source();
        source.private_environment = true;
        source.files[0]
            .content
            .extend_from_slice(b"    network_mode: none\n    cgroup: private\n");
        if !warn {
            source.files[0]
                .content
                .extend_from_slice(b"    security_opt: [no-new-privileges:true]\n");
        }
        let result = f
            .runtime
            .apply(&f.claim(), &source, &[], &f.cancellation, None)
            .await
            .unwrap();
        assert_eq!(result.status, citadel_stacks::StackReleaseStatus::Healthy);
        let findings: Vec<String> = sqlx::query_scalar(
            "SELECT findings FROM workloadassessments WHERE stackid=$1 AND complete",
        )
        .bind(f.stack_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(findings.len(), usize::from(warn));
    }
    f.runtime
        .delete(
            &StackDeletionClaim {
                stack_id: f.stack_id,
                platform_id: f.platform_id,
                platform_offline: false,
                project_name: f.project_name.clone(),
                platform_type: citadel_platforms::PlatformKind::Docker,
            },
            &f.cancellation,
        )
        .await
        .unwrap();
    f.dispose().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL, CITADEL_RUNTIME_IMAGE, Docker CLI, Compose, and a Unix socket"]
async fn local_compose_stack_apply_creates_owned_runtime_and_cleans_it() {
    let fixture = Fixture::new("Docker").await;
    let mut source = fixture.source();
    source.files[0]
        .content
        .extend_from_slice(b"    security_opt: [no-new-privileges:true]\n    cgroup: private\n    volumes: [data:/data]\nvolumes: { data: {} }\n");
    let mut included = source.clone();
    included.files[0]
        .content
        .extend_from_slice(b"include: [child.yml]\n");
    included.files.push(StackSourceFile {
        relative_path: "child.yml".into(),
        content: format!("services:\n  helper:\n    image: {}\n", fixture.image).into_bytes(),
    });
    for _ in 0..2 {
        let result = fixture
            .runtime
            .apply(
                &fixture.claim(),
                &included,
                &[],
                &fixture.cancellation,
                None,
            )
            .await;
        assert!(
            matches!(result, Err(citadel_stacks::StackError::Validation(message)) if message.contains("helper"))
        );
    }
    assert!(
        fixture
            .docker
            .list_containers(true)
            .await
            .unwrap()
            .iter()
            .all(|c| c.labels.get("com.docker.compose.project") != Some(&fixture.project_name))
    );
    let applied = fixture
        .runtime
        .apply(&fixture.claim(), &source, &[], &fixture.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        applied.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        applied.messages
    );

    let containers = fixture.docker.list_containers(true).await.unwrap();
    let owned = containers
        .iter()
        .filter(|container| {
            container.labels.get("com.citadel.stack-id") == Some(&fixture.stack_id.to_string())
        })
        .collect::<Vec<_>>();
    assert_eq!(owned.len(), 1);
    let first_container = owned[0].id.clone();
    let snapshot = fixture
        .runtime
        .runtime_snapshot(
            fixture.platform_id,
            &fixture.project_name,
            StackOrchestrationMode::DockerCompose,
            &fixture.cancellation,
        )
        .await
        .unwrap();
    assert_eq!(snapshot.containers.len(), 1);
    assert_eq!(snapshot.containers[0].docker_container_id, first_container);
    // A successful full apply records these immutable IDs on the Stack.
    sqlx::query("UPDATE stacks SET lastappliedcontainers=$2 WHERE id=$1")
        .bind(fixture.stack_id)
        .bind([&first_container])
        .execute(&fixture.pool)
        .await
        .unwrap();
    let mut replacement = fixture.claim();
    replacement.actor_id = citadel_identity::SYSTEM_ACTOR_ID;
    sqlx::query("UPDATE workloadassessments SET findings=ARRAY['Service db: previous finding'] WHERE stackid=$1")
        .bind(fixture.stack_id).execute(&fixture.pool).await.unwrap();
    let mut scoped = replacement.clone();
    scoped.service_names = vec!["web".into()];
    source.files[0].content = String::from_utf8(source.files[0].content.clone())
        .unwrap()
        .replace("sleep 60", "sleep 61")
        .into_bytes();
    let scoped_result = fixture
        .runtime
        .apply(&scoped, &source, &[], &fixture.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        scoped_result.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        scoped_result.messages
    );
    let assessment: (bool, Vec<String>) =
        sqlx::query_as("SELECT complete, findings FROM workloadassessments WHERE stackid=$1")
            .bind(fixture.stack_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert!(!assessment.0);
    assert_eq!(assessment.1, ["Service db: previous finding"]);
    let captured = fixture
        .runtime
        .applied_containers(&scoped, &fixture.cancellation)
        .await
        .unwrap();
    assert_eq!(captured.applied.len(), 1);
    assert_ne!(captured.applied[0], first_container);
    let store = citadel_adapters::persistence::postgres::stacks::PostgresStackRepository::new(
        fixture.pool.clone(),
    );
    use citadel_stacks::StackRepository;
    store
        .complete_apply(
            citadel_primitives::ActorId::new(scoped.actor_id),
            &scoped,
            &scoped_result,
            &[],
            None,
            Some(&captured),
        )
        .await
        .unwrap();
    // Start the next fixture claim with the ownership evidence saved by real completion.
    sqlx::query("UPDATE stacks SET controlstate='Processing',rowversion=$2 WHERE id=$1")
        .bind(scoped.stack_id)
        .bind(scoped.row_version)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE stackreleases SET status='Applying' WHERE id=$1")
        .bind(scoped.release_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    source.files[0].content = String::from_utf8(source.files[0].content.clone())
        .unwrap()
        .replace("sleep 61", "sleep 62")
        .into_bytes();
    let next = fixture
        .runtime
        .apply(&scoped, &source, &[], &fixture.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        next.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        next.messages
    );
    let next_ids = fixture
        .runtime
        .applied_containers(&scoped, &fixture.cancellation)
        .await
        .unwrap();
    assert_ne!(next_ids.applied, captured.applied);
    sqlx::query("UPDATE stacks SET lastappliedcontainers=$2 WHERE id=$1")
        .bind(scoped.stack_id)
        .bind(&next_ids.applied)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let other_name = format!("{}_other", fixture.project_name);
    fixture
        .docker
        .create_volume(&citadel_docker::client::projection::VolumeCreateOptions {
            name: other_name.clone(),
            driver: "local".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    for manifest in [
        String::from_utf8(source.files[0].content.clone())
            .unwrap()
            .replace("data:/data", "data:/different"),
        String::from_utf8(source.files[0].content.clone())
            .unwrap()
            .replace("data:/data", "other:/data")
            .replace("data: {}", "other: {}"),
    ] {
        let mut unrelated = source.clone();
        unrelated.files[0].content = manifest.into_bytes();
        let refused = fixture
            .runtime
            .apply(&replacement, &unrelated, &[], &fixture.cancellation, None)
            .await;
        assert!(
            matches!(&refused, Err(citadel_stacks::StackError::Validation(reason)) if reason.contains("Volume Download")),
            "{refused:?}"
        );
    }
    fixture
        .docker
        .delete_volume(&other_name, false)
        .await
        .unwrap();
    replacement.spec.common_mut().destroy_before_deploy = true;
    let reapplied = fixture
        .runtime
        .apply(&replacement, &source, &[], &fixture.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        reapplied.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        reapplied.messages
    );
    let containers = fixture.docker.list_containers(true).await.unwrap();
    let owned = containers
        .iter()
        .filter(|container| {
            container.labels.get("com.citadel.stack-id") == Some(&fixture.stack_id.to_string())
        })
        .collect::<Vec<_>>();
    assert_eq!(owned.len(), 1);
    assert_ne!(
        owned[0].id, first_container,
        "DestroyBeforeDeploy replaces the previous container"
    );
    let deleting = StackDeletionClaim {
        stack_id: fixture.stack_id,
        platform_id: fixture.platform_id,
        platform_offline: false,
        project_name: fixture.project_name.clone(),
        platform_type: citadel_platforms::PlatformKind::Docker,
    };
    // An invalid replacement removes the old container before startup fails.
    // The remaining default network must allow both a corrected Apply and Delete.
    let mut clean = fixture.source();
    clean.files[0]
        .content
        .extend_from_slice(b"    security_opt: [no-new-privileges:true]\n    cgroup: private\n");
    let mut broken = clean.clone();
    broken.files[0].content = String::from_utf8(clean.files[0].content.clone())
        .unwrap()
        .replace(&fixture.image, "127.0.0.1:1/unavailable:fixture")
        .into_bytes();
    for delete_before_retry in [false, true] {
        let failed = fixture
            .runtime
            .apply(&replacement, &broken, &[], &fixture.cancellation, None)
            .await
            .unwrap();
        assert_ne!(failed.status, citadel_stacks::StackReleaseStatus::Healthy);
        assert!(
            !fixture
                .docker
                .list_containers(true)
                .await
                .unwrap()
                .iter()
                .any(
                    |c| c.labels.get("com.citadel.stack-id") == Some(&fixture.stack_id.to_string())
                )
        );
        let networks = fixture.docker.list_networks().await.unwrap();
        assert!(
            networks
                .iter()
                .any(
                    |n| n.labels.get("com.docker.compose.project") == Some(&fixture.project_name)
                        && n.labels.get("com.citadel.stack-id")
                            == Some(&fixture.stack_id.to_string())
                )
        );
        if delete_before_retry {
            fixture
                .runtime
                .delete(&deleting, &fixture.cancellation)
                .await
                .unwrap();
            assert!(
                !fixture
                    .docker
                    .list_networks()
                    .await
                    .unwrap()
                    .iter()
                    .any(|n| n.labels.get("com.docker.compose.project")
                        == Some(&fixture.project_name))
            );
        }
        let corrected = fixture
            .runtime
            .apply(&replacement, &clean, &[], &fixture.cancellation, None)
            .await
            .unwrap();
        assert_eq!(
            corrected.status,
            citadel_stacks::StackReleaseStatus::Healthy,
            "{:?}",
            corrected.messages
        );
    }
    // A post-deploy failure can leave a running container. Delete must remove
    // those exact resources even though the operation reported a failure.
    replacement.spec.common_mut().post_deploy = Some(citadel_stacks::StackCommand {
        path: "./".into(),
        commands: vec!["exit 1".into()],
    });
    let failed = fixture
        .runtime
        .apply(&replacement, &clean, &[], &fixture.cancellation, None)
        .await
        .unwrap();
    assert_eq!(failed.status, citadel_stacks::StackReleaseStatus::Failed);
    let remaining_ids: Vec<_> = fixture
        .docker
        .list_containers(true)
        .await
        .unwrap()
        .into_iter()
        .filter(|c| c.labels.get("com.citadel.stack-id") == Some(&fixture.stack_id.to_string()))
        .map(|c| c.id)
        .collect();
    assert!(!remaining_ids.is_empty());
    fixture
        .runtime
        .delete(&deleting, &fixture.cancellation)
        .await
        .unwrap();
    assert!(
        fixture
            .docker
            .list_containers(true)
            .await
            .unwrap()
            .iter()
            .all(|c| !remaining_ids.contains(&c.id))
    );
    fixture
        .docker
        .delete_volume(&format!("{}_data", fixture.project_name), false)
        .await
        .unwrap();
    fixture.dispose().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL and a Docker Compose daemon"]
async fn local_compose_first_apply_failure_preserves_only_a_deployed_project() {
    use citadel_adapters::persistence::postgres::stacks::PostgresStackRepository;
    use citadel_stacks::{StackError, StackRepository};
    let actor = citadel_primitives::ActorId::new(citadel_identity::SYSTEM_ACTOR_ID);
    for (has_runtime_resources, fails_in_hook) in [(false, false), (true, true), (true, false)] {
        let f = Fixture::new("Docker").await;
        let mut claim = f.claim();
        claim.actor_id = actor.value();
        claim.spec.common_mut().post_deploy = fails_in_hook.then(|| citadel_stacks::StackCommand {
            path: "./".into(),
            commands: vec!["exit 1".into()],
        });
        sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,createdat,applyingreleaseid) VALUES($1,$2,$3,now(),$4)")
            .bind(f.stack_id).bind(f.platform_id).bind(&f.project_name).bind(f.release_id).execute(&f.pool).await.unwrap();
        let mut source = f.source();
        source.files[0].content.extend_from_slice(
            b"    security_opt: [no-new-privileges:true]\n    cgroup: private\n",
        );
        if !has_runtime_resources {
            source.files[0]
                .content
                .extend_from_slice(b"    env_file: missing-required.env\n");
        } else if !fails_in_hook {
            source.files[0]
                .content
                .extend_from_slice(b"    entrypoint: [\"/missing-fixture-executable\"]\n");
        }
        let applied = f
            .runtime
            .apply(&claim, &source, &[], &f.cancellation, None)
            .await;
        if has_runtime_resources {
            let result = applied.unwrap();
            assert_eq!(
                result.status,
                citadel_stacks::StackReleaseStatus::Failed,
                "{:?}",
                result.messages
            );
        } else {
            assert!(matches!(applied, Err(StackError::Validation(_))));
        }
        let store = PostgresStackRepository::new(f.pool.clone());
        if has_runtime_resources && !fails_in_hook {
            let committed: bool = sqlx::query_scalar("SELECT applyingreleaseid IS NULL FROM stackswarmnamespacereservations WHERE stackid=$1")
                .bind(f.stack_id).fetch_one(&f.pool).await.unwrap();
            assert!(
                committed,
                "a partial up with no hook must retain the project"
            );
            // Simulate Core exiting after Docker created the container and before
            // it could persist the result. Recovery must preserve the same target.
            sqlx::query(
                "UPDATE stackswarmnamespacereservations SET applyingreleaseid=$2 WHERE stackid=$1",
            )
            .bind(f.stack_id)
            .bind(f.release_id)
            .execute(&f.pool)
            .await
            .unwrap();
            f.runtime.observe(&claim, &f.cancellation).await.unwrap();
            store
                .expire_apply(actor, &claim, "fixture interrupted")
                .await
                .unwrap();
        } else {
            store
                .fail_apply(actor, &claim, "fixture failure", false)
                .await
                .unwrap();
        }
        let project_ids = || async {
            f.docker
                .list_containers(true)
                .await
                .unwrap()
                .into_iter()
                .filter(|c| c.labels.get("com.docker.compose.project") == Some(&f.project_name))
                .map(|c| c.id)
                .collect::<Vec<_>>()
        };
        let ids = project_ids().await;
        assert_eq!(ids.len(), usize::from(has_runtime_resources));
        let current = store.get_authorized(actor, true, f.stack_id).await.unwrap();
        let mut next = f.spec();
        next.common_mut().project_name = Some(format!("{}-changed", f.project_name));
        let updated = store
            .update(
                actor.into(),
                true,
                f.stack_id,
                current.row_version,
                &citadel_stacks::UpdateStack {
                    name: None,
                    description: None,
                    platform_id: None,
                    stack_source: None,
                    spec: None,
                    drift_policy: None,
                    row_version: Some(current.row_version),
                },
                &next,
            )
            .await;
        if has_runtime_resources {
            assert!(matches!(updated, Err(StackError::ProjectIdentityChanged)));
            let claims = store
                .claim_delete(actor, true, &[f.stack_id])
                .await
                .unwrap();
            assert_eq!(claims[0].project_name, f.project_name);
            f.runtime.delete(&claims[0], &f.cancellation).await.unwrap();
            assert!(project_ids().await.is_empty());
            assert!(
                f.docker
                    .list_containers(true)
                    .await
                    .unwrap()
                    .iter()
                    .all(|c| !ids.contains(&c.id))
            );
        } else {
            updated.unwrap();
        }
        f.dispose().await;
    }
}

#[tokio::test]
#[ignore = "requires the disposable workload database fixture"]
async fn compose_network_and_swarm_service_conflicts_identify_the_resource() {
    use axum::{Json, Router, routing::get};
    use citadel_stacks::StackError;
    let fixture = Fixture::new("Docker").await;
    let project = &fixture.project_name;
    let removed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let deleted = removed.clone();
    let networks = serde_json::json!([{
        "Id":"existing-network", "Name":"counter_default", "Scope":"local", "Containers":{},
        "Labels":{"com.docker.compose.project":project,"com.docker.compose.network":"default"}
    }]);
    let services = serde_json::json!([{
        "ID":"existing-service", "Version":{"Index":1},
        "Spec":{"Name":"counter_web","Labels":{"com.docker.stack.namespace":project}}
    }]);
    let docker = Router::new()
        .route(
            "/version",
            get(|| async { Json(serde_json::json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})) }),
        )
        .route(
            "/v1.49/containers/json",
            get(|| async { Json(serde_json::json!([])) }),
        )
        .route(
            "/v1.49/networks",
            get(move || async move { Json(networks) }),
        )
        .route(
            "/v1.49/networks/existing-network",
            axum::routing::delete(move || {
                deleted.store(true, std::sync::atomic::Ordering::SeqCst);
                async { axum::http::StatusCode::NO_CONTENT }
            }),
        )
        .route(
            "/v1.49/services",
            get(move || async move { Json(services) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, docker).await.unwrap() });
    let docker = DockerClient::with_endpoint(endpoint, Duration::from_secs(2), "/host").unwrap();
    let router = StackRuntimeRouter::new(fixture.pool.clone(), docker, None);
    let result = router
        .apply(
            &fixture.claim(),
            &fixture.source(),
            &[],
            &fixture.cancellation,
            None,
        )
        .await;
    assert!(
        matches!(&result, Err(StackError::ProjectOwnership { detail: message, .. })
        if message.contains("counter_default") && message.contains("unused")),
        "{result:?}"
    );

    let mut claim = StackDeletionClaim {
        stack_id: fixture.stack_id,
        platform_id: fixture.platform_id,
        platform_offline: false,
        project_name: fixture.project_name.clone(),
        platform_type: citadel_platforms::PlatformKind::Docker,
    };
    // Apply must not adopt a project label alone. Delete can leave the empty
    // network untouched.
    router.delete(&claim, &fixture.cancellation).await.unwrap();
    assert!(!removed.load(std::sync::atomic::Ordering::SeqCst));

    claim.platform_type = citadel_platforms::PlatformKind::DockerSwarm;
    let result = router.delete(&claim, &fixture.cancellation).await;
    assert!(
        matches!(&result, Err(StackError::ProjectOwnership { detail: message, .. })
        if message.contains("Swarm service") && message.contains("counter_web")),
        "{result:?}"
    );
    server.abort();
    fixture.dispose().await;
}

#[tokio::test]
#[ignore = "requires the disposable workload database fixture"]
async fn local_compose_delete_requires_live_ownership_before_sending_mutations() {
    use axum::{Json, Router, routing::get};
    let fixture = Fixture::new("Docker").await;
    let project = fixture.project_name.clone();
    let mutations = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let deleted = mutations.clone();
    let former_owner = Uuid::now_v7();
    let foreign_network = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let report_foreign_network = foreign_network.clone();
    let network_project = project.clone();
    sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid, platformid, namespace, createdat, importedownerid, importedcontainers) VALUES ($1,$2,$3,now(),$4,ARRAY['different-container'])")
        .bind(fixture.stack_id).bind(fixture.platform_id).bind(&project).bind(former_owner)
        .execute(&fixture.pool).await.unwrap();
    let report_foreign_endpoint = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let foreign_endpoint = report_foreign_endpoint.clone();
    let owned_network = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let report_owned_network = owned_network.clone();
    let owner = fixture.stack_id;
    let deleted_network = mutations.clone();
    let docker = Router::new()
        .route(
            "/version",
            get(|| async { Json(serde_json::json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})) }),
        )
        .route(
            "/v1.49/containers/json",
            get(move || {
                let project = project.clone();
                async move {
                    Json(serde_json::json!([{
                        "Id":"fixture-container", "State":"exited",
                        "NetworkSettings":{"Networks":{"backend":{"NetworkID":"fixture-network","EndpointID":""}}},
                        "Names":["/fixture"],
                        "Labels": {
                            "com.docker.compose.project":project,
                            "com.citadel.managed": "true",
                            "com.citadel.stack-id": former_owner
                        }
                    }]))
                }
            }),
        )
        .route(
            "/v1.49/networks",
            get(move || {
                let networks = if report_foreign_network.load(std::sync::atomic::Ordering::SeqCst) {
                    serde_json::json!([{"Id": "foreign", "Name": "other_default", "Labels": {"com.docker.compose.project": network_project, "com.citadel.stack-id": Uuid::now_v7()}}])
                } else {
                    let endpoints = if report_foreign_endpoint.load(std::sync::atomic::Ordering::SeqCst) {
                        serde_json::json!({"different-container":{"Name":"other"}})
                    } else { serde_json::json!({}) };
                    let mut labels = serde_json::json!({
                        "com.docker.compose.project":network_project,"com.docker.compose.network":"backend"
                    });
                    if report_owned_network.load(std::sync::atomic::Ordering::SeqCst) {
                        labels["com.citadel.stack-id"] = serde_json::json!(owner);
                    }
                    serde_json::json!([{"Id":"fixture-network","Containers":endpoints,"Labels":labels}])
                };
                async move { Json(networks) }
            }),
        )
        .route("/v1.49/networks/fixture-network", axum::routing::delete(move || {
            deleted_network.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { axum::http::StatusCode::NO_CONTENT }
        }))
        .route(
            "/v1.49/containers/fixture-container",
            axum::routing::delete(move |axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String,String>>| {
                assert_eq!(query.get("v").map(String::as_str), Some("false"));
                deleted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async { axum::http::StatusCode::NO_CONTENT }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, docker).await.unwrap() });
    let docker = DockerClient::with_endpoint(endpoint, Duration::from_secs(2), "/host").unwrap();
    let router = StackRuntimeRouter::new(fixture.pool.clone(), docker, None);
    let claim = StackDeletionClaim {
        stack_id: fixture.stack_id,
        platform_id: fixture.platform_id,
        platform_offline: false,
        project_name: fixture.project_name.clone(),
        platform_type: citadel_platforms::PlatformKind::Docker,
    };
    let result = router.delete(&claim, &fixture.cancellation).await;
    assert!(
        matches!(&result, Err(citadel_stacks::StackError::ProjectOwnership { detail: message, .. })
            if message.contains("Container") && message.contains("fixture")),
        "{result:?}"
    );
    assert_eq!(mutations.load(std::sync::atomic::Ordering::SeqCst), 0);
    sqlx::query("UPDATE stackswarmnamespacereservations SET importedcontainers=ARRAY['fixture-container'] WHERE stackid=$1")
        .bind(fixture.stack_id).execute(&fixture.pool).await.unwrap();
    let result = router.delete(&claim, &fixture.cancellation).await;
    assert!(
        matches!(&result, Err(citadel_stacks::StackError::ProjectOwnership { detail: message, .. })
            if message.contains("other_default") && message.contains("another Stack") && !message.contains("remove")),
        "{result:?}"
    );
    assert_eq!(mutations.load(std::sync::atomic::Ordering::SeqCst), 0);
    foreign_network.store(false, std::sync::atomic::Ordering::SeqCst);
    for owned in [true, false] {
        owned_network.store(owned, std::sync::atomic::Ordering::SeqCst);
        assert!(matches!(
            router.delete(&claim, &fixture.cancellation).await,
            Err(citadel_stacks::StackError::ProjectOwnership { detail: message, .. })
                if message.contains("fixture-network") && message.contains("outside this Stack")
        ));
        assert_eq!(mutations.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
    foreign_endpoint.store(false, std::sync::atomic::Ordering::SeqCst);
    router.delete(&claim, &fixture.cancellation).await.unwrap();
    assert_eq!(mutations.load(std::sync::atomic::Ordering::SeqCst), 2);
    server.abort();
    fixture.dispose().await;
}

#[tokio::test]
#[ignore = "requires the disposable workload database fixture"]
async fn edge_compose_snapshot_requests_only_the_project_including_stopped_containers() {
    use citadel_adapters::connectors::edge::{EdgeRegistry, EdgeTarget};
    use citadel_contracts::citadel::{
        containers::v1::{DeleteContainerRequest, ListContainersRequest, ListContainersResponse},
        edge::v1::{EdgeCommandKind, core_envelope},
        networks::v1::ListNetworksResponse,
    };
    use prost::Message;

    let fixture = Fixture::new("Docker").await;
    sqlx::query("UPDATE platforms SET connectortype='EdgeAgent' WHERE id=$1")
        .bind(fixture.platform_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let registry = EdgeRegistry::default();
    let (session, mut outbound) = registry
        .register(EdgeTarget::platform(fixture.platform_id), Uuid::now_v7())
        .unwrap();
    let router = fixture.runtime.clone().with_edge(registry);
    let (snapshot, ()) = tokio::join!(
        router.runtime_snapshot(
            fixture.platform_id,
            &fixture.project_name,
            StackOrchestrationMode::DockerCompose,
            &fixture.cancellation
        ),
        async {
            let envelope = tokio::time::timeout(Duration::from_secs(5), outbound.recv())
                .await
                .unwrap()
                .unwrap();
            let Some(core_envelope::Body::Command(command)) = envelope.body else {
                panic!("expected a container list command");
            };
            assert_eq!(command.kind(), EdgeCommandKind::ContainerList);
            let request = ListContainersRequest::decode(command.payload.as_slice()).unwrap();
            let label = format!("com.docker.compose.project={}", fixture.project_name);
            assert_eq!(request.filters.len(), 1);
            assert_eq!(request.filters["label"].options, [(label, true)].into());
            assert_eq!(request.all, Some(true));
            assert_eq!(request.size, Some(false));
            assert!(request.metadata_only && !request.observe_health);
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            session.output(id, ListContainersResponse::default().encode_to_vec());
            session.complete(id, true);
        },
    );
    assert!(snapshot.unwrap().containers.is_empty());
    let claim = StackDeletionClaim {
        stack_id: fixture.stack_id,
        platform_id: fixture.platform_id,
        platform_offline: false,
        project_name: fixture.project_name.clone(),
        platform_type: citadel_platforms::PlatformKind::Docker,
    };
    for (managed, alias) in [
        (None, None),
        (Some("false"), None),
        (Some("true"), Some("false")),
        (Some("true"), None),
    ] {
        let owned = managed == Some("true") && alias.is_none();
        let (result, ()) = tokio::join!(router.delete(&claim, &fixture.cancellation), async {
            let envelope = tokio::time::timeout(Duration::from_secs(5), outbound.recv())
                .await
                .unwrap()
                .unwrap();
            let Some(core_envelope::Body::Command(command)) = envelope.body else {
                panic!("expected the ownership lookup");
            };
            assert_eq!(command.kind(), EdgeCommandKind::ContainerList);
            let mut response = ListContainersResponse::default();
            let container = response
                .containers
                .entry("fixture-container".into())
                .or_default();
            container.id = "fixture-container".into();
            container.stack_id = fixture.stack_id.to_string();
            container.labels =
                [("com.citadel.stack-id".into(), fixture.stack_id.to_string())].into();
            if let Some(value) = managed {
                container
                    .labels
                    .insert("com.citadel.managed".into(), value.into());
            }
            if let Some(value) = alias {
                container
                    .labels
                    .insert("x-citadel.managed".into(), value.into());
            }
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            session.output(id, response.encode_to_vec());
            session.complete(id, true);
            if owned {
                for kind in [
                    EdgeCommandKind::NetworkList,
                    EdgeCommandKind::ContainerDelete,
                ] {
                    let envelope = tokio::time::timeout(Duration::from_secs(5), outbound.recv())
                        .await
                        .unwrap()
                        .unwrap();
                    let Some(core_envelope::Body::Command(command)) = envelope.body else {
                        panic!("expected Stack cleanup");
                    };
                    assert_eq!(command.kind(), kind);
                    let id = Uuid::parse_str(&envelope.command_id).unwrap();
                    if kind == EdgeCommandKind::NetworkList {
                        session.output(id, ListNetworksResponse::default().encode_to_vec());
                    } else {
                        let request =
                            DeleteContainerRequest::decode(command.payload.as_slice()).unwrap();
                        assert_eq!(request.ids, ["fixture-container"]);
                        assert_eq!(request.v, Some(false));
                        session.output(id, ().encode_to_vec());
                    }
                    session.complete(id, true);
                }
                return;
            }
            assert!(
                tokio::time::timeout(Duration::from_millis(100), outbound.recv())
                    .await
                    .is_err()
            );
        });
        if owned {
            result.unwrap();
            continue;
        }
        assert!(matches!(
            result,
            Err(citadel_stacks::StackError::ProjectOwnership { .. })
        ));
    }

    fixture.dispose().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and a Swarm manager"]
async fn local_swarm_partial_first_apply_pins_project_until_delete() {
    for private_environment in [false, true] {
        check_partial_swarm_apply(private_environment).await;
    }
}

async fn check_partial_swarm_apply(private_environment: bool) {
    use citadel_adapters::persistence::postgres::stacks::PostgresStackRepository;
    use citadel_stacks::{StackError, StackRepository};

    let fixture = Fixture::new("DockerSwarm").await;
    sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,createdat,applyingreleaseid) VALUES($1,$2,$3,now(),$4)")
        .bind(fixture.stack_id).bind(fixture.platform_id).bind(&fixture.project_name).bind(fixture.release_id)
        .execute(&fixture.pool).await.unwrap();
    // The manager creates the project network and accepts one service before
    // refusing the second allocation of the same ingress port.
    let port = 30_000 + fixture.stack_id.as_u128() % 20_000;
    let service = format!(
        "{{image: '{}', ports: ['{port}:80'], deploy: {{replicas: 0}}}}",
        fixture.image
    );
    let collision = format!("services:\n  web: {service}\n  other: {service}\n");
    let mut partial = fixture.source_for(collision);
    partial.private_environment = private_environment;
    let failed = fixture
        .runtime
        .apply(&fixture.claim(), &partial, &[], &fixture.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        failed.status,
        citadel_stacks::StackReleaseStatus::Failed,
        "{:?}",
        failed.messages
    );
    if private_environment {
        let [check, diagnostic] = failed.messages.as_slice() else {
            panic!("expected a clean assessment and a safe port conflict message");
        };
        assert_eq!(
            diagnostic.event_type,
            citadel_stacks::StackApplyEventType::SystemMessage
        );
        let message = diagnostic.error_detail().unwrap();
        assert!(message.contains("published port is already in use"));
        assert!(!message.contains(&port.to_string()));
        assert!(!message.contains(&fixture.project_name));
        assert_eq!(
            check.event_type,
            citadel_stacks::StackApplyEventType::PolicyFinding
        );
        assert!(check.message.is_none() && check.policy_rule.is_none() && check.service.is_none());
    }
    let retained: bool = sqlx::query_scalar("SELECT applyingreleaseid IS NULL FROM stackswarmnamespacereservations WHERE stackid=$1 AND namespace=$2")
        .bind(fixture.stack_id).bind(&fixture.project_name).fetch_one(&fixture.pool).await.unwrap();
    assert!(
        retained,
        "a partial first Swarm Apply must retain its live project: {:?}",
        failed.messages
    );
    let store = PostgresStackRepository::new(fixture.pool.clone());
    let actor = citadel_primitives::ActorId::new(citadel_identity::SYSTEM_ACTOR_ID);
    store
        .fail_apply(actor, &fixture.claim(), "fixture deploy failure", false)
        .await
        .unwrap();
    let current = store
        .get_authorized(actor, true, fixture.stack_id)
        .await
        .unwrap();
    let mut renamed = fixture.spec();
    renamed.common_mut().project_name = Some(format!("{}-changed", fixture.project_name));
    let result = store
        .update(
            actor.into(),
            true,
            fixture.stack_id,
            current.row_version,
            &citadel_stacks::UpdateStack {
                name: None,
                description: None,
                platform_id: None,
                stack_source: None,
                spec: None,
                drift_policy: None,
                row_version: Some(current.row_version),
            },
            &renamed,
        )
        .await;
    assert!(matches!(result, Err(StackError::ProjectIdentityChanged)));
    let label = fixture.stack_id.to_string();
    let owned_services = || async {
        fixture
            .docker
            .list_swarm_services()
            .await
            .unwrap()
            .into_iter()
            .filter(|s| s.spec["Labels"]["com.citadel.stack-id"].as_str() == Some(label.as_str()))
            .map(|s| s.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(owned_services().await.len(), 1);
    let deleting = store
        .claim_delete(actor, true, &[fixture.stack_id])
        .await
        .unwrap()
        .remove(0);
    assert_eq!(deleting.project_name, fixture.project_name);
    fixture
        .runtime
        .delete(&deleting, &fixture.cancellation)
        .await
        .unwrap();
    assert!(owned_services().await.is_empty());
    fixture.dispose().await;
}

#[tokio::test]
#[ignore = "requires the workload fixture and a Docker daemon already initialized as a Swarm manager"]
async fn local_swarm_stack_apply_and_delete_use_the_native_stack_lifecycle() {
    let fixture = Fixture::new("DockerSwarm").await;
    let mut source = fixture.source();
    let starter = include_str!("../../../frontend/src/features/stacks/form/swarm-starter.yaml");
    source.files[0].content = format!("{}\n    command: [sh, -c, 'sleep 60']\n    volumes: [data:/data]\nvolumes: {{ data: {{}} }}\n",
        starter.replace("hello_world:", "web:").replace("image: hello-world", &format!("image: {}",fixture.image))).into_bytes();
    let applied = fixture
        .runtime
        .apply(&fixture.claim(), &source, &[], &fixture.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        applied.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        applied.messages
    );

    let mut automatic = fixture.claim();
    let ids = fixture
        .runtime
        .applied_containers(&automatic, &fixture.cancellation)
        .await
        .unwrap();
    assert_eq!(ids.applied.len(), 1);
    sqlx::query("UPDATE stacks SET lastappliedcontainers=$2 WHERE id=$1")
        .bind(fixture.stack_id)
        .bind(&ids.applied)
        .execute(&fixture.pool)
        .await
        .unwrap();
    automatic.actor_id = citadel_identity::SYSTEM_ACTOR_ID;
    let next = fixture
        .runtime
        .apply(&automatic, &source, &[], &fixture.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        next.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        next.messages
    );
    let services = fixture.docker.list_swarm_services().await.unwrap();
    assert!(services.iter().any(|service| {
        service.spec.get("Name").and_then(serde_json::Value::as_str)
            == Some(&format!("{}_web", fixture.project_name))
    }));

    let snapshot = citadel_platforms::jobs::collect_swarm_snapshot(
        &fixture.docker,
        &citadel_platforms::jobs::InventoryCollectionTarget {
            platform_id: fixture.platform_id,
            platform_type: citadel_platforms::PlatformKind::DockerSwarm,
        },
        &fixture.cancellation,
    )
    .await
    .unwrap();
    persist_manager_snapshot(&fixture.pool, &snapshot).await;
    // A failed deployment that rolled back to healthy tasks is still a failed
    // release. Exercise the runtime observation boundary with Docker's states.
    for state in ["rollback_completed", "rollback_paused"] {
        sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,createdat,applyingreleaseid) VALUES($1,$2,$3,now(),$4) ON CONFLICT(platformid,namespace) DO UPDATE SET applyingreleaseid=excluded.applyingreleaseid")
            .bind(fixture.stack_id).bind(fixture.platform_id).bind(&fixture.project_name).bind(fixture.release_id)
            .execute(&fixture.pool).await.unwrap();
        let updated = sqlx::query("UPDATE swarmserviceprojections SET updatestate=$3 WHERE platformid=$1 AND dockerstacknamespace=$2")
            .bind(fixture.platform_id)
            .bind(&fixture.project_name)
            .bind(state)
            .execute(&fixture.pool)
            .await
            .unwrap();
        assert_eq!(updated.rows_affected(), 1);
        let observed = fixture
            .runtime
            .observe(&fixture.claim(), &fixture.cancellation)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(observed.status, citadel_stacks::StackReleaseStatus::Failed);
        let retained: bool = sqlx::query_scalar("SELECT applyingreleaseid IS NULL FROM stackswarmnamespacereservations WHERE stackid=$1 AND namespace=$2")
            .bind(fixture.stack_id).bind(&fixture.project_name).fetch_one(&fixture.pool).await.unwrap();
        assert!(
            retained,
            "failed Swarm recovery must keep its original namespace"
        );
    }

    fixture
        .runtime
        .delete(
            &StackDeletionClaim {
                stack_id: fixture.stack_id,
                platform_id: fixture.platform_id,
                platform_offline: false,
                project_name: fixture.project_name.clone(),
                platform_type: citadel_platforms::PlatformKind::DockerSwarm,
            },
            &fixture.cancellation,
        )
        .await
        .unwrap();
    fixture.dispose().await;
}

#[tokio::test]
#[ignore = "requires a disposable Swarm manager and workload database"]
async fn local_swarm_import_checks_the_service_id_before_apply_and_delete() {
    use citadel_adapters::persistence::postgres::stacks::PostgresStackRepository;
    use citadel_primitives::ActorId;
    use citadel_stacks::{ImportComposeProject, StackImportKind, StackRepository};

    let mut f = Fixture::new("DockerSwarm").await;
    let former = f.stack_id;
    let actor = ActorId::new(citadel_identity::SYSTEM_ACTOR_ID);
    let store = PostgresStackRepository::new(f.pool.clone());
    // Deploy under the original ID, then remove its database registration offline.
    let mut source = f.source();
    source.files[0]
        .content
        .extend_from_slice(b"    deploy: {replicas: 0}\n");
    let result = f
        .runtime
        .apply(&f.claim(), &source, &[], &f.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        result.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        result.messages
    );
    let network = f
        .docker
        .list_networks()
        .await
        .unwrap()
        .into_iter()
        .find(|network| {
            network.labels.get("com.docker.stack.namespace") == Some(&f.project_name)
                && network.labels.get("com.citadel.stack-id") == Some(&former.to_string())
        })
        .expect("the imported Swarm network carries the former owner's label");
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(former)
        .execute(&f.pool)
        .await
        .unwrap();
    let snapshot = citadel_platforms::jobs::collect_swarm_snapshot(
        &f.docker,
        &citadel_platforms::jobs::InventoryCollectionTarget {
            platform_id: f.platform_id,
            platform_type: citadel_platforms::PlatformKind::DockerSwarm,
        },
        &f.cancellation,
    )
    .await
    .unwrap();
    persist_manager_snapshot(&f.pool, &snapshot).await;
    let preview = f
        .runtime
        .import_claim(
            f.platform_id,
            &f.project_name,
            Some(StackImportKind::SwarmStack),
            &f.cancellation,
        )
        .await
        .unwrap();
    assert_eq!(preview.orphaned_owner_id, Some(former));
    assert_eq!(preview.service_ids.len(), 1);
    let imported = store
        .import(
            actor,
            true,
            &ImportComposeProject {
                platform_id: f.platform_id,
                name: f.project_name.clone(),
                project_name: f.project_name.clone(),
                description: None,
                tag_ids: vec![],
                spec: f.spec(),
                import_kind: StackImportKind::SwarmStack,
                preview_fingerprint: preview.runtime_fingerprint.clone(),
                detected_secret_values: Default::default(),
            },
            &preview,
        )
        .await
        .unwrap();
    f.stack_id = imported.id;
    let claim = store
        .claim_apply(actor, true, f.stack_id, None, None)
        .await
        .unwrap();
    f.release_id = claim.release_id;
    let deletion = StackDeletionClaim {
        platform_id: f.platform_id,
        stack_id: f.stack_id,
        platform_offline: false,
        project_name: f.project_name.clone(),
        platform_type: citadel_platforms::PlatformKind::DockerSwarm,
    };
    sqlx::query("UPDATE stackswarmnamespacereservations SET importedservices=ARRAY['different-id'] WHERE stackid=$1")
        .bind(f.stack_id).execute(&f.pool).await.unwrap();
    assert!(matches!(
        f.runtime.delete(&deletion, &f.cancellation).await,
        Err(citadel_stacks::StackError::ProjectOwnership { .. })
    ));
    let mut source = f.source();
    source.files[0]
        .content
        .extend_from_slice(b"    deploy: {replicas: 0}\n");
    assert!(matches!(
        f.runtime
            .apply(&claim, &source, &[], &f.cancellation, None)
            .await,
        Err(citadel_stacks::StackError::ProjectOwnership { .. })
    ));
    sqlx::query("UPDATE stackswarmnamespacereservations SET importedservices=$2 WHERE stackid=$1")
        .bind(f.stack_id)
        .bind(&preview.service_ids)
        .execute(&f.pool)
        .await
        .unwrap();
    let result = f
        .runtime
        .apply(&claim, &source, &[], &f.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        result.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        result.messages
    );
    f.runtime.delete(&deletion, &f.cancellation).await.unwrap();
    assert!(
        f.docker
            .list_swarm_services()
            .await
            .unwrap()
            .iter()
            .all(|s| !preview.service_ids.contains(&s.id))
    );
    assert!(
        f.docker
            .list_networks()
            .await
            .unwrap()
            .iter()
            .all(|n| n.id != network.id)
    );
    f.dispose().await;
}

struct Fixture {
    pool: sqlx::PgPool,
    docker: DockerClient,
    runtime: StackRuntimeRouter,
    cancellation: CancellationToken,
    platform_id: Uuid,
    stack_id: Uuid,
    release_id: Uuid,
    project_name: String,
    platform_type: &'static str,
    image: String,
}

impl Fixture {
    async fn new(platform_type: &'static str) -> Self {
        let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
            .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
        MigrationRunner::migrate(&database_url).await.unwrap();
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&database_url)
            .await
            .unwrap();
        let fixture = Self::with_pool(platform_type, pool).await;
        fixture.enforce_policy().await;
        if platform_type == "DockerSwarm" {
            fixture.refresh_manager().await;
        }
        fixture
    }

    async fn with_pool(platform_type: &'static str, pool: sqlx::PgPool) -> Self {
        let image = std::env::var("CITADEL_RUNTIME_IMAGE")
            .expect("CITADEL_RUNTIME_IMAGE is required for this fixture");
        let platform_id = Uuid::now_v7();
        let stack_id = Uuid::now_v7();
        let project_name = format!("citadel-rust-{}", stack_id.simple());
        sqlx::query(
            r#"INSERT INTO platforms(
                   id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
                   platformdescriptor,status,volumecount)
               VALUES($1,'unix:///var/run/docker.sock','Local',1,0,1048576,$2,0,
                      json_build_object('$type',$3),'Online',0)"#,
        )
        .bind(platform_id)
        .bind(format!("workload-stack-{}", platform_id.simple()))
        .bind(platform_type)
        .execute(&pool)
        .await
        .unwrap();
        let docker = DockerClient::new(
            std::env::var("CITADEL_RUNTIME_DOCKER_SOCKET")
                .unwrap_or_else(|_| "/var/run/docker.sock".into()),
            Duration::from_secs(15),
        )
        .unwrap();
        let runtime = StackRuntimeRouter::new(pool.clone(), docker.clone(), None);
        let release_id = Uuid::now_v7();
        let fixture = Self {
            pool,
            docker,
            runtime,
            cancellation: CancellationToken::new(),
            platform_id,
            stack_id,
            release_id,
            project_name,
            platform_type,
            image,
        };
        let spec = fixture.spec();
        sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,currentstackreleaseid,controlstate,rowversion) VALUES($1,$2,$3,'WebEditor',$5,$6,$4,'Processing',1)")
            .bind(stack_id).bind(&fixture.project_name).bind(Uuid::from_u128(1)).bind(release_id)
            .bind(citadel_stacks::StackDriftPolicy::default().to_storage_value().unwrap())
            .bind(citadel_stacks::StackUpdateState::new(&spec).to_storage_value().unwrap())
            .execute(&fixture.pool).await.unwrap();
        sqlx::query("INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version) VALUES($1,$2,$3,$5,$4,'Applying','1')")
            .bind(release_id).bind(Uuid::from_u128(1)).bind(platform_id).bind(stack_id).bind(spec.to_storage_value().unwrap()).execute(&fixture.pool).await.unwrap();
        fixture
    }

    async fn enforce_policy(&self) {
        sqlx::query("UPDATE platforms SET workloadpolicy=$2 WHERE id=$1")
            .bind(self.platform_id)
            .bind(sqlx::types::Json(
                citadel_platforms::security::WorkloadPolicy {
                    mode: citadel_platforms::security::PolicyMode::Enforced,
                    ..citadel_platforms::security::WorkloadPolicy::for_new_platform(
                        self.platform_type == "DockerSwarm",
                    )
                },
            ))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    async fn refresh_manager(&self) {
        let snapshot = citadel_platforms::jobs::collect_swarm_snapshot(
            &self.docker,
            &citadel_platforms::jobs::InventoryCollectionTarget {
                platform_id: self.platform_id,
                platform_type: citadel_platforms::PlatformKind::DockerSwarm,
            },
            &self.cancellation,
        )
        .await
        .unwrap();
        persist_manager_snapshot(&self.pool, &snapshot).await;
    }

    fn spec(&self) -> StackSpec {
        StackSpec::WebEditor {
            compose_file: format!(
                "services:\n  web:\n    image: {}\n    command: [\"sh\", \"-c\", \"sleep 60\"]\n",
                self.image
            ),
            update_behavior: StackUpdateBehavior::Disabled,
            common: StackSpecCommon {
                project_name: Some(self.project_name.clone()),
                destroy_before_deploy: false,
                ..Default::default()
            },
        }
    }

    fn source(&self) -> StackApplySource {
        self.source_for(self.spec().compose_file().unwrap().to_owned())
    }

    fn source_for(&self, compose: String) -> StackApplySource {
        let labels = create_ownership_labels_override(
            std::slice::from_ref(&compose),
            self.stack_id,
            self.release_id,
            self.platform_type == "DockerSwarm",
            None,
        )
        .unwrap();
        StackApplySource {
            host: None,
            config_volumes: Default::default(),
            protected_dotenv: false,
            private_environment: false,
            generated_env_path: None,
            files: vec![
                StackSourceFile {
                    relative_path: "compose.yml".to_owned(),
                    content: compose.into_bytes(),
                },
                StackSourceFile {
                    relative_path: ".citadel/citadel.labels.yml".to_owned(),
                    content: labels.into_bytes(),
                },
            ],
            compose_paths: vec!["compose.yml".to_owned()],
            env_file_paths: Vec::new(),
            working_directory: ".".to_owned(),
            labels_override_path: Some(".citadel/citadel.labels.yml".to_owned()),
            resolved_commit_sha: None,
        }
    }

    fn claim(&self) -> StackOperationClaim {
        StackOperationClaim {
            registry_association: None,
            stack_id: self.stack_id,
            release_id: self.release_id,
            platform_id: self.platform_id,
            name: self.project_name.clone(),
            project_name: self.project_name.clone(),
            platform_type:
                citadel_adapters::persistence::postgres::platforms::classification::platform_kind(
                    self.platform_type,
                )
                .unwrap(),
            spec: self.spec(),
            row_version: 1,
            actor_id: Uuid::nil(),
            operation: "Apply".to_owned(),
            service_names: Vec::new(),
        }
    }

    async fn dispose(self) {
        sqlx::query("DELETE FROM stacks WHERE id=$1")
            .bind(self.stack_id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM platforms WHERE id=$1")
            .bind(self.platform_id)
            .execute(&self.pool)
            .await
            .unwrap();
        self.pool.close().await;
    }
}

#[tokio::test]
#[ignore = "requires an isolated two-node Swarm, CITADEL_RUNTIME_DOCKER_SOCKET and disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn swarm_material_capture_preserves_mounts_fences_late_results_and_recovers_interrupted_release()
 {
    let f = Fixture::new("DockerSwarm").await;
    let compose = format!(
        "version: '3.8'\nservices:\n  web:\n    image: {}\n    command: ['sh', '-c', 'sleep 600']\n    configs:\n      - source: settings\n        target: /etc/settings\n    secrets:\n      - source: token\n        target: auth-token\n    deploy:\n      replicas: 2\n      placement:\n        max_replicas_per_node: 1\nconfigs:\n  settings:\n    file: ./settings.txt\nsecrets:\n  token:\n    file: ./token.txt\n",
        f.image
    );
    let labels = create_ownership_labels_override(
        std::slice::from_ref(&compose),
        f.stack_id,
        f.release_id,
        true,
        None,
    )
    .unwrap();
    let source = StackApplySource {
        host: None,
        config_volumes: Default::default(),
        protected_dotenv: false,
        private_environment: false,
        generated_env_path: None,
        files: vec![
            StackSourceFile {
                relative_path: "compose.yml".into(),
                content: compose.into_bytes(),
            },
            StackSourceFile {
                relative_path: "labels.yml".into(),
                content: labels.into_bytes(),
            },
            StackSourceFile {
                relative_path: "settings.txt".into(),
                content: b"test-settings".to_vec(),
            },
            StackSourceFile {
                relative_path: "token.txt".into(),
                content: b"test-only-secret-value".to_vec(),
            },
        ],
        compose_paths: vec!["compose.yml".into()],
        env_file_paths: vec![],
        working_directory: ".".into(),
        labels_override_path: Some("labels.yml".into()),
        resolved_commit_sha: None,
    };
    let claim = f.claim();
    let result = f
        .runtime
        .apply(&claim, &source, &[], &f.cancellation, None)
        .await
        .unwrap();
    assert_eq!(
        result.status,
        citadel_stacks::StackReleaseStatus::Healthy,
        "{:?}",
        result.messages
    );
    let rows: Vec<(String,String,String,serde_json::Value)> = sqlx::query_as("SELECT kind,dockerresourceid,composeresourcename,mounts FROM stackreleaseswarmresources WHERE stackreleaseid=$1 ORDER BY kind").bind(f.release_id).fetch_all(&f.pool).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "Config");
    assert_eq!(rows[0].2, "settings");
    assert_eq!(
        rows[0].3,
        serde_json::json!([{"ServiceName":"web","TargetName":"/etc/settings"}])
    );
    assert_eq!(rows[1].0, "Secret");
    assert_eq!(rows[1].2, "token");
    assert_eq!(
        rows[1].3,
        serde_json::json!([{"ServiceName":"web","TargetName":"auth-token"}])
    );
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("test-only-secret-value")
    );
    let mut late = claim.clone();
    late.row_version += 1;
    assert!(
        f.runtime
            .apply(&late, &source, &[], &f.cancellation, None)
            .await
            .is_err()
    );
    let after: Vec<(String,String,String,serde_json::Value)> = sqlx::query_as("SELECT kind,dockerresourceid,composeresourcename,mounts FROM stackreleaseswarmresources WHERE stackreleaseid=$1 ORDER BY kind").bind(f.release_id).fetch_all(&f.pool).await.unwrap();
    assert_eq!(
        after, rows,
        "a late operation must not replace retained metadata"
    );
    // Crash after resource capture, before healthy completion: periodic inventory
    // can now recover using the exact immutable resource records.
    sqlx::query("UPDATE stacks SET controlstate='Idle' WHERE id=$1")
        .bind(f.stack_id)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE stackreleases SET status='TimedOut' WHERE id=$1")
        .bind(f.release_id)
        .execute(&f.pool)
        .await
        .unwrap();
    let snapshot = citadel_platforms::jobs::collect_swarm_snapshot(
        &f.docker,
        &citadel_platforms::jobs::InventoryCollectionTarget {
            platform_id: f.platform_id,
            platform_type: citadel_platforms::PlatformKind::DockerSwarm,
        },
        &f.cancellation,
    )
    .await
    .unwrap();
    assert_eq!(
        snapshot.swarm.as_ref().unwrap().nodes.len(),
        2,
        "fixture must exercise two real Swarm nodes"
    );
    let nodes: std::collections::BTreeSet<_> = snapshot
        .swarm
        .as_ref()
        .unwrap()
        .tasks
        .iter()
        .filter(|t| t.state.eq_ignore_ascii_case("running"))
        .map(|t| &t.node_id)
        .collect();
    assert_eq!(nodes.len(), 2, "both nodes must run a task");
    persist_manager_snapshot(&f.pool, &snapshot).await;
    let status: String = sqlx::query_scalar("SELECT status FROM stackreleases WHERE id=$1")
        .bind(f.release_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(status, "Healthy");
    // Stop only the explicitly supplied, labelled disposable outer DinD worker.
    // No event is delivered to Core here: periodic reconciliation must repair it.
    let worker = std::env::var("CITADEL_RUNTIME_SWARM_WORKER").expect("disposable worker required");
    let label = tokio::process::Command::new("docker")
        .env_remove("DOCKER_HOST")
        .args([
            "inspect",
            "--format",
            "{{index .Config.Labels \"citadel.test\"}}",
            &worker,
        ])
        .output()
        .await
        .unwrap();
    assert!(label.status.success());
    assert_eq!(String::from_utf8_lossy(&label.stdout).trim(), "jobs-live");
    let stopped = tokio::process::Command::new("docker")
        .env_remove("DOCKER_HOST")
        .args(["stop", "--time", "2", &worker])
        .output()
        .await
        .unwrap();
    assert!(stopped.status.success());
    let degraded = wait_for_live_stack_status(&f, "Degraded").await;
    // Always restart this fixture before asserting, including a failed observation.
    let restarted = tokio::process::Command::new("docker")
        .env_remove("DOCKER_HOST")
        .args(["start", &worker])
        .output()
        .await
        .unwrap();
    assert!(restarted.status.success());
    assert!(
        degraded,
        "lost worker must degrade the Stack without a daemon event"
    );
    assert!(
        wait_for_live_stack_status(&f, "Healthy").await,
        "worker rejoin must restore healthy status"
    );
    for service in f
        .docker
        .list_swarm_services()
        .await
        .unwrap()
        .into_iter()
        .filter(|s| {
            s.spec
                .pointer("/Labels/com.citadel.stack-id")
                .and_then(serde_json::Value::as_str)
                == Some(&f.stack_id.to_string())
        })
    {
        f.docker.delete_swarm_service(&service.id).await.unwrap();
    }
    f.dispose().await;
}

async fn wait_for_live_stack_status(f: &Fixture, expected: &str) -> bool {
    tokio::time::timeout(Duration::from_secs(90), async {
        loop {
            let snapshot = citadel_platforms::jobs::collect_swarm_snapshot(
                &f.docker,
                &citadel_platforms::jobs::InventoryCollectionTarget {
                    platform_id: f.platform_id,
                    platform_type: citadel_platforms::PlatformKind::DockerSwarm,
                },
                &f.cancellation,
            )
            .await
            .unwrap();
            persist_manager_snapshot(&f.pool, &snapshot).await;
            let status: String = sqlx::query_scalar("SELECT status FROM stackreleases WHERE id=$1")
                .bind(f.release_id)
                .fetch_one(&f.pool)
                .await
                .unwrap();
            if status == expected {
                return;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
    .await
    .is_ok()
}

async fn persist_manager_snapshot(
    pool: &sqlx::PgPool,
    snapshot: &citadel_platforms::RuntimeInventorySnapshot,
) {
    use citadel_platforms::jobs::{ResourceInventory, ResourceSnapshot};
    let store = citadel_adapters::persistence::postgres::platforms::inventory::store::PostgresInventoryProjectionStore::new(pool.clone());
    for inventory in [
        ResourceInventory::Platform(Box::new(snapshot.info.clone())),
        ResourceInventory::Swarm {
            inventory: snapshot.swarm.clone().unwrap(),
            networks: snapshot.networks.clone(),
        },
    ] {
        store
            .persist_resource(&ResourceSnapshot {
                platform_id: snapshot.platform_id,
                observed_at: snapshot.observed_at,
                inventory,
            })
            .await
            .unwrap();
    }
}
