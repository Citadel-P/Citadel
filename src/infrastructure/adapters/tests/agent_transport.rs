use citadel_platforms::{PlatformInfoPort, PlatformStatsPort};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use citadel_adapters::connectors::agent::client::AgentClient;
use citadel_adapters::connectors::agent::client::AgentRequestSigner;
use citadel_contracts::citadel::platforms::v1::platform_service_server::{
    PlatformService, PlatformServiceServer,
};
use citadel_contracts::citadel::platforms::v1::{
    CheckHealthResponse, DaemonEventResponse, DaemonResourceEventResponse, PlatformStatsRequest,
    PlatformStatsResponse, PruneRequest, PruneResponse, daemon_event_response,
};
use citadel_contracts::citadel::shared_models::v1::{PlatformInfoResponse, PlatformStatMessage};
use citadel_platforms::{PlatformHealthPort, RuntimeErrorKind};
use futures_util::{Stream, StreamExt};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tonic::{Request, Response, Status};

type StatsStream =
    Pin<Box<dyn Stream<Item = Result<PlatformStatsResponse, Status>> + Send + 'static>>;
type EventStream =
    Pin<Box<dyn Stream<Item = Result<DaemonEventResponse, Status>> + Send + 'static>>;

#[derive(Clone, Copy)]
enum HandshakeBehavior {
    Permanent,
    FailOnce,
    Delay,
}

#[derive(Clone)]
struct FixtureService {
    behavior: HandshakeBehavior,
    attempts: Arc<AtomicUsize>,
    nonces: Arc<Mutex<Vec<Vec<u8>>>>,
}

#[tonic::async_trait]
impl PlatformService for FixtureService {
    async fn refresh_host_updates(&self, _: Request<()>) -> Result<Response<()>, Status> {
        Err(Status::unimplemented("host updates"))
    }
    async fn set_agent_update_drain(
        &self,
        _: tonic::Request<citadel_contracts::citadel::platforms::v1::AgentUpdateDrainRequest>,
    ) -> Result<
        tonic::Response<citadel_contracts::citadel::platforms::v1::AgentUpdateDrainResponse>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented("fixture"))
    }
    async fn get_agent_update_info(
        &self,
        _: tonic::Request<()>,
    ) -> Result<
        tonic::Response<citadel_contracts::citadel::platforms::v1::AgentUpdateInfo>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented("fixture"))
    }
    async fn update_agent(
        &self,
        _: tonic::Request<citadel_contracts::citadel::platforms::v1::UpdateAgentRequest>,
    ) -> Result<
        tonic::Response<citadel_contracts::citadel::platforms::v1::UpdateAgentResponse>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented("fixture"))
    }

    async fn get_platform_info(
        &self,
        request: Request<()>,
    ) -> Result<Response<PlatformInfoResponse>, Status> {
        let nonce = request
            .metadata()
            .get_bin("x-nonce-bin")
            .ok_or_else(|| Status::unauthenticated("missing nonce"))?
            .to_bytes()
            .map_err(|_| Status::unauthenticated("invalid nonce"))?
            .to_vec();
        self.nonces.lock().await.push(nonce);
        let attempt = self.attempts.fetch_add(1, Ordering::Relaxed);
        match self.behavior {
            HandshakeBehavior::FailOnce if attempt == 0 => {
                return Err(Status::unavailable("temporary"));
            }
            HandshakeBehavior::Permanent => {
                return Err(Status::data_loss("Malformed Docker response"));
            }
            HandshakeBehavior::Delay => tokio::time::sleep(Duration::from_millis(100)).await,
            HandshakeBehavior::FailOnce => {}
        }
        Ok(Response::new(platform_info()))
    }

    type StreamHealthStream =
        Pin<Box<dyn Stream<Item = Result<CheckHealthResponse, Status>> + Send>>;
    async fn stream_health(
        &self,
        request: Request<tonic::Streaming<()>>,
    ) -> Result<Response<Self::StreamHealthStream>, Status> {
        assert!(request.metadata().get_bin("x-signature-bin").is_some());
        self.nonces.lock().await.push(
            request
                .metadata()
                .get_bin("x-nonce-bin")
                .unwrap()
                .to_bytes()
                .unwrap()
                .to_vec(),
        );
        let mut probes = request.into_inner();
        Ok(Response::new(Box::pin(async_stream::try_stream! {
            while probes.message().await?.is_some() {
                yield CheckHealthResponse{healthy:true};
            }
        })))
    }

    async fn check_health(
        &self,
        request: Request<()>,
    ) -> Result<Response<CheckHealthResponse>, Status> {
        assert!(request.metadata().get_bin("x-signature-bin").is_some());
        assert!(request.metadata().get_bin("x-nonce-bin").is_some());
        Ok(Response::new(CheckHealthResponse { healthy: true }))
    }

    async fn prune(
        &self,
        request: Request<PruneRequest>,
    ) -> Result<Response<PruneResponse>, Status> {
        assert!(request.metadata().get_bin("x-signature-bin").is_some());
        let attempt = self.attempts.fetch_add(1, Ordering::Relaxed);
        if attempt == 0 {
            return Err(Status::unavailable("ambiguous prune failure"));
        }
        Ok(Response::new(PruneResponse {
            resource: request.into_inner().resource,
            space_reclaimed: 42,
            images_deleted: vec!["old".into()],
            ..Default::default()
        }))
    }

    type StreamPlatformStatsStream = StatsStream;

    async fn stream_platform_stats(
        &self,
        _: Request<PlatformStatsRequest>,
    ) -> Result<Response<Self::StreamPlatformStatsStream>, Status> {
        Ok(Response::new(Box::pin(futures_util::stream::pending())))
    }

    type StreamDaemonEventStream = EventStream;

    async fn stream_daemon_event(
        &self,
        request: Request<()>,
    ) -> Result<Response<Self::StreamDaemonEventStream>, Status> {
        if request.metadata().get_bin("x-signature-bin").is_none() {
            return Err(Status::unauthenticated("missing signature"));
        }
        Ok(Response::new(Box::pin(futures_util::stream::iter([Ok(
            DaemonEventResponse {
                kind: Some(daemon_event_response::Kind::DaemonResourceEventResponse(
                    DaemonResourceEventResponse {
                        r#type: 9,
                        action: "update".to_owned(),
                        resource_id: "service-1".to_owned(),
                    },
                )),
                ..Default::default()
            },
        )]))))
    }
}

#[tokio::test]
async fn platform_prune_is_signed_and_never_replayed_after_ambiguous_failure() {
    use citadel_platforms::prune::{PlatformPrunePort, PruneResource};
    let (address, attempts, _, stop) = start_fixture(HandshakeBehavior::FailOnce).await;
    let client = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[5; 32]).unwrap(),
        Duration::from_secs(1),
        true,
    )
    .await
    .unwrap();
    let cancel = CancellationToken::new();
    assert!(client.prune(PruneResource::Image, &cancel).await.is_err());
    assert_eq!(
        attempts.load(Ordering::Relaxed),
        1,
        "A failed destructive request must not retry"
    );
    let result = client.prune(PruneResource::Image, &cancel).await.unwrap();
    assert_eq!(result.space_reclaimed, 42);
    assert_eq!(result.images_deleted, vec!["old"]);
    assert_eq!(attempts.load(Ordering::Relaxed), 2);
    stop.cancel();
}

fn platform_info() -> PlatformInfoResponse {
    PlatformInfoResponse {
        id: "daemon".to_owned(),
        agent_version: "fixture".to_owned(),
        api_version: "1.49".to_owned(),
        minimum_api_version: "1.41".to_owned(),
        platform_stat: Some(PlatformStatMessage {
            container_count: 2,
            containers_running: 1,
            containers_stopped: 1,
            ..Default::default()
        }),
        ..Default::default()
    }
}

async fn start_fixture(
    behavior: HandshakeBehavior,
) -> (
    String,
    Arc<AtomicUsize>,
    Arc<Mutex<Vec<Vec<u8>>>>,
    CancellationToken,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let incoming = async_stream::stream! {
        loop { yield listener.accept().await.map(|(stream, _)| stream); }
    };
    let attempts = Arc::new(AtomicUsize::new(0));
    let nonces = Arc::new(Mutex::new(Vec::new()));
    let service = FixtureService {
        behavior,
        attempts: Arc::clone(&attempts),
        nonces: Arc::clone(&nonces),
    };
    let cancellation = CancellationToken::new();
    let server_cancellation = cancellation.clone();
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(PlatformServiceServer::new(service))
            .serve_with_incoming_shutdown(incoming, server_cancellation.cancelled_owned())
            .await
            .unwrap();
    });
    (format!("http://{address}"), attempts, nonces, cancellation)
}

#[tokio::test]
async fn health_uses_the_signed_health_rpc_without_inventory_handshakes() {
    let (address, attempts, openings, stop) = start_fixture(HandshakeBehavior::FailOnce).await;
    let client = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[5; 32]).unwrap(),
        Duration::from_secs(1),
        true,
    )
    .await
    .unwrap();
    let token = CancellationToken::new();
    for _ in 0..citadel_contracts::DIRECT_HEALTH_PROBES_PER_STREAM {
        client.clone().probe(&token).await.unwrap();
    }
    assert_eq!(openings.lock().await.len(), 1);
    client.probe(&token).await.unwrap();
    assert_eq!(openings.lock().await.len(), 2);
    assert_eq!(attempts.load(Ordering::Relaxed), 0);
    token.cancel();
    assert_eq!(
        client.probe(&token).await.unwrap_err().kind,
        RuntimeErrorKind::Cancelled
    );
    stop.cancel();
}

#[tokio::test]
async fn health_stream_reopens_only_after_successful_rotation() {
    let (address, _, openings, stop) = start_fixture(HandshakeBehavior::FailOnce).await;
    let _guard = stop.drop_guard();
    let dir = tempfile::tempdir().unwrap();
    let active = dir.path().join("active");
    let moved = dir.path().join("moved");
    let signer = AgentRequestSigner::load_or_create(&active.join("signing-key")).unwrap();
    let client = AgentClient::connect(&address, signer.clone(), Duration::from_secs(2), true)
        .await
        .unwrap();
    let token = CancellationToken::new();
    client.probe(&token).await.unwrap();
    std::fs::rename(&active, &moved).unwrap();
    assert!(signer.rotate().is_err());
    client.clone().probe(&token).await.unwrap();
    assert_eq!(openings.lock().await.len(), 1);
    std::fs::rename(&moved, &active).unwrap();
    signer.rotate().unwrap();
    client.probe(&token).await.unwrap();
    client.clone().probe(&token).await.unwrap();
    assert_eq!(openings.lock().await.len(), 2);
}

#[tokio::test]
async fn retries_unavailable_with_a_fresh_signed_nonce() {
    let (address, attempts, nonces, server_cancellation) =
        start_fixture(HandshakeBehavior::FailOnce).await;
    let client = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[5; 32]).unwrap(),
        Duration::from_secs(1),
        true,
    )
    .await
    .unwrap();
    let cancellation = CancellationToken::new();

    let info = client.get_info(&cancellation).await.unwrap();

    assert_eq!(info.daemon_id, "daemon");
    assert_eq!(attempts.load(Ordering::Relaxed), 2);
    let nonces = nonces.lock().await;
    assert_eq!(nonces.len(), 2);
    assert_ne!(nonces[0], nonces[1]);
    server_cancellation.cancel();
}

#[tokio::test]
async fn permanent_platform_info_failure_is_single_attempt() {
    let (address, attempts, _, stop) = start_fixture(HandshakeBehavior::Permanent).await;
    let client = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[5; 32]).unwrap(),
        Duration::from_secs(1),
        true,
    )
    .await
    .unwrap();
    let error = client
        .get_info(&CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind, RuntimeErrorKind::Remote);
    assert!(!error.retryable);
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    stop.cancel();
}

#[tokio::test]
async fn normalizes_a_unary_deadline_and_bounds_retries() {
    let (address, attempts, _, server_cancellation) = start_fixture(HandshakeBehavior::Delay).await;
    let client = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[6; 32]).unwrap(),
        Duration::from_millis(25),
        true,
    )
    .await
    .unwrap();
    let cancellation = CancellationToken::new();

    let error = client.get_info(&cancellation).await.unwrap_err();

    assert_eq!(error.kind, RuntimeErrorKind::Timeout);
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    server_cancellation.cancel();
}

#[tokio::test]
async fn persisted_agent_address_rebinds_without_sending_to_the_startup_endpoint() {
    let (old_address, old_attempts, _, old_stop) = start_fixture(HandshakeBehavior::FailOnce).await;
    let (new_address, new_attempts, _, new_stop) = start_fixture(HandshakeBehavior::FailOnce).await;
    let base = AgentClient::connect(
        &old_address,
        AgentRequestSigner::from_bytes(&[6; 32]).unwrap(),
        Duration::from_secs(1),
        true,
    )
    .await
    .unwrap();
    let rebound = base.at_address(&new_address, uuid::Uuid::now_v7()).unwrap();
    assert_eq!(base.address(), old_address);
    assert_eq!(rebound.address(), new_address);
    rebound.get_info(&CancellationToken::new()).await.unwrap();
    assert_eq!(old_attempts.load(Ordering::Relaxed), 0);
    assert_eq!(new_attempts.load(Ordering::Relaxed), 2);
    assert!(
        base.at_address("file:///var/run/docker.sock", uuid::Uuid::now_v7())
            .is_err()
    );
    old_stop.cancel();
    new_stop.cancel();
}

#[tokio::test]
async fn cancellation_ends_an_open_agent_stream() {
    let (address, _, _, server_cancellation) = start_fixture(HandshakeBehavior::FailOnce).await;
    let client = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[8; 32]).unwrap(),
        Duration::from_secs(1),
        true,
    )
    .await
    .unwrap();
    let cancellation = CancellationToken::new();
    let mut stream = client
        .stream_stats(Duration::from_millis(10), &cancellation)
        .await
        .unwrap();

    cancellation.cancel();

    assert!(
        tokio::time::timeout(Duration::from_secs(1), stream.next())
            .await
            .unwrap()
            .is_none()
    );
    server_cancellation.cancel();
}

#[tokio::test]
async fn signed_agent_daemon_events_are_normalized_for_reconciliation() {
    let (address, _, _, server_cancellation) = start_fixture(HandshakeBehavior::FailOnce).await;
    let client = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[9; 32]).unwrap(),
        Duration::from_secs(1),
        true,
    )
    .await
    .unwrap();
    let cancellation = CancellationToken::new();
    let mut stream = client.stream_daemon_events(&cancellation).await.unwrap();

    let event = stream.next().await.unwrap().unwrap();

    assert_eq!(event.resource_type, "service");
    assert_eq!(event.action, "update");
    assert!(stream.next().await.is_none());
    server_cancellation.cancel();
}

#[tokio::test]
async fn cancelled_task_inspection_does_not_issue_an_agent_request() {
    use citadel_platforms::SwarmTaskRuntimePort;
    let (address, _, _, server_cancellation) = start_fixture(HandshakeBehavior::FailOnce).await;
    let client = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[9; 32]).unwrap(),
        Duration::from_secs(1),
        true,
    )
    .await
    .unwrap();
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    assert_eq!(
        client
            .inspect_task("task", &cancellation)
            .await
            .unwrap_err()
            .kind,
        RuntimeErrorKind::Cancelled
    );
    server_cancellation.cancel();
}

#[tokio::test]
async fn private_ca_is_required_preserved_on_retarget_and_checks_the_hostname() {
    citadel_tls::ensure_provider().unwrap();
    let root = std::env::temp_dir().join(format!("citadel-agent-tls-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir(&root).unwrap();
    let output = std::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
            "-addext",
            "subjectAltName=DNS:localhost",
            "-addext",
            "basicConstraints=critical,CA:FALSE",
            "-keyout",
            "key.pem",
            "-out",
            "cert.pem",
        ])
        .current_dir(&root)
        .output()
        .expect("openssl is required for the Agent TLS test");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let certificate = std::fs::read(root.join("cert.pem")).unwrap();
    let key = std::fs::read(root.join("key.pem")).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let incoming = async_stream::stream! {
        loop { yield listener.accept().await.map(|(stream, _)| stream); }
    };
    let stop = CancellationToken::new();
    let shutdown = stop.clone();
    let service = FixtureService {
        behavior: HandshakeBehavior::Delay,
        attempts: Arc::new(AtomicUsize::new(0)),
        nonces: Arc::new(Mutex::new(Vec::new())),
    };
    let base = AgentClient::lazy(
        "https://unused.invalid",
        AgentRequestSigner::from_bytes(&[5; 32]).unwrap(),
        Duration::from_secs(2),
        false,
    )
    .unwrap()
    .with_ca_certificate(Some(certificate.clone().into()))
    .unwrap();
    let server = tonic::transport::Server::builder()
        .tls_config(
            tonic::transport::ServerTlsConfig::new()
                .identity(tonic::transport::Identity::from_pem(&certificate, key)),
        )
        .unwrap()
        .add_service(PlatformServiceServer::new(service));
    let task = tokio::spawn(async move {
        server
            .serve_with_incoming_shutdown(incoming, shutdown.cancelled())
            .await
            .unwrap();
    });
    let address = format!("https://localhost:{port}");
    let untrusted = AgentClient::lazy(
        &address,
        AgentRequestSigner::from_bytes(&[5; 32]).unwrap(),
        Duration::from_secs(2),
        false,
    )
    .unwrap();
    assert!(untrusted.get_info(&CancellationToken::new()).await.is_err());
    let trusted = base.at_address(&address, uuid::Uuid::now_v7()).unwrap();
    trusted.get_info(&CancellationToken::new()).await.unwrap();
    base.for_address(&address, uuid::Uuid::now_v7(), &CancellationToken::new())
        .await
        .unwrap()
        .get_info(&CancellationToken::new())
        .await
        .unwrap();
    assert!(
        base.at_address(&format!("https://127.0.0.1:{port}"), uuid::Uuid::now_v7())
            .unwrap()
            .get_info(&CancellationToken::new())
            .await
            .is_err()
    );
    assert!(
        base.at_address(&format!("http://localhost:{port}"), uuid::Uuid::now_v7())
            .is_err()
    );
    stop.cancel();
    task.await.unwrap();
}

#[path = "agent_transport/registered.rs"]
mod registered;

#[tokio::test]
async fn bound_waiters_share_a_dial_and_reserve_health_capacity() {
    citadel_tls::ensure_provider().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let id = uuid::Uuid::now_v7();
    let pin = AgentRequestSigner::from_bytes(&[18; 32])
        .unwrap()
        .public_key_base64();
    let signer = AgentRequestSigner::from_bytes(&[19; 32])
        .unwrap()
        .with_enrollments(&format!("{id}={pin}"))
        .unwrap()
        .for_agent(id);
    let agent = AgentClient::lazy(
        &format!(
            "https://localhost:{}",
            listener.local_addr().unwrap().port()
        ),
        signer,
        Duration::from_secs(5),
        false,
    )
    .unwrap();
    let first = CancellationToken::new();
    let rest = CancellationToken::new();
    let mut leader = Box::pin(agent.get_info(&first));
    // Hold TLS open. Poll in a known order without timing the scheduler.
    let (mut socket, _) = tokio::select! {
        result = &mut leader => panic!("unexpected early result {result:?}"),
        accepted = listener.accept() => accepted.unwrap(),
    };
    let mut pending: Vec<_> = (0..59).map(|_| Box::pin(agent.get_info(&rest))).collect();
    for call in &mut pending {
        assert!(futures_util::poll!(call).is_pending());
    }
    let busy = agent.get_info(&rest).await.unwrap_err();
    assert_eq!(busy.kind, RuntimeErrorKind::ResourceExhausted);
    let mut health = Box::pin(agent.probe(&rest));
    assert!(futures_util::poll!(&mut health).is_pending());
    first.cancel();
    assert_eq!(leader.await.unwrap_err().kind, RuntimeErrorKind::Cancelled);
    drop(pending);
    assert!(futures_util::poll!(&mut health).is_pending());
    // The health waiter owns the existing socket until it also cancels.
    use tokio::io::AsyncReadExt;
    let mut bytes = [0; 4096];
    tokio::select! {
        _ = listener.accept() => panic!("a second connection was started"),
        result = &mut health => panic!("health request was lost {result:?}"),
        n = socket.read(&mut bytes) => assert!(n.unwrap()>0),
    }
    rest.cancel();
    assert_eq!(health.await.unwrap_err().kind, RuntimeErrorKind::Cancelled);
    tokio::time::timeout(Duration::from_secs(1), socket.read_to_end(&mut Vec::new()))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_EXECUTION_DATABASE_URL"]
async fn file_enrollment_survives_restart_and_removal_stays_revoked() {
    use citadel_adapters::persistence::postgres::platforms::direct::PostgresDirectPolicies;
    use citadel_platforms::management::{AgentSigningPort, DirectPolicy, DirectTarget};
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let target = DirectTarget {
        id: uuid::Uuid::now_v7(),
        pool: true,
    };
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("enrollments");
    let public = AgentRequestSigner::from_bytes(&[10; 32])
        .unwrap()
        .public_key_base64();
    std::fs::write(&path, format!("{}={public}", target.audience())).unwrap();
    let signer = AgentRequestSigner::from_bytes(&[11; 32]).unwrap();
    let store = Arc::new(PostgresDirectPolicies(pool.clone()));
    for _ in 0..2 {
        let core = signer
            .clone()
            .with_policy_store(store.clone(), Some(&path))
            .await
            .unwrap();
        let policy = core.direct_status(target).policy;
        assert_eq!(policy.mode(), "Bound");
        assert_eq!(policy.revision, 1);
        assert!(
            core.set_direct_policy(
                target,
                DirectPolicy {
                    revision: 1,
                    ..Default::default()
                }
            )
            .await
            .is_err()
        );
    }
    for _ in 0..2 {
        let core = signer
            .clone()
            .with_policy_store(store.clone(), None)
            .await
            .unwrap();
        let policy = core.direct_status(target).policy;
        assert_eq!(policy.mode(), "Revoked");
        assert_eq!(policy.revision, 2);
        assert!(policy.file);
    }
    pool.close().await;
}
