//! A bound sender belongs to exactly one physical TLS connection. Hyper never
//! reconnects it. Only a subsequent operation may establish a new generation.
use super::{AgentRequestSigner, RuntimeCapabilityError, invalid_address};
use citadel_agent_auth::{SIGNATURE_LEN, acceptance, direct_session};
use futures_util::{
    FutureExt,
    future::{BoxFuture, WeakShared},
};
use http_body_util::BodyExt;
use hyper::{Request, Response, Uri, body::Body as _, client::conn::http2};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use std::sync::atomic::Ordering;
use std::{
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    sync::{Mutex, OwnedSemaphorePermit, Semaphore},
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use tonic::{body::Body, transport::Channel as Signed};
use tower::Service;
type Failure = Box<dyn std::error::Error + Send + Sync>;
type Sender = http2::SendRequest<Body>;

pub(super) fn connect_error(error: Failure) -> RuntimeCapabilityError {
    if let Some(status) = error.downcast_ref::<tonic::Status>() {
        return super::normalize_status(status.clone());
    }
    if let Some(cause) = error.downcast_ref::<RuntimeCapabilityError>() {
        return RuntimeCapabilityError::new(cause.kind, cause.message.clone(), cause.retryable);
    }
    RuntimeCapabilityError::new(
        citadel_platforms::RuntimeErrorKind::Unavailable,
        format!("failed to connect to the Agent: {error}"),
        true,
    )
}

pub(super) fn jitter(base: Duration) -> Duration {
    let mut random = [0; 1];
    let _ = getrandom::fill(&mut random);
    base + base * u32::from(random[0]) / 1024
}

#[derive(Clone, Copy)]
pub(super) struct RequestSize(pub(super) usize);

#[derive(Clone)]
pub(super) struct Generation {
    streams: std::sync::Weak<Streams>,
    renew: Instant,
    ended: CancellationToken,
}
impl Generation {
    pub(super) fn health_cached(&self, cache: &Arc<super::health::Cache>) {
        if let Some(streams) = self.streams.upgrade() {
            streams.health.get_or_init(|| Arc::downgrade(cache));
            // Renewal can race the probe returning its stream to the cache.
            if self.stale() {
                streams.release_idle_health();
            }
            // A waiter may have arrived while the probe still held the lock.
            streams.available.notify_waiters();
        }
    }

    pub fn stale(&self) -> bool {
        self.ended.is_cancelled() || self.renew <= Instant::now()
    }
}

type Attempt = BoxFuture<'static, Result<Session, tonic::Status>>;

#[derive(Default)]
struct Dial {
    pending: Option<WeakShared<Attempt>>,
    session: Option<Session>,
    failure: Option<(Instant, CancellationToken, CancellationToken, tonic::Status)>,
}

#[derive(Clone, Copy)]
pub(super) struct Deadline(Instant);

// Tonic constructs a fresh request on every attempt. Keep the outer read
// deadline scoped to polling its future, including after retry backoff.
tokio::task_local! {
    pub(super) static RETRY_DEADLINE: Instant;
}

fn expired() -> tonic::Status {
    tonic::Status::deadline_exceeded("Direct RPC deadline elapsed")
}

// Hyper cancels queued requests when their connection disappears. Tonic
// also uses Cancelled for timeouts, so require the local transport cause
// and the explicit read-retry scope before scheduling another attempt.
pub(super) fn disconnected_read(status: &tonic::Status) -> bool {
    if RETRY_DEADLINE.try_with(|_| ()).is_err() {
        return false;
    }
    let mut cause = std::error::Error::source(status);
    while let Some(error) = cause {
        if let Some(transport) = error.downcast_ref::<hyper::Error>() {
            return transport.is_canceled();
        }
        cause = error.source();
    }
    false
}

impl Deadline {
    pub(super) fn set<T>(request: &mut tonic::Request<T>, timeout: Duration) {
        let now = Instant::now();
        if let Some(at) = now.checked_add(timeout) {
            let at = RETRY_DEADLINE
                .try_with(|outer| at.min(*outer))
                .unwrap_or(at);
            request.extensions_mut().insert(Self(at));
        }
    }

    fn forward(self, req: &mut Request<Body>) -> Result<(), tonic::Status> {
        let remaining = self
            .0
            .checked_duration_since(Instant::now())
            .filter(|t| !t.is_zero())
            .ok_or_else(expired)?;
        let mut timeout = tonic::Request::new(());
        timeout.set_timeout(remaining);
        let headers = timeout.into_parts().0.into_headers();
        req.headers_mut()
            .insert("grpc-timeout", headers["grpc-timeout"].clone());
        Ok(())
    }
}

const CONTROL_SLOTS: usize = 4;
const ORDINARY_SLOTS: usize = 60;
const CONTROL_BYTES: usize = 64 * 1024;
const ORDINARY_BYTES: usize = 2 * super::MAX_GRPC_MESSAGE_BYTES - CONTROL_BYTES;

struct Openings {
    slots: Arc<Semaphore>,
    bytes: Arc<Semaphore>,
}

impl Openings {
    fn new(slots: usize, bytes: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(slots)),
            bytes: Arc::new(Semaphore::new(bytes)),
        }
    }

    fn admit(&self, req: &mut Request<Body>) -> Result<Pending, tonic::Status> {
        let busy = |_| tonic::Status::resource_exhausted("Direct session queue full");
        let size = req
            .extensions()
            .get::<RequestSize>()
            .ok_or_else(|| tonic::Status::internal("Missing Direct opening size"))?
            .0;
        let slot = self.slots.clone().try_acquire_owned().map_err(busy)?;
        let bytes = self
            .bytes
            .clone()
            .try_acquire_many_owned(u32::try_from(size).unwrap_or(u32::MAX))
            .map_err(busy)?;
        // The caller owns its target slot. A dispatched wrapper owns a
        // connection-local stream reservation until Hyper consumes or drops
        // it, so cancellation cannot fill an unbounded dispatcher queue.
        let body = std::mem::take(req.body_mut());
        let admission = Arc::new(Admission {
            stream: Default::default(),
            queued: std::sync::Mutex::new(Some((body, bytes))),
        });
        let pending = Pending {
            admission: admission.clone(),
            _slot: slot,
        };
        let frames = async_stream::stream! {
            let Some((mut body, bytes)) = admission.take() else {
                yield Err(tonic::Status::cancelled("Direct opening cancelled"));
                return;
            };
            // Tonic emits the complete opening protobuf in its first DATA
            // frame. Charge its allocation through the last HTTP/2 slice.
            let mut opening = Some((admission, bytes));
            while let Some(frame) = body.frame().await {
                yield frame.map(|frame| frame.map_data(|data| match opening.take() {
                    Some(permits) => bytes::Bytes::from_owner(Opening { data, _permits: permits }),
                    None => data,
                }));
            }
        };
        *req.body_mut() = Body::new(http_body_util::StreamBody::new(frames));
        Ok(pending)
    }
}

struct Admission {
    stream: std::sync::OnceLock<(Arc<StreamLease>, OwnedSemaphorePermit)>,
    queued: std::sync::Mutex<Option<(Body, OwnedSemaphorePermit)>>,
}

impl Admission {
    fn take(&self) -> Option<(Body, OwnedSemaphorePermit)> {
        self.queued
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

struct Pending {
    admission: Arc<Admission>,
    _slot: OwnedSemaphorePermit,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.admission.take();
    }
}

struct Opening {
    data: bytes::Bytes,
    _permits: (Arc<Admission>, OwnedSemaphorePermit),
}

impl AsRef<[u8]> for Opening {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}

#[derive(Clone)]
pub(super) struct SignedLease {
    // All endpoints for this target share the policy, but replacing one
    // endpoint must not revoke the channel created for its successor.
    _policy: Arc<CancellationToken>,
    endpoint: CancellationToken,
}
impl SignedLease {
    async fn cancelled(&self) {
        self.endpoint.cancelled().await;
    }
    fn new(policy: Arc<CancellationToken>) -> Self {
        Self {
            endpoint: policy.child_token(),
            _policy: policy,
        }
    }
}

#[derive(Clone)]
pub(super) enum Channel {
    Signed(Signed, SignedLease),
    Bound(Arc<Target>),
}
pub(super) struct Target {
    retired: CancellationToken,
    origin: Uri,
    tls: Arc<rustls::ClientConfig>,
    pin: super::enrollment::Pin,
    signer: AgentRequestSigner,
    current: Mutex<Dial>,
    control: Openings,
    pending: Openings,
    timeout: Duration,
}
// Hyper drives HTTP/2 socket I/O and streaming request bodies on its executor.
// Dropping the outer connection future alone leaves those tasks running.
#[derive(Clone)]
struct SessionExecutor {
    retired: CancellationToken,
    lifetime: CancellationToken,
    enrollment: CancellationToken,
    revoked: CancellationToken,
}

impl<F> hyper::rt::Executor<F> for SessionExecutor
where
    F: Future<Output = ()> + Send + 'static,
{
    fn execute(&self, task: F) {
        let session = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                biased;
                () = session.lifetime.cancelled() => {},
                () = session.retired.cancelled() => {},
                () = session.enrollment.cancelled() => {},
                () = session.revoked.cancelled() => {},
                () = task => {},
            }
        });
    }
}

// Hyper's ready() only checks whether its sender is closed. Keep waiters
// outside Hyper until the peer has stream capacity on this exact connection.
struct Streams {
    health: std::sync::OnceLock<std::sync::Weak<super::health::Cache>>,
    // Limit dispatcher tombstones even if the peer advertises no stream limit.
    dispatch: Arc<Semaphore>,
    control: Arc<Semaphore>,
    available: tokio::sync::Notify,
    counts: std::sync::Mutex<StreamCounts>,
}
struct StreamCounts {
    limit: usize,
    active: usize,
}
struct StreamLease(Arc<Streams>);

impl Streams {
    fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            health: Default::default(),
            dispatch: Arc::new(Semaphore::new(ORDINARY_SLOTS)),
            control: Arc::new(Semaphore::new(CONTROL_SLOTS)),
            available: Default::default(),
            counts: std::sync::Mutex::new(StreamCounts { limit, active: 0 }),
        })
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, StreamCounts> {
        self.counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // A probe holds the cache lock while in use. Never wait for it here:
    // it may itself be waiting for the dial lock or for a stream.
    fn release_idle_health(self: &Arc<Self>) -> bool {
        if let Some(cache) = self.health.get().and_then(std::sync::Weak::upgrade)
            && let Ok(mut idle) = cache.try_lock()
            && let Some(generation) = idle.as_ref().and_then(|s| s.generation.as_ref())
            && generation.streams.ptr_eq(&Arc::downgrade(self))
        {
            idle.take();
            return true;
        }
        false
    }

    async fn acquire(self: &Arc<Self>) -> Arc<StreamLease> {
        loop {
            let notified = self.available.notified();
            {
                let mut counts = self.counts();
                if counts.active < counts.limit {
                    counts.active += 1;
                    return Arc::new(StreamLease(self.clone()));
                }
            }
            if !self.release_idle_health() {
                notified.await;
            }
        }
    }
}

impl Drop for StreamLease {
    fn drop(&mut self) {
        self.0.counts().active -= 1;
        self.0.available.notify_waiters();
    }
}

struct Connection {
    _lifetime: tokio_util::sync::DropGuard,
    _driver: tokio_util::task::AbortOnDropHandle<()>,
}

#[derive(Clone)]
struct Session {
    streams: Arc<Streams>,
    driver: Arc<Connection>,
    enrollment: CancellationToken,
    sender: Sender,
    generation: Generation,
    revoked: CancellationToken,
}

impl super::AgentClient {
    // A signed build attempt retains its original executor for reconciliation.
    // Replacing a registered address must never move that attempt to a new host.
    pub(crate) fn release_pool_address(&self) {
        if let Channel::Bound(target) = &self.channel {
            target.retired.cancel();
        }
    }

    // Configuration changes retire stale clones and their active streams.
    pub(crate) fn retire_direct_session(&self) {
        match &self.channel {
            Channel::Bound(target) => target.retired.cancel(),
            Channel::Signed(_, lease) => lease.endpoint.cancel(),
        }
    }
}
// Scoped to one target_batch closure on one client. Only the immutable
// verifier and protocol settings are shared. Each dial supplies its own
// server name, and resumption is disabled even between identical addresses.
#[derive(Default)]
pub(super) struct TrustBatch {
    native: std::sync::OnceLock<rustls::RootCertStore>,
    bound: std::sync::OnceLock<Result<Arc<rustls::ClientConfig>, &'static str>>,
}

fn bound_tls(
    ca: Option<&[u8]>,
    batch: Option<&std::sync::OnceLock<rustls::RootCertStore>>,
) -> Result<Arc<rustls::ClientConfig>, &'static str> {
    let mut roots = batch
        .map(|b| b.get_or_init(super::native_trust).clone())
        .unwrap_or_else(super::native_trust);
    if roots.is_empty() {
        return Err("No native TLS trust roots");
    }
    if let Some(ca) = ca {
        let invalid = || "Invalid Direct Agent CA";
        let mut certs = CertificateDer::pem_slice_iter(ca).peekable();
        if certs.peek().is_none() {
            return Err(invalid());
        }
        for cert in certs {
            roots
                .add(cert.map_err(|_| invalid())?)
                .map_err(|_| invalid())?;
        }
    }
    let provider =
        citadel_tls::ensure_provider().map_err(|_| "Direct Agent TLS provider unavailable")?;
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| "Invalid Direct Agent TLS provider")?
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec()];
    tls.resumption = rustls::client::Resumption::disabled();
    Ok(Arc::new(tls))
}

impl Channel {
    pub(super) fn retired(&self) -> bool {
        match self {
            Self::Bound(t) => t.retired.is_cancelled() || t.pin.retired.is_cancelled(),
            Self::Signed(_, lease) => lease.endpoint.is_cancelled(),
        }
    }

    pub(super) fn lazy(
        address: &str,
        signer: &AgentRequestSigner,
        ca: Option<&[u8]>,
        timeout: Duration,
        batch: Option<&TrustBatch>,
    ) -> Result<Self, RuntimeCapabilityError> {
        let pin = match signer.lease() {
            Err(pin) => pin,
            Ok(lease) => {
                return Ok(Self::Signed(
                    super::agent_endpoint_with_roots(
                        address,
                        timeout,
                        ca,
                        batch.map(|t| &t.native),
                    )?
                    .connect_lazy(),
                    SignedLease::new(lease),
                ));
            }
        };
        let origin = address
            .parse::<Uri>()
            .map_err(|_| invalid_address("Invalid Direct origin"))?;
        if origin.scheme_str() != Some("https") {
            return Err(invalid_address("Bound Direct sessions require HTTPS"));
        }
        let tls = match batch {
            Some(trust) => trust
                .bound
                .get_or_init(|| bound_tls(ca, Some(&trust.native)))
                .clone(),
            None => bound_tls(ca, None),
        }
        .map_err(invalid_address)?;
        Ok(Self::Bound(Arc::new(Target {
            retired: CancellationToken::new(),
            origin,
            tls,
            pin,
            signer: signer.clone(),
            current: Mutex::default(),
            control: Openings::new(CONTROL_SLOTS, CONTROL_BYTES),
            pending: Openings::new(ORDINARY_SLOTS, ORDINARY_BYTES),
            timeout,
        })))
    }
    pub(super) async fn connect(
        address: &str,
        signer: &AgentRequestSigner,
        ca: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Self, Failure> {
        if let Ok(lease) = signer.lease() {
            return Ok(Self::Signed(
                super::agent_endpoint(address, timeout, ca)?
                    .connect()
                    .await?,
                SignedLease::new(lease),
            ));
        }
        let channel = Self::lazy(address, signer, ca, timeout, None)?;
        if let Self::Bound(target) = &channel {
            target.sender().await?;
        }
        Ok(channel)
    }
}
impl Service<Request<Body>> for Channel {
    type Response = Response<Body>;
    type Error = Failure;
    type Future = futures_util::future::BoxFuture<'static, Result<Self::Response, Failure>>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        match self {
            Self::Signed(channel, _) => channel.poll_ready(cx).map_err(Into::into),
            Self::Bound(_) => Poll::Ready(Ok(())),
        }
    }
    fn call(&mut self, mut req: Request<Body>) -> Self::Future {
        match self {
            Self::Signed(channel, lease) => {
                let lease = lease.clone();
                if lease.endpoint.is_cancelled() || !req.headers().contains_key("x-signature-bin") {
                    return Box::pin(async {
                        Err(tonic::Status::unauthenticated("Direct policy changed").into())
                    });
                }
                let response = channel.call(req);
                Box::pin(async move {
                    let response = tokio::select! {
                        biased;
                        () = lease.cancelled() => return Err(tonic::Status::unauthenticated("Direct policy changed").into()),
                        result = response => result?,
                    };
                    Ok(response.map(move |mut body| {
                        let frames = async_stream::stream! {
                            loop {
                                tokio::select! {
                                    biased;
                                    () = lease.cancelled() => {
                                        yield Err(tonic::Status::unauthenticated("Direct policy changed"));
                                        break;
                                    },
                                    frame = body.frame() => match frame {
                                        Some(frame) => yield frame,
                                        None => break,
                                    }
                                }
                            }
                        };
                        Body::new(http_body_util::StreamBody::new(frames))
                    }))
                })
            }
            Self::Bound(target) => {
                let target = target.clone();
                let deadline = req.extensions().get::<Deadline>().copied();
                Box::pin(async move {
                    let send = async move {
                        let control = matches!(
                            req.uri().path().rsplit('/').next(),
                            Some(
                                "StreamHealth"
                                    | "CheckHealth"
                                    | "ReconcileBuild"
                                    | "ReconcileData"
                                    | "CheckBuildHost"
                            )
                        );
                        let queue = if control {
                            &target.control
                        } else {
                            &target.pending
                        };
                        let slot = queue.admit(&mut req)?;
                        let mut parts = req.uri().clone().into_parts();
                        parts.scheme = target.origin.scheme().cloned();
                        parts.authority = target.origin.authority().cloned();
                        *req.uri_mut() = Uri::from_parts(parts)?;
                        let mut session =
                            tokio::time::timeout(target.timeout, target.sender()).await??;
                        let stream = tokio::select! {
                            biased;
                            () = session.generation.ended.cancelled() => return Err(tonic::Status::unavailable("Direct connection closed").into()),
                            () = tokio::time::sleep_until(session.generation.renew) => return Err(tonic::Status::unavailable("Direct session needs renewal").into()),
                            permit = session.streams.acquire() => permit,
                        };
                        session.sender.ready().await?;
                        if target.retired.is_cancelled()
                            || target.pin.retired.is_cancelled()
                            || session.generation.stale()
                            || session.revoked.is_cancelled()
                            || session.enrollment.is_cancelled()
                        {
                            return Err(tonic::Status::unauthenticated(
                                "Direct session expired or revoked",
                            )
                            .into());
                        }
                        let dispatch = if control {
                            &session.streams.control
                        } else {
                            &session.streams.dispatch
                        };
                        let permit = dispatch.clone().try_acquire_owned().map_err(|_| {
                            tonic::Status::resource_exhausted("Direct dispatcher full")
                        })?;
                        slot.admission
                            .stream
                            .get_or_init(|| (stream.clone(), permit));
                        if let Some(deadline) = deadline {
                            deadline.forward(&mut req)?;
                        }
                        let mut response = session.sender.send_request(req).await?;
                        drop(slot);
                        response.extensions_mut().insert(session.generation);
                        Ok::<_, Failure>(
                            response
                                .map(|body| response_body(body, session.driver, stream, deadline)),
                        )
                    };
                    match deadline {
                        Some(Deadline(at)) => tokio::time::timeout_at(at, send)
                            .await
                            .map_err(|_| expired())?,
                        None => send.await,
                    }
                })
            }
        }
    }
}
// A caller may retain a completed body. Release the HTTP/2 reservation
// and draining driver on the terminal frame, error, deadline or cancellation.
fn response_body(
    body: hyper::body::Incoming,
    driver: Arc<Connection>,
    stream: Arc<StreamLease>,
    deadline: Option<Deadline>,
) -> Body {
    if body.is_end_stream() {
        return Body::empty();
    }
    let mut active = Some((body, driver, stream));
    let mut timer = deadline.map(|Deadline(at)| Box::pin(tokio::time::sleep_until(at)));
    let frames = futures_util::stream::poll_fn(move |cx| {
        let Some((body, _, _)) = active.as_mut() else {
            return Poll::Ready(None);
        };
        if timer
            .as_mut()
            .is_some_and(|timer| timer.as_mut().poll(cx).is_ready())
        {
            active.take();
            return Poll::Ready(Some(Err(expired())));
        }
        let frame = std::task::ready!(std::pin::Pin::new(&mut *body).poll_frame(cx));
        if !matches!(frame, Some(Ok(_))) || body.is_end_stream() {
            active.take();
        }
        Poll::Ready(frame.map(|item| item.map_err(|e| tonic::Status::from_error(Box::new(e)))))
    });
    Body::new(http_body_util::StreamBody::new(frames))
}

impl Target {
    async fn sender(self: &Arc<Self>) -> Result<Session, tonic::Status> {
        let mut current = self.current.lock().await;
        if self.retired.is_cancelled() || self.pin.retired.is_cancelled() {
            return Err(tonic::Status::unauthenticated("Direct target retired"));
        }
        if let Some(s) = current.session.as_ref()
            && !s.generation.stale()
            && !s.revoked.is_cancelled()
            && !s.enrollment.is_cancelled()
            && !s.sender.is_closed()
        {
            return Ok(s.clone());
        }
        if let Some(old) = current.session.take() {
            old.generation.ended.cancel();
            // An inventory call may renew long before the next health probe.
            // Only live responses should keep the retired connection draining.
            old.streams.release_idle_health();
        }
        if let Some((until, pin, signer, status)) = &current.failure
            && *until > Instant::now()
            && !pin.is_cancelled()
            && !signer.is_cancelled()
        {
            return Err(status.clone());
        }
        current.failure = None;
        // Waiters drive one physical attempt. Cancelling one caller leaves
        // the others connected. The last waiter drops the socket and timer.
        let attempt = match current.pending.as_ref().and_then(WeakShared::upgrade) {
            Some(attempt) => attempt,
            None => {
                let attempt = self.clone().dial().boxed().shared();
                current.pending = attempt.downgrade();
                attempt
            }
        };
        drop(current);
        attempt.await
    }

    async fn dial(self: Arc<Self>) -> Result<Session, tonic::Status> {
        let enrollment = self.pin.key.borrow().1.clone();
        let revoked = self.signer.revocation.borrow().clone();
        let result = tokio::select! {
            biased;
            () = self.retired.cancelled() => Err(tonic::Status::unauthenticated("Direct target retired").into()),
            () = enrollment.cancelled() => Err(tonic::Status::unauthenticated("Direct enrollment changed").into()),
            () = revoked.cancelled() => Err(tonic::Status::unauthenticated("Direct signing key changed").into()),
            result = tokio::time::timeout(Duration::from_secs(10), self.open()) => result.unwrap_or_else(|_| Err(tonic::Status::deadline_exceeded("Direct handshake timed out").into())),
        };
        let mut current = self.current.lock().await;
        current.pending = None;
        match result {
            Ok(session) => {
                current.session = Some(session.clone());
                Ok(session)
            }
            Err(error) => {
                self.pin.evidence.failures.fetch_add(1, Ordering::Relaxed);
                let status = error
                    .downcast_ref::<tonic::Status>()
                    .cloned()
                    .unwrap_or_else(|| {
                        tonic::Status::unavailable(format!("Direct handshake failed: {error}"))
                    });
                current.failure = Some((
                    Instant::now() + jitter(Duration::from_millis(150)),
                    enrollment,
                    revoked,
                    status.clone(),
                ));
                Err(status)
            }
        }
    }
    async fn open(&self) -> Result<Session, Failure> {
        let (pin, enrollment) = self.pin.key.borrow().clone();
        let pin =
            pin.ok_or_else(|| tonic::Status::unauthenticated("Direct Agent enrollment revoked"))?;
        let (key, revoked) = {
            let key = self
                .signer
                .key
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (key.clone(), self.signer.revocation.borrow().clone())
        };
        let host = self
            .origin
            .host()
            .ok_or("Missing Agent host")?
            .trim_matches(['[', ']']);
        let tcp =
            tokio::net::TcpStream::connect((host, self.origin.port_u16().unwrap_or(443))).await?;
        tcp.set_nodelay(true)?;
        let stream = tokio_rustls::TlsConnector::from(self.tls.clone())
            .connect(ServerName::try_from(host.to_owned())?, tcp)
            .await?;
        let (_, tls) = stream.get_ref();
        if tls.protocol_version() != Some(rustls::ProtocolVersion::TLSv1_3)
            || tls.alpn_protocol() != Some(b"h2")
            || tls.negotiated_key_exchange_group().map(|g| g.name())
                != Some(rustls::NamedGroup::X25519MLKEM768)
            || tls.handshake_kind() == Some(rustls::HandshakeKind::Resumed)
        {
            return Err(tonic::Status::unauthenticated("Ineligible Direct TLS transport").into());
        }
        let binding =
            tls.export_keying_material([0; 32], b"EXPORTER-Channel-Binding", Some(&[]))?;
        let executor = SessionExecutor {
            retired: self.retired.clone(),
            lifetime: CancellationToken::new(),
            enrollment: enrollment.clone(),
            revoked: revoked.clone(),
        };
        let lifetime = executor.lifetime.clone().drop_guard();
        let (mut sender, driver) = http2::handshake(executor, TokioIo::new(stream)).await?;
        let renew = Instant::now() + Duration::from_secs(570);
        let mut driver = Box::pin(driver);
        let origin = &self.origin;
        {
            let proof = async {
                let nonce = post(&mut sender, origin, "challenge", vec![]).await?;
                let opening = direct_session(
                    &self.signer.session_audience,
                    nonce.as_ref().try_into()?,
                    &binding,
                );
                let signature = key.sign(&opening)?;
                let expected = acceptance(&opening, &signature);
                let reply = post(&mut sender, origin, "proof", signature).await?;
                pin.verify(&expected, &reply)
                    .map_err(|_| tonic::Status::unauthenticated("Invalid Direct Agent identity"))?;
                Ok::<(), Failure>(())
            };
            tokio::pin!(proof);

            tokio::select! {
                () = enrollment.cancelled() => return Err("Direct Agent revoked".into()),
                () = revoked.cancelled() => return Err("Direct key rotated".into()),
                _ = &mut driver => return Err("Direct connection closed during authentication".into()),
                result = &mut proof => result?,
            }
        }
        let stop = revoked.clone();
        let removed = enrollment.clone();
        // Once the last sender is dropped Hyper drains outstanding streams. Key
        // replacement interrupts even a retired connection still draining.
        if self.retired.is_cancelled() || removed.is_cancelled() || stop.is_cancelled() {
            return Err(tonic::Status::unauthenticated(
                "Direct credentials changed during authentication",
            )
            .into());
        }
        let retired = self.retired.clone();
        let mut limit = driver.current_max_send_streams();
        let streams = Streams::new(limit);
        let generation = Generation {
            streams: Arc::downgrade(&streams),
            renew,
            ended: CancellationToken::new(),
        };
        let active = self.pin.evidence.connected(
            generation.clone(),
            [retired.clone(), removed.clone(), stop.clone()],
        );
        let ended = generation.ended.clone().drop_guard();
        let capacity = streams.clone();
        let driver = std::future::poll_fn(move |cx| {
            let result = driver.as_mut().poll(cx);
            let current = driver.current_max_send_streams();
            if current != limit {
                capacity.counts().limit = current;
                limit = current;
                capacity.available.notify_waiters();
            }
            result
        });
        let driver = tokio::spawn(async move {
            let _ended = ended;
            let _active = active;
            tokio::select! {
                biased;
                () = retired.cancelled() => {},
                () = removed.cancelled() => {},
                () = stop.cancelled() => {},
                _ = driver => {},
            }
        });
        Ok(Session {
            streams,
            driver: Arc::new(Connection {
                _lifetime: lifetime,
                _driver: tokio_util::task::AbortOnDropHandle::new(driver),
            }),
            sender,
            enrollment,
            generation,
            revoked,
        })
    }
}
// A local marker distinguishes pre-dispatch proof admission from overload
// returned after a gRPC operation reached the Agent.
#[derive(Debug, thiserror::Error)]
#[error("Direct handshake capacity exhausted")]
pub(super) struct HandshakeBusy;

async fn post(
    sender: &mut Sender,
    origin: &Uri,
    path: &str,
    data: Vec<u8>,
) -> Result<bytes::Bytes, Failure> {
    let request = Request::post(format!(
        "https://{}/{path}",
        origin.authority().ok_or("Missing authority")?
    ))
    .body(Body::new(http_body_util::Full::new(bytes::Bytes::from(
        data,
    ))))?;
    sender.ready().await?;
    let reply = sender.send_request(request).await?;
    if !reply.status().is_success() {
        let status = match reply.status() {
            hyper::StatusCode::TOO_MANY_REQUESTS => {
                let mut status = tonic::Status::resource_exhausted(HandshakeBusy.to_string());
                status.set_source(Arc::new(HandshakeBusy));
                status
            }
            code if code.is_server_error() => {
                tonic::Status::unavailable("Direct handshake unavailable")
            }
            _ => tonic::Status::unauthenticated("Direct authentication rejected"),
        };
        return Err(status.into());
    }
    Ok(
        http_body_util::Limited::new(reply.into_body(), SIGNATURE_LEN)
            .collect()
            .await?
            .to_bytes(),
    )
}

#[cfg(test)]
impl Target {
    // Observe the driver and its stream/dispatcher leases without keeping
    // the connection or its tasks alive.
    pub(super) async fn release_check(&self) -> impl Fn() -> bool + use<> {
        let current = self.current.lock().await;
        let session = current.session.as_ref().unwrap();
        let driver = Arc::downgrade(&session.driver);
        let streams = Arc::downgrade(&session.streams);
        move || driver.strong_count() == 0 && streams.strong_count() == 0
    }

    pub(super) fn available(&self, control: bool) -> (usize, usize) {
        let queue = if control {
            &self.control
        } else {
            &self.pending
        };
        (
            queue.slots.available_permits(),
            queue.bytes.available_permits(),
        )
    }
}

#[tokio::test(start_paused = true)]
async fn retry_budget_is_absolute_and_expiry_prevents_dispatch() {
    let deadline = Instant::now() + Duration::from_secs(5);
    RETRY_DEADLINE
        .scope(deadline, async {
            tokio::time::advance(Duration::from_secs(2)).await;
            let mut retry = tonic::Request::new(());
            Deadline::set(&mut retry, Duration::from_secs(5));
            let retry = *retry.extensions().get::<Deadline>().unwrap();
            let mut req = Request::new(Body::empty());
            retry.forward(&mut req).unwrap();
            assert_eq!(req.headers()["grpc-timeout"], "3000000u");
            tokio::time::advance(Duration::from_secs(3)).await;
            assert_eq!(
                retry.forward(&mut req).unwrap_err().code(),
                tonic::Code::DeadlineExceeded
            );
        })
        .await;
}

#[tokio::test]
async fn registration_shares_only_the_bound_tls_configuration_within_a_batch() {
    citadel_tls::ensure_provider().unwrap();
    let platform = uuid::Uuid::now_v7();
    let pool = uuid::Uuid::now_v7();
    let pin = AgentRequestSigner::from_bytes(&[8; 32])
        .unwrap()
        .public_key_base64();
    let signer = AgentRequestSigner::from_bytes(&[9; 32])
        .unwrap()
        .with_enrollments(&format!("{platform}={pin}\nBuildAgentPool/{pool}={pin}"))
        .unwrap();
    let base = super::AgentClient::lazy("https://localhost", signer, Duration::from_secs(3), false)
        .unwrap();
    let batch = base.target_batch();
    let select = |id, pool| citadel_platforms::management::DirectTarget { id, pool };
    let address = "https://localhost:9000";
    let Channel::Bound(a) = batch(address, select(platform, false)).unwrap().channel else {
        panic!()
    };
    let Channel::Bound(b) = batch(address, select(pool, true)).unwrap().channel else {
        panic!()
    };
    assert!(Arc::ptr_eq(&a.tls, &b.tls));
    assert_ne!(a.signer.session_audience, b.signer.session_audience);
    assert!(!Arc::ptr_eq(&a, &b));
    let Channel::Bound(next) = base.target_batch()(address, select(platform, false))
        .unwrap()
        .channel
    else {
        panic!()
    };
    assert!(!Arc::ptr_eq(&a.tls, &next.tls));
}
