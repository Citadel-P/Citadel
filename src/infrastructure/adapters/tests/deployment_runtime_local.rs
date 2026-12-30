#![cfg(unix)]

use std::time::Duration;

use citadel_adapters::connectors::routing::deployments::DeploymentRuntimeRouter;
use citadel_adapters::persistence::postgres::deployments::PostgresDeploymentRepository;
use citadel_database::MigrationRunner;
use citadel_deployments::{
    ContainerRestartPolicy, CreateDeployment, DeploymentImageInfo, DeploymentRepository,
    DeploymentRuntime, DeploymentSecuritySpec, DeploymentSpec, LifeCycleSpec,
    RuntimeContainerState, RuntimeDeploymentCommand, UpdateBehavior,
};
use citadel_docker::client::DockerClient;
use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_primitives::ActorId;
use sqlx::postgres::PgPoolOptions;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[path = "fixtures/container_exec.rs"]
mod container_exec;

struct Fixture {
    pool: sqlx::PgPool,
    docker: DockerClient,
    runtime: DeploymentRuntimeRouter,
    platform_id: Uuid,
    command: RuntimeDeploymentCommand,
}

async fn fixture() -> Fixture {
    let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
        .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
    let image = std::env::var("CITADEL_RUNTIME_IMAGE")
        .expect("CITADEL_RUNTIME_IMAGE is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&database_url)
        .await
        .unwrap();
    let platform_id = Uuid::now_v7();
    let deployment_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO platforms(
               id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
               platformdescriptor,status,volumecount)
           VALUES($1,'local','Local',1,0,1048576,$2,0,
                  '{"$type":"Docker"}'::json,'Online',0)"#,
    )
    .bind(platform_id)
    .bind(format!("workload-runtime-{}", platform_id.simple()))
    .execute(&pool)
    .await
    .unwrap();

    let docker = DockerClient::new(
        std::env::var("CITADEL_RUNTIME_DOCKER_SOCKET")
            .unwrap_or_else(|_| "/var/run/docker.sock".into()),
        Duration::from_secs(10),
    )
    .unwrap();
    let runtime = DeploymentRuntimeRouter::new(pool.clone(), docker.clone(), None);

    let mut command = RuntimeDeploymentCommand {
        create_only: false,
        no_new_privileges: false,
        private_cgroup_namespace: false,
        deployment_id,
        name: format!("citadel-rust-deployment-apply-{}", deployment_id.simple()),
        image_id: image,
        spec: DeploymentSpec {
            image: DeploymentImageInfo::Local {
                image_id: Uuid::now_v7().to_string(),
            },
            update_behavior: UpdateBehavior::Disabled,
            life_cycle_spec: Some(LifeCycleSpec {
                run_as_uid: None,
                read_only_root: false,
                restart_policy: ContainerRestartPolicy::No,
                stop_signal: None,
                stop_timeout: Some(5),
            }),
            resource_spec: None,
            security_spec: Some(DeploymentSecuritySpec {
                private_cgroup_namespace: true,
                no_new_privileges: true,
            }),
            labels: None,
            ports: Some(vec!["53/udp".into()]),
            volumes: None,
            networks: None,
            command: Some(vec!["sleep".to_owned(), "30".to_owned()]),
            config_files: None,
            sops: None,
            environment_import: Vec::new(),
            environment_variables: None,
        },
        environment_variables: Vec::new(),
    };

    let deployment = PostgresDeploymentRepository::new(pool.clone())
        .create(
            ActorId::new(SYSTEM_ACTOR_ID),
            true,
            &CreateDeployment {
                name: command.name.clone(),
                platform_id,
                description: None,
                spec: command.spec.clone(),
                tag_ids: Vec::new(),
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    command.deployment_id = deployment.id;
    Fixture {
        pool,
        docker,
        runtime,
        platform_id,
        command,
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL and a Docker Unix socket"]
async fn local_apply_creates_observes_and_deletes_a_real_container() {
    let Fixture {
        pool,
        docker,
        runtime,
        platform_id,
        mut command,
    } = fixture().await;
    let deployment_id = command.deployment_id;
    let cancellation = CancellationToken::new();
    check_inherited_no_new_privileges(&pool, platform_id, &command, &cancellation).await;

    let evaluate = citadel_platforms::security::WorkloadPolicy {
        mode: citadel_platforms::security::PolicyMode::Evaluate,
        ..Default::default()
    };
    sqlx::query("UPDATE platforms SET workloadpolicy=$2 WHERE id=$1")
        .bind(platform_id)
        .bind(sqlx::types::Json(evaluate))
        .execute(&pool)
        .await
        .unwrap();
    let mut defaults = command.clone();
    defaults.spec.security_spec = None;
    let messages = runtime
        .admit_container(platform_id, SYSTEM_ACTOR_ID, &mut defaults, &cancellation)
        .await
        .unwrap();
    assert_eq!(messages.len(), 2);
    assert!(!defaults.private_cgroup_namespace && !defaults.no_new_privileges);

    let messages = runtime
        .admit_container(platform_id, SYSTEM_ACTOR_ID, &mut command, &cancellation)
        .await
        .unwrap();
    assert!(messages.is_empty(), "{messages:?}");
    assert!(command.private_cgroup_namespace && command.no_new_privileges);

    let holder = docker
        .create_container(
            &format!("port-holder-{deployment_id}"),
            &serde_json::json!({
                "Image": command.image_id,
                "Cmd": ["sleep", "60"],
                "ExposedPorts": {"80/tcp": {}},
                "HostConfig": {"PortBindings": {"80/tcp": [{"HostPort": "0"}]}}
            }),
        )
        .await
        .unwrap();
    docker.start_container(&holder).await.unwrap();
    let owner = docker.inspect_container_document(&holder).await.unwrap();
    let port = owner["NetworkSettings"]["Ports"]["80/tcp"][0]["HostPort"]
        .as_str()
        .unwrap();
    let mut blocked = command.clone();
    blocked.spec.ports = Some(vec![format!("{port}:80")]);
    let rejected = runtime
        .apply_container(platform_id, &blocked, &cancellation)
        .await;
    let rejected = rejected.unwrap();
    runtime
        .delete_container(
            platform_id,
            &rejected.docker_container_id,
            None,
            &cancellation,
        )
        .await
        .unwrap();
    command.spec.ports = Some(vec!["0:80".into(), "53/udp".into()]);
    let applied = runtime
        .apply_container(platform_id, &command, &cancellation)
        .await;
    docker.delete_container(&holder, false, true).await.unwrap();
    let container_id = match &applied {
        Ok(result) => Some(result.docker_container_id.clone()),
        Err(_) => docker
            .list_containers(true)
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|container| {
                container.labels.get("com.citadel.deployment-id")
                    == Some(&command.deployment_id.to_string())
            })
            .map(|container| container.id),
    };
    let inspected = if let Some(id) = &container_id {
        Some(docker.inspect_container_document(id).await)
    } else {
        None
    };
    if let Some(container_id) = &container_id {
        runtime
            .delete_container(platform_id, container_id, None, &cancellation)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    let mut offline_command = command.clone();
    offline_command.deployment_id = Uuid::now_v7();
    offline_command.name = format!(
        "citadel-rust-deployment-apply-offline-{}",
        offline_command.deployment_id.simple()
    );
    let offline_error = runtime
        .apply_container(platform_id, &offline_command, &cancellation)
        .await
        .unwrap_err();
    assert!(offline_error.to_string().contains("disconnected"));
    assert!(
        docker
            .list_containers(true)
            .await
            .unwrap()
            .iter()
            .all(|container| {
                container.labels.get("com.citadel.deployment-id")
                    != Some(&offline_command.deployment_id.to_string())
            })
    );
    dispose(pool, platform_id, deployment_id).await;

    assert_eq!(rejected.state, RuntimeContainerState::Created);
    assert!(
        rejected
            .start_error
            .as_deref()
            .is_some_and(|s| s.contains("already in use")),
        "{rejected:?}"
    );
    let applied = applied.unwrap();
    assert_ne!(applied.docker_container_id, rejected.docker_container_id);
    assert_eq!(applied.state, RuntimeContainerState::Running);
    let document = inspected
        .expect("created container")
        .expect("Docker inspect");
    assert_eq!(document["HostConfig"]["CgroupnsMode"], "private");
    assert_eq!(
        document["HostConfig"]["SecurityOpt"],
        serde_json::json!(["no-new-privileges:true"])
    );
    assert!(document["Config"]["ExposedPorts"].get("53/udp").is_some());
    assert!(
        document["HostConfig"]["PortBindings"]
            .get("53/udp")
            .is_none()
    );
}

async fn check_inherited_no_new_privileges(
    pool: &sqlx::PgPool,
    platform_id: Uuid,
    command: &RuntimeDeploymentCommand,
    cancellation: &CancellationToken,
) {
    // With only no-new-privileges enforced, Docker default must still pass the Linux preflight.
    sqlx::query(r#"UPDATE platforms SET workloadpolicy = jsonb_set(workloadpolicy, '{protections}', '["EngineControlMount","NoNewPrivileges"]') WHERE id=$1"#)
        .bind(platform_id).execute(pool).await.unwrap();
    let mut inherited = command.clone();
    inherited.spec.security_spec = None;
    let fixture = tempfile::tempdir().unwrap();
    let socket = fixture.path().join("windows.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    use axum::{Json, Router, routing::get};
    let interrupted = CancellationToken::new();
    let interrupt_on_info = interrupted.clone();
    let app = Router::new()
        .route("/version", get(|| async {
            Json(serde_json::json!({"Version":"28.0","ApiVersion":"1.49","MinAPIVersion":"1.41"}))
        }))
        .route("/v1.49/info", get(move || {
            interrupt_on_info.cancel();
            async { Json(serde_json::json!({"ID":"windows-fixture","OSType":"windows"})) }
        }));
    let server = tokio::spawn(axum::serve(listener, app).into_future());
    let windows = DeploymentRuntimeRouter::new(
        pool.clone(),
        DockerClient::new(&socket, Duration::from_secs(2)).unwrap(),
        None,
    );
    let cancelled = windows
        .admit_container(platform_id, SYSTEM_ACTOR_ID, &mut inherited, &interrupted)
        .await;
    assert!(
        matches!(
            cancelled,
            Err(citadel_deployments::DeploymentError::Cancelled)
        ),
        "{cancelled:?}"
    );
    let disconnected = DeploymentRuntimeRouter::new(
        pool.clone(),
        DockerClient::new(
            fixture.path().join("unavailable.sock"),
            Duration::from_secs(2),
        )
        .unwrap(),
        None,
    );
    let unavailable = disconnected
        .admit_container(platform_id, SYSTEM_ACTOR_ID, &mut inherited, cancellation)
        .await;
    assert!(
        matches!(
            unavailable,
            Err(citadel_deployments::DeploymentError::Runtime(_))
        ),
        "{unavailable:?}"
    );
    let recorded: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workloadassessments WHERE deploymentid=$1")
            .bind(command.deployment_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        recorded, 0,
        "connector failures must not record a policy assessment"
    );
    let rejected = windows
        .admit_container(platform_id, SYSTEM_ACTOR_ID, &mut inherited, cancellation)
        .await;
    server.abort();
    let _ = server.await;
    assert!(
        matches!(
            rejected,
            Err(citadel_deployments::DeploymentError::FieldValidation {
                field: "platformId",
                ..
            })
        ),
        "{rejected:?}"
    );
}

async fn dispose(pool: sqlx::PgPool, platform_id: Uuid, deployment_id: Uuid) {
    sqlx::query("DELETE FROM deployments WHERE id=$1")
        .bind(deployment_id)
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
#[ignore = "requires a disposable PostgreSQL database and Docker Engine API 1.45+"]
async fn local_replacement_rotates_and_removes_files_and_fences_old_observations() {
    use citadel_primitives::config_file::ConfigFile;
    let Fixture {
        pool,
        docker,
        runtime,
        platform_id,
        mut command,
    } = fixture().await;
    let id = command.deployment_id;
    let cancel = CancellationToken::new();
    let actor = container_exec::volume_user(&pool, platform_id).await;
    let mut volumes = Vec::new();
    let mut last_id = None;
    for version in 1..=3 {
        command.spec.labels = Some(
            [(
                citadel_deployments::APPLY_VERSION_LABEL.to_owned(),
                version.to_string(),
            )]
            .into(),
        );
        command.spec.config_files = (version < 3).then(|| {
            vec![ConfigFile {
                path: "app.conf".into(),
                target: "/etc/citadel-test.conf".into(),
                revision: Some(Uuid::now_v7()),
                content: Some(format!("revision-{version}")),
                bindings: None,
            }]
        });
        command.environment_variables = if version < 3 {
            vec![format!("APP_REVISION={version}")]
        } else {
            Vec::new()
        };
        runtime
            .admit_container(platform_id, actor, &mut command, &cancel)
            .await
            .unwrap();
        if let Some(files) = &command.spec.config_files {
            volumes.push(files[0].volume(id).unwrap());
        }
        let applied = runtime
            .apply_container(platform_id, &command, &cancel)
            .await
            .unwrap();
        assert_eq!(applied.state, RuntimeContainerState::Running, "{applied:?}");
        let current = applied.docker_container_id;
        assert_ne!(last_id.as_ref(), Some(&current));
        assert!(
            runtime
                .observe_deployment(platform_id, id, version - 1, &cancel)
                .await
                .unwrap()
                .is_none()
        );
        let observed = runtime
            .observe_deployment(platform_id, id, version, &cancel)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(observed.docker_container_id, current);
        let check = if version < 3 {
            format!(
                r#"test "$APP_REVISION" = {version} && grep -qx revision-{version} /etc/citadel-test.conf"#
            )
        } else {
            r#"test -z "${APP_REVISION+x}" && test ! -e /etc/citadel-test.conf"#.into()
        };
        container_exec::check(&docker, &current, &check).await;
        if version == 1 {
            docker
                .delete_container(&current, false, true)
                .await
                .unwrap();
        } else {
            runtime
                .delete_container(platform_id, &current, None, &cancel)
                .await
                .unwrap();
        }
        assert!(
            runtime
                .observe_deployment(platform_id, id, version, &cancel)
                .await
                .unwrap()
                .is_none()
        );
        last_id = Some(current);
    }
    for volume in volumes {
        docker.delete_volume(&volume, false).await.unwrap();
    }
    dispose(pool, platform_id, id).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and Docker Unix socket"]
async fn local_retry_after_missing_image_leaves_an_unrelated_name_owner_intact() {
    let Fixture {
        pool,
        docker,
        runtime,
        platform_id,
        command,
    } = fixture().await;
    let cancel = CancellationToken::new();
    let mut missing = command.clone();
    missing.image_id = format!("fixture-missing-{}:latest", command.deployment_id);
    let error = runtime
        .apply_container(platform_id, &missing, &cancel)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("image"), "{error}");

    let unrelated = docker
        .create_container(
            &command.name,
            &serde_json::json!({
                "Image": command.image_id,
                "Cmd": ["sleep", "180"]
            }),
        )
        .await
        .unwrap();
    docker.start_container(&unrelated).await.unwrap();
    let error = runtime
        .apply_container(platform_id, &command, &cancel)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("already uses this name"),
        "{error}"
    );
    let owner = docker.inspect_container_document(&unrelated).await.unwrap();
    assert_eq!(owner["Name"], format!("/{}", command.name));
    assert_eq!(owner["State"]["Running"], true);
    assert!(
        owner["Config"]["Labels"]
            .get("com.citadel.deployment-id")
            .is_none()
    );
    docker
        .delete_container(&unrelated, false, true)
        .await
        .unwrap();

    let result = runtime
        .apply_container(platform_id, &command, &cancel)
        .await
        .unwrap();
    assert_eq!(result.state, RuntimeContainerState::Running);
    let own = docker
        .inspect_container_document(&result.docker_container_id)
        .await
        .unwrap();
    assert_eq!(
        own["Config"]["Labels"]["com.citadel.deployment-id"],
        command.deployment_id.to_string()
    );
    runtime
        .delete_container(platform_id, &result.docker_container_id, None, &cancel)
        .await
        .unwrap();
    dispose(pool, platform_id, command.deployment_id).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and Docker Unix socket"]
async fn local_recreate_checks_even_stopped_name_owners_before_deleting_the_original() {
    let Fixture {
        pool,
        docker,
        runtime,
        platform_id,
        command,
    } = fixture().await;
    let cancel = CancellationToken::new();
    let occupied = format!("{}.next", command.name);
    let unrelated = docker
        .create_container(
            &occupied,
            &serde_json::json!({"Image": command.image_id, "Cmd": ["sleep", "180"]}),
        )
        .await
        .unwrap();
    let original = runtime
        .apply_container(platform_id, &command, &cancel)
        .await
        .unwrap();
    let id = &original.docker_container_id;
    let conflict = runtime
        .delete_container(platform_id, id, Some(&occupied), &cancel)
        .await;
    let observed = docker.inspect_container_document(id).await;
    let cleanup = runtime
        .delete_container(platform_id, id, Some(&command.name), &cancel)
        .await;
    docker
        .delete_container(&unrelated, true, true)
        .await
        .unwrap();
    dispose(pool, platform_id, command.deployment_id).await;

    assert!(matches!(
        conflict,
        Err(citadel_deployments::DeploymentError::Conflict(_))
    ));
    assert_eq!(observed.unwrap()["State"]["Running"], true);
    cleanup.unwrap();
}
