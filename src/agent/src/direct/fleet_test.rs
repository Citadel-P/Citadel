//! Loopback Direct health load with a distinct signed client and listener per target.
use super::test_tls as tls;

use axum::{Router, routing::get};
use axum_server::tls_rustls::RustlsConfig;
use citadel_adapters::connectors::agent::client::{AgentClient, AgentRequestSigner};
use citadel_platforms::PlatformHealthPort;
use futures_util::{StreamExt, TryStreamExt};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

#[tokio::test]
#[ignore = "disposable fleet benchmark, run alone with OpenSSL"]
async fn signed_health() {
    tls::install_provider();
    let size: usize = std::env::var("CITADEL_TEST_FLEET_SIZE")
        .unwrap_or_else(|_| "1".into())
        .parse()
        .unwrap();
    assert!(matches!(size, 1 | 10 | 100));
    let cert = tls::Certificates::new();
    let pem = cert.0.join("cert.pem");
    let tls = RustlsConfig::from_pem_file(&pem, cert.0.join("key.pem"))
        .await
        .unwrap();
    let signer = AgentRequestSigner::from_bytes(&[42; 32]).unwrap();
    let stop = CancellationToken::new();
    let _guard = stop.clone().drop_guard();
    let daemon = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = daemon.local_addr().unwrap();
    let pings = Arc::new(AtomicUsize::new(0));
    let count = pings.clone();
    let mock = Router::new()
        .route(
            "/_ping",
            get(move || async move {
                count.fetch_add(1, Ordering::Relaxed);
                "OK"
            }),
        )
        .route(
            "/version",
            get(|| async {
                axum::Json(serde_json::json!({
                    "Version":"28.0.0","ApiVersion":"1.49","MinAPIVersion":"1.41"
                }))
            }),
        );
    let shutdown = stop.clone();
    let docker = tokio::spawn(async move {
        axum::serve(daemon, mock)
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap();
    });
    let base = AgentClient::lazy(
        "https://localhost:9000",
        signer.clone(),
        Duration::from_secs(2),
        false,
    )
    .unwrap()
    .with_ca_certificate(Some(std::fs::read(pem).unwrap().into()))
    .unwrap();
    let resolve = base.address_batch();
    let mut clients = Vec::new();
    let mut handles = Vec::new();
    let mut tasks = tokio::task::JoinSet::new();
    let openings = Arc::new(AtomicUsize::new(0));
    let start = Instant::now();
    for _ in 0..size {
        let id = uuid::Uuid::now_v7();
        let config = crate::config::AgentConfig::from_lookup(|name| match name {
            "CITADEL_AGENT_ID" => Some(id.to_string()),
            "CITADEL_CORE_PUBLIC_KEY" => Some(signer.public_key_base64()),
            "DOCKER_HOST" => Some(format!("tcp://{host}")),
            _ => None,
        })
        .unwrap();
        let components = crate::composition::build(&config).await.unwrap();
        let crate::config::AgentMode::Direct(direct) = config.mode else {
            unreachable!()
        };
        let runtime = super::Runtime::new(components.docker, stop.clone(), None);
        let count = openings.clone();
        let router = super::router(runtime, direct.hub_public_key, &direct.audience).layer(
            axum::middleware::from_fn(
                move |req: axum::extract::Request, next: axum::middleware::Next| {
                    let count = count.clone();
                    async move {
                        assert!(req.headers().contains_key("x-signature-bin"));
                        count.fetch_add(1, Ordering::Relaxed);
                        next.run(req).await
                    }
                },
            ),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = axum_server::Handle::new();
        tasks.spawn(
            axum_server::from_tcp(listener)
                .unwrap()
                .acceptor(crate::app::tls_acceptor(tls.clone()))
                .handle(handle.clone())
                .serve(router.into_make_service()),
        );
        handles.push(handle);
        clients.push(resolve(&format!("https://localhost:{port}"), id).unwrap());
    }
    let setup = start.elapsed();
    let mut cadence = tokio::time::interval(Duration::from_secs(5));
    cadence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let rounds = 2 * citadel_contracts::DIRECT_HEALTH_PROBES_PER_STREAM + 1;
    let mut times = Vec::new();
    for _ in 0..rounds {
        if std::env::var_os("CITADEL_TEST_ACCELERATED").is_none() {
            cadence.tick().await;
        }
        let now = Instant::now();
        futures_util::stream::iter(clients.iter().map(|client| client.probe(&stop)))
            .buffer_unordered(4)
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        times.push(now.elapsed());
    }
    assert_eq!(pings.load(Ordering::Relaxed), size * rounds);
    assert_eq!(openings.load(Ordering::Relaxed), size * 3);
    let cold = times.remove(0);
    times.sort_unstable();
    eprintln!(
        "targets={size} rounds={rounds} setup={setup:?} cold={cold:?} median_round={:?} maximum_round={:?}",
        times[times.len() / 2],
        times.last().unwrap()
    );
    drop(clients);
    for handle in handles {
        handle.shutdown();
    }
    while let Some(task) = tasks.join_next().await {
        task.unwrap().unwrap();
    }
    stop.cancel();
    docker.await.unwrap();
}
