use axum::{Extension, Router, body::Bytes, extract::Request};
use axum_server::{
    accept::{Accept, NoDelayAcceptor},
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
use citadel_agent_auth::{SigningKey, VerifyingKey, acceptance, direct_session};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::net::TcpStream;
use tower::Layer;
const LABEL: &[u8] = b"EXPORTER-Channel-Binding";
#[derive(Clone)]
struct Policy {
    audience: [u8; 32],
    permits: Arc<tokio::sync::Semaphore>,
    #[cfg(test)]
    count: Arc<std::sync::atomic::AtomicUsize>,
}
impl Policy {
    fn new(id: &str) -> Self {
        Self {
            audience: Sha256::digest(id).into(),
            permits: Arc::new(tokio::sync::Semaphore::new(8)),
            #[cfg(test)]
            count: Default::default(),
        }
    }
}
pub(super) fn bound(ext: &axum::http::Extensions) -> Result<bool, tonic::Status> {
    if ext.get::<Policy>().is_none() {
        return Ok(false);
    }
    if let Some(Some(socket)) = ext.get::<Option<Arc<Socket>>>()
        && matches!(*socket.state.lock().unwrap(), State::Active(until) if tokio::time::Instant::now() < until)
    {
        return Ok(true);
    }
    Err(tonic::Status::unauthenticated("Direct session required"))
}
/// Only the authenticated listener supplies this identity. Keep both the
/// socket ID and TLS exporter out of the application wire protocol.
#[cfg(target_os = "linux")]
pub(super) fn host_connection(ext: &axum::http::Extensions) -> Result<uuid::Uuid, tonic::Status> {
    if bound(ext)?
        && let Some(Some(socket)) = ext.get::<Option<Arc<Socket>>>()
    {
        return Ok(socket.host_connection);
    }
    Err(tonic::Status::unauthenticated(
        "Bound Direct session required",
    ))
}

pub(crate) fn routes(
    router: Router,
    id: &str,
    key: VerifyingKey,
    agent: Arc<SigningKey>,
) -> Router {
    session_routes(router, Policy::new(id), key, agent)
}

fn session_routes(
    router: Router,
    policy: Policy,
    key: VerifyingKey,
    agent: Arc<SigningKey>,
) -> Router {
    // Limit key access to the handshake handler.
    let handshake = Router::new()
        .route("/proof", axum::routing::post(proof))
        .layer(Extension(key))
        .layer(Extension(agent));
    router
        .merge(handshake)
        .route("/challenge", axum::routing::post(challenge))
        .layer(Extension(policy))
}

enum State {
    Fresh,
    Pending([u8; 32], tokio::time::Instant),
    Verifying,
    Active(tokio::time::Instant),
    Failed,
}
pub(crate) struct Socket {
    #[cfg(target_os = "linux")]
    host_connection: uuid::Uuid,
    binding: [u8; 32],
    state: Mutex<State>,
}
#[derive(Clone)]
pub(crate) struct Listener(RustlsAcceptor<NoDelayAcceptor>);

impl Listener {
    pub(crate) fn new(tls: RustlsConfig) -> Self {
        // Bound sessions always require a fresh TLS exporter. Avoid issuing
        // unusable tickets or retaining their state on the Agent.
        let mut config = (*tls.get_inner()).clone();
        config.send_tls13_tickets = 0;
        config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        Self(crate::app::tls_acceptor(RustlsConfig::from_config(
            Arc::new(config),
        )))
    }
}

// Own the authentication deadline in the socket instead of spawning one task
// per peer. Once authenticated, expiry fences new RPCs while existing streams drain.
pub(crate) struct HandshakeIo<T> {
    stream: T,
    socket: Option<Arc<Socket>>,
    timeout: std::pin::Pin<Box<tokio::time::Sleep>>,
}

impl<T> HandshakeIo<T> {
    fn new(stream: T, socket: Option<Arc<Socket>>) -> Self {
        Self {
            stream,
            socket,
            timeout: Box::pin(tokio::time::sleep(Duration::from_secs(10))),
        }
    }
}
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
impl<T: AsyncRead + Unpin> AsyncRead for HandshakeIo<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.socket.is_some()
            && self.timeout.as_mut().poll(cx).is_ready()
            && let Some(socket) = self.socket.take()
        {
            let mut state = socket.state.lock().unwrap();
            if !matches!(*state, State::Active(_)) {
                *state = State::Failed;
                return Poll::Ready(Err(std::io::ErrorKind::TimedOut.into()));
            }
        }
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}
impl<T: AsyncWrite + Unpin> AsyncWrite for HandshakeIo<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

impl<S: Send + 'static> Accept<TcpStream, S> for Listener {
    type Stream = HandshakeIo<<RustlsAcceptor<NoDelayAcceptor> as Accept<TcpStream, S>>::Stream>;
    type Service = <Extension<Option<Arc<Socket>>> as Layer<S>>::Service;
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
                return Ok((
                    HandshakeIo::new(stream, None),
                    Extension(None::<Arc<Socket>>).layer(service),
                ));
            }
            let binding = tls
                .export_keying_material([0; 32], LABEL, Some(&[]))
                .map_err(std::io::Error::other)?;
            let socket = Arc::new(Socket {
                #[cfg(target_os = "linux")]
                host_connection: uuid::Uuid::now_v7(),
                binding,
                state: Mutex::new(State::Fresh),
            });
            Ok((
                HandshakeIo::new(stream, Some(socket.clone())),
                Extension(Some(socket)).layer(service),
            ))
        })
    }
}

async fn challenge(
    Extension(socket): Extension<Option<Arc<Socket>>>,
) -> Result<Bytes, axum::http::StatusCode> {
    let socket = socket.ok_or(axum::http::StatusCode::FORBIDDEN)?;
    let mut state = socket.state.lock().unwrap();
    if !matches!(*state, State::Fresh) {
        return Err(axum::http::StatusCode::FORBIDDEN);
    }
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce).map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;
    *state = State::Pending(nonce, tokio::time::Instant::now() + Duration::from_secs(5));
    Ok(nonce.to_vec().into())
}

async fn proof(
    Extension(socket): Extension<Option<Arc<Socket>>>,
    Extension(key): Extension<VerifyingKey>,
    Extension(policy): Extension<Policy>,
    Extension(agent): Extension<Arc<SigningKey>>,
    request: Request,
) -> Result<Bytes, axum::http::StatusCode> {
    use axum::http::StatusCode;
    let socket = socket.ok_or(StatusCode::FORBIDDEN)?;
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
    let _permit = policy.permits.try_acquire().map_err(|_| {
        *socket.state.lock().unwrap() = State::Failed;
        StatusCode::TOO_MANY_REQUESTS
    })?;
    let read = axum::body::to_bytes(request.into_body(), citadel_agent_auth::SIGNATURE_LEN);
    let message = direct_session(&policy.audience, &nonce, &socket.binding);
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
        #[cfg(test)]
        policy
            .count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *state = State::Active(tokio::time::Instant::now() + Duration::from_secs(600));
        Ok(Bytes::from(signature))
    } else {
        *state = State::Failed;
        Err(StatusCode::FORBIDDEN)
    }
}

#[cfg(test)]
#[path = "binding_test.rs"]
mod binding_test;
