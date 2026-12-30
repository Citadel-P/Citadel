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
    proofs: AtomicUsize,
    reads: AtomicUsize,
    busy: std::sync::atomic::AtomicBool,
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
                self.proofs.fetch_add(1, Ordering::Relaxed);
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
            "StreamHealth" => {
                let mut probes = req.into_body();
                let replies = async_stream::stream! {
                    while let Some(Ok(frame)) = probes.frame().await {
                        if frame.is_data() {
                            // gRPC framing for CheckHealthResponse { healthy: true }.
                            yield Ok::<_,tonic::Status>(hyper::body::Frame::data(
                                Bytes::from_static(&[0,0,0,0,2,8,1])));
                        }
                    }
                };
                Response::builder()
                    .header("content-type", "application/grpc")
                    .body(Body::new(http_body_util::StreamBody::new(replies)))
                    .unwrap()
            }
            "Finished" => {
                let _ = req.into_body().collect().await;
                Response::new(full(vec![1]))
            }
            "GetPlatformInfo" => {
                self.reads.fetch_add(1, Ordering::Relaxed);
                *self.timeout.lock().unwrap() =
                    req.headers()["grpc-timeout"].to_str().unwrap().to_owned();
                let _ = req.into_body().collect().await;
                if self.busy.load(Ordering::Relaxed) {
                    return tonic::Status::resource_exhausted("busy").into_http();
                }
                Response::builder()
                    .header("content-type", "application/grpc")
                    .header("grpc-status", "0")
                    .body(full(vec![0; 5]))
                    .unwrap()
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
    let provider = citadel_tls::ensure_provider().unwrap();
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
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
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
        let mut connections = tokio::task::JoinSet::new();
        loop {
            let (socket, _) = tokio::select! {
                socket = listener.accept() => socket.unwrap(),
                done = connections.join_next(), if !connections.is_empty() => {
                    done.unwrap().unwrap();
                    continue;
                }
            };
            let peer = peer.clone();
            let acceptor = acceptor.clone();
            connections.spawn(async move {
                let socket = acceptor.accept(socket).await.unwrap();
                let binding = socket
                    .get_ref()
                    .1
                    .export_keying_material([0; 32], b"EXPORTER-Channel-Binding", Some(&[]))
                    .unwrap();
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
            });
        }
    });
    (client, tokio_util::task::AbortOnDropHandle::new(task))
}

fn opening(path: &str, size: usize) -> Request<Body> {
    let mut req = Request::post(path).body(full(vec![1; size + 5])).unwrap();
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

#[tokio::test]
async fn generated_read_retries_proof_capacity_only_before_dispatch() {
    let peer = Arc::new(Peer::default());
    peer.rejection.store(429, Ordering::Relaxed);
    let (client, _server) = fixture(peer.clone(), Duration::from_secs(3)).await;
    let cancel = CancellationToken::new();
    client.platform_info(&cancel).await.unwrap();
    assert_eq!(peer.proofs.load(Ordering::Relaxed), 2);
    assert_eq!(peer.reads.load(Ordering::Relaxed), 1);
    peer.busy.store(true, Ordering::Relaxed);
    let err = client.platform_info(&cancel).await.unwrap_err();
    assert_eq!(err.kind, RuntimeErrorKind::ResourceExhausted);
    assert!(!err.retryable);
    assert_eq!(peer.reads.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn stream_wait_is_deducted_and_expired_openings_never_reach_the_peer() {
    let peer = Arc::new(Peer::default());
    let (mut client, _server) = fixture(peer.clone(), Duration::from_secs(2)).await;
    let cancel = CancellationToken::new();
    let events = client
        .channel
        .call(opening("/StreamDaemonEvent", 0))
        .await
        .unwrap();
    let mut read = Box::pin(client.platform_info(&cancel));
    assert!(futures_util::poll!(&mut read).is_pending());
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(1200)).await;
    tokio::time::resume();
    drop(events);
    read.await.unwrap();
    let wire = peer.timeout.lock().unwrap().clone();
    assert!(
        wire.strip_suffix('u').unwrap().parse::<u64>().unwrap() <= 800_000,
        "{wire}"
    );
    let events = client
        .channel
        .call(opening("/StreamDaemonEvent", 0))
        .await
        .unwrap();
    let mut expired = Box::pin(client.reserve_data(Default::default(), &cancel));
    assert!(futures_util::poll!(&mut expired).is_pending());
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(3)).await;
    tokio::time::resume();
    assert_eq!(expired.await.unwrap_err().kind, RuntimeErrorKind::Timeout);
    drop(events);
    client.platform_info(&cancel).await.unwrap();
    assert_eq!(peer.mutations.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn cancelled_control_waiters_cannot_block_a_new_connection() {
    let peer = Arc::new(Peer::default());
    let (mut client, _server) = fixture(peer.clone(), Duration::from_secs(3)).await;
    let Channel::Bound(target) = client.channel.clone() else {
        unreachable!()
    };
    let mut events = client
        .channel
        .call(opening("/StreamDaemonEvent", 0))
        .await
        .unwrap()
        .into_body();
    let free = target.available(true);
    for _ in 0..16 {
        let mut calls = [
            "/CheckHealth",
            "/CheckBuildHost",
            "/ReconcileBuild",
            "/ReconcileData",
        ]
        .map(|path| client.channel.call(opening(path, 64)));
        for call in &mut calls {
            assert!(futures_util::poll!(call).is_pending());
        }
        tokio::task::yield_now().await;
        assert_eq!(target.available(true).0, 0);
        drop(calls);
        assert_eq!(target.available(true), free);
    }
    // Keep an ordinary opening buffered across renewal on the old connection.
    let ordinary = target.available(false);
    let mut queued = client.channel.call(opening("/Build", 256 * 1024));
    assert!(futures_util::poll!(&mut queued).is_pending());
    assert_eq!(
        target.available(false),
        (ordinary.0 - 1, ordinary.1 - 256 * 1024)
    );
    let released = target.release_check().await;
    advance_to_renewal().await;
    timeout(
        Duration::from_secs(3),
        client.channel.call(opening("/CheckHealth", 0)),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(peer.proofs.load(Ordering::Relaxed), 2);
    assert!(futures_util::poll!(Box::pin(events.frame())).is_pending());
    assert!(!released());
    assert!(
        timeout(Duration::from_secs(2), queued)
            .await
            .expect("queued opening did not resolve on renewal")
            .is_err()
    );
    assert_eq!(target.available(false), ordinary);
    drop(events);
    wait_for_release(released).await;
}

type Write = (DirectPolicies, tokio::sync::oneshot::Sender<bool>);
struct ControlledStore {
    initial: DirectPolicies,
    writes: tokio::sync::mpsc::Sender<Write>,
}

impl DirectPolicyStore for ControlledStore {
    fn load(&self) -> BoxFuture<'_, DirectResult<DirectPolicies>> {
        Box::pin(async { Ok(self.initial.clone()) })
    }

    fn save_batch(
        &self,
        mut changes: DirectPolicies,
    ) -> BoxFuture<'_, DirectResult<DirectPolicies>> {
        Box::pin(async move {
            let (send, receive) = tokio::sync::oneshot::channel();
            self.writes.send((changes.clone(), send)).await.unwrap();
            if !receive.await.unwrap() {
                return Err(RuntimeCapabilityError::new(
                    RuntimeErrorKind::Unavailable,
                    "blocked store",
                    false,
                ));
            }
            for policy in changes.values_mut() {
                policy.revision += 1;
            }
            Ok(changes)
        })
    }
}

async fn controlled_signer(
    initial: DirectPolicies,
    file: Option<&std::path::Path>,
) -> (AgentRequestSigner, tokio::sync::mpsc::Receiver<Write>) {
    let (writes, rx) = tokio::sync::mpsc::channel(1);
    let signer = AgentRequestSigner::from_bytes(&[9; 32])
        .unwrap()
        .with_policy_store(Arc::new(ControlledStore { initial, writes }), file)
        .await
        .unwrap();
    (signer, rx)
}

#[tokio::test]
async fn first_file_policy_fences_signed_stream_and_fresh_callers_until_commit() {
    use futures_util::StreamExt;
    timeout(Duration::from_secs(10), async {
        let key = AgentRequestSigner::from_bytes(&[8; 32])
            .unwrap()
            .public_key_base64();
        for entry in ["revoked", key.as_str()] {
            let id = uuid::Uuid::now_v7();
            let (signer, mut writes) = controlled_signer(Default::default(), None).await;
            let peer = Arc::new(Peer::default());
            let (client, _server) =
                serve(peer.clone(), Duration::from_secs(3), signer.for_agent(id)).await;
            let cancel = CancellationToken::new();
            let mut events = client.stream_daemon_events(&cancel).await.unwrap();
            let mut changes = client.policy_changes();
            let file = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(file.path(), format!("{id}={entry}")).unwrap();
            let monitor = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(
                client
                    .clone()
                    .monitor_direct_enrollments(file.path().to_owned(), cancel.clone()),
            ));
            let (_, fail) = writes.recv().await.unwrap();
            assert!(matches!(events.next().await, Some(Err(_))));
            let fresh = || client.at_address(client.address(), id).unwrap();
            assert!(client.retired());
            assert!(fresh().platform_info(&cancel).await.is_err());
            fail.send(false).unwrap();
            let (retry, commit) = writes.recv().await.unwrap();
            assert_eq!(retry.values().next().unwrap().revision, 0);
            assert!(fresh().platform_info(&cancel).await.is_err());
            assert_eq!(peer.proofs.load(Ordering::Relaxed), 0);
            assert_eq!(peer.reads.load(Ordering::Relaxed), 0);
            assert!(!changes.has_changed().unwrap());
            commit.send(true).unwrap();
            changes.changed().await.unwrap();
            let result = fresh().platform_info(&cancel).await;
            if entry == "revoked" {
                assert_eq!(result.unwrap_err().kind, RuntimeErrorKind::Authentication);
            } else {
                result.unwrap();
                assert_eq!(peer.proofs.load(Ordering::Relaxed), 1);
            }
            cancel.cancel();
            monitor.await.unwrap().unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn file_restrictions_precede_unrelated_writer_and_supersede_late_commits() {
    timeout(Duration::from_secs(10), async {
        let [ui, first, second] = [(); 3].map(|_| DirectTarget {
            id: uuid::Uuid::now_v7(),
            pool: false,
        });
        let key = AgentRequestSigner::from_bytes(&[8; 32])
            .unwrap()
            .public_key_base64();
        let initial = [first, second]
            .map(|target| {
                (
                    target,
                    DirectPolicy {
                        file: true,
                        public_key: Some(key.clone()),
                        revision: 1,
                        revoked: false,
                    },
                )
            })
            .into();
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            file.path(),
            format!("{}={key}\n{}={key}", first.id, second.id),
        )
        .unwrap();
        let (signer, mut writes) = controlled_signer(initial, Some(file.path())).await;
        let connect = |id| {
            serve(
                Default::default(),
                Duration::from_secs(3),
                signer.clone().for_agent(id),
            )
        };
        let (mut a, _s1) = connect(first.id).await;
        let (mut b, _s2) = connect(second.id).await;
        let mut events = a
            .channel
            .call(opening("/StreamDaemonEvent", 0))
            .await
            .unwrap()
            .into_body();
        let mut ui_save = Box::pin(signer.change(ui, DirectPolicy::default()));
        assert!(futures_util::poll!(&mut ui_save).is_pending());
        let (_, finish_ui) = writes.recv().await.unwrap();
        let stop = CancellationToken::new();
        std::fs::write(file.path(), format!("{}={key}", second.id)).unwrap();
        let monitor = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(
            a.clone()
                .monitor_direct_enrollments(file.path().to_owned(), stop.clone()),
        ));
        assert!(!matches!(events.frame().await, Some(Ok(_))));
        assert!(a.platform_info(&stop).await.is_err());
        b.platform_info(&stop).await.unwrap();
        let mut other = b
            .channel
            .call(opening("/StreamDaemonEvent", 0))
            .await
            .unwrap()
            .into_body();
        finish_ui.send(true).unwrap();
        ui_save.await.unwrap();
        let (batch, finish) = writes.recv().await.unwrap();
        assert!(batch[&first].revoked);
        finish.send(true).unwrap();
        let mut changes = a.policy_changes();
        changes.changed().await.unwrap();
        std::fs::write(
            file.path(),
            format!("{}={key}\n{}={key}", first.id, second.id),
        )
        .unwrap();
        let (restore, late) = writes.recv().await.unwrap();
        assert!(restore[&first].public_key.is_some());
        std::fs::write(file.path(), format!("{}=revoked", first.id)).unwrap();
        assert!(!matches!(other.frame().await, Some(Ok(_))));
        late.send(true).unwrap();
        let (latest, commit) = writes.recv().await.unwrap();
        assert_eq!(latest[&first].revision, 3);
        assert!(latest[&first].revoked && latest[&second].revoked);
        assert!(!changes.has_changed().unwrap());
        assert!(a.platform_info(&stop).await.is_err());
        commit.send(true).unwrap();
        changes.changed().await.unwrap();
        assert_eq!(signer.status(first).policy.mode(), "Revoked");
        stop.cancel();
        monitor.await.unwrap().unwrap();
    })
    .await
    .unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "30-second slow-reader and cancellation sample, run alone on Linux"]
async fn sustained_slow_reader() {
    fn rss_kib() -> usize {
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }
    let peer = Arc::new(Peer::default());
    let (mut client, _server) = fixture(peer.clone(), Duration::from_secs(5)).await;
    let Channel::Bound(target) = client.channel.clone() else {
        unreachable!()
    };
    client.channel.call(opening("/Warm", 0)).await.unwrap();
    let ordinary = target.available(false);
    let control = target.available(true);
    let mut health = Vec::new();
    let mut cleanup = Vec::new();
    let started = std::time::Instant::now();
    for round in 0..120 {
        if round == 40 || round == 80 {
            advance_to_renewal().await;
        }
        let size = 256 * 1024;
        let mut upload = client.channel.call(opening("/Build", size));
        tokio::select! {
            _ = peer.paused.notified() => {},
            result = &mut upload => panic!("early result {result:?}"),
            _ = sleep(Duration::from_secs(5)) => panic!("upload did not start"),
        }
        let mut queued = [ordinary.1 / 2, ordinary.1 / 2 - size]
            .map(|n| client.channel.call(opening("/Build", n)));
        for call in &mut queued {
            assert!(futures_util::poll!(call).is_pending());
        }
        let begin = std::time::Instant::now();
        let mut check = client.channel.call(opening("/CheckHealth", 0));
        let mut reconcile = client.channel.call(opening("/ReconcileData", 64));
        assert!(futures_util::poll!(&mut check).is_pending());
        assert!(futures_util::poll!(&mut reconcile).is_pending());
        sleep(Duration::from_millis(250)).await;
        let used = target.available(false);
        let reserved = target.available(true);
        assert_eq!(used, (ordinary.0 - 3, 0));
        assert_eq!(reserved, (control.0 - 2, control.1 - 64));
        let peak = rss_kib();
        drop(queued);
        assert_eq!(target.available(false), (ordinary.0 - 1, ordinary.1 - size));
        peer.resume.notify_one();
        let (reply, h, c) = timeout(Duration::from_secs(5), async {
            tokio::join!(
                upload,
                async {
                    check.await.unwrap();
                    begin.elapsed().as_micros()
                },
                async {
                    reconcile.await.unwrap();
                    begin.elapsed().as_micros()
                },
            )
        })
        .await
        .unwrap();
        reply.unwrap();
        health.push(h);
        cleanup.push(c);
        assert_eq!(target.available(false), ordinary);
        assert_eq!(target.available(true), control);
        eprintln!(
            "round={round} retained_bytes={} ordinary_slots={} control_slots={} health_us={h} reconcile_us={c} loaded_kib={peak} recovered_kib={}",
            ordinary.1 - used.1 + control.1 - reserved.1,
            ordinary.0 - used.0,
            control.0 - reserved.0,
            rss_kib()
        );
    }
    assert_eq!(peer.proofs.load(Ordering::Relaxed), 3);
    health.sort_unstable();
    cleanup.sort_unstable();
    eprintln!(
        "elapsed={:?} health_p95_us={} reconcile_p95_us={}",
        started.elapsed(),
        health[113],
        cleanup[113]
    );
}

#[tokio::test]
async fn idle_health_yields_the_last_stream_to_inventory() {
    use citadel_platforms::PlatformHealthPort;
    let peer = Arc::new(Peer::default());
    let (client, _server) = fixture(peer.clone(), Duration::from_secs(2)).await;
    let cancel = CancellationToken::new();
    client.probe(&cancel).await.unwrap();
    client.probe(&cancel).await.unwrap();
    client.platform_info(&cancel).await.unwrap();
    client.probe(&cancel).await.unwrap();
    // Queue inventory while a reused probe owns the cache lock.
    let (probe, inventory) =
        tokio::join!(biased; client.probe(&cancel), client.platform_info(&cancel));
    probe.unwrap();
    inventory.unwrap();
    assert_eq!(peer.proofs.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn consumed_response_returns_capacity_before_its_handle_is_dropped() {
    let (mut client, _server) = fixture(Default::default(), Duration::from_secs(2)).await;
    let mut response = client.channel.call(opening("/Finished", 0)).await.unwrap();
    while let Some(frame) = response.body_mut().frame().await {
        frame.unwrap();
    }
    client
        .platform_info(&CancellationToken::new())
        .await
        .unwrap();
    drop(response);
}

#[tokio::test]
async fn only_a_transport_cancelled_read_can_retry_after_disconnect() {
    let (client, _peer) = tokio::io::duplex(8192);
    let (mut sender, driver) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(client))
            .await
            .unwrap();
    drop(driver);
    let cause = sender
        .send_request(opening("/Inventory", 0))
        .await
        .unwrap_err();
    assert!(cause.is_canceled());
    let status = tonic::Status::from_error(Box::new(cause));
    assert!(!super::normalize_status(status.clone()).retryable);
    super::session::RETRY_DEADLINE
        .scope(Instant::now() + Duration::from_secs(2), async {
            let remote = tonic::Status::cancelled(status.message());
            assert!(!super::normalize_status(remote).retryable);
            let error = super::normalize_status(status);
            assert!(error.retryable);
            assert_eq!(error.kind, RuntimeErrorKind::Unavailable);
        })
        .await;
}

async fn advance_to_renewal() {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(571)).await;
    tokio::time::resume();
}

async fn wait_for_release(released: impl Fn() -> bool) {
    timeout(Duration::from_secs(2), async {
        while !released() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("retired Direct generation still owns transport resources");
}

#[tokio::test]
async fn inventory_renewal_releases_idle_health_without_another_probe() {
    use citadel_platforms::PlatformHealthPort;
    let (client, _server) = fixture(Default::default(), Duration::from_secs(3)).await;
    let Channel::Bound(target) = &client.channel else {
        unreachable!()
    };
    let stop = CancellationToken::new();
    client.probe(&stop).await.unwrap();
    let released = target.release_check().await;
    advance_to_renewal().await;
    client.platform_info(&stop).await.unwrap();
    wait_for_release(released).await;
    client.probe(&stop).await.unwrap();
}

#[tokio::test]
async fn repeated_renewal_releases_drivers_tasks_and_opening_budgets() {
    use citadel_platforms::PlatformHealthPort;
    let metrics = tokio::runtime::Handle::current().metrics();
    let baseline = metrics.num_alive_tasks();
    let peer = Arc::new(Peer::default());
    let (client, server) = fixture(peer.clone(), Duration::from_secs(3)).await;
    let Channel::Bound(target) = &client.channel else {
        unreachable!()
    };
    let ordinary = target.available(false);
    let control = target.available(true);
    let stop = CancellationToken::new();
    client.probe(&stop).await.unwrap();
    let active = metrics.num_alive_tasks();
    for cycle in 1..=100 {
        let released = target.release_check().await;
        advance_to_renewal().await;
        client.probe(&stop).await.unwrap();
        client.probe(&stop).await.unwrap();
        wait_for_release(|| released() && metrics.num_alive_tasks() <= active).await;
        assert_eq!(peer.proofs.load(Ordering::Relaxed), cycle + 1);
        assert_eq!(target.available(false), ordinary);
        assert_eq!(target.available(true), control);
    }
    let released = target.release_check().await;
    drop(client);
    // The test listener remains alive to observe client-initiated teardown.
    wait_for_release(|| released() && metrics.num_alive_tasks() == baseline + 1).await;
    drop(server);
    wait_for_release(|| metrics.num_alive_tasks() == baseline).await;
}
