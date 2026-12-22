//! Loopback Direct health load with a distinct Direct client and listener per target.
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
    let bound = std::env::var_os("CITADEL_TEST_BOUND_FLEET").is_some();
    let pool = std::env::var_os("CITADEL_TEST_POOL_FLEET").is_some();
    let renew = std::env::var_os("CITADEL_TEST_RENEW_FLEET").is_some();
    let mut signer = AgentRequestSigner::from_bytes(&[42; 32]).unwrap();
    let targets: Vec<_> = (0..size)
        .map(|_| {
            let id = uuid::Uuid::now_v7();
            let mut seed = [0; 32];
            getrandom::fill(&mut seed).unwrap();
            (
                id,
                Arc::new(citadel_agent_auth::SigningKey::from_bytes(&seed).unwrap()),
            )
        })
        .collect();
    if bound {
        use base64::Engine;
        let pins = targets
            .iter()
            .map(|(id, key)| {
                format!(
                    "{}{id}={}",
                    if pool { "BuildAgentPool/" } else { "" },
                    base64::engine::general_purpose::STANDARD
                        .encode(key.verifying_key().as_bytes())
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        signer = signer.with_enrollments(&pins).unwrap();
    }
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
    let resolve = base.target_batch();
    let mut clients = Vec::new();
    let mut handles = Vec::new();
    let mut tasks = tokio::task::JoinSet::new();
    let openings = Arc::new(AtomicUsize::new(0));
    let start = Instant::now();
    let proofs = Arc::new(AtomicUsize::new(0));
    for (id, key) in targets {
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
        let audience = if pool && bound {
            format!("BuildAgentPool/{id}")
        } else {
            direct.audience
        };
        let router = super::router(runtime, direct.hub_public_key.clone(), &audience);
        let router = if bound {
            super::session::routes(router, &audience, direct.hub_public_key, key)
        } else {
            router
        };
        let verified = proofs.clone();
        let router = router.layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let count = count.clone();
                let verified = verified.clone();
                async move {
                    if bound && matches!(req.uri().path(), "/challenge" | "/proof") {
                        let proof = req.uri().path() == "/proof";
                        let response = next.run(req).await;
                        if proof && response.status().is_success() {
                            verified.fetch_add(1, Ordering::Relaxed);
                        }
                        return response;
                    }
                    assert_eq!(req.headers().contains_key("x-signature-bin"), !bound);
                    count.fetch_add(1, Ordering::Relaxed);
                    next.run(req).await
                }
            },
        ));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = axum_server::Handle::new();
        let server = axum_server::from_tcp(listener)
            .unwrap()
            .handle(handle.clone());
        if bound {
            tasks.spawn(
                server
                    .acceptor(super::session::Listener::new(tls.clone()))
                    .serve(router.into_make_service()),
            );
        } else {
            tasks.spawn(
                server
                    .acceptor(crate::app::tls_acceptor(tls.clone()))
                    .serve(router.into_make_service()),
            );
        }
        handles.push(handle);
        clients.push(
            resolve(
                &format!("https://localhost:{port}"),
                citadel_platforms::management::DirectTarget { id, pool },
            )
            .unwrap(),
        );
    }
    let setup = start.elapsed();
    let mut cadence = tokio::time::interval(Duration::from_secs(5));
    cadence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let rounds = 2 * citadel_contracts::DIRECT_HEALTH_PROBES_PER_STREAM + 1;
    let mut times = Vec::new();
    for round in 0..rounds {
        if renew && round == citadel_contracts::DIRECT_HEALTH_PROBES_PER_STREAM + 1 {
            // The second health stream still has capacity. Force renewal of
            // the underlying socket while it remains cached.
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(571)).await;
            tokio::time::resume();
        }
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
    let proofs = proofs.load(Ordering::Relaxed);
    if bound {
        assert!((size..=size * 2).contains(&proofs));
        if renew || start.elapsed() >= Duration::from_secs(600) {
            assert_eq!(proofs, 2 * size);
        } else if start.elapsed() < Duration::from_secs(570) {
            assert_eq!(proofs, size);
        }
    } else {
        assert_eq!(proofs, 0);
    }
    let cold = times.remove(0);
    times.sort_unstable();
    eprintln!(
        "targets={size} bound={bound} proofs={proofs} rounds={rounds} setup={setup:?} cold={cold:?} median_round={:?} maximum_round={:?}",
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
