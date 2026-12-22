use super::super as direct;
use axum::{Json, Router, routing::get};
use axum_server::tls_rustls::RustlsConfig;
use base64::{Engine, engine::general_purpose::STANDARD};
use citadel_agent_auth::SigningKey;
use direct::Runtime;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

// Control messages travel only over the parent's private pipes.
async fn read() -> Value {
    tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).unwrap() == 0 {
            return Value::Null;
        }
        serde_json::from_str(&line).unwrap()
    })
    .await
    .unwrap()
}
fn reply(value: Value) {
    println!("@sample={value}");
}

pub(super) async fn agents() {
    let spec = read().await;
    let path = PathBuf::from(spec["directory"].as_str().unwrap());
    let edge = spec["mode"] == "edge";
    let bound = spec["mode"] == "bound";
    let tls = if edge {
        None
    } else {
        Some(
            RustlsConfig::from_pem_file(path.join("cert.pem"), path.join("key.pem"))
                .await
                .unwrap(),
        )
    };
    let core = SigningKey::from_bytes(&[42; 32]).unwrap().verifying_key();
    let stop = CancellationToken::new();
    let _guard = stop.clone().drop_guard();
    let mut tasks = JoinSet::new();
    let mut handles = vec![];
    let mut listeners = vec![];
    for (index, item) in spec["targets"].as_array().unwrap().iter().enumerate() {
        let id = item["id"].as_str().unwrap();
        let pool = item["pool"] == true;
        let config = crate::config::AgentConfig::from_lookup(|name| match name {
            "DOCKER_HOST" => Some(format!("tcp://127.0.0.1:{}", spec["docker"][index])),
            "CITADEL_AGENT_ID" => Some(id.into()),
            "CITADEL_CORE_PUBLIC_KEY" => Some(STANDARD.encode(core.as_bytes())),
            "CITADEL_AGENT_MODE" if edge => Some("edge".into()),
            "CITADEL_CORE_URL" => Some(format!("https://localhost:{}", spec["intake"])),
            "CITADEL_EDGE_CORE_CA_CERTIFICATE_PATH" => {
                Some(path.join("cert.pem").display().to_string())
            }
            "CITADEL_EDGE_AGENT_PROFILE" => Some(
                if pool {
                    "edge-build-agent"
                } else {
                    "edge-agent"
                }
                .into(),
            ),
            "CITADEL_EDGE_ENROLLMENT_TOKEN" => item["token"].as_str().map(str::to_owned),
            "CITADEL_EDGE_AGENT_KEY_PATH" => {
                Some(path.join(format!("{id}.key")).display().to_string())
            }
            "CITADEL_EDGE_IDENTITY_PATH" => {
                Some(path.join(format!("{id}.json")).display().to_string())
            }
            _ => None,
        })
        .unwrap();
        let parts = crate::composition::build(&config).await.unwrap();
        if let Some(agent) = parts.edge {
            let shutdown = stop.clone();
            tasks.spawn(async move { agent.run(shutdown).await.unwrap() });
            continue;
        }
        let audience = if bound && pool {
            format!("BuildAgentPool/{id}")
        } else {
            id.to_owned()
        };
        let runtime = Runtime::new(parts.docker, stop.clone(), None);
        let router = direct::router(runtime, core.clone(), &audience);
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).unwrap();
        let key = Arc::new(SigningKey::from_bytes(&seed).unwrap());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        listeners.push(json!({
            "port":listener.local_addr().unwrap().port(),
            "pin":STANDARD.encode(key.verifying_key().as_bytes())
        }));
        let handle = axum_server::Handle::new();
        let server = axum_server::from_tcp(listener)
            .unwrap()
            .handle(handle.clone());
        handles.push(handle);
        let verifier = core.clone();
        let config = tls.clone().unwrap();
        tasks.spawn(async move {
            if bound {
                let router = direct::session::routes(router, &audience, verifier, key);
                server
                    .acceptor(direct::session::Listener::new(config))
                    .serve(router.into_make_service())
                    .await
                    .unwrap();
            } else {
                server
                    .acceptor(crate::app::tls_acceptor(config))
                    .serve(router.into_make_service())
                    .await
                    .unwrap();
            }
        });
    }
    reply(json!(listeners));
    assert!(read().await.is_null());
    stop.cancel();
    for handle in handles {
        handle.shutdown();
    }
    while let Some(t) = tasks.join_next().await {
        t.unwrap();
    }
}

// Forward encrypted TCP payloads without terminating TLS or recording data.
async fn relay(from: TcpStream, to: TcpStream, counts: Arc<[AtomicU64; 3]>) {
    async fn pump(
        mut input: tokio::net::tcp::ReadHalf<'_>,
        mut output: tokio::net::tcp::WriteHalf<'_>,
        count: &AtomicU64,
    ) -> std::io::Result<()> {
        let mut buf = vec![0; 16384];
        loop {
            let n = input.read(&mut buf).await?;
            if n == 0 {
                return output.shutdown().await;
            }
            count.fetch_add(n as u64, Ordering::Relaxed);
            output.write_all(&buf[..n]).await?;
        }
    }
    let (mut from, mut to) = (from, to);
    from.set_nodelay(true).unwrap();
    to.set_nodelay(true).unwrap();
    counts[2].fetch_add(1, Ordering::Relaxed);
    let (a, b) = from.split();
    let (c, d) = to.split();
    let _ = tokio::try_join!(pump(a, d, &counts[0]), pump(c, b, &counts[1]));
}

fn mock_daemon(index: usize) -> Router {
    let containers: Vec<_> = (0..24)
        .map(|i| {
            json!({
                "Id":format!("container-{i}"), "Names":[format!("/web-{i}")],
                "Image":"example/web:1.0", "State":"running", "Status":"Up 2 hours",
                "Labels":{"environment":"production","service":"web"},
                "Ports":[{"PrivatePort":80,"PublicPort":8000+i,"Type":"tcp"}]
            })
        })
        .collect();
    let version = Json(json!({"Version":"29","ApiVersion":"1.49","MinAPIVersion":"1.41"}));
    let info = Json(json!({
        "ID":format!("fixture-{index:03}"), "Name":"test",
        "ServerVersion":"29","NCPU":4,"MemTotal":8589934592_i64
    }));
    Router::new()
        .route("/_ping",get("OK"))
        .route("/version",get(version))
        .route("/{version}/containers/json",get(Json(containers)))
        .route("/{version}/info",get(info))
        .route("/{version}/events",get(||async {
            axum::body::Body::from_stream(async_stream::stream!{
                let event = concat!(
                    r#"{"Type":"service","Action":"create","Actor":{"ID":"service"},"scope":"swarm"}"#,
                    "\n"
                );
                yield Ok::<_,std::io::Error>(bytes::Bytes::from_static(event.as_bytes()));
                std::future::pending::<()>().await;
            })
        }))
}

#[derive(Clone, Copy)]
enum RelayAction {
    Disconnect,
    Drain,
}

pub(super) async fn io() {
    let size: usize = std::env::var("CITADEL_TEST_FLEET_SIZE")
        .unwrap()
        .parse()
        .unwrap();
    assert!(matches!(size, 1 | 10 | 100));
    let mut services = JoinSet::new();
    let mut docker_ports = vec![];
    for index in 0..size + usize::from(super::idle_seconds() == 0) {
        let docker = TcpListener::bind("127.0.0.1:0").await.unwrap();
        docker_ports.push(docker.local_addr().unwrap().port());
        let mock = mock_daemon(index);
        services.spawn(async move { axum::serve(docker, mock).await.unwrap() });
    }
    reply(json!(docker_ports));
    let counts = Arc::new([const { AtomicU64::new(0) }; 3]);
    let mut ports = vec![];
    let routes = read().await;
    let (control, _) = tokio::sync::watch::channel(RelayAction::Disconnect);
    let (ack, mut closed) = tokio::sync::mpsc::channel(1);
    for port in routes.as_array().unwrap() {
        let target = u16::try_from(port.as_u64().unwrap()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        ports.push(listener.local_addr().unwrap().port());
        let counters = counts.clone();
        let mut control = control.subscribe();
        let ack = ack.clone();
        services.spawn(async move {
            let mut active = JoinSet::new();
            loop {
                tokio::select! {
                    _ = control.changed() => {
                        let action = *control.borrow_and_update();
                        match action {
                            RelayAction::Disconnect => active.shutdown().await,
                            RelayAction::Drain => {
                                // Each Direct target has its own relay. Wait for
                                // retired connections to close without forcing them.
                                while active.len() > 1 {
                                    active.join_next().await.unwrap().unwrap();
                                }
                                assert_eq!(active.len(), 1);
                            }
                        }
                        ack.send(()).await.unwrap();
                    }
                    Some(t) = active.join_next() => t.unwrap(),
                    result = listener.accept() => {
                        let (stream, _) = result.unwrap();
                        let count = counters.clone();
                        active.spawn(async move {
                            let upstream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, target)).await.unwrap();
                            relay(stream, upstream, count).await;
                        });
                    }
                }
            }
        });
    }
    reply(json!(ports));
    loop {
        match read().await {
            Value::Null => break,
            Value::String(action) if matches!(action.as_str(), "disconnect" | "drain") => {
                let listeners = control.receiver_count();
                control
                    .send(if action == "drain" {
                        RelayAction::Drain
                    } else {
                        RelayAction::Disconnect
                    })
                    .unwrap();
                for _ in 0..listeners {
                    closed.recv().await.unwrap();
                }
            }
            Value::String(action) if action == "sample" => {}
            _ => panic!("invalid sample command"),
        }
        reply(json!(counts.each_ref().map(|n| n.load(Ordering::Relaxed))));
    }
    services.shutdown().await;
}
