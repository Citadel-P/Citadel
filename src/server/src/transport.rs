pub mod edge_handshake;
mod local_http;
pub use local_http::DockerLoopback;

use crate::{
    Readiness,
    config::{TransportConfig, TransportMode},
};
use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{
        HeaderMap, Method, Request, StatusCode,
        header::{
            ACCEPT, AUTHORIZATION, CONTENT_SECURITY_POLICY_REPORT_ONLY, CONTENT_TYPE, HOST,
            HeaderName, HeaderValue, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY,
            X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
        },
        uri::Authority,
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::any,
};
use axum_server::{
    Handle,
    accept::{Accept, NoDelayAcceptor},
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
use citadel_platforms::edge_management::IngressTransport;
use serde::Serialize;
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    str::FromStr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;
use tower::Layer;
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    limit::RequestBodyLimitLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};

const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

#[derive(Clone)]
struct SecurityState {
    require_edge_proxy: bool,
    transport: Arc<TransportConfig>,
    readiness: Arc<Readiness>,
    rate_limit: Arc<FixedWindowRateLimit>,
    clients: Arc<ClientRateLimits>,
}

struct FixedWindowRateLimit {
    state: AtomicU64,
    limit: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProblemDetails {
    r#type: &'static str,
    title: &'static str,
    status: u16,
    detail: &'static str,
    request_id: String,
}

pub fn secure_router(
    router: Router,
    transport: &TransportConfig,
    readiness: Arc<Readiness>,
) -> Result<Router, Box<dyn std::error::Error>> {
    let router = secure_router_with_grpc(router, transport, readiness, None)?;
    // Headers only: do not buffer streaming responses or change WebSocket upgrades.
    // Keep script/connection restrictions observational until browser validation is complete.
    Ok(router
        .layer(SetResponseHeaderLayer::if_not_present(
            X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            CONTENT_SECURITY_POLICY_REPORT_ONLY,
            browser_csp(transport)?,
        )))
}

// Shared transport protections; browser headers are added by secure_router.
pub fn secure_router_with_grpc(
    mut router: Router,
    transport: &TransportConfig,
    readiness: Arc<Readiness>,
    grpc: Option<Router>,
) -> Result<Router, Box<dyn std::error::Error>> {
    // As with the documentation router, construct schema-derived metadata before
    // serving requests: the deeper middleware stack can overflow in debug builds.
    crate::api::endpoint_catalog::initialize();
    router = router.route("/api/{*path}", any(api_not_found));

    if let Some(root) = &transport.static_root {
        if !root.is_dir() {
            return Err(format!("SPA root {} is not a directory", root.display()).into());
        }
        router = router.fallback_service(
            ServeDir::new(root).fallback(ServeFile::new(root.join("index.html"))),
        );
    }

    let cors = if transport.cors_origins.is_empty() {
        CorsLayer::new()
    } else {
        let origins = transport
            .cors_origins
            .iter()
            .map(|origin| HeaderValue::from_str(origin))
            .collect::<Result<Vec<_>, _>>()?;
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins))
            .allow_credentials(true)
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::PATCH,
                Method::DELETE,
                Method::OPTIONS,
            ])
            .allow_headers([
                ACCEPT,
                AUTHORIZATION,
                CONTENT_TYPE,
                HeaderName::from_static("x-csrf-token"),
            ])
    };
    let security = SecurityState {
        require_edge_proxy: grpc.is_some() && transport.mode == TransportMode::ReverseProxy,
        transport: Arc::new(transport.clone()),
        readiness,
        rate_limit: Arc::new(FixedWindowRateLimit::new(
            transport
                .requests_per_minute
                .saturating_mul(100)
                .min(u64::from(u32::MAX)),
        )),
        clients: Arc::new(ClientRateLimits::default()),
    };
    router = router.layer(RequestBodyLimitLayer::new(transport.body_limit_bytes));
    // gRPC bounds each decoded message, not the aggregate bytes transferred
    // over a long-lived authenticated bidirectional connection.
    if let Some(grpc) = grpc {
        router = router.merge(grpc);
    }
    let mut router = router
        .layer(cors)
        .layer(middleware::from_fn_with_state(
            security,
            security_middleware,
        ))
        .layer(PropagateRequestIdLayer::new(REQUEST_ID.clone()))
        .layer(SetRequestIdLayer::new(REQUEST_ID.clone(), MakeRequestUuid));
    if transport.mode == TransportMode::Direct {
        router = router.layer(SetResponseHeaderLayer::if_not_present(
            STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        ));
    }
    Ok(router)
}

fn browser_csp(
    transport: &TransportConfig,
) -> Result<HeaderValue, axum::http::header::InvalidHeaderValue> {
    let origin = transport.public_url.origin().ascii_serialization();
    // PublicUrl is a validated HTTP(S) origin. Explicit WS(S) covers browsers that
    // do not match WebSockets against connect-src 'self'. Never trust the Host header.
    let websocket = origin.replacen("http", "ws", 1);
    HeaderValue::from_str(&format!(
        "default-src 'self'; script-src 'self'; script-src-attr 'none'; \
         style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
         worker-src 'self' blob:; connect-src 'self' {origin} {websocket}; \
         object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
    ))
}

async fn api_not_found(headers: HeaderMap) -> Response {
    let request_id = headers
        .get(&REQUEST_ID)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("unknown")
        .to_owned();
    problem(
        StatusCode::NOT_FOUND,
        "API endpoint not found",
        "The requested Citadel API endpoint does not exist.",
        request_id,
    )
}

pub fn panic_response(_error: Box<dyn std::any::Any + Send + 'static>) -> Response {
    problem(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Internal server error",
        "An unexpected error occurred.",
        "unknown".to_owned(),
    )
}

/// Capture the completed handshake once per socket, before HTTP/2 multiplexing.
/// Forwarded headers cannot supply or override this evidence.
#[derive(Clone)]
struct ObservedTls(RustlsAcceptor<NoDelayAcceptor>);

impl<S: Send + 'static> Accept<TcpStream, S> for ObservedTls {
    type Stream = <RustlsAcceptor<NoDelayAcceptor> as Accept<TcpStream, S>>::Stream;
    type Service = <axum::Extension<IngressTransport> as Layer<S>>::Service;
    type Future =
        futures_util::future::BoxFuture<'static, std::io::Result<(Self::Stream, Self::Service)>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let handshake = self.0.accept(stream, service);
        Box::pin(async move {
            let (stream, service) = handshake.await?;
            let (_, connection) = stream.get_ref();
            let evidence = IngressTransport::Tls {
                version: match connection.protocol_version() {
                    Some(rustls::ProtocolVersion::TLSv1_3) => "TLS 1.3",
                    Some(rustls::ProtocolVersion::TLSv1_2) => "TLS 1.2",
                    _ => "TLS",
                },
                cipher: connection
                    .negotiated_cipher_suite()
                    .and_then(|suite| suite.suite().as_str()),
                key_exchange: connection
                    .negotiated_key_exchange_group()
                    .and_then(|group| group.name().as_str()),
            };
            Ok((stream, axum::Extension(evidence).layer(service)))
        })
    }
}

pub async fn serve(
    address: SocketAddr,
    transport: &TransportConfig,
    app: Router,
    cancellation: CancellationToken,
    shutdown_timeout: Duration,
) -> std::io::Result<()> {
    serve_with_handle(
        address,
        transport,
        app,
        cancellation,
        shutdown_timeout,
        Handle::new(),
    )
    .await
}

pub async fn serve_with_handle(
    address: SocketAddr,
    transport: &TransportConfig,
    app: Router,
    cancellation: CancellationToken,
    shutdown_timeout: Duration,
    handle: Handle<SocketAddr>,
) -> std::io::Result<()> {
    match transport.mode {
        TransportMode::Direct => {
            citadel_tls::ensure_provider()?;
            let tls = RustlsConfig::from_pem_file(
                transport
                    .certificate_path
                    .as_ref()
                    .expect("Direct mode was validated with a certificate"),
                transport
                    .certificate_private_key_path
                    .as_ref()
                    .expect("Direct mode was validated with a private key"),
            )
            .await?;
            let service = app.into_make_service_with_connect_info::<SocketAddr>();
            let server = axum_server::bind(address)
                .acceptor(ObservedTls(
                    RustlsAcceptor::new(tls).acceptor(NoDelayAcceptor),
                ))
                .handle(handle.clone())
                .serve(service);
            tokio::pin!(server);
            tokio::select! {
                biased;
                result = &mut server => result,
                () = cancellation.cancelled() => {
                    handle.graceful_shutdown(Some(shutdown_timeout));
                    server.await
                },
            }
        }
        TransportMode::ReverseProxy | TransportMode::Disabled => {
            let evidence = if transport.mode == TransportMode::ReverseProxy {
                IngressTransport::ReverseProxy {
                    https_reported: false,
                }
            } else {
                IngressTransport::Cleartext
            };
            let service = app
                .layer(axum::Extension(evidence))
                .into_make_service_with_connect_info::<SocketAddr>();
            let server = axum_server::bind(address)
                .handle(handle.clone())
                .serve(service);
            tokio::pin!(server);
            tokio::select! {
                biased;
                result = &mut server => result,
                () = cancellation.cancelled() => {
                    handle.graceful_shutdown(Some(shutdown_timeout));
                    server.await
                },
            }
        }
    }
}

async fn security_middleware(
    axum::extract::State(state): axum::extract::State<SecurityState>,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    let request_id = request
        .headers()
        .get(&REQUEST_ID)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("unknown")
        .to_owned();
    if request.method() == Method::POST
        && request.uri().path().trim_end_matches('/') == "/api/v1/authentication/logout"
        && !trusted_browser_origin(&state.transport, &request)
    {
        return problem(
            StatusCode::FORBIDDEN,
            "Invalid origin",
            "Logout requires a trusted Origin.",
            request_id,
        );
    }
    // Host endpoints require a non-ambient Bearer credential. Also enforce
    // configured browser origins on the server, before any source operation.
    let path = request.uri().path().trim_end_matches('/');
    if request.headers().contains_key(axum::http::header::ORIGIN)
        && ((path == "/api/v1/stacks" && request.method() == Method::POST)
            || (path.starts_with("/api/v1/stacks/")
                && (path.contains("/host-source/")
                    || path.ends_with("/unmanage")
                    || path.ends_with("/releases")
                    || matches!(
                        path,
                        "/api/v1/stacks/apply"
                            | "/api/v1/stacks/rollback"
                            | "/api/v1/stacks/start"
                            | "/api/v1/stacks/stop"
                            | "/api/v1/stacks/pause"
                            | "/api/v1/stacks/resume"
                            | "/api/v1/stacks/restart"
                    )))
            || (path.starts_with("/api/v1/platforms/")
                && (path.contains("/unmanaged-compose-projects/")
                    || path.ends_with("/host-stack-roots")
                    || path.ends_with("/host-stack-projects"))))
        && !trusted_browser_origin(&state.transport, &request)
        && !local_http::same_loopback_origin(&state.transport, request.headers())
    {
        return problem(
            StatusCode::FORBIDDEN,
            "Invalid origin",
            "Untrusted request origin.",
            request_id,
        );
    }
    if !allowed_host(&state.transport, &request) {
        return problem(
            StatusCode::BAD_REQUEST,
            "Invalid host",
            "The request host is not allowed.",
            request_id,
        );
    }
    // The Edge listener in ReverseProxy mode is a private h2c upstream.
    // Headerless local probes on the separate HTTP listener remain valid.
    let forwarded_pair = state.transport.mode == TransportMode::ReverseProxy
        && ["x-forwarded-for", "x-forwarded-proto"]
            .iter()
            .all(|name| request.headers().get_all(*name).iter().count() == 1);
    if state.require_edge_proxy && !forwarded_pair {
        return problem(
            StatusCode::BAD_REQUEST,
            "Invalid Edge proxy headers",
            "The Edge proxy must supply one X-Forwarded-For and one X-Forwarded-Proto header.",
            request_id,
        );
    }
    if !trusted_forwarding(&state.transport, &request) {
        return problem(
            StatusCode::BAD_REQUEST,
            "Invalid forwarded headers",
            "Forwarded headers were supplied by an untrusted peer or exceeded the configured limit.",
            request_id,
        );
    }
    // Only the validated, unambiguous pair attests to HTTPS. Headerless API
    // requests are allowed and carry no evidence of the preceding hop.
    if forwarded_pair
        && let Some(IngressTransport::ReverseProxy { https_reported }) =
            request.extensions_mut().get_mut::<IngressTransport>()
    {
        *https_reported = true;
    }
    // Liveness must not fail because public HTTP traffic exhausted its budget.
    let health_probe = request.uri().path() == "/health";
    let path = request.uri().path();
    let budget = if matches!(
        path,
        "/api/v1/authentication/login" | "/api/v1/setup/initialize"
    ) || path.starts_with("/api/v1/authentication/mfa/")
    {
        RequestBudget::Authentication
    } else if path.starts_with("/assets/")
        && matches!(*request.method(), Method::GET | Method::HEAD)
        && state.transport.static_root.is_some()
        && request
            .extensions()
            .get::<axum::extract::MatchedPath>()
            .is_none()
    {
        // Only the SPA fallback serves bundled files. A registered route always
        // uses the ordinary budget, even if its path starts with /assets/.
        RequestBudget::Asset
    } else {
        RequestBudget::General
    };
    if !health_probe
        && (!state.clients.admit(
            client_ip(&state.transport, &request),
            budget,
            state.transport.requests_per_minute,
            current_minute(),
        ) || !state.rate_limit.admit())
    {
        let mut response = problem(
            StatusCode::TOO_MANY_REQUESTS,
            "Rate limit exceeded",
            "The request limit was exceeded. Try again later.",
            request_id,
        );
        response.headers_mut().insert(
            axum::http::header::RETRY_AFTER,
            HeaderValue::from_static("60"),
        );
        return response;
    }
    if request.method() != Method::OPTIONS
        && !state.readiness.is_setup()
        && setup_gated(request.uri().path())
    {
        if state.readiness.is_database_ready() {
            return crate::api::error::error_response(
                citadel_identity::IdentityError::SetupRequired,
                request.headers(),
            );
        }
        return problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "Setup unavailable",
            "Citadel setup state is unavailable.",
            request_id,
        );
    }
    let response = next.run(request).await;
    if response.status() == StatusCode::PAYLOAD_TOO_LARGE {
        return problem(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Request body too large",
            "The request body exceeded this route's configured limit.",
            request_id,
        );
    }
    response
}

fn allowed_host(transport: &TransportConfig, request: &Request<Body>) -> bool {
    if transport.mode == TransportMode::Disabled && transport.allowed_hosts.is_empty() {
        return true;
    }
    let Ok(header) = request
        .headers()
        .get(HOST)
        .map(|value| value.to_str())
        .transpose()
    else {
        return false;
    };
    // HTTP/2 carries :authority in the URI; gRPC need not send a Host header.
    let authority = (request.version() == axum::http::Version::HTTP_2)
        .then(|| request.uri().authority().map(Authority::as_str))
        .flatten();
    if let (Some(header), Some(authority)) = (header, authority)
        && !header.eq_ignore_ascii_case(authority)
    {
        return false;
    }
    let Some(host) = header.or(authority) else {
        return false;
    };
    let Ok(authority) = Authority::from_str(host) else {
        return false;
    };
    transport
        .allowed_hosts
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(authority.host()))
}

fn trusted_browser_origin(transport: &TransportConfig, request: &Request<Body>) -> bool {
    let mut origins = request.headers().get_all(axum::http::header::ORIGIN).iter();
    let Some(origin) = origins.next().and_then(|value| value.to_str().ok()) else {
        return false;
    };
    origins.next().is_none()
        && (origin == transport.public_url.origin().ascii_serialization()
            || transport
                .cors_origins
                .iter()
                .any(|allowed| allowed == origin))
}

pub(crate) fn has_forwarding_headers(headers: &HeaderMap) -> bool {
    headers
        .keys()
        .any(|name| name == "forwarded" || name.as_str().starts_with("x-forwarded-"))
}

fn trusted_forwarding(transport: &TransportConfig, request: &Request<Body>) -> bool {
    let forwarded_for = request.headers().get("x-forwarded-for");
    let forwarded_proto = request.headers().get("x-forwarded-proto");
    if transport.mode != TransportMode::ReverseProxy {
        return forwarded_for.is_none() && forwarded_proto.is_none();
    }
    if forwarded_for.is_none() && forwarded_proto.is_none() {
        return true;
    }
    let Some(peer) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect| connect.0.ip())
    else {
        return false;
    };
    if !is_trusted_peer(transport, peer) {
        return false;
    }
    let Some(forwarded_for) = forwarded_for.and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let hops = forwarded_for.split(',').map(str::trim).collect::<Vec<_>>();
    if hops.is_empty()
        || hops.len() > transport.forward_limit
        || hops
            .iter()
            .any(|address| address.parse::<IpAddr>().is_err())
    {
        return false;
    }
    forwarded_proto
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("https"))
}

// Walk from the socket toward the client, trusting only configured proxy hops.
// trusted_forwarding has already validated the header syntax and hop limit.
fn client_ip(transport: &TransportConfig, request: &Request<Body>) -> IpAddr {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect| connect.0.ip())
        .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
    if transport.mode != TransportMode::ReverseProxy || !is_trusted_peer(transport, peer) {
        return peer;
    }
    let mut address = peer;
    if let Some(header) = request
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
    {
        for hop in header.split(',').rev() {
            if !is_trusted_peer(transport, address) {
                break;
            }
            let Ok(parsed) = hop.trim().parse() else {
                return peer;
            };
            address = parsed;
        }
    }
    address
}

#[derive(Default)]
struct ClientRateLimits(Mutex<ClientWindows>);
#[derive(Default)]
struct ClientWindows {
    minute: u64,
    entries: HashMap<IpAddr, ClientWindow>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RequestBudget {
    General,
    Authentication,
    Asset,
}

#[derive(Default)]
struct ClientWindow {
    assets: u64,
    requests: u64,
    authentication: u64,
}
impl ClientRateLimits {
    fn admit(&self, ip: IpAddr, budget: RequestBudget, limit: u64, minute: u64) -> bool {
        const MAX_CLIENTS: usize = 10_000;
        let mut state = self.0.lock().expect("client rate limit poisoned");
        // All clients use the same fixed window. Expire it once, rather than
        // scanning a full map on every admitted or rejected request.
        if state.minute != minute {
            state.entries.clear();
            state.minute = minute;
        }
        let entries = &mut state.entries;
        if entries.len() >= MAX_CLIENTS && !entries.contains_key(&ip) {
            return false;
        }
        let entry = entries.entry(ip).or_default();
        if budget == RequestBudget::Asset {
            // A cold page load fetches many chunks. Keep their allowance bounded
            // independently, under the same aggregate Core ceiling.
            if entry.assets >= limit.saturating_mul(4) {
                return false;
            }
            entry.assets += 1;
            return true;
        }
        let authentication = budget == RequestBudget::Authentication;
        if entry.requests >= limit || (authentication && entry.authentication >= 20) {
            return false;
        }
        entry.requests += 1;
        if authentication {
            entry.authentication += 1;
        }
        true
    }
}

fn is_trusted_peer(transport: &TransportConfig, peer: IpAddr) -> bool {
    transport.known_proxies.contains(&peer)
        || transport
            .known_networks
            .iter()
            .any(|network| network.contains(&peer))
}

fn setup_gated(path: &str) -> bool {
    let explicitly_exempt = crate::openapi::setup_exempt(path);
    !explicitly_exempt
        && !path.starts_with("/api/v1/setup")
        && (path.starts_with("/api/v1")
            || path.starts_with("/hubs")
            || path.starts_with("/listener"))
}

fn problem(
    status: StatusCode,
    title: &'static str,
    detail: &'static str,
    request_id: String,
) -> Response {
    (
        status,
        [
            (axum::http::header::CONTENT_TYPE, "application/problem+json"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        axum::Json(ProblemDetails {
            r#type: "about:blank",
            title,
            status: status.as_u16(),
            detail,
            request_id,
        }),
    )
        .into_response()
}

impl FixedWindowRateLimit {
    fn new(limit: u64) -> Self {
        Self {
            state: AtomicU64::new(current_minute() << 32),
            limit,
        }
    }

    fn admit(&self) -> bool {
        let minute = current_minute();
        let mut observed = self.state.load(Ordering::Acquire);
        loop {
            let observed_minute = observed >> 32;
            let count = observed & u64::from(u32::MAX);
            if observed_minute == minute && count >= self.limit {
                return false;
            }
            let next = if observed_minute == minute {
                observed + 1
            } else {
                (minute << 32) | 1
            };
            match self.state.compare_exchange_weak(
                observed,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => observed = actual,
            }
        }
    }
}

fn current_minute() -> u64 {
    (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 60)
        & u64::from(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use ipnet::IpNet;
    use tower::ServiceExt;
    use url::Url;

    #[test]
    fn fixed_window_rejects_after_the_bound() {
        let limiter = FixedWindowRateLimit::new(2);
        assert!(limiter.admit());
        assert!(limiter.admit());
        assert!(!limiter.admit());
    }

    #[test]
    fn client_and_authentication_budgets_are_isolated() {
        let limits = ClientRateLimits::default();
        let alice = "192.0.2.1".parse().unwrap();
        let bob = "192.0.2.2".parse().unwrap();
        for _ in 0..20 {
            assert!(limits.admit(alice, RequestBudget::Authentication, 600, 10));
        }
        assert!(!limits.admit(alice, RequestBudget::Authentication, 600, 10));
        assert!(limits.admit(alice, RequestBudget::General, 600, 10));
        assert!(limits.admit(bob, RequestBudget::Authentication, 600, 10));
        assert!(limits.admit(alice, RequestBudget::Authentication, 600, 11));
        for _ in 1..600 {
            assert!(limits.admit(alice, RequestBudget::General, 600, 11));
        }
        assert!(!limits.admit(alice, RequestBudget::General, 600, 11));
        assert!(limits.admit(bob, RequestBudget::General, 600, 11));
    }

    #[test]
    fn saturated_client_window_preserves_limits_and_reopens_on_the_next_minute() {
        let limits = ClientRateLimits::default();
        let ip = |i| IpAddr::V4(std::net::Ipv4Addr::from(i));
        for i in 0..10_000_u32 {
            assert!(limits.admit(ip(i), RequestBudget::General, 1, 10));
        }
        assert!(!limits.admit(ip(0), RequestBudget::General, 1, 10));
        assert!(!limits.admit(ip(10_000), RequestBudget::General, 1, 10));
        assert!(limits.admit(ip(10_000), RequestBudget::General, 1, 11));
        assert!(limits.admit(ip(0), RequestBudget::General, 1, 11));
        assert_eq!(limits.0.lock().unwrap().entries.len(), 2);
    }

    #[test]
    fn forwarded_client_identity_stops_at_the_first_untrusted_hop() {
        let mut transport = fixture_transport();
        transport.mode = TransportMode::ReverseProxy;
        transport.known_proxies = vec!["127.0.0.1".parse().unwrap()];
        transport.known_networks.clear();
        let mut request = Request::builder()
            .header("x-forwarded-for", "192.0.2.99, 192.0.2.1")
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
        assert_eq!(
            client_ip(&transport, &request),
            "192.0.2.1".parse::<IpAddr>().unwrap()
        );
        request
            .extensions_mut()
            .insert(ConnectInfo("192.0.2.5:1234".parse::<SocketAddr>().unwrap()));
        assert_eq!(
            client_ip(&transport, &request),
            "192.0.2.5".parse::<IpAddr>().unwrap()
        );
    }

    #[tokio::test]
    async fn exhausted_client_cannot_block_another_client_or_liveness() {
        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let mut transport = fixture_transport();
        transport.requests_per_minute = 1;
        let app = secure_router(
            Router::new()
                .route("/api/v1/test", get(|| async { "ok" }))
                .route("/health", get(|| async { "ok" }))
                .route("/ready", get(|| async { "ok" })),
            &transport,
            readiness,
        )
        .unwrap();
        for (peer, path, status) in [
            ("192.0.2.1:1234", "/api/v1/test", StatusCode::OK),
            (
                "192.0.2.1:1234",
                "/api/v1/test",
                StatusCode::TOO_MANY_REQUESTS,
            ),
            ("192.0.2.2:1234", "/api/v1/test", StatusCode::OK),
            ("192.0.2.1:1234", "/health", StatusCode::OK),
            ("192.0.2.1:1234", "/ready", StatusCode::TOO_MANY_REQUESTS),
            ("192.0.2.3:1234", "/ready", StatusCode::OK),
            ("192.0.2.3:1234", "/ready", StatusCode::TOO_MANY_REQUESTS),
        ] {
            let mut request = Request::builder().uri(path).body(Body::empty()).unwrap();
            request
                .extensions_mut()
                .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{peer} {path}");
        }
    }

    #[tokio::test]
    async fn bundled_assets_have_a_bounded_budget_separate_from_api_and_page_requests() {
        let root = std::env::temp_dir().join(format!("citadel-assets-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("assets/app.js"), "export {};").unwrap();
        std::fs::write(root.join("index.html"), "index").unwrap();
        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let mut transport = fixture_transport();
        transport.requests_per_minute = 1;
        transport.static_root = Some(root.clone());
        let app = secure_router(
            Router::new()
                .route("/api/v1/test", get(|| async { "ok" }))
                .route("/assets/dynamic", get(|| async { "dynamic" })),
            &transport,
            readiness,
        )
        .unwrap();
        for (method, path, status) in [
            (Method::GET, "/assets/app.js?v=1", StatusCode::OK),
            (Method::GET, "/api/v1/test", StatusCode::OK),
            (
                Method::GET,
                "/assets/dynamic",
                StatusCode::TOO_MANY_REQUESTS,
            ),
            (
                Method::POST,
                "/assets/app.js",
                StatusCode::TOO_MANY_REQUESTS,
            ),
            (Method::GET, "/stacks", StatusCode::TOO_MANY_REQUESTS),
            (Method::HEAD, "/assets/app.js", StatusCode::OK),
            (Method::GET, "/assets/app.js", StatusCode::OK),
            (Method::GET, "/assets/app.js", StatusCode::OK),
            (Method::GET, "/assets/app.js", StatusCode::TOO_MANY_REQUESTS),
            (Method::GET, "/api/v1/test", StatusCode::TOO_MANY_REQUESTS),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{path}");
            if status == StatusCode::TOO_MANY_REQUESTS {
                assert!(
                    response
                        .headers()
                        .contains_key(axum::http::header::RETRY_AFTER)
                );
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn grpc_streams_are_not_subject_to_the_rest_aggregate_body_limit() {
        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let transport = fixture_transport();
        let read_body = || async |body: axum::body::Bytes| body;
        let rest = Router::new().route("/api/v1/test", axum::routing::post(read_body()));
        let grpc = Router::new().route(
            "/citadel.edge.v1.EdgeAgentService/Connect",
            axum::routing::post(read_body()),
        );
        let app = secure_router_with_grpc(rest, &transport, readiness, Some(grpc)).unwrap();
        for (path, expected) in [
            ("/api/v1/test", StatusCode::PAYLOAD_TOO_LARGE),
            ("/citadel.edge.v1.EdgeAgentService/Connect", StatusCode::OK),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri(path)
                        .body(Body::from(vec![0; transport.body_limit_bytes + 1]))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "{path}");
        }
    }

    #[tokio::test]
    async fn setup_gate_returns_problem_details_and_preserves_health() {
        let readiness = Arc::new(Readiness::default());
        let app = Router::new()
            .route("/health", get(|| async { "ok" }))
            .route(
                "/api/v1/private",
                get(|| async { "private" }).post(|_: axum::body::Bytes| async { "private" }),
            );
        let app = secure_router(app, &fixture_transport(), Arc::clone(&readiness)).unwrap();

        let blocked = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/private")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blocked.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            blocked
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .unwrap(),
            "application/problem+json"
        );
        assert!(blocked.headers().contains_key(&REQUEST_ID));

        readiness.set(true, false);
        let setup_required = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/private")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(setup_required.status(), StatusCode::CONFLICT);
        assert_eq!(
            setup_required.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
        assert_browser_headers(&setup_required);
        let correlation = setup_required.headers()[&REQUEST_ID]
            .to_str()
            .unwrap()
            .to_owned();
        let body = axum::body::to_bytes(setup_required.into_body(), 4096)
            .await
            .unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["type"], "setup_required");
        assert_eq!(problem["requestId"], correlation);

        readiness.set_setup(true);
        let too_large = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/private")
                    .body(Body::from(vec![0_u8; 1_025]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(too_large.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_browser_headers(&too_large);
        assert_eq!(
            too_large
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .unwrap(),
            "application/problem+json"
        );

        let health = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health.status(), StatusCode::OK);
    }

    #[test]
    fn browser_policy_allows_local_workers_and_explicit_public_websockets() {
        for (origin, websocket) in [
            ("https://citadel.example:8443", "wss://citadel.example:8443"),
            ("http://[::1]:8000", "ws://[::1]:8000"),
        ] {
            let mut transport = fixture_transport();
            transport.public_url = origin.parse().unwrap();
            let policy = browser_csp(&transport).unwrap();
            let policy = policy.to_str().unwrap();
            assert!(policy.contains("worker-src 'self' blob:"));
            assert!(policy.contains(&format!("connect-src 'self' {origin} {websocket};")));
            assert!(policy.contains("script-src 'self';"));
            assert!(!policy.contains("'unsafe-eval'"));
        }
    }

    fn assert_browser_headers(response: &Response) {
        let headers = response.headers();
        assert_eq!(headers[X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[X_FRAME_OPTIONS], "DENY");
        assert_eq!(headers[REFERRER_POLICY], "strict-origin-when-cross-origin");
        assert!(headers.contains_key(CONTENT_SECURITY_POLICY_REPORT_ONLY));
        assert!(!headers.contains_key(axum::http::header::CONTENT_SECURITY_POLICY));
    }

    #[tokio::test]
    async fn api_proxy_evidence_is_per_request_and_requires_one_trusted_https_report() {
        let mut transport = fixture_transport();
        transport.mode = TransportMode::ReverseProxy;
        transport.allowed_hosts = vec!["api.example.test".into()];
        transport.known_proxies = vec!["10.0.0.2".parse().unwrap()];
        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let path = "/api/v1/instance/security";
        let routes = Router::new().route(
            path,
            axum::routing::get(
                |axum::Extension(ingress): axum::Extension<IngressTransport>| async move {
                    axum::Json(crate::api::resources::common::IngressTransportView::from(
                        ingress,
                    ))
                },
            ),
        );
        let app = secure_router(routes, &transport, readiness)
            .unwrap()
            .layer(axum::Extension(IngressTransport::ReverseProxy {
                https_reported: false,
            }));
        for (peer, protocols, expected) in [
            (2, &["https"][..], Some(true)),
            (2, &[], Some(false)),
            (2, &["https", "http"], Some(false)),
            (2, &["http"], None),
            (3, &["https"], None),
        ] {
            let mut request = Request::get(path)
                .header(HOST, "api.example.test")
                .extension(ConnectInfo(SocketAddr::from(([10, 0, 0, peer], 1234))));
            if !protocols.is_empty() {
                request = request.header("x-forwarded-for", "192.0.2.2");
            }
            for protocol in protocols {
                request = request.header("x-forwarded-proto", *protocol);
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let Some(reported) = expected else {
                assert_eq!(response.status(), StatusCode::BAD_REQUEST);
                continue;
            };
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
                serde_json::json!({"kind": "ReverseProxy", "httpsReported": reported}),
            );
        }
    }

    #[tokio::test]
    async fn edge_reverse_proxy_requires_a_trusted_https_hop_before_dispatch() {
        let mut transport = fixture_transport();
        transport.mode = TransportMode::ReverseProxy;
        transport.allowed_hosts = vec!["edge.example.test".into()];
        transport.known_proxies = vec!["10.0.0.2".parse().unwrap()];
        let path = "/citadel.edge.v1.EdgeAgentService/Connect";
        let routes = Router::new().route(path, axum::routing::post(|| async { StatusCode::OK }));
        let app = secure_router_with_grpc(
            Router::new(),
            &transport,
            Arc::new(Readiness::default()),
            Some(routes),
        )
        .unwrap();
        for (peer, protocols, expected) in [
            (2, &[][..], StatusCode::BAD_REQUEST),
            (3, &["https"], StatusCode::BAD_REQUEST),
            (2, &["http"], StatusCode::BAD_REQUEST),
            (2, &["https", "http"], StatusCode::BAD_REQUEST),
            (2, &["https"], StatusCode::OK),
        ] {
            let mut request = Request::post(path)
                .header(HOST, "edge.example.test")
                .version(axum::http::Version::HTTP_2)
                .extension(ConnectInfo(SocketAddr::from(([10, 0, 0, peer], 1234))));
            if !protocols.is_empty() {
                request = request.header("x-forwarded-for", "192.0.2.2");
            }
            for protocol in protocols {
                request = request.header("x-forwarded-proto", *protocol);
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
    }

    #[tokio::test]
    async fn browser_headers_are_scoped_to_http_while_hsts_is_shared() {
        for mode in [
            TransportMode::Disabled,
            TransportMode::ReverseProxy,
            TransportMode::Direct,
        ] {
            let readiness = Arc::new(Readiness::default());
            readiness.set(true, true);
            readiness.set_setup(true);
            let mut transport = fixture_transport();
            transport.mode = mode;
            transport.known_proxies = vec!["10.0.0.2".parse().unwrap()];
            transport.allowed_hosts = vec!["localhost".to_owned()];
            let routes = Router::new().route("/test", get(|| async { "ok" }));
            let http = secure_router(routes.clone(), &transport, Arc::clone(&readiness)).unwrap();
            let edge = secure_router_with_grpc(Router::new(), &transport, readiness, Some(routes))
                .unwrap();
            for (app, browser) in [(http, true), (edge, false)] {
                let mut request = Request::get("/test").header(HOST, "localhost");
                if !browser && mode == TransportMode::ReverseProxy {
                    request = request
                        .extension(ConnectInfo(SocketAddr::from(([10, 0, 0, 2], 1234))))
                        .header("x-forwarded-for", "192.0.2.2")
                        .header("x-forwarded-proto", "https");
                }
                let response = app
                    .oneshot(request.body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                assert!(response.headers().contains_key(&REQUEST_ID));
                if browser {
                    assert_browser_headers(&response);
                } else {
                    for header in [
                        X_CONTENT_TYPE_OPTIONS,
                        X_FRAME_OPTIONS,
                        REFERRER_POLICY,
                        CONTENT_SECURITY_POLICY_REPORT_ONLY,
                    ] {
                        assert!(!response.headers().contains_key(header));
                    }
                }
                assert_eq!(
                    response.headers().get(STRICT_TRANSPORT_SECURITY),
                    (mode == TransportMode::Direct)
                        .then_some(&HeaderValue::from_static("max-age=31536000")),
                );
            }
        }
    }

    #[tokio::test]
    async fn browser_headers_preserve_streaming_and_upgrade_responses() {
        use futures_util::{StreamExt, stream};
        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let routes = Router::new()
            .route(
                "/stream",
                get(|| async {
                    Body::from_stream(
                        stream::iter([Ok::<_, std::io::Error>("first log line")])
                            .chain(stream::pending()),
                    )
                }),
            )
            .route(
                "/upgrade",
                get(|| async {
                    (
                        StatusCode::SWITCHING_PROTOCOLS,
                        [("upgrade", "websocket"), ("connection", "upgrade")],
                    )
                }),
            );
        let app = secure_router(routes, &fixture_transport(), readiness).unwrap();
        let response = tokio::time::timeout(
            Duration::from_secs(1),
            app.clone().oneshot(
                Request::builder()
                    .uri("/stream")
                    .body(Body::empty())
                    .unwrap(),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_browser_headers(&response);
        let mut stream = response.into_body().into_data_stream();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), stream.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            "first log line"
        );
        // An open stream must not prevent the first chunk reaching its client.
        drop(stream);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/upgrade")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
        assert_eq!(response.headers()["upgrade"], "websocket");
        assert_eq!(response.headers()["connection"], "upgrade");
        assert_browser_headers(&response);
    }

    #[tokio::test]
    async fn spa_deep_links_return_the_index_document_with_success() {
        let root = std::env::temp_dir().join(format!("citadel-spa-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("index.html"), "<html>citadel</html>").unwrap();

        std::fs::write(root.join("editor.worker.js"), "self.onmessage = () => {}; ").unwrap();
        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let mut transport = fixture_transport();
        transport.static_root = Some(root.clone());
        let app = secure_router(Router::new(), &transport, readiness).unwrap();

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/profile")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_browser_headers(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body, "<html>citadel</html>");
        let worker = app
            .oneshot(
                Request::builder()
                    .uri("/editor.worker.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(worker.status(), StatusCode::OK);
        assert_browser_headers(&worker);
        // nosniff must not stop a correctly served Monaco worker from executing.
        assert!(matches!(
            worker.headers()[CONTENT_TYPE].to_str().unwrap(),
            "text/javascript" | "application/javascript"
        ));
        let body = axum::body::to_bytes(worker.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(body, "self.onmessage = () => {}; ");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn unknown_api_routes_return_problem_details_instead_of_the_spa() {
        let root = std::env::temp_dir().join(format!("citadel-spa-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("index.html"), "<html>citadel</html>").unwrap();

        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let mut transport = fixture_transport();
        transport.static_root = Some(root.clone());
        let app = secure_router(Router::new(), &transport, readiness).unwrap();

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/not-implemented")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_browser_headers(&response);
        assert_eq!(
            response.headers().get(axum::http::header::CONTENT_TYPE),
            Some(&HeaderValue::from_static("application/problem+json"))
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reverse_proxy_headers_require_a_trusted_peer_and_https() {
        let mut transport = fixture_transport();
        transport.mode = TransportMode::ReverseProxy;
        transport.known_networks = vec!["10.0.0.0/24".parse::<IpNet>().unwrap()];
        let request = Request::builder()
            .header("x-forwarded-for", "192.0.2.2")
            .header("x-forwarded-proto", "https")
            .extension(ConnectInfo(SocketAddr::from(([10, 0, 0, 3], 1234))))
            .body(Body::empty())
            .unwrap();
        assert!(trusted_forwarding(&transport, &request));

        let request = Request::builder()
            .header("x-forwarded-for", "192.0.2.2")
            .header("x-forwarded-proto", "http")
            .extension(ConnectInfo(SocketAddr::from(([10, 0, 0, 3], 1234))))
            .body(Body::empty())
            .unwrap();
        assert!(!trusted_forwarding(&transport, &request));
    }

    #[tokio::test]
    async fn tls_evidence_is_from_the_handshake_and_preserves_peer_info() {
        use rustls::pki_types::{CertificateDer, pem::PemObject};

        let directory =
            std::env::temp_dir().join(format!("citadel-ingress-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir(&directory).unwrap();
        let certificate = directory.join("cert.pem");
        let key = directory.join("key.pem");
        let output = std::process::Command::new("openssl")
            .current_dir(&directory)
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
            .output()
            .unwrap();
        assert!(output.status.success());
        let pem = std::fs::read(&certificate).unwrap();
        let root = reqwest::Certificate::from_pem(&pem).unwrap();
        let mut config = fixture_transport();
        config.mode = TransportMode::Direct;
        config.certificate_path = Some(certificate);
        config.certificate_private_key_path = Some(key);
        let app = Router::new().route(
            "/",
            get(
                |axum::Extension(transport): axum::Extension<IngressTransport>,
                 ConnectInfo(peer): ConnectInfo<SocketAddr>| async move {
                    assert!(peer.ip().is_loopback());
                    axum::Json(crate::api::resources::common::IngressTransportView::from(
                        transport,
                    ))
                },
            ),
        );
        let handle = Handle::new();
        let listener = handle.clone();
        let stop = CancellationToken::new();
        let _guard = stop.clone().drop_guard();
        let cancel = stop.clone();
        let server = tokio::spawn(async move {
            serve_with_handle(
                "127.0.0.1:0".parse().unwrap(),
                &config,
                app,
                cancel,
                Duration::from_secs(2),
                listener,
            )
            .await
        });
        let address = tokio::time::timeout(Duration::from_secs(5), handle.listening())
            .await
            .unwrap()
            .unwrap();
        // The listener has loaded its key. Clean up before the handshake assertions.
        std::fs::remove_dir_all(directory).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(&pem).unwrap())
            .unwrap();
        let classical = rustls::ClientConfig::builder_with_provider(
            rustls::crypto::ring::default_provider().into(),
        )
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        for (client, expected) in [
            (
                reqwest::Client::builder().add_root_certificate(root),
                "X25519MLKEM768",
            ),
            (
                reqwest::Client::builder().tls_backend_preconfigured(classical),
                "X25519",
            ),
        ] {
            let response: serde_json::Value = client
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap()
                .get(format!("https://localhost:{}/", address.port()))
                .header("x-forwarded-proto", "http")
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(response["kind"], "Tls");
            assert_eq!(response["version"], "TLS 1.3");
            assert!(
                response["cipher"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("TLS"))
            );
            assert_eq!(response["keyExchange"], expected);
        }
        stop.cancel();
        server.await.unwrap().unwrap();
    }

    fn fixture_transport() -> TransportConfig {
        TransportConfig {
            mode: TransportMode::Disabled,
            public_url: Url::parse("http://localhost:8000").unwrap(),
            edge_agent_public_url: Url::parse("http://localhost:8001").unwrap(),
            edge_grpc_port: 8001,
            allowed_hosts: Vec::new(),
            known_proxies: Vec::new(),
            known_networks: Vec::new(),
            forward_limit: 1,
            certificate_path: None,
            certificate_private_key_path: None,
            cors_origins: Vec::new(),
            body_limit_bytes: 1_024,
            requests_per_minute: 100,
            openapi_enabled: false,
            static_root: None,
        }
    }

    #[tokio::test]
    async fn host_projects_accept_same_origin_loopback_aliases_on_the_public_port() {
        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let path = "/api/v1/platforms/fixture/host-stack-projects";
        let mut transport = fixture_transport();
        transport.public_url = "http://localhost:18000".parse().unwrap();
        transport.allowed_hosts = vec!["localhost".into(), "127.0.0.1".into()];
        transport.cors_origins = vec!["http://localhost:5173".into()];
        let app = secure_router(
            Router::new().route(
                path,
                axum::routing::post(|| async { StatusCode::NO_CONTENT }),
            ),
            &transport,
            readiness,
        )
        .unwrap();
        let alias = "127.0.0.1:18000";
        let origin = "http://127.0.0.1:18000";
        for (host, source, expected) in [
            (alias, origin, StatusCode::NO_CONTENT),
            (
                "localhost:18000",
                "http://localhost:5173",
                StatusCode::NO_CONTENT,
            ),
            ("localhost:18000", origin, StatusCode::FORBIDDEN),
            (alias, "http://127.0.0.1:5173", StatusCode::FORBIDDEN),
            (
                "127.0.0.1:5173",
                "http://127.0.0.1:5173",
                StatusCode::FORBIDDEN,
            ),
            (alias, "https://127.0.0.1:18000", StatusCode::FORBIDDEN),
            (
                "example.test:18000",
                "http://example.test:18000",
                StatusCode::FORBIDDEN,
            ),
            ("[::1]:18000", "http://[::1]:18000", StatusCode::BAD_REQUEST),
        ] {
            let request = Request::post(path)
                .header(HOST, host)
                .header("Origin", source);
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "{host} from {source}");
        }
        for (header, value) in [
            ("Origin", origin),
            ("Host", alias),
            ("Forwarded", "proto=http"),
        ] {
            let request = Request::post(path)
                .header(HOST, alias)
                .header("Origin", origin)
                .header(header, value);
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{header}");
        }
        transport.mode = TransportMode::ReverseProxy;
        let request = Request::post(path)
            .header(HOST, alias)
            .header("Origin", origin)
            .body(Body::empty())
            .unwrap();
        assert!(!local_http::same_loopback_origin(
            &transport,
            request.headers()
        ));
        transport.mode = TransportMode::Disabled;
        transport.public_url = "http://example.test:18000".parse().unwrap();
        assert!(!local_http::same_loopback_origin(
            &transport,
            request.headers()
        ));
    }

    #[tokio::test]
    async fn logout_requires_a_trusted_origin_before_dispatch() {
        let readiness = Arc::new(Readiness::default());
        readiness.set(true, true);
        readiness.set_setup(true);
        let app = secure_router(
            Router::new().route(
                "/api/v1/authentication/logout",
                axum::routing::post(|| async { StatusCode::NO_CONTENT }),
            ),
            &fixture_transport(),
            readiness,
        )
        .unwrap();
        for (origin, expected) in [
            (None, StatusCode::FORBIDDEN),
            (Some("https://evil.test"), StatusCode::FORBIDDEN),
            (Some("null"), StatusCode::FORBIDDEN),
            (Some("http://localhost:8000"), StatusCode::NO_CONTENT),
        ] {
            let mut request = Request::builder()
                .method(Method::POST)
                .uri("/api/v1/authentication/logout")
                .header("Cookie", "refresh_token=fixture");
            if let Some(origin) = origin {
                request = request.header("Origin", origin);
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
    }

    #[test]
    fn explicitly_configured_hosts_apply_in_disabled_tls_mode() {
        let mut transport = fixture_transport();
        transport.allowed_hosts = vec!["localhost".into()];
        assert!(!allowed_host(
            &transport,
            &Request::builder()
                .header("Host", "evil.test")
                .body(Body::empty())
                .unwrap()
        ));
        assert!(allowed_host(
            &transport,
            &Request::builder()
                .header("Host", "localhost:8000")
                .body(Body::empty())
                .unwrap()
        ));
    }

    #[test]
    fn http2_authority_uses_the_host_allowlist_without_accepting_conflicts() {
        use axum::http::Version;
        let mut transport = fixture_transport();
        transport.allowed_hosts = vec!["fixture-core".into()];
        for (version, authority, header, allowed) in [
            (Version::HTTP_2, "fixture-core:8001", None, true),
            (Version::HTTP_2, "evil.test:8001", None, false),
            (
                Version::HTTP_2,
                "fixture-core:8001",
                Some("fixture-core:8001"),
                true,
            ),
            (
                Version::HTTP_2,
                "fixture-core:8001",
                Some("evil.test:8001"),
                false,
            ),
            (
                Version::HTTP_2,
                "evil.test:8001",
                Some("fixture-core:8001"),
                false,
            ),
            (Version::HTTP_11, "fixture-core:8001", None, false),
        ] {
            let mut request = Request::builder()
                .version(version)
                .uri(format!("http://{authority}/"));
            if let Some(header) = header {
                request = request.header(HOST, header);
            }
            assert_eq!(
                allowed_host(&transport, &request.body(Body::empty()).unwrap()),
                allowed
            );
        }
    }
}
