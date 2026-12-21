//! Isolated physical-connection experiment. No production authentication bypass.
use super::test_tls as tls;

use super::{Runtime, VolumeServiceServer};
use axum::{
    Extension, Router, body::Bytes, extract::Request, middleware::Next, response::Response,
};
use axum_server::{
    accept::{Accept, NoDelayAcceptor},
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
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
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use tower::Layer;

const LABEL: &[u8] = b"EXPORTER-Channel-Binding";
const ID: &str = "7fb4c244-485a-4b80-9611-b29e456adf65";
enum State {
    Fresh,
    Pending([u8; 32], tokio::time::Instant),
    Verifying,
    Active,
    Failed,
}
struct Socket {
    binding: [u8; 32],
    state: Mutex<State>,
}
#[derive(Clone)]
struct Listener(RustlsAcceptor<NoDelayAcceptor>);

impl<S: Send + 'static> Accept<TcpStream, S> for Listener {
    type Stream = <RustlsAcceptor<NoDelayAcceptor> as Accept<TcpStream, S>>::Stream;
    type Service = <Extension<Arc<Socket>> as Layer<S>>::Service;
    type Future =
        futures_util::future::BoxFuture<'static, std::io::Result<(Self::Stream, Self::Service)>>;
    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let handshake = self.0.accept(stream, service);
        Box::pin(async move {
            let (stream, service) = handshake.await?;
            let (_, tls) = stream.get_ref();
            if tls.protocol_version() != Some(rustls::ProtocolVersion::TLSv1_3)
                || tls.alpn_protocol() != Some(b"h2")
                || tls.negotiated_key_exchange_group().map(|g| g.name())
                    != Some(rustls::NamedGroup::X25519MLKEM768)
                || tls.handshake_kind() == Some(rustls::HandshakeKind::Resumed)
            {
                return Err(std::io::Error::other("ineligible transport"));
            }
            let binding = tls
                .export_keying_material([0; 32], LABEL, Some(&[]))
                .map_err(std::io::Error::other)?;
            let socket = Arc::new(Socket {
                binding,
                state: Mutex::new(State::Fresh),
            });
            Ok((stream, Extension(socket).layer(service)))
        })
    }
}

async fn gate(Extension(socket): Extension<Arc<Socket>>, req: Request, next: Next) -> Response {
    if !matches!(*socket.state.lock().unwrap(), State::Active)
        || req.headers().contains_key("x-signature-bin")
    {
        return tonic::Status::unauthenticated("inactive").into_http();
    }
    next.run(req).await
}

async fn challenge(Extension(socket): Extension<Arc<Socket>>) -> Result<Bytes, hyper::StatusCode> {
    let mut state = socket.state.lock().unwrap();
    if !matches!(*state, State::Fresh) {
        return Err(hyper::StatusCode::FORBIDDEN);
    }
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce).unwrap();
    *state = State::Pending(nonce, tokio::time::Instant::now() + Duration::from_secs(5));
    Ok(nonce.to_vec().into())
}

// Agent acceptance is independent of the endpoint certificate. Bind it to
// this exact Core proof as well as the audience, challenge and TLS exporter.
fn acceptance(opening: &[u8], signature: &[u8]) -> Vec<u8> {
    [
        b"citadel-direct-accept-v1\0agent\0core\0".as_slice(),
        &Sha256::digest(opening),
        &Sha256::digest(signature),
    ]
    .concat()
}

async fn proof(
    Extension(socket): Extension<Arc<Socket>>,
    Extension(key): Extension<VerifyingKey>,
    Extension(count): Extension<Arc<AtomicUsize>>,
    Extension(agent): Extension<Arc<SigningKey>>,
    request: Request,
) -> Result<Bytes, hyper::StatusCode> {
    use hyper::StatusCode;
    // Consume the attempt before waiting for bytes. A duplicate cannot race
    // the first proof to activation or reset its deadline.
    let (nonce, deadline) = {
        let mut state = socket.state.lock().unwrap();
        let State::Pending(nonce, deadline) = *state else {
            *state = State::Failed;
            return Err(StatusCode::FORBIDDEN);
        };
        *state = State::Verifying;
        (nonce, deadline)
    };
    let read = axum::body::to_bytes(request.into_body(), citadel_agent_auth::SIGNATURE_LEN);
    let message = direct_session(&Sha256::digest(ID).into(), &nonce, &socket.binding);
    let response = match tokio::time::timeout_at(deadline, read).await {
        Ok(Ok(body))
            if deadline > tokio::time::Instant::now() && key.verify(&message, &body).is_ok() =>
        {
            agent.sign(&acceptance(&message, &body)).ok()
        }
        _ => None,
    };
    let mut state = socket.state.lock().unwrap();
    if let Some(signature) = response
        && matches!(*state, State::Verifying)
        && deadline > tokio::time::Instant::now()
    {
        count.fetch_add(1, Ordering::Relaxed);
        *state = State::Active;
        Ok(Bytes::from(signature))
    } else {
        *state = State::Failed;
        Err(StatusCode::FORBIDDEN)
    }
}

#[tokio::test(start_paused = true)]
async fn stalled_proof_consumes_the_challenge_and_times_out() {
    let socket = Arc::new(Socket {
        binding: [1; 32],
        state: Mutex::new(State::Fresh),
    });
    let count = Arc::new(AtomicUsize::new(0));
    let key = SigningKey::from_bytes(&[42; 32]).unwrap();
    let nonce = challenge(Extension(socket.clone())).await.unwrap();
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
            Extension(socket.clone()),
            Extension(key.verifying_key()),
            Extension(count.clone()),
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
            .list(ListVolumesRequest {
                names_only: true,
                ..Default::default()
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

#[tokio::test]
async fn physical_connection_binding() {
    tokio::time::timeout(Duration::from_secs(90), exercise())
        .await
        .unwrap();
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
        .add(CertificateDer::from_pem_file(pem).unwrap())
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
    let gate_state = runtime.update_gate.clone();
    let router = tonic::service::Routes::new(VolumeServiceServer::new(runtime))
        .into_axum_router()
        .layer(axum::middleware::from_fn_with_state(
            gate_state,
            super::updates::admission,
        ))
        .layer(axum::middleware::from_fn(gate))
        .route("/challenge", axum::routing::post(challenge))
        .route("/proof", axum::routing::post(proof))
        .layer(Extension(key.verifying_key()))
        .layer(Extension(agent))
        .layer(Extension(accepted.clone()));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = axum_server::Handle::new();
    let server = tokio::spawn(
        axum_server::from_tcp(listener)
            .unwrap()
            .acceptor(Listener(crate::app::tls_acceptor(tls.clone())))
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
    sample("mutual", || a.inventory()).await;
    assert_eq!(docker_calls.load(Ordering::Relaxed), 1024);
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
    assert_eq!(docker_calls.load(Ordering::Relaxed), 1025);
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
            .serve(super::router(runtime, key, ID).into_make_service()),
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

async fn sample<F, T, E>(policy: &str, call: impl Fn() -> F)
where
    F: std::future::Future<Output = Result<T, E>>,
    E: std::fmt::Debug,
{
    let mut durations = Vec::with_capacity(1024);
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
    durations.sort_unstable();
    let percentile = |p: usize| durations[(p * durations.len()).div_ceil(100) - 1].as_micros();
    eprintln!(
        "1024 inventory calls, concurrency 16, {policy}, {elapsed:?}, p50/p95/p99 {}/{}/{} us",
        percentile(50),
        percentile(95),
        percentile(99)
    );
}
