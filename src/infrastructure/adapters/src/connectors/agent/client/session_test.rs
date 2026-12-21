//! A constrained HTTP/2 peer for exercising the real bound client after acceptance.
use super::{
    AgentClient, AgentRequestSigner, RuntimeCapabilityError,
    session::{Channel, RequestSize, connect_error},
};
use citadel_agent_auth::{acceptance, direct_session};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, pem::PemObject};
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tonic::body::Body;
use tower::Service;

use bytes::Bytes;
use citadel_agent_auth::SigningKey;
use citadel_platforms::RuntimeErrorKind;
use citadel_platforms::management::{
    DirectPolicies, DirectPolicy, DirectPolicyStore, DirectResult, DirectTarget,
};
use hyper::{StatusCode, body::Incoming};
use hyper_util::rt::TokioExecutor;
use std::sync::atomic::{AtomicU16, AtomicUsize};
use tokio::time::{sleep, timeout};

#[derive(Default)]
struct Peer {
    rejection: AtomicU16,
    delay: Duration,
    mutations: AtomicUsize,
    timeout: std::sync::Mutex<String>,
    paused: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

fn full(data: impl Into<Bytes>) -> Body {
    Body::new(http_body_util::Full::new(data.into()))
}

impl Peer {
    async fn respond(&self, req: Request<Incoming>, transcript: Vec<u8>) -> Response<Body> {
        let path = req.uri().path().rsplit('/').next().unwrap();
        match path {
            "challenge" => Response::new(full(vec![7; 32])),
            "proof" => {
                let proof = req.into_body().collect().await.unwrap().to_bytes();
                let code = self.rejection.swap(0, Ordering::Relaxed);
                if code != 0 {
                    return Response::builder()
                        .status(code)
                        .body(Body::empty())
                        .unwrap();
                }
                sleep(self.delay).await;
                let identity = SigningKey::from_bytes(&[8; 32]).unwrap();
                Response::new(full(
                    identity.sign(&acceptance(&transcript, &proof)).unwrap(),
                ))
            }
            method => {
                if method == "Build" {
                    self.paused.notify_one();
                    self.resume.notified().await;
                }
                let stalled = matches!(method, "ReserveData" | "StreamDaemonEvent");
                if method == "ReserveData" {
                    self.mutations.fetch_add(1, Ordering::Relaxed);
                    *self.timeout.lock().unwrap() =
                        req.headers()["grpc-timeout"].to_str().unwrap().to_owned();
                }
                let _ = req.into_body().collect().await;
                let body = if stalled {
                    let stream = futures_util::stream::pending::<
                        Result<hyper::body::Frame<Bytes>, tonic::Status>,
                    >();
                    Body::new(http_body_util::StreamBody::new(stream))
                } else {
                    Body::empty()
                };
                Response::builder()
                    .header("content-type", "application/grpc")
                    .body(body)
                    .unwrap()
            }
        }
    }
}

fn certificate() -> (Vec<u8>, rustls::ServerConfig) {
    use rustls::pki_types::PrivateKeyDer;
    citadel_tls::ensure_provider().unwrap();
    let dir = tempfile::tempdir().unwrap();
    assert!(
        std::process::Command::new("openssl")
            .current_dir(dir.path())
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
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
                "cert.pem"
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    let cert = std::fs::read(dir.path().join("cert.pem")).unwrap();
    let key = PrivateKeyDer::from_pem_file(dir.path().join("key.pem")).unwrap();
    let mut tls = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from_pem_slice(&cert).unwrap()], key)
        .unwrap();
    tls.alpn_protocols = vec![b"h2".to_vec()];
    (cert, tls)
}

async fn fixture(
    peer: Arc<Peer>,
    budget: Duration,
) -> (AgentClient, tokio_util::task::AbortOnDropHandle<()>) {
    let id = uuid::Uuid::now_v7();
    let pin = AgentRequestSigner::from_bytes(&[8; 32])
        .unwrap()
        .public_key_base64();
    let signer = AgentRequestSigner::from_bytes(&[9; 32])
        .unwrap()
        .with_enrollments(&format!("{id}={pin}"))
        .unwrap()
        .for_agent(id);
    serve(peer, budget, signer).await
}

async fn serve(
    peer: Arc<Peer>,
    budget: Duration,
    signer: AgentRequestSigner,
) -> (AgentClient, tokio_util::task::AbortOnDropHandle<()>) {
    let (cert, tls) = certificate();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "https://localhost:{}",
        listener.local_addr().unwrap().port()
    );
    let audience = signer.session_audience;
    let client = AgentClient::lazy(&url, signer, budget, false)
        .unwrap()
        .with_ca_certificate(Some(cert.into()))
        .unwrap();
    let task = tokio::spawn(async move {
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let socket = acceptor.accept(socket).await.unwrap();
            let binding = socket
                .get_ref()
                .1
                .export_keying_material([0; 32], b"EXPORTER-Channel-Binding", Some(&[]))
                .unwrap();
            let peer = peer.clone();
            let service = hyper::service::service_fn(move |req| {
                let peer = peer.clone();
                async move {
                    Ok::<_, std::convert::Infallible>(
                        peer.respond(req, direct_session(&audience, &[7; 32], &binding))
                            .await,
                    )
                }
            });
            let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                .max_concurrent_streams(1)
                .initial_stream_window_size(8192)
                .serve_connection(TokioIo::new(socket), service)
                .await;
        }
    });
    (client, tokio_util::task::AbortOnDropHandle::new(task))
}

fn opening(path: &str, size: usize) -> Request<Body> {
    let mut req = Request::post(path).body(full(vec![0; size + 5])).unwrap();
    req.extensions_mut().insert(RequestSize(size));
    req
}

#[tokio::test]
async fn authenticated_slow_reader_bounds_openings_and_reserves_cleanup() {
    timeout(Duration::from_secs(8), async {
        let peer = Arc::new(Peer::default());
        let (mut client, _server) = fixture(peer.clone(), Duration::from_secs(3)).await;
        let Channel::Bound(target) = client.channel.clone() else {
            unreachable!()
        };
        client.channel.call(opening("/Warm", 0)).await.unwrap();
        let (ordinary_slots, ordinary_bytes) = target.available(false);
        let (control_slots, control_bytes) = target.available(true);
        assert_eq!((ordinary_slots, control_slots), (60, 4));
        assert_eq!(ordinary_bytes + control_bytes, 32 * 1024 * 1024);
        let size = ordinary_bytes / 2;
        let mut first = client.channel.call(opening("/Build", size));
        tokio::select! {
            _ = peer.paused.notified() => {},
            result = &mut first => panic!("early result {result:?}"),
        }
        let mut second = client.channel.call(opening("/Build", size));
        assert!(futures_util::poll!(&mut second).is_pending());
        assert_eq!(target.available(false).1, 0);
        let busy = client.channel.call(opening("/Build", 1)).await.unwrap_err();
        assert_eq!(
            connect_error(busy).kind,
            RuntimeErrorKind::ResourceExhausted
        );
        let mut calls: Vec<_> = [
            "/CheckHealth",
            "/ReconcileData",
            "/CheckBuildHost",
            "/ReconcileBuild",
        ]
        .map(|path| client.channel.call(opening(path, 64)))
        .into();
        for call in &mut calls {
            assert!(futures_util::poll!(call).is_pending());
        }
        assert_eq!(target.available(true).0, 0);
        drop(second);
        assert_eq!(target.available(false).1, size);
        peer.resume.notify_one();
        first.await.unwrap();
        for call in calls {
            call.await.unwrap();
        }
        assert_eq!(target.available(true).1, control_bytes);
        assert_eq!(target.available(false).1, ordinary_bytes);
        let events = client
            .channel
            .call(opening("/StreamDaemonEvent", 0))
            .await
            .unwrap();
        assert_eq!(target.available(false).0, 60);
        let mut queued: Vec<_> = (0..60)
            .map(|_| client.channel.call(opening("/Inventory", 1)))
            .collect();
        for call in &mut queued {
            assert!(futures_util::poll!(call).is_pending());
        }
        let busy = client
            .channel
            .call(opening("/Inventory", 1))
            .await
            .unwrap_err();
        assert_eq!(
            connect_error(busy).kind,
            RuntimeErrorKind::ResourceExhausted
        );
        drop(queued);
        assert_eq!(target.available(false).1, ordinary_bytes);
        drop(events);
        client
            .channel
            .call(opening("/StreamHealth", 0))
            .await
            .unwrap();
        assert_eq!(target.available(false).0, 60);
        assert_eq!(target.available(false).1, ordinary_bytes);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn slow_proof_reduces_wire_timeout_and_stalled_mutation_body_expires_once() {
    let peer = Arc::new(Peer {
        delay: Duration::from_millis(250),
        ..Default::default()
    });
    let (client, _server) = fixture(peer.clone(), Duration::from_secs(1)).await;
    let start = Instant::now();
    let cancel = CancellationToken::new();
    let error = timeout(
        Duration::from_secs(2),
        client.reserve_data(Default::default(), &cancel),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(error.kind, RuntimeErrorKind::Timeout);
    assert!(start.elapsed() >= Duration::from_secs(1));
    let wire = peer.timeout.lock().unwrap();
    assert!(wire.strip_suffix('u').unwrap().parse::<u64>().unwrap() <= 750_000);
    assert_eq!(peer.mutations.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn proof_overload_and_server_failure_recover_without_masking_rejection() {
    let peer = Arc::new(Peer::default());
    let (mut client, _server) = fixture(peer.clone(), Duration::from_secs(3)).await;
    for (status, kind, retryable) in [
        (
            StatusCode::TOO_MANY_REQUESTS,
            RuntimeErrorKind::ResourceExhausted,
            true,
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            RuntimeErrorKind::Unavailable,
            true,
        ),
        (
            StatusCode::FORBIDDEN,
            RuntimeErrorKind::Authentication,
            false,
        ),
    ] {
        peer.rejection.store(status.as_u16(), Ordering::Relaxed);
        let error = connect_error(client.channel.call(opening("/Read", 0)).await.unwrap_err());
        assert_eq!((error.kind, error.retryable), (kind, retryable));
        sleep(Duration::from_millis(210)).await;
    }
    client.channel.call(opening("/Read", 0)).await.unwrap();
}

struct BlockingStore {
    initial: DirectPolicies,
    first: tokio::sync::Notify,
    release: tokio::sync::Notify,
    attempts: AtomicUsize,
}

impl DirectPolicyStore for BlockingStore {
    fn load(&self) -> BoxFuture<'_, DirectResult<DirectPolicies>> {
        Box::pin(async { Ok(self.initial.clone()) })
    }
    fn save_batch(
        &self,
        mut changes: DirectPolicies,
    ) -> BoxFuture<'_, DirectResult<DirectPolicies>> {
        Box::pin(async move {
            assert_eq!(changes.len(), 2);
            assert!(changes.values().all(|p| p.file && p.revision == 1));
            if self.attempts.fetch_add(1, Ordering::Relaxed) == 0 {
                assert!(changes.values().all(|p| p.revoked));
                self.first.notify_one();
                self.release.notified().await;
                return Err(RuntimeCapabilityError::new(
                    RuntimeErrorKind::Unavailable,
                    "store unavailable",
                    false,
                ));
            }
            for policy in changes.values_mut() {
                assert!(!policy.revoked);
                policy.revision += 1;
            }
            Ok(changes)
        })
    }
}

#[tokio::test]
async fn invalid_file_stops_all_managed_streams_before_storage_and_recovers_after_failure() {
    timeout(Duration::from_secs(8), async {
        let [a, b, ui] = [(); 3].map(|_| DirectTarget {
            id: uuid::Uuid::now_v7(),
            pool: false,
        });
        let pin = AgentRequestSigner::from_bytes(&[8; 32])
            .unwrap()
            .public_key_base64();
        let initial = [a, b, ui]
            .map(|target| {
                (
                    target,
                    DirectPolicy {
                        file: target != ui,
                        public_key: Some(pin.clone()),
                        revoked: false,
                        revision: 1,
                    },
                )
            })
            .into();
        let store = Arc::new(BlockingStore {
            initial,
            first: Default::default(),
            release: Default::default(),
            attempts: Default::default(),
        });
        let file = tempfile::NamedTempFile::new().unwrap();
        let text = format!("{}={pin}\n{}={pin}", a.id, b.id);
        std::fs::write(file.path(), &text).unwrap();
        let signer = AgentRequestSigner::from_bytes(&[9; 32])
            .unwrap()
            .with_policy_store(store.clone(), Some(file.path()))
            .await
            .unwrap();
        let connect = |target: DirectTarget| {
            serve(
                Default::default(),
                Duration::from_secs(2),
                signer.clone().for_agent(target.id),
            )
        };
        let (mut first, _s1) = connect(a).await;
        let (mut second, _s2) = connect(b).await;
        let (mut manual, _s3) = connect(ui).await;
        let events = || opening("/StreamDaemonEvent", 0);
        let mut one = first.channel.call(events()).await.unwrap().into_body();
        let mut two = second.channel.call(events()).await.unwrap().into_body();
        let mut unaffected = manual.channel.call(events()).await.unwrap().into_body();
        let mut changes = first.policy_changes();
        let stop = CancellationToken::new();
        std::fs::write(file.path(), "malformed").unwrap();
        let monitor = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(
            first
                .clone()
                .monitor_direct_enrollments(file.path().to_owned(), stop.clone()),
        ));
        store.first.notified().await;
        for body in [&mut one, &mut two] {
            assert!(!matches!(body.frame().await, Some(Ok(_))));
        }
        for client in [&mut first, &mut second] {
            let error = client.channel.call(events()).await.unwrap_err();
            assert_eq!(connect_error(error).kind, RuntimeErrorKind::Authentication);
        }
        assert!(!changes.has_changed().unwrap());
        std::fs::write(file.path(), &text).unwrap();
        store.release.notify_one();
        changes.changed().await.unwrap();
        assert_eq!(store.attempts.load(Ordering::Relaxed), 2);
        for client in [&mut first, &mut second] {
            client.channel.call(events()).await.unwrap();
        }
        assert!(futures_util::poll!(Box::pin(unaffected.frame())).is_pending());
        assert_eq!(signer.status(ui).policy.revision, 1);
        stop.cancel();
        monitor.await.unwrap().unwrap();
    })
    .await
    .unwrap();
}
