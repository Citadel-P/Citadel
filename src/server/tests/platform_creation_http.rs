#![cfg(unix)]

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use chrono::{Duration, Utc};
use citadel_adapters::persistence::postgres::identity::authentication::store::PostgresIdentityStore;
use citadel_adapters::persistence::postgres::identity::authentication::store::StaticEntitlementService;
use citadel_adapters::persistence::postgres::platforms::PostgresPlatformReader;
use citadel_adapters::persistence::postgres::platforms::registration::PostgresPlatformRegistrationRepository;
use citadel_adapters::security::identity::crypto::Argon2PasswordHasher;
use citadel_adapters::security::identity::crypto::JwtSessionTokenCodec;
use citadel_adapters::security::identity::crypto::OpaqueServiceAccountTokenCodec;
use citadel_database::MigrationRunner;
use citadel_docker::client::DockerClient;
use citadel_identity::{
    ADMIN_ROLE_ID, ActorPrincipal, AuthenticatedPrincipalType, IdentityService,
    NoopServiceAccountLastUsedTracker, SYSTEM_ACTOR_ID, SystemClock,
};
use citadel_platforms::{
    CreatePlatformInput, PlatformConnectorType, PlatformReadService, PlatformRegistrationError,
    PlatformRegistrationRuntime, PlatformRegistrationService, RuntimeCapabilityError,
    RuntimeErrorKind, RuntimePlatformInfo,
};
use citadel_primitives::ActorId;
use citadel_server::{
    api::routes::{platforms as platforms_http, platforms::PlatformsHttpState},
    metrics::Metrics,
    realtime::RealtimeHub,
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    sync::{Arc, Mutex},
    time::Duration as StdDuration,
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

#[path = "platform_creation_http/deletion.rs"]
mod deletion;

struct StaticInfo {
    calls: AtomicUsize,
    info: InfoOutcome,
}

#[derive(Clone)]
enum InfoOutcome {
    Value(Box<RuntimePlatformInfo>),
    Error(RuntimeErrorKind, String, bool),
}

impl StaticInfo {
    fn standalone(daemon_id: impl Into<String>) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            info: InfoOutcome::Value(Box::new(RuntimePlatformInfo {
                daemon_id: daemon_id.into(),
                server_version: "28.0.0".into(),
                operating_system: "Linux".into(),
                os_type: "linux".into(),
                architecture: "x86_64".into(),
                cpu_count: 4,
                memory_total: 8 * 1024 * 1024 * 1024,
                container_count: 1,
                containers_running: 1,
                containers_paused: 0,
                containers_stopped: 0,
                api_version: "1.49".into(),
                security: Default::default(),
                host_updates: None,
                minimum_api_version: "1.41".into(),
                agent_version: Some("test-agent".into()),
                swarm: None,
            })),
        }
    }

    fn swarm(daemon_id: impl Into<String>, cluster_id: impl Into<String>) -> Self {
        let mut inventory = Self::standalone(daemon_id);
        let cluster_id = cluster_id.into();
        let InfoOutcome::Value(info) = &mut inventory.info else {
            unreachable!()
        };
        info.container_count = 2;
        info.containers_stopped = 1;
        info.swarm = Some(citadel_platforms::RuntimeSwarmInfo {
            node_id: "manager-1".into(),
            node_addr: "10.0.0.1".into(),
            local_node_state: "active".into(),
            control_available: true,
            nodes: 1,
            managers: 1,
            cluster_id: Some(cluster_id),
            ..Default::default()
        });
        inventory
    }

    fn error(kind: RuntimeErrorKind, message: impl Into<String>) -> Self {
        let mut inventory = Self::standalone("unused");
        inventory.info = InfoOutcome::Error(kind, message.into(), false);
        inventory
    }
}

impl citadel_platforms::PlatformInfoPort for StaticInfo {
    fn get_info<'a>(
        &'a self,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimePlatformInfo, RuntimeCapabilityError>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let outcome = self.info.clone();
        Box::pin(async move {
            match outcome {
                InfoOutcome::Value(info) => Ok(*info),
                InfoOutcome::Error(kind, message, retryable) => {
                    Err(RuntimeCapabilityError::new(kind, message, retryable))
                }
            }
        })
    }
}

struct StaticRegistrationRuntime {
    inventory: Arc<StaticInfo>,
    selections: Mutex<Vec<(PlatformConnectorType, String)>>,
}

impl PlatformRegistrationRuntime for StaticRegistrationRuntime {
    fn info_for(
        &self,
        connector_type: PlatformConnectorType,
        address: &str,
        _agent_id: Uuid,
    ) -> Result<Arc<dyn citadel_platforms::PlatformInfoPort>, PlatformRegistrationError> {
        self.selections
            .lock()
            .unwrap()
            .push((connector_type, address.to_owned()));
        Ok(self.inventory.clone())
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn create_platform_enforces_authorization_and_commits_metadata_before_inventory() {
    let database_url = std::env::var("CITADEL_PLATFORM_DATABASE_URL")
        .expect("CITADEL_PLATFORM_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let identity = Arc::new(IdentityService::new(
        Arc::new(PostgresIdentityStore::new(pool.clone())),
        Arc::new(citadel_identity::CredentialWork::new(Arc::new(
            Argon2PasswordHasher::default(),
        ))),
        Arc::new(
            JwtSessionTokenCodec::new(&[61_u8; 32], "fixture".into(), "fixture".into()).unwrap(),
        ),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        Duration::minutes(15),
        Duration::days(30),
    ));
    let (administrator, denied) = seed_actors(&pool).await;
    let runtime = Arc::new(StaticRegistrationRuntime {
        inventory: Arc::new(StaticInfo::standalone(format!(
            "daemon-{}",
            Uuid::now_v7().simple()
        ))),
        selections: Mutex::new(Vec::new()),
    });
    let registrations = Arc::new(PlatformRegistrationService::new(
        Arc::new(PostgresPlatformRegistrationRepository::new(pool.clone())),
        runtime.clone(),
    ));
    let socket = std::env::temp_dir().join(format!("unused-{}.sock", Uuid::now_v7()));
    let public_key =
        citadel_adapters::connectors::agent::client::AgentRequestSigner::from_bytes(&[71; 32])
            .unwrap()
            .public_key_base64();
    let setup = Arc::new(
        citadel_server::api::resources::platforms::views::AgentSetupView::new(
            public_key.clone(),
            "citadel-agent:test".into(),
            false,
        ),
    );
    let app = platforms_http::router(PlatformsHttpState {
        backup_coverage: None,
        node_agent_store: Arc::new(citadel_adapters::persistence::postgres::platforms::node_agents::store::PostgresNodeAgentLifecycleStore::new(pool.clone(), Default::default())),
    node_agent_runtime: Arc::new(citadel_adapters::connectors::routing::node_agents::NodeAgentRuntimeRouter{runtime:citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter::new(pool.clone(), DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(), None, citadel_adapters::connectors::edge::EdgeRegistry::default()),edge:citadel_adapters::connectors::edge::EdgeRegistry::default()}),
    node_agent_coverage: Arc::new(citadel_adapters::persistence::postgres::platforms::node_agents::coverage::PostgresNodeAgentCoverageReader{pool:pool.clone(),sessions:citadel_adapters::connectors::edge::EdgeRegistry::default()}),
    deletions: Arc::new(citadel_platforms::deletion::PlatformDeletionService::new(
        Arc::new(citadel_adapters::persistence::postgres::platforms::deletion::PostgresPlatformDeletionRepository::new(pool.clone())),
        Arc::new(citadel_adapters::connectors::edge::EdgeRegistry::default()),
    )),
    management: Arc::new(citadel_platforms::management::PlatformManagementService::new(
            Arc::new(citadel_adapters::persistence::postgres::platforms::management::PostgresPlatformManagementRepository(pool.clone())),
            Arc::new(citadel_adapters::connectors::routing::platforms::management::PlatformManagementRuntimeAdapter {local:DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(),agent:None,edge:citadel_adapters::connectors::edge::EdgeRegistry::default()}),
        )),
    image_store: Arc::new(citadel_adapters::persistence::postgres::platforms::images::PostgresImageMutationStore(pool.clone(),None)),
    projections: Arc::new(citadel_adapters::persistence::postgres::platforms::inventory::store::PostgresInventoryProjectionStore::new(pool.clone())),
        statistics: Arc::new(citadel_adapters::persistence::postgres::platforms::statistics::reader::PostgresStatisticsReader::new(pool.clone())),
        services: Arc::new(citadel_adapters::persistence::postgres::swarm_services::PostgresSwarmServiceRepository::new(pool.clone())),
        image_updates: { let runtime = citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter::new(pool.clone(), DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(), None, citadel_adapters::connectors::edge::EdgeRegistry::default()); Arc::new(citadel_platforms::image_updates::ImageUpdateService::new(Arc::new(runtime.clone()), Arc::new(citadel_adapters::connectors::registries::image_updates::ImageUpdateAdapter {credentials:None, pool:pool.clone(), runtime, cache:Arc::new(Default::default()) }), Arc::new(citadel_adapters::persistence::postgres::platforms::image_updates::PostgresImageUpdateStore(pool.clone())), )) },
        runtime: Arc::new(citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter::new(pool.clone(), DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(), None, citadel_adapters::connectors::edge::EdgeRegistry::default())),
        tasks: citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
        operation_logs: citadel_activities::operation_logs::OperationLogs::new(Arc::new(citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore::new(pool.clone())), |_| {}),
        volume_activity: Arc::new(citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore::new(pool.clone())),
    volume_coverage: Arc::new(citadel_adapters::persistence::postgres::backups::coverage::PostgresVolumeCoverageReader::new(pool.clone(), Default::default())),
    registry_browser: Arc::new(citadel_adapters::connectors::registries::browser::DefaultRegistryBrowser::default()),
    volume_content: Arc::new(citadel_adapters::connectors::routing::volumes::content::VolumeContentAdapter::new(
            pool.clone(),
            DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(),
            None,
            citadel_adapters::connectors::edge::EdgeRegistry::default(),
            "citadel-agent:test".into(),
        citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
)),
        containers: Arc::new(
            citadel_adapters::connectors::routing::containers::ContainerRuntimeRouter::new(
                pool.clone(),
                DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(),
                None,
                citadel_adapters::connectors::edge::EdgeRegistry::default(),
            )
            .into_service(std::sync::Arc::new(citadel_server::tasks::platforms::TrackedContainerTasks::new(citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new())))),
        ),
        identity,
        platforms: Arc::new(PlatformReadService::new(Arc::new(
            PostgresPlatformReader::new(pool.clone()),
        ))),
        registrations,
        registries: Arc::new(
            citadel_adapters::persistence::postgres::registries::PostgresRegistryRepository::new(pool.clone()),
        ),
        security: Arc::new(citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity(pool.clone())),
        platform_metadata: Arc::new(
            citadel_adapters::persistence::postgres::platforms::PostgresPlatformMetadataRepository::new(
                pool.clone(),
            ),
        ),
        realtime: None,
        stats_sample_max_age: StdDuration::from_secs(30),
    })
    .layer(axum::Extension(setup));

    for (principal, status) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(denied.clone()), StatusCode::FORBIDDEN),
    ] {
        assert_eq!(agent_setup_request(&app, principal).await.status(), status);
    }

    let input = json!({
        "name": format!("local-{}", Uuid::now_v7().simple()),
        "address": null,
        "description": "Local Docker",
        "type": "Docker",
        "connectorType": "Local",
        "pruneHistoricalSwarmTaskContainers": true,
        "tagIds": []
    });
    assert_eq!(
        request(&app, None, input.clone()).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&app, Some(denied), input.clone()).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(runtime.inventory.calls.load(Ordering::Relaxed), 0);

    let invalid = json!({"name":"bad name","address":null,"type":"Docker","connectorType":"Local"});
    assert_eq!(
        request(&app, Some(administrator.clone()), invalid)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(runtime.inventory.calls.load(Ordering::Relaxed), 0);

    let mut targets = sqlx::postgres::PgListener::connect_with(&pool)
        .await
        .unwrap();
    targets
        .listen(citadel_runtime::RuntimeSignal::Targets.channel())
        .await
        .unwrap();
    let response = request(&app, Some(administrator.clone()), input.clone()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    let platform_id = Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();
    assert_eq!(body["address"], "http://localhost.docker");
    assert_eq!(body["availability"]["enabled"], true);
    assert_eq!(body["imageCount"], 0);
    assert_eq!(body["platformDescriptor"]["containerCount"], 1);
    assert_eq!(body["platformDescriptor"]["containersRunning"], 1);
    assert_eq!(runtime.inventory.calls.load(Ordering::Relaxed), 1);

    let persisted: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM platforms WHERE id=$1), (SELECT COUNT(*) FROM images WHERE platformid=$1), (SELECT COUNT(*) FROM containers WHERE platformid=$1)",
    )
    .bind(platform_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(persisted, (1, 0, 0));
    let policy: Value = sqlx::query_scalar("SELECT workloadpolicy FROM platforms WHERE id=$1")
        .bind(platform_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(policy["mode"], "Disabled");
    assert!(
        policy["protections"]
            .as_array()
            .unwrap()
            .contains(&json!("NoNewPrivileges"))
    );
    let notification = tokio::time::timeout(StdDuration::from_secs(2), targets.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        notification.channel(),
        citadel_runtime::RuntimeSignal::Targets.channel()
    );
    drop(targets);

    // The unchanged Platform form requests this endpoint after creation. It
    // must not touch Docker, rotate keys or expose private signing material.
    let mut setup_ids = Vec::new();
    for _ in 0..2 {
        let setup = agent_setup_request(&app, Some(administrator.clone())).await;
        assert_eq!(setup.status(), StatusCode::OK);
        assert!(
            setup.headers()["cache-control"]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        let data: Value =
            serde_json::from_slice(&to_bytes(setup.into_body(), 64 * 1024).await.unwrap()).unwrap();
        let agent_id = Uuid::parse_str(data["agentId"].as_str().unwrap()).unwrap();
        assert!(!agent_id.is_nil());
        assert_eq!(
            data["environment"]["CITADEL_AGENT_ID"],
            agent_id.to_string()
        );
        assert!(
            data["dockerRunCommand"]
                .as_str()
                .unwrap()
                .contains(&agent_id.to_string())
        );
        setup_ids.push(agent_id);
        assert_eq!(data["hubPublicKey"], public_key);
        assert_eq!(data["environment"]["CITADEL_CORE_PUBLIC_KEY"], public_key);
        assert_eq!(data["agentImage"], "citadel-agent:test");
        assert_eq!(data["requiresTls"], false);
        assert!(
            data["dockerRunCommand"]
                .as_str()
                .unwrap()
                .contains("-p 9000:9000")
        );
        assert!(!data.to_string().contains("PRIVATE_KEY="));
    }
    assert_ne!(setup_ids[0], setup_ids[1]);
    let mut repeat = Request::builder()
        .uri(format!(
            "/api/v1/platforms/agent/setup?agentId={}",
            setup_ids[0]
        ))
        .body(Body::empty())
        .unwrap();
    repeat.extensions_mut().insert(administrator.clone());
    let response = app.clone().oneshot(repeat).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let repeated = response_json(response).await;
    assert_eq!(repeated["agentId"], setup_ids[0].to_string());
    assert_eq!(runtime.inventory.calls.load(Ordering::Relaxed), 1);
    let activity_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM activityevents WHERE resourceid=$1 AND eventtype='PlatformCreated' AND status='Success'",
    )
    .bind(platform_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(activity_count, 1);

    let duplicate = json!({
        "name": input["name"].clone(),
        "address": null,
        "type": "Docker"
    });
    assert_eq!(
        request(&app, Some(administrator), duplicate).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        runtime.inventory.calls.load(Ordering::Relaxed),
        1,
        "known name/address conflicts must not contact Docker"
    );

    sqlx::query("DELETE FROM activityevents WHERE resourceid=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM containers WHERE platformid=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM images WHERE platformid=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
}

async fn agent_setup_request(
    app: &Router,
    actor: Option<ActorPrincipal>,
) -> axum::response::Response {
    let mut request = Request::builder()
        .uri("/api/v1/platforms/agent/setup")
        .body(Body::empty())
        .unwrap();
    if let Some(actor) = actor {
        request.extensions_mut().insert(actor);
    }
    app.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn agent_platform_creation_persists_tags_transport_and_realtime_change() {
    let suffix = Uuid::now_v7().simple().to_string();
    let name = format!("agent-{suffix}");
    let address = format!("https://agent-{suffix}.example.test:5001");
    let harness = harness(StaticInfo::standalone(format!("daemon-{suffix}"))).await;
    let tag_id = seed_tag(&harness.pool, &suffix).await;
    let mut events = harness.realtime.subscribe();
    let agent_id = Uuid::now_v7();

    let response = request(
        &harness.app,
        Some(harness.administrator.clone()),
        json!({
            "name": name,
            "address": format!("{address}/"),
            "description": "Remote Docker agent",
            "type": "Docker",
            "agentId": agent_id, "connectorType": "Agent",
            "tagIds": [tag_id]
        }),
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    let response_body = response_json(response).await;
    let platform_id = Uuid::parse_str(response_body["id"].as_str().unwrap()).unwrap();
    assert_eq!(platform_id, agent_id);
    let persisted: (String, String, i64, i64, i64) = sqlx::query_as(
        r#"SELECT address, connectortype,
                  (SELECT COUNT(*) FROM images WHERE platformid=platforms.id),
                  (SELECT COUNT(*) FROM containers WHERE platformid=platforms.id),
                  (SELECT COUNT(*) FROM resourcetags WHERE resourcetype='Platform' AND resourceid=platforms.id)
           FROM platforms WHERE id=$1"#,
    )
    .bind(platform_id)
    .fetch_one(&harness.pool)
    .await
    .unwrap();
    assert_eq!(persisted, (address.clone(), "Agent".into(), 0, 0, 1));
    assert_eq!(
        harness.runtime.selections.lock().unwrap().as_slice(),
        [(PlatformConnectorType::Agent, address)]
    );
    assert!(
        events.try_recv().is_ok(),
        "creation must notify realtime readers"
    );
    cleanup_platform(&harness.pool, platform_id).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn swarm_manager_creation_persists_cluster_metadata_without_inline_inventory() {
    let suffix = Uuid::now_v7().simple().to_string();
    let cluster_id = format!("cluster-{suffix}");
    let name = format!("swarm-{suffix}");
    let harness = harness(StaticInfo::swarm(
        format!("daemon-{suffix}"),
        cluster_id.clone(),
    ))
    .await;

    let response = request(
        &harness.app,
        Some(harness.administrator.clone()),
        json!({
            "name": name,
            "address": format!("https://manager-{suffix}.example.test:5001"),
            "type": "DockerSwarm",
            "agentId": Uuid::now_v7(), "connectorType": "Agent"
        }),
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    let platform_id = Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();
    let persisted: (String, String, bool, i64, i64) = sqlx::query_as(
        r#"SELECT clusterid, platformdescriptor::jsonb->>'$type', prunehistoricalswarmtaskcontainers,
                  (SELECT COUNT(*) FROM containers WHERE platformid=platforms.id),
                  (SELECT COUNT(*) FROM swarmnodeprojections WHERE platformid=platforms.id)
           FROM platforms WHERE id=$1"#,
    )
    .bind(platform_id)
    .fetch_one(&harness.pool)
    .await
    .unwrap();
    assert_eq!(persisted, (cluster_id, "DockerSwarm".into(), true, 0, 0));
    let policy: Value = sqlx::query_scalar("SELECT workloadpolicy FROM platforms WHERE id=$1")
        .bind(platform_id)
        .fetch_one(&harness.pool)
        .await
        .unwrap();
    assert_eq!(policy["mode"], "Disabled");
    assert!(
        !policy["protections"]
            .as_array()
            .unwrap()
            .contains(&json!("NoNewPrivileges"))
    );
    assert_eq!(harness.runtime.inventory.calls.load(Ordering::Relaxed), 1);
    cleanup_platform(&harness.pool, platform_id).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_creation_preserves_runtime_errors_and_rejects_invalid_daemon_types() {
    let authentication = harness(StaticInfo::error(
        RuntimeErrorKind::Authentication,
        "Agent rejected the Core signature.",
    ))
    .await;
    let response = request(
        &authentication.app,
        Some(authentication.administrator.clone()),
        agent_input("auth-failure", "Docker"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(
        response_text(response)
            .await
            .contains("Agent rejected the Core signature.")
    );

    let missing_id = harness(StaticInfo::standalone("  ")).await;
    let response = request(
        &missing_id.app,
        Some(missing_id.administrator.clone()),
        agent_input("missing-daemon", "Docker"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(platform_count(&missing_id.pool, "missing-daemon").await, 0);

    let active_swarm = harness(StaticInfo::swarm("daemon-active", "cluster-active")).await;
    let response = request(
        &active_swarm.app,
        Some(active_swarm.administrator.clone()),
        agent_input("wrong-standalone", "Docker"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(
        response_text(response)
            .await
            .contains("active Swarm member")
    );
    assert_eq!(
        active_swarm.runtime.inventory.calls.load(Ordering::Relaxed),
        1
    );

    let mut worker_inventory = StaticInfo::swarm("daemon-worker", "cluster-worker");
    let InfoOutcome::Value(worker_info) = &mut worker_inventory.info else {
        unreachable!()
    };
    worker_info.swarm.as_mut().unwrap().control_available = false;
    let worker = harness(worker_inventory).await;
    let response = request(
        &worker.app,
        Some(worker.administrator.clone()),
        agent_input("swarm-worker", "DockerSwarm"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(response_text(response).await.contains("manager node"));
    assert_eq!(worker.runtime.inventory.calls.load(Ordering::Relaxed), 1);

    let mut missing_cluster_inventory = StaticInfo::swarm("daemon-no-cluster", "discarded-cluster");
    let InfoOutcome::Value(missing_cluster_info) = &mut missing_cluster_inventory.info else {
        unreachable!()
    };
    missing_cluster_info.swarm.as_mut().unwrap().cluster_id = None;
    let missing_cluster = harness(missing_cluster_inventory).await;
    let response = request(
        &missing_cluster.app,
        Some(missing_cluster.administrator.clone()),
        agent_input("missing-cluster", "DockerSwarm"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(response_text(response).await.contains("cluster id"));
    assert_eq!(
        missing_cluster
            .runtime
            .inventory
            .calls
            .load(Ordering::Relaxed),
        1
    );

    let unsupported = harness(StaticInfo::standalone("unused-daemon")).await;
    let response = request(
        &unsupported.app,
        Some(unsupported.administrator),
        agent_input("unsupported-platform", "Kubernetes"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        unsupported.runtime.inventory.calls.load(Ordering::Relaxed),
        0
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_creation_rejects_address_daemon_and_cluster_duplicates() {
    let suffix = Uuid::now_v7().simple().to_string();
    let daemon_id = format!("duplicate-daemon-{suffix}");
    let duplicate_harness = harness(StaticInfo::standalone(daemon_id)).await;
    let address = format!("https://first-{suffix}.example.test:5001");
    let first_name = format!("first-{suffix}");
    let first = request(
        &duplicate_harness.app,
        Some(duplicate_harness.administrator.clone()),
        json!({"name":first_name,"address":address,"type":"Docker","agentId":Uuid::now_v7(),"connectorType":"Agent"}),
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    let first_id = Uuid::parse_str(response_json(first).await["id"].as_str().unwrap()).unwrap();
    let calls_after_create = duplicate_harness
        .runtime
        .inventory
        .calls
        .load(Ordering::Relaxed);

    let duplicate_address = request(
        &duplicate_harness.app,
        Some(duplicate_harness.administrator.clone()),
        json!({"name":format!("address-{suffix}"),"address":address,"type":"Docker","agentId":Uuid::now_v7(),"connectorType":"Agent"}),
    )
    .await;
    assert_eq!(duplicate_address.status(), StatusCode::CONFLICT);
    assert_eq!(
        duplicate_harness
            .runtime
            .inventory
            .calls
            .load(Ordering::Relaxed),
        calls_after_create,
        "known address conflicts must not contact the runtime"
    );

    let duplicate_daemon = request(
        &duplicate_harness.app,
        Some(duplicate_harness.administrator),
        json!({"name":format!("daemon-{suffix}"),"address":format!("https://second-{suffix}.example.test:5001"),"type":"Docker","agentId":Uuid::now_v7(),"connectorType":"Agent"}),
    )
    .await;
    assert_eq!(duplicate_daemon.status(), StatusCode::CONFLICT);
    assert!(response_text(duplicate_daemon).await.contains(&first_name));

    let duplicate_daemon_from_local = request(
        &duplicate_harness.app,
        Some(seed_actor(&duplicate_harness.pool, true).await),
        json!({"name":format!("local-daemon-{suffix}"),"type":"Docker","connectorType":"Local"}),
    )
    .await;
    assert_eq!(duplicate_daemon_from_local.status(), StatusCode::CONFLICT);
    assert!(
        response_text(duplicate_daemon_from_local)
            .await
            .contains(&first_name)
    );

    let cluster_id = format!("duplicate-cluster-{suffix}");
    let first_cluster = harness(StaticInfo::swarm(
        format!("cluster-daemon-a-{suffix}"),
        cluster_id.clone(),
    ))
    .await;
    let response = request(
        &first_cluster.app,
        Some(first_cluster.administrator.clone()),
        json!({"name":format!("cluster-a-{suffix}"),"address":format!("https://cluster-a-{suffix}.example.test"),"type":"DockerSwarm","agentId":Uuid::now_v7(),"connectorType":"Agent"}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let cluster_platform_id =
        Uuid::parse_str(response_json(response).await["id"].as_str().unwrap()).unwrap();

    let second_cluster = harness(StaticInfo::swarm(
        format!("cluster-daemon-b-{suffix}"),
        cluster_id,
    ))
    .await;
    let response = request(
        &second_cluster.app,
        Some(second_cluster.administrator),
        json!({"name":format!("cluster-b-{suffix}"),"address":format!("https://cluster-b-{suffix}.example.test"),"type":"DockerSwarm","agentId":Uuid::now_v7(),"connectorType":"Agent"}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(response_text(response).await.contains("Swarm cluster"));

    cleanup_platform(&duplicate_harness.pool, first_id).await;
    cleanup_platform(&first_cluster.pool, cluster_platform_id).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_creation_rolls_back_invalid_tags_and_serializes_competing_creates() {
    let suffix = Uuid::now_v7().simple().to_string();
    let invalid_tag = harness(StaticInfo::standalone(format!("tag-daemon-{suffix}"))).await;
    let name = format!("invalid-tag-{suffix}");
    let response = request(
        &invalid_tag.app,
        Some(invalid_tag.administrator.clone()),
        json!({
            "name": name,
            "address": format!("https://invalid-tag-{suffix}.example.test"),
            "type": "Docker",
            "agentId": Uuid::now_v7(), "connectorType": "Agent",
            "tagIds": [Uuid::now_v7()]
        }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(platform_count(&invalid_tag.pool, &name).await, 0);

    let rollback_name = format!("rollback-{suffix}");
    let rollback_runtime = Arc::new(StaticRegistrationRuntime {
        inventory: Arc::new(StaticInfo::standalone(format!("rollback-daemon-{suffix}"))),
        selections: Mutex::new(Vec::new()),
    });
    let rollback_service = PlatformRegistrationService::new(
        Arc::new(PostgresPlatformRegistrationRepository::new(
            invalid_tag.pool.clone(),
        )),
        rollback_runtime,
    );
    let rollback_input: CreatePlatformInput = serde_json::from_value(json!({
        "name": rollback_name,
        "address": format!("https://rollback-{suffix}.example.test"),
        "type": "Docker",
        "agentId": Uuid::now_v7(), "connectorType": "Agent"
    }))
    .unwrap();
    let error = rollback_service
        .create(
            ActorId::new(Uuid::now_v7()),
            rollback_input,
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, PlatformRegistrationError::Storage(_)));
    assert_eq!(platform_count(&invalid_tag.pool, &rollback_name).await, 0);

    let competing = harness(StaticInfo::standalone(format!("race-daemon-{suffix}"))).await;
    let input = json!({
        "name": format!("race-{suffix}"),
        "address": format!("https://race-{suffix}.example.test"),
        "type": "Docker",
        "agentId": Uuid::now_v7(), "connectorType": "Agent"
    });
    let (left, right) = tokio::join!(
        request(
            &competing.app,
            Some(competing.administrator.clone()),
            input.clone()
        ),
        request(&competing.app, Some(competing.administrator.clone()), input)
    );
    let mut statuses = [left.status(), right.status()];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    let platform_id: Uuid = sqlx::query_scalar("SELECT id FROM platforms WHERE name=$1")
        .bind(format!("race-{suffix}"))
        .fetch_one(&competing.pool)
        .await
        .unwrap();
    cleanup_platform(&competing.pool, platform_id).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_patch_reports_json_field_errors_without_writes() {
    let suffix = Uuid::now_v7().simple().to_string();
    let harness = harness(StaticInfo::standalone(format!("daemon-{suffix}"))).await;
    let response = request(
        &harness.app,
        Some(harness.administrator.clone()),
        json!({
            "name":format!("validation-{suffix}"),
            "address":format!("https://validation-{suffix}.example.test:5001"),
            "type":"Docker", "agentId":Uuid::now_v7(),"connectorType":"Agent"
        }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let original = response_json(response).await;
    let id = Uuid::parse_str(original["id"].as_str().unwrap()).unwrap();
    let selections = harness.runtime.selections.lock().unwrap().len();
    for (suffix, input, field, structured) in [
        ("", json!({"address":false}), "address", false),
        ("/_metadata", json!({"description":42}), "description", true),
    ] {
        let mut request = Request::builder()
            .method(Method::PATCH)
            .uri(format!("/api/v1/platforms/{id}{suffix}"))
            .header("content-type", "application/json")
            .body(Body::from(input.to_string()))
            .unwrap();
        request
            .extensions_mut()
            .insert(harness.administrator.clone());
        let response = harness.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = response_json(response).await;
        let explanation = if structured {
            body["errors"][format!("$.{field}")][0].as_str().unwrap()
        } else {
            body["errors"]["$"][0].as_str().unwrap()
        };
        assert!(explanation.contains("string"), "{body}");
        assert!(body.to_string().contains(field), "{body}");
    }
    let persisted: (String, String) =
        sqlx::query_as("SELECT name,address FROM platforms WHERE id=$1")
            .bind(id)
            .fetch_one(&harness.pool)
            .await
            .unwrap();
    assert_eq!(persisted.0, original["name"]);
    assert_eq!(persisted.1, original["address"]);
    assert_eq!(harness.runtime.selections.lock().unwrap().len(), selections);
    cleanup_platform(&harness.pool, id).await;
}

struct TestHarness {
    app: Router,
    pool: sqlx::PgPool,
    administrator: ActorPrincipal,
    runtime: Arc<StaticRegistrationRuntime>,
    realtime: RealtimeHub,
    edge: citadel_adapters::connectors::edge::EdgeRegistry,
}

async fn harness(inventory: StaticInfo) -> TestHarness {
    let database_url = std::env::var("CITADEL_PLATFORM_DATABASE_URL")
        .expect("CITADEL_PLATFORM_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let identity = Arc::new(IdentityService::new(
        Arc::new(PostgresIdentityStore::new(pool.clone())),
        Arc::new(citadel_identity::CredentialWork::new(Arc::new(
            Argon2PasswordHasher::default(),
        ))),
        Arc::new(
            JwtSessionTokenCodec::new(&[61_u8; 32], "fixture".into(), "fixture".into()).unwrap(),
        ),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        Duration::minutes(15),
        Duration::days(30),
    ));
    let administrator = seed_actor(&pool, true).await;
    let runtime = Arc::new(StaticRegistrationRuntime {
        inventory: Arc::new(inventory),
        selections: Mutex::new(Vec::new()),
    });
    let registrations = Arc::new(PlatformRegistrationService::new(
        Arc::new(PostgresPlatformRegistrationRepository::new(pool.clone())),
        runtime.clone(),
    ));
    let realtime = RealtimeHub::new(16, Arc::new(Metrics::default()));
    let edge = citadel_adapters::connectors::edge::EdgeRegistry::default();
    let socket = std::env::temp_dir().join(format!("unused-{}.sock", Uuid::now_v7()));
    let app = platforms_http::router(PlatformsHttpState {
        backup_coverage: None,
        node_agent_store: Arc::new(citadel_adapters::persistence::postgres::platforms::node_agents::store::PostgresNodeAgentLifecycleStore::new(pool.clone(), Default::default())),
    node_agent_runtime: Arc::new(citadel_adapters::connectors::routing::node_agents::NodeAgentRuntimeRouter{runtime:citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter::new(pool.clone(), DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(), None, edge.clone()),edge:edge.clone()}),
    node_agent_coverage: Arc::new(citadel_adapters::persistence::postgres::platforms::node_agents::coverage::PostgresNodeAgentCoverageReader{pool:pool.clone(),sessions:edge.clone()}),
    deletions: Arc::new(citadel_platforms::deletion::PlatformDeletionService::new(
        Arc::new(citadel_adapters::persistence::postgres::platforms::deletion::PostgresPlatformDeletionRepository::new(pool.clone())),
        Arc::new(edge.clone()),
    )),
    management: Arc::new(citadel_platforms::management::PlatformManagementService::new(
            Arc::new(citadel_adapters::persistence::postgres::platforms::management::PostgresPlatformManagementRepository(pool.clone())),
            Arc::new(citadel_adapters::connectors::routing::platforms::management::PlatformManagementRuntimeAdapter {local:DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(),agent:None,edge:edge.clone()}),
        )),
    image_store: Arc::new(citadel_adapters::persistence::postgres::platforms::images::PostgresImageMutationStore(pool.clone(),None)),
    projections: Arc::new(citadel_adapters::persistence::postgres::platforms::inventory::store::PostgresInventoryProjectionStore::new(pool.clone())),
        statistics: Arc::new(citadel_adapters::persistence::postgres::platforms::statistics::reader::PostgresStatisticsReader::new(pool.clone())),
        services: Arc::new(citadel_adapters::persistence::postgres::swarm_services::PostgresSwarmServiceRepository::new(pool.clone())),
        image_updates: { let runtime = citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter::new(pool.clone(), DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(), None, edge.clone()); Arc::new(citadel_platforms::image_updates::ImageUpdateService::new(Arc::new(runtime.clone()), Arc::new(citadel_adapters::connectors::registries::image_updates::ImageUpdateAdapter {credentials:None, pool:pool.clone(), runtime, cache:Arc::new(Default::default()) }), Arc::new(citadel_adapters::persistence::postgres::platforms::image_updates::PostgresImageUpdateStore(pool.clone())), )) },
        runtime: Arc::new(citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter::new(pool.clone(), DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(), None, edge.clone())),
        tasks: citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
        operation_logs: citadel_activities::operation_logs::OperationLogs::new(Arc::new(citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore::new(pool.clone())), |_| {}),
        volume_activity: Arc::new(citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore::new(pool.clone())),
    volume_coverage: Arc::new(citadel_adapters::persistence::postgres::backups::coverage::PostgresVolumeCoverageReader::new(pool.clone(), Default::default())),
    registry_browser: Arc::new(citadel_adapters::connectors::registries::browser::DefaultRegistryBrowser::default()),
    volume_content: Arc::new(citadel_adapters::connectors::routing::volumes::content::VolumeContentAdapter::new(
            pool.clone(),
            DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(),
            None,
            edge.clone(),
            "citadel-agent:test".into(),
        citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
)),
        containers: Arc::new(
            citadel_adapters::connectors::routing::containers::ContainerRuntimeRouter::new(
                pool.clone(),
                DockerClient::new(&socket, StdDuration::from_secs(1)).unwrap(),
                None,
                edge.clone(),
            )
            .into_service(std::sync::Arc::new(citadel_server::tasks::platforms::TrackedContainerTasks::new(citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new())))),
        ),
        identity,
        platforms: Arc::new(PlatformReadService::new(Arc::new(
            PostgresPlatformReader::new(pool.clone()),
        ))),
        registrations,
        registries: Arc::new(
            citadel_adapters::persistence::postgres::registries::PostgresRegistryRepository::new(pool.clone()),
        ),
        security: Arc::new(citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity(pool.clone())),
        platform_metadata: Arc::new(
            citadel_adapters::persistence::postgres::platforms::PostgresPlatformMetadataRepository::new(
                pool.clone(),
            ),
        ),
        realtime: Some(realtime.clone()),
        stats_sample_max_age: StdDuration::from_secs(30),
    });
    TestHarness {
        app,
        pool,
        administrator,
        runtime,
        realtime,
        edge,
    }
}

fn agent_input(name: &str, platform_type: &str) -> Value {
    json!({
        "name": name,
        "address": format!("https://{name}.example.test:5001"),
        "type": platform_type,
        "agentId": Uuid::now_v7(), "connectorType": "Agent"
    })
}

async fn response_json(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap()).unwrap()
}

async fn response_text(response: axum::response::Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

async fn platform_count(pool: &sqlx::PgPool, name: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM platforms WHERE name=$1")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn seed_tag(pool: &sqlx::PgPool, suffix: &str) -> Uuid {
    let id = Uuid::now_v7();
    let name = format!("platform-tag-{suffix}");
    sqlx::query(
        "INSERT INTO tags (id,color,createdbyactorid,name,normalizedname) VALUES ($1,'#112233',$2,$3,$4)",
    )
    .bind(id)
    .bind(SYSTEM_ACTOR_ID)
    .bind(&name)
    .bind(name.to_uppercase())
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn cleanup_platform(pool: &sqlx::PgPool, platform_id: Uuid) {
    sqlx::query("DELETE FROM resourcetags WHERE resourcetype='Platform' AND resourceid=$1")
        .bind(platform_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE resourceid=$1")
        .bind(platform_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform_id)
        .execute(pool)
        .await
        .unwrap();
}

async fn seed_actors(pool: &sqlx::PgPool) -> (ActorPrincipal, ActorPrincipal) {
    let administrator = seed_actor(pool, true).await;
    let denied = seed_actor(pool, false).await;
    (administrator, denied)
}

async fn seed_actor(pool: &sqlx::PgPool, administrator: bool) -> ActorPrincipal {
    let actor_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    let name = format!("platform-create-{}", user_id.simple());
    let mut transaction = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO actors (id,isenabled,type) VALUES ($1,TRUE,'User')")
        .bind(actor_id)
        .execute(&mut *transaction)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users (id,actorid,createdat,createdbyactorid,email,name) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(user_id)
        .bind(actor_id)
        .bind(Utc::now())
        .bind(SYSTEM_ACTOR_ID)
        .bind(format!("{name}@example.test"))
        .bind(&name)
        .execute(&mut *transaction)
        .await
        .unwrap();
    if administrator {
        sqlx::query("INSERT INTO actorroles (actorid,roleid) VALUES ($1,$2)")
            .bind(actor_id)
            .bind(ADMIN_ROLE_ID)
            .execute(&mut *transaction)
            .await
            .unwrap();
    }
    transaction.commit().await.unwrap();
    ActorPrincipal {
        subject_id: user_id,
        actor_id: ActorId::new(actor_id),
        name,
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: administrator
            .then(|| "Admin".to_owned())
            .into_iter()
            .collect(),
    }
}

async fn request(
    app: &Router,
    principal: Option<ActorPrincipal>,
    body: Value,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/platforms")
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    if let Some(principal) = principal {
        request.extensions_mut().insert(principal);
    }
    app.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_availability_pauses_without_inspection_and_recovers_expired_deadlines() {
    use citadel_adapters::persistence::postgres::platforms::{
        management::PostgresPlatformManagementRepository, status,
    };
    use citadel_platforms::management::PlatformAvailabilityStore;
    let name = format!("paused-{}", Uuid::now_v7().simple());
    let h = harness(StaticInfo::standalone(&name)).await;
    let created = request(
        &h.app,
        Some(h.administrator.clone()),
        agent_input(&name, "Docker"),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let original = response_json(created).await;
    let id = Uuid::parse_str(original["id"].as_str().unwrap()).unwrap();
    assert_eq!(original["availability"]["enabled"], true);
    use citadel_instance::{SchedulePurpose, ScheduleReader};
    let schedules = citadel_adapters::persistence::postgres::instance::PostgresSchedules::new(
        h.pool.clone(),
        Default::default(),
    );
    let selections = h.runtime.selections.lock().unwrap().len();
    let patch = |availability: Value| {
        let mut req = Request::builder()
            .method(Method::PATCH)
            .uri(format!("/api/v1/platforms/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(json!({"availability":availability}).to_string()))
            .unwrap();
        req.extensions_mut().insert(h.administrator.clone());
        h.app.clone().oneshot(req)
    };
    let writer = seed_actor(&h.pool, false).await;
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,$3,$4,$5,0)")
        .bind(Uuid::now_v7())
        .bind(writer.actor_id.value())
        .bind(citadel_primitives::PermissionLevel::Write as i32)
        .bind(id)
        .bind(citadel_primitives::ResourceType::Platform as i32)
        .execute(&h.pool).await.unwrap();
    let mut denied = Request::builder()
        .method(Method::PATCH)
        .uri(format!("/api/v1/platforms/{id}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"availability":{"enabled":false,"windows":[]}}).to_string(),
        ))
        .unwrap();
    denied.extensions_mut().insert(writer);
    assert_eq!(
        h.app.clone().oneshot(denied).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let invalid = patch(json!({"enabled":false,"windows":[],"resumeAt":"2020-01-01T00:00:00Z"}))
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let deadline = chrono::Utc::now() + chrono::Duration::hours(1);
    let paused =
        patch(json!({"enabled":false,"reason":"Upgrade","windows":[],"resumeAt":deadline}))
            .await
            .unwrap();
    assert_eq!(paused.status(), StatusCode::OK);
    let paused = response_json(paused).await;
    assert_eq!(paused["status"], "Disabled");
    assert_eq!(paused["availability"]["reason"], "Upgrade");
    assert_eq!(
        schedules
            .batch_deadline(SchedulePurpose::PlatformAvailability)
            .await
            .unwrap()
            .unwrap()
            .timestamp(),
        deadline.timestamp()
    );
    status::platform_online(&h.pool, id).await.unwrap();
    status::platform_offline(&h.pool, id).await.unwrap();
    let store = PostgresPlatformManagementRepository(h.pool.clone());
    store.transition_due().await.unwrap();
    let current = || {
        sqlx::query_as::<_,(String,bool,bool)>("SELECT status,(availability->>'enabled')::boolean,nexttransition IS NULL FROM platforms WHERE id=$1").bind(id).fetch_one(&h.pool)
    };
    assert_eq!(current().await.unwrap(), ("Disabled".into(), false, false));
    sqlx::query("UPDATE platforms SET nexttransition=now(),availability=jsonb_set(availability,'{resumeAt}',to_jsonb(now()-interval '1 minute')) WHERE id=$1")
        .bind(id).execute(&h.pool).await.unwrap();
    store.transition_due().await.unwrap();
    assert_eq!(current().await.unwrap(), ("Offline".into(), true, true));
    status::platform_online(&h.pool, id).await.unwrap();
    assert_eq!(current().await.unwrap(), ("Online".into(), true, true));
    assert_eq!(
        patch(json!({"enabled":false,"windows":[]}))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        patch(json!({"enabled":true,"windows":[]}))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(current().await.unwrap(), ("Offline".into(), true, true));
    assert_eq!(h.runtime.selections.lock().unwrap().len(), selections);
    assert_eq!(
        schedules
            .batch_deadline(SchedulePurpose::PlatformAvailability)
            .await
            .unwrap(),
        None
    );
    let at = chrono::Utc::now();
    let window = json!({"$type":"Daily","name":"Overnight","timezone":"UTC",
        "startTime":(at-chrono::Duration::minutes(10)).format("%H:%M").to_string(),
        "endTime":(at+chrono::Duration::minutes(10)).format("%H:%M").to_string()});
    let scheduled = patch(json!({"enabled":true,"windows":[window]}))
        .await
        .unwrap();
    assert_eq!(scheduled.status(), StatusCode::OK);
    let scheduled = response_json(scheduled).await;
    assert_eq!(scheduled["status"], "Maintenance");
    assert!(scheduled["nextTransition"].is_string());
    status::platform_online(&h.pool, id).await.unwrap();
    assert_eq!(
        current().await.unwrap(),
        ("Maintenance".into(), true, false)
    );
    let events = sqlx::query_scalar::<_,i64>(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='PlatformAvailabilityChanged'"
    ).bind(id).fetch_one(&h.pool).await.unwrap();
    assert_eq!(events, 5);
    cleanup_platform(&h.pool, id).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_registration_sets_initial_availability_before_monitoring() {
    let name = format!("paused-{}", Uuid::now_v7().simple());
    let h = harness(StaticInfo::standalone(&name)).await;
    let mut input = agent_input(&name, "Docker");
    input["availability"] = json!({"enabled":false,"windows":[],"resumeAt":"2020-01-01T00:00:00Z"});
    let invalid = request(&h.app, Some(h.administrator.clone()), input.clone()).await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    assert!(h.runtime.selections.lock().unwrap().is_empty());

    let deadline = chrono::DateTime::from_timestamp_millis(
        (Utc::now() + Duration::hours(1)).timestamp_millis(),
    )
    .unwrap();
    input["availability"] =
        json!({"enabled":false,"windows":[],"reason":"Upgrade","resumeAt":deadline});
    let direct = request(&h.app, Some(h.administrator.clone()), input).await;
    assert_eq!(direct.status(), StatusCode::OK);
    let direct = response_json(direct).await;
    assert_eq!(direct["status"], "Disabled");
    assert_eq!(direct["availability"]["reason"], "Upgrade");
    assert_eq!(direct["nextTransition"], json!(deadline));
    assert_eq!(direct["availability"]["resumeAt"], json!(deadline));
    assert_eq!(h.runtime.selections.lock().unwrap().len(), 1);
    cleanup_platform(
        &h.pool,
        Uuid::parse_str(direct["id"].as_str().unwrap()).unwrap(),
    )
    .await;

    let at = Utc::now();
    let window = json!({"$type":"Daily","name":"Overnight","timezone":"UTC",
        "startTime":(at-Duration::minutes(10)).format("%H:%M").to_string(),
        "endTime":(at+Duration::minutes(10)).format("%H:%M").to_string()});
    let edge = request(&h.app, Some(h.administrator), json!({
        "name":format!("edge-{}",Uuid::now_v7().simple()),"type":"Docker","connectorType":"EdgeAgent",
        "availability":{"enabled":true,"windows":[window]}
    })).await;
    assert_eq!(edge.status(), StatusCode::OK);
    let edge = response_json(edge).await;
    assert_eq!(edge["status"], "Maintenance");
    assert_eq!(edge["availability"]["windows"][0]["name"], "Overnight");
    assert!(edge["nextTransition"].is_string());
    assert_eq!(h.runtime.selections.lock().unwrap().len(), 1);
    cleanup_platform(
        &h.pool,
        Uuid::parse_str(edge["id"].as_str().unwrap()).unwrap(),
    )
    .await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_writer_can_register_only_with_default_availability() {
    let name = format!("writer-{}", Uuid::now_v7().simple());
    let h = harness(StaticInfo::standalone(&name)).await;
    let writer = seed_actor(&h.pool, false).await;
    sqlx::query("WITH role AS (INSERT INTO roles(id,name,roletype) VALUES($1,$2,'Custom')),
        assigned AS (INSERT INTO actorroles(actorid,roleid) VALUES($3,$1))
        INSERT INTO permissions(id,roleid,resourcetype,permissionlevel,specificpermissions) VALUES($4,$1,$5,$6,0)")
        .bind(Uuid::now_v7()).bind(&name).bind(writer.actor_id.value()).bind(Uuid::now_v7())
        .bind(citadel_primitives::ResourceType::Platform as i32)
        .bind(citadel_primitives::PermissionLevel::Write as i32)
        .execute(&h.pool).await.unwrap();
    let mut input = agent_input(&name, "Docker");
    input["availability"] = json!({"enabled":false,"windows":[]});
    let denied = request(&h.app, Some(writer.clone()), input).await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert!(h.runtime.selections.lock().unwrap().is_empty());
    let created = request(&h.app, Some(writer), agent_input(&name, "Docker")).await;
    assert_eq!(created.status(), StatusCode::OK);
    let body = response_json(created).await;
    assert_eq!(body["availability"]["enabled"], true);
    cleanup_platform(
        &h.pool,
        Uuid::parse_str(body["id"].as_str().unwrap()).unwrap(),
    )
    .await;
}
