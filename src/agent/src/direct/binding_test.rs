//! Exercise the production Direct gate with raw peers and the Core client.
use super::*;
use crate::direct::{Runtime, test_tls as tls};

use axum::{Extension, Router, body::Bytes, extract::Request};
use axum_server::tls_rustls::RustlsConfig;
use base64::{Engine, engine::general_purpose::STANDARD};
use citadel_agent_auth::{SigningKey, VerifyingKey, direct_session};
use citadel_contracts::citadel::volumes::v1::{
    ListVolumesRequest, volume_service_client::VolumeServiceClient,
};
use http_body_util::BodyExt;
use hyper::client::conn::http2;
use hyper_util::rt::{TokioExecutor, TokioIo};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

#[cfg(target_os = "linux")]
#[tokio::test]
async fn host_permits_follow_one_authenticated_direct_socket() {
    let mut ext = axum::http::Extensions::new();
    assert!(host_connection(&ext).is_err());
    ext.insert(Policy::new("platform"));
    let fresh = || {
        Arc::new(Socket {
            host_connection: uuid::Uuid::now_v7(),
            binding: [0; 32],
            state: Mutex::new(State::Fresh),
        })
    };
    let first = fresh();
    ext.insert(Some(first.clone()));
    assert!(host_connection(&ext).is_err());
    let until = tokio::time::Instant::now() + Duration::from_secs(60);
    *first.state.lock().unwrap() = State::Active(until);
    let issued = host_connection(&ext).unwrap();
    assert_eq!(host_connection(&ext).unwrap(), issued);
    *first.state.lock().unwrap() = State::Active(tokio::time::Instant::now());
    assert!(host_connection(&ext).is_err());
    let next = fresh();
    *next.state.lock().unwrap() = State::Active(until);
    ext.insert(Some(next));
    assert_ne!(host_connection(&ext).unwrap(), issued);
}

#[tokio::test(start_paused = true)]
async fn abandoned_handshakes_close_the_socket() {
    use tokio::io::AsyncReadExt;
    let (a, _b) = tokio::io::duplex(16);
    let socket = Arc::new(Socket {
        #[cfg(target_os = "linux")]
        host_connection: uuid::Uuid::now_v7(),
        binding: [0; 32],
        state: Mutex::new(State::Fresh),
    });
    let mut stream = HandshakeIo::new(a, Some(socket.clone()));
    let start = tokio::time::Instant::now();
    assert_eq!(
        stream.read_u8().await.unwrap_err().kind(),
        std::io::ErrorKind::TimedOut
    );
    assert_eq!(start.elapsed(), Duration::from_secs(10));
    assert!(matches!(*socket.state.lock().unwrap(), State::Failed));
}

const ID: &str = "7fb4c244-485a-4b80-9611-b29e456adf65";
#[tokio::test(start_paused = true)]
async fn stalled_proof_consumes_the_challenge_and_times_out() {
    let socket = Arc::new(Socket {
        #[cfg(target_os = "linux")]
        host_connection: uuid::Uuid::now_v7(),
        binding: [1; 32],
        state: Mutex::new(State::Fresh),
    });
    let count = Arc::new(AtomicUsize::new(0));
    let key = SigningKey::from_bytes(&[42; 32]).unwrap();
    let nonce = challenge(Extension(Some(socket.clone()))).await.unwrap();
    let signature = key
        .sign(&direct_session(
            &Sha256::digest(ID).into(),
            nonce.as_ref().try_into().unwrap(),
            &socket.binding,
        ))
        .unwrap();
    let pending = axum::body::Body::from_stream(futures_util::stream::pending::<
        Result<Bytes, std::io::Error>,
    >());
    let start = tokio::time::Instant::now();
    for body in [pending, axum::body::Body::from(signature)] {
        let status = proof(
            Extension(Some(socket.clone())),
            Extension(key.verifying_key()),
            Extension(Policy {
                count: count.clone(),
                ..Policy::new(ID)
            }),
            Extension(Arc::new(SigningKey::from_bytes(&[17; 32]).unwrap())),
            Request::new(body),
        )
        .await;
        assert_eq!(status.unwrap_err(), hyper::StatusCode::FORBIDDEN);
    }
    assert_eq!(start.elapsed(), Duration::from_secs(5));
    assert_eq!(count.load(Ordering::Relaxed), 0);
    assert!(matches!(*socket.state.lock().unwrap(), State::Failed));
}

type Sender = http2::SendRequest<tonic::body::Body>;
async fn dial(
    address: SocketAddr,
    config: Arc<rustls::ClientConfig>,
) -> tokio_rustls::client::TlsStream<TcpStream> {
    let tcp = TcpStream::connect(address).await.unwrap();
    tcp.set_nodelay(true).unwrap();
    tokio_rustls::TlsConnector::from(config)
        .connect("localhost".try_into().unwrap(), tcp)
        .await
        .unwrap()
}

struct Connection {
    sender: Sender,
    binding: [u8; 32],
    driver: tokio::task::JoinHandle<Result<(), hyper::Error>>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.driver.abort();
    }
}
impl Connection {
    async fn open(address: SocketAddr, config: Arc<rustls::ClientConfig>) -> Self {
        let stream = dial(address, config).await;
        let (_, tls) = stream.get_ref();
        assert_eq!(
            tls.protocol_version(),
            Some(rustls::ProtocolVersion::TLSv1_3)
        );
        assert_eq!(tls.alpn_protocol(), Some(b"h2".as_slice()));
        assert_eq!(
            tls.negotiated_key_exchange_group().unwrap().name(),
            rustls::NamedGroup::X25519MLKEM768
        );
        let binding = tls
            .export_keying_material([0; 32], LABEL, Some(&[]))
            .unwrap();
        let (sender, driver) = http2::handshake(TokioExecutor::new(), TokioIo::new(stream))
            .await
            .unwrap();
        Self {
            sender,
            binding,
            driver: tokio::spawn(driver),
        }
    }
    async fn post(&self, path: &str, data: Vec<u8>) -> (hyper::StatusCode, Bytes) {
        let request = hyper::Request::post(format!("https://localhost/{path}"))
            .body(tonic::body::Body::new(http_body_util::Full::new(
                Bytes::from(data),
            )))
            .unwrap();
        let reply = self.sender.clone().send_request(request).await.unwrap();
        (
            reply.status(),
            http_body_util::Limited::new(reply.into_body(), citadel_agent_auth::SIGNATURE_LEN)
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
    }
    async fn authenticate(
        &self,
        key: &SigningKey,
        binding: &[u8; 32],
        agent: &VerifyingKey,
    ) -> bool {
        let (status, challenge) = self.post("challenge", vec![]).await;
        let Ok(nonce) = challenge.as_ref().try_into() else {
            return false;
        };
        if !status.is_success() {
            return false;
        }
        let message = direct_session(&Sha256::digest(ID).into(), nonce, binding);
        let signature = key.sign(&message).unwrap();
        let confirmation = acceptance(&message, &signature);
        let (status, proof) = self.post("proof", signature).await;
        status.is_success() && agent.verify(&confirmation, &proof).is_ok()
    }
    async fn inventory(&self) -> Result<(), tonic::Status> {
        let mut sender = self.sender.clone();
        let service = tower::service_fn(move |request| sender.send_request(request));
        VolumeServiceClient::with_origin(service, "https://localhost".parse().unwrap())
            .list({
                let mut req = tonic::Request::new(ListVolumesRequest {
                    names_only: true,
                    ..Default::default()
                });
                req.metadata_mut().insert_bin(
                    "x-audience-sha256-bin",
                    tonic::metadata::MetadataValue::from_bytes(&Sha256::digest(ID)),
                );
                req
            })
            .await?;
        Ok(())
    }
}

// A generation owns one driver. Concurrent callers wait on its initialization,
// never on application calls. Dropping a failed dial discards the socket.
struct Target<'a> {
    addr: SocketAddr,
    client: Arc<rustls::ClientConfig>,
    key: &'a SigningKey,
    agent: VerifyingKey,
    current: tokio::sync::Mutex<Arc<tokio::sync::OnceCell<Connection>>>,
    proofs: AtomicUsize,
}

impl Target<'_> {
    async fn inventory(&self) -> Result<(), tonic::Status> {
        let generation = {
            let mut slot = self.current.lock().await;
            if slot
                .get()
                .is_some_and(|connection| connection.sender.is_closed())
            {
                *slot = Arc::default();
            }
            slot.clone()
        };
        let connection = tokio::time::timeout(
            Duration::from_secs(5),
            generation.get_or_try_init(|| async {
                let connection = Connection::open(self.addr, self.client.clone()).await;
                self.proofs.fetch_add(1, Ordering::Relaxed);
                if !connection
                    .authenticate(self.key, &connection.binding, &self.agent)
                    .await
                {
                    return Err(tonic::Status::unauthenticated("Agent acceptance failed"));
                }
                Ok(connection)
            }),
        )
        .await
        .map_err(|_| tonic::Status::deadline_exceeded("Direct handshake timed out"))??;
        connection.inventory().await
    }
}

const RENEWAL_ADVANCE: Duration = Duration::from_secs(571);

#[tokio::test]
async fn physical_connection_binding() {
    // The renewal check advances Tokio's clock. Wall time excludes that jump.
    let start = std::time::Instant::now();
    let budget = Duration::from_secs(90);
    tokio::time::timeout(budget + RENEWAL_ADVANCE, exercise())
        .await
        .unwrap();
    assert!(start.elapsed() < budget);
}

async fn exercise() {
    tls::install_provider();
    let cert = tls::Certificates::new();
    let pem = cert.0.join("cert.pem");
    let tls = RustlsConfig::from_pem_file(&pem, cert.0.join("key.pem"))
        .await
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    roots
        .add(CertificateDer::from_pem_file(&pem).unwrap())
        .unwrap();
    let mut client = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    client.alpn_protocols = vec![b"h2".to_vec()];
    client.resumption = rustls::client::Resumption::disabled();
    let client = Arc::new(client);
    let daemon = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = daemon.local_addr().unwrap();
    let docker_calls = Arc::new(AtomicUsize::new(0));
    let calls = docker_calls.clone();
    let mock = Router::new().fallback(move |req: Request| {
        let calls = calls.clone();
        async move {
            if req.uri().path().ends_with("/version") {
                return axum::Json(serde_json::json!({
                    "Version":"28.0.0","ApiVersion":"1.49","MinAPIVersion":"1.41"
                }));
            }
            assert!(req.uri().path().ends_with("/volumes"));
            calls.fetch_add(1, Ordering::Relaxed);
            axum::Json(serde_json::json!({"Volumes":[]}))
        }
    });
    let stop = CancellationToken::new();
    let _guard = stop.clone().drop_guard();
    let shutdown = stop.clone();
    let docker = tokio::spawn(async move {
        axum::serve(daemon, mock)
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap();
    });
    let key = SigningKey::from_bytes(&[42; 32]).unwrap();
    let config = crate::config::AgentConfig::from_lookup(|name| match name {
        "CITADEL_AGENT_ID" => Some(ID.to_owned()),
        "CITADEL_CORE_PUBLIC_KEY" => Some(STANDARD.encode(key.verifying_key().as_bytes())),
        "DOCKER_HOST" => Some(format!("tcp://{host}")),
        _ => None,
    })
    .unwrap();
    let components = crate::composition::build(&config).await.unwrap();
    let runtime = Runtime::new(components.docker, stop.clone(), None);
    // Fixture provisioning supplies the public identity independently of TLS.
    let agent = Arc::new(SigningKey::from_bytes(&[17; 32]).unwrap());
    let pin = agent.verifying_key();
    let accepted = Arc::new(AtomicUsize::new(0));
    if std::env::var_os("CITADEL_COMPARE_SIGNED").is_some() {
        signed_inventory(
            runtime.clone(),
            key.verifying_key(),
            tls.clone(),
            &cert,
            &stop,
        )
        .await;
        assert_eq!(docker_calls.swap(0, Ordering::Relaxed), 1025);
    }
    let router = session_routes(
        crate::direct::router(runtime, key.verifying_key(), ID),
        Policy {
            count: accepted.clone(),
            ..Policy::new(ID)
        },
        key.verifying_key(),
        agent,
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = axum_server::Handle::new();
    let server = tokio::spawn(
        axum_server::from_tcp(listener)
            .unwrap()
            .acceptor(Listener::new(tls.clone()))
            .handle(handle.clone())
            .serve(router.into_make_service()),
    );
    let a = Target {
        addr,
        client: client.clone(),
        key: &key,
        agent: pin.clone(),
        current: Default::default(),
        proofs: AtomicUsize::new(0),
    };
    let other = Connection::open(addr, client.clone()).await;
    let b = Connection::open(addr, client.clone()).await;

    assert_eq!(
        b.inventory().await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert!(!b.authenticate(&key, &other.binding, &pin).await);
    assert_eq!(
        b.inventory().await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(
        b.post("challenge", vec![]).await.0,
        hyper::StatusCode::FORBIDDEN
    );
    for length in [
        64,
        citadel_agent_auth::SIGNATURE_LEN + 1,
        citadel_agent_auth::SIGNATURE_LEN,
    ] {
        let invalid = Connection::open(addr, client.clone()).await;
        let (status, challenge) = invalid.post("challenge", vec![]).await;
        assert!(status.is_success());
        assert_eq!(
            invalid.inventory().await.unwrap_err().code(),
            tonic::Code::Unauthenticated
        );
        let nonce = challenge.as_ref().try_into().unwrap();
        let audience = Sha256::digest(ID).into();
        let valid = key
            .sign(&direct_session(&audience, nonce, &invalid.binding))
            .unwrap();
        let mut attempt = if length == citadel_agent_auth::SIGNATURE_LEN {
            key.sign(&direct_session(&[0; 32], nonce, &invalid.binding))
                .unwrap()
        } else {
            valid.clone()
        };
        attempt.resize(length, 0);
        for bytes in [attempt, valid] {
            assert_eq!(
                invalid.post("proof", bytes).await.0,
                hyper::StatusCode::FORBIDDEN
            );
        }
        assert_eq!(
            invalid.inventory().await.unwrap_err().code(),
            tonic::Code::Unauthenticated
        );
    }
    // A trusted TLS terminator can fabricate HTTP success and echo the Core
    // proof. It must still be unable to issue the Agent's signed acceptance.
    let fake = Router::new()
        .route(
            "/challenge",
            axum::routing::post(|| async { vec![7u8; 32] }),
        )
        .route(
            "/proof",
            axum::routing::post(|body: Bytes| async move { body }),
        );
    let fake_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    fake_listener.set_nonblocking(true).unwrap();
    let fake_addr = fake_listener.local_addr().unwrap();
    let fake_handle = axum_server::Handle::new();
    let fake_task = tokio::spawn(
        axum_server::from_tcp(fake_listener)
            .unwrap()
            .acceptor(crate::app::tls_acceptor(tls.clone()))
            .handle(fake_handle.clone())
            .serve(fake.into_make_service()),
    );
    let impostor = Target {
        addr: fake_addr,
        client: client.clone(),
        key: &key,
        agent: pin.clone(),
        current: Default::default(),
        proofs: AtomicUsize::new(0),
    };
    assert_eq!(
        impostor.inventory().await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert!(impostor.current.lock().await.get().is_none());
    fake_handle.shutdown();
    fake_task.await.unwrap().unwrap();
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = proxy.local_addr().unwrap();
    let upstream = client.clone();
    let relay = tokio::spawn(async move {
        let (tcp, _) = proxy.accept().await.unwrap();
        let mut downstream = tokio_rustls::TlsAcceptor::from(tls.get_inner())
            .accept(tcp)
            .await
            .unwrap();
        let mut upstream = dial(addr, upstream).await;
        let _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await;
    });
    let terminated = Connection::open(proxy_addr, client.clone()).await;
    assert!(
        !terminated
            .authenticate(&key, &terminated.binding, &pin)
            .await
    );
    assert_eq!(
        terminated.inventory().await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    drop(terminated);
    relay.abort();
    let _ = relay.await;
    assert_eq!(docker_calls.load(Ordering::Relaxed), 0);
    a.inventory().await.unwrap();
    assert_eq!(docker_calls.load(Ordering::Relaxed), 1);
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(a.proofs.load(Ordering::Relaxed), 1);
    assert_eq!(
        other.inventory().await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    let old = a.current.lock().await.clone();
    let socket = old.get().unwrap();
    socket.driver.abort();
    while !socket.sender.is_closed() {
        tokio::task::yield_now().await;
    }
    a.inventory().await.unwrap();
    assert_eq!(a.proofs.load(Ordering::Relaxed), 2);
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    assert_eq!(docker_calls.load(Ordering::Relaxed), 2);
    // Exercise the real transport, including cloned clients and signer rotation.
    use citadel_adapters::connectors::agent::client::{AgentClient, AgentRequestSigner};
    use citadel_platforms::{VolumeInventoryPort, VolumeNameFilter};
    let path = cert.0.join("core");
    std::fs::write(&path, [42; 32]).unwrap();
    let enrollment = format!("{ID}={}", STANDARD.encode(pin.as_bytes()));
    let signer = AgentRequestSigner::from_file(&path)
        .unwrap()
        .with_enrollments(&enrollment)
        .unwrap();
    let base = AgentClient::lazy(
        "https://localhost",
        signer.clone(),
        Duration::from_secs(5),
        false,
    )
    .unwrap()
    .with_ca_certificate(Some(std::fs::read(&pem).unwrap().into()))
    .unwrap();
    let id = ID.parse().unwrap();
    assert!(base.at_address("http://localhost", id).is_err());
    let core = base
        .at_address(&format!("https://localhost:{}", addr.port()), id)
        .unwrap();
    let clone = core.clone();
    let call = || clone.list_volume_names(VolumeNameFilter::All, &stop);
    sample("mutual", call).await;
    assert_eq!(accepted.load(Ordering::Relaxed), 3);
    tokio::time::pause();
    tokio::time::advance(RENEWAL_ADVANCE).await;
    tokio::time::resume();
    call().await.unwrap();
    assert_eq!(accepted.load(Ordering::Relaxed), 4);
    base.reload_direct_enrollments(&format!("{ID}=revoked"))
        .unwrap();
    assert!(call().await.is_err());
    base.reload_direct_enrollments(&format!("{ID}={}", signer.public_key_base64()))
        .unwrap();
    assert!(call().await.is_err());
    assert_eq!(docker_calls.load(Ordering::Relaxed), 1027);
    base.reload_direct_enrollments(&enrollment).unwrap();
    call().await.unwrap();
    assert!(base.reload_direct_enrollments("invalid").is_err());
    assert!(call().await.is_err());
    base.reload_direct_enrollments(&enrollment).unwrap();
    call().await.unwrap();
    signer.rotate().unwrap();
    assert!(call().await.is_err());
    assert_eq!(docker_calls.load(Ordering::Relaxed), 1029);
    drop(a);
    drop(other);
    drop(b);
    handle.shutdown();
    server.await.unwrap().unwrap();
    stop.cancel();
    docker.await.unwrap();
}

async fn signed_inventory(
    runtime: Runtime,
    key: VerifyingKey,
    tls: RustlsConfig,
    cert: &tls::Certificates,
    stop: &CancellationToken,
) {
    use citadel_adapters::connectors::agent::client::{AgentClient, AgentRequestSigner};
    use citadel_platforms::{VolumeInventoryPort, VolumeNameFilter};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = axum_server::Handle::new();
    let server = tokio::spawn(
        axum_server::from_tcp(listener)
            .unwrap()
            .acceptor(crate::app::tls_acceptor(tls))
            .handle(handle.clone())
            .serve(crate::direct::router(runtime, key, ID).into_make_service()),
    );
    let signer = AgentRequestSigner::from_bytes(&[42; 32])
        .unwrap()
        .for_agent(ID.parse().unwrap());
    let core = AgentClient::lazy(
        &format!("https://localhost:{port}"),
        signer,
        Duration::from_secs(10),
        false,
    )
    .unwrap()
    .with_ca_certificate(Some(std::fs::read(cert.0.join("cert.pem")).unwrap().into()))
    .unwrap();
    let call = || core.list_volume_names(VolumeNameFilter::All, stop);
    call().await.unwrap();
    sample("signed", call).await;
    handle.shutdown();
    server.await.unwrap().unwrap();
}

// The fixture runs both endpoints and the mock daemon in one process.
// Sample Linux user + kernel ticks only inside each measured workload.
fn process_ticks() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let user = fields.next()?.parse::<u64>().ok()?;
    let system = fields.next()?.parse::<u64>().ok()?;
    Some(user + system)
}

async fn sample<F, T, E>(policy: &str, call: impl Fn() -> F)
where
    F: std::future::Future<Output = Result<T, E>>,
    E: std::fmt::Debug,
{
    let mut durations = Vec::with_capacity(1024);
    let cpu = process_ticks();
    let start = std::time::Instant::now();
    for _ in 0..64 {
        let batch = futures_util::future::join_all((0..16).map(|_| async {
            let begin = std::time::Instant::now();
            let result = call().await;
            (begin.elapsed(), result)
        }))
        .await;
        for (elapsed, result) in batch {
            result.unwrap();
            durations.push(elapsed);
        }
    }
    let elapsed = start.elapsed();
    if let (Some(first), Some(last)) = (cpu, process_ticks()) {
        eprintln!(
            "inventory {policy} process ticks {}",
            last.saturating_sub(first)
        );
    }
    durations.sort_unstable();
    let percentile = |p: usize| durations[(p * durations.len()).div_ceil(100) - 1].as_micros();
    eprintln!(
        "1024 inventory calls, concurrency 16, {policy}, {elapsed:?}, p50/p95/p99 {}/{}/{} us",
        percentile(50),
        percentile(95),
        percentile(99)
    );
}

#[tokio::test(start_paused = true)]
async fn expired_connection_cannot_start_work_or_reauthenticate() {
    let socket = Arc::new(Socket {
        #[cfg(target_os = "linux")]
        host_connection: uuid::Uuid::now_v7(),
        binding: [1; 32],
        state: Mutex::new(State::Active(
            tokio::time::Instant::now() + Duration::from_secs(600),
        )),
    });
    let mut ext = axum::http::Extensions::new();
    ext.insert(Policy::new(ID));
    assert!(bound(&ext).is_err());
    ext.insert(Some(socket.clone()));
    assert!(bound(&ext).unwrap());
    tokio::time::advance(Duration::from_secs(600)).await;
    assert!(bound(&ext).is_err());
    assert!(challenge(Extension(Some(socket))).await.is_err());
}

#[test]
fn private_identity_requires_tls_and_loads_only_an_owner_key() {
    let tmp = std::env::temp_dir().join(format!("citadel-direct-{}", uuid::Uuid::now_v7()));
    let key = SigningKey::from_bytes(&[7; 32]).unwrap();
    let parse = |tls: bool| {
        crate::config::AgentConfig::from_lookup(|name| match name {
            "CITADEL_AGENT_ID" => Some(ID.to_owned()),
            "CITADEL_CORE_PUBLIC_KEY" => Some(STANDARD.encode(key.verifying_key().as_bytes())),
            "CITADEL_DIRECT_IDENTITY_FILE" => Some(tmp.display().to_string()),
            "CITADEL_AGENT_TLS_MODE" if tls => Some("Direct".into()),
            "CITADEL_AGENT_TLS_CERTIFICATE_PATH" if tls => Some("cert.pem".into()),
            "CITADEL_AGENT_TLS_PRIVATE_KEY_PATH" if tls => Some("key.pem".into()),
            _ => None,
        })
    };
    assert!(parse(true).is_err());
    std::fs::write(&tmp, [9; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(parse(true).is_err());
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert!(parse(false).is_err());
    let crate::config::AgentMode::Direct(direct) = parse(true).unwrap().mode else {
        panic!()
    };
    assert_eq!(
        direct.session_key.unwrap().verifying_key().as_bytes(),
        SigningKey::from_bytes(&[9; 32])
            .unwrap()
            .verifying_key()
            .as_bytes()
    );
    std::fs::remove_file(tmp).unwrap();
}
