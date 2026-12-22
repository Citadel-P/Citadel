use super::{
    super::test_tls::Certificates,
    workload::{self, Client},
};
use citadel_adapters::{
    connectors::{
        agent::client::{AgentClient, AgentRequestSigner},
        edge::{EdgeIntake, EdgeRegistry, EdgeRuntime, EdgeTarget},
    },
    persistence::postgres::platforms::edge::store::PostgresEdgeStore,
};
use citadel_contracts::citadel::edge::v1::edge_agent_service_server::EdgeAgentServiceServer;
use citadel_platforms::management::DirectTarget;
use serde_json::{Value, json};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdout, Command},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Worker {
    child: Child,
    output: Lines<BufReader<ChildStdout>>,
}
impl Worker {
    fn start(role: &str) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "direct::performance_test::mixed_fleet",
                "--ignored",
                "--nocapture",
            ])
            .env("CITADEL_TEST_FLEET_ROLE", role)
            .env_remove("CITADEL_AGENT_TEST_DATABASE_URL")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, output }
    }
    async fn receive(&mut self) -> Value {
        loop {
            let line = self
                .output
                .next_line()
                .await
                .unwrap()
                .expect("fixture exited");
            if let Some((_, data)) = line.split_once("@sample=") {
                return serde_json::from_str(data).unwrap();
            }
        }
    }
    async fn request(&mut self, msg: Value) -> Value {
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{msg}\n").as_bytes())
            .await
            .unwrap();
        self.receive().await
    }
    async fn finish(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().await.unwrap().success());
    }
}

fn ticks(pid: u32) -> u64 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let mut fields = stat.rsplit_once(')').unwrap().1.split_whitespace().skip(11);
    fields.next().unwrap().parse::<u64>().unwrap() + fields.next().unwrap().parse::<u64>().unwrap()
}

fn rss_kib(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|value| value.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .expect("Linux process RSS")
}

struct Meter {
    io: Worker,
    agent: u32,
    edge: bool,
    last: [u64; 5],
}
impl Meter {
    async fn sample(&mut self) -> [u64; 5] {
        let [a, b, n]: [u64; 3] =
            serde_json::from_value(self.io.request(json!("sample")).await).unwrap();
        let (sent, received) = if self.edge { (b, a) } else { (a, b) };
        let current = [
            ticks(std::process::id()),
            ticks(self.agent),
            sent,
            received,
            n,
        ];
        let delta = std::array::from_fn(|i| current[i] - self.last[i]);
        self.last = current;
        delta
    }
    async fn report(
        &mut self,
        phase: &str,
        at: Instant,
        calls: usize,
        times: &[u128],
        expected: Option<usize>,
    ) {
        let elapsed_us = at.elapsed().as_micros();
        let [core, agent, sent, received, sockets] = self.sample().await;
        if let Some(expected) = expected {
            assert_eq!(sockets, expected as u64, "{phase} connection count");
        }
        let latency: Vec<_> = if times.is_empty() {
            vec![]
        } else {
            [50, 95, 99]
                .map(|p| times[(p * times.len()).div_ceil(100) - 1])
                .to_vec()
        };
        eprintln!(
            "measurement {}",
            json!({
                "phase":phase,"us":elapsed_us,"calls":calls,
                "core_ticks":core,"agent_ticks":agent,
                "core_rss_kib":rss_kib(std::process::id()),"agent_rss_kib":rss_kib(self.agent),
                "sent":sent,"received":received,"connections":sockets,
                "refresh_p50_p95_p99_us":latency
            })
        );
    }
}

async fn intake(
    store: PostgresEdgeStore,
    registry: EdgeRegistry,
    cert: &Certificates,
    stop: CancellationToken,
) -> (u16, tokio_util::task::AbortOnDropHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let identity = tonic::transport::Identity::from_pem(
        std::fs::read(cert.0.join("cert.pem")).unwrap(),
        std::fs::read(cert.0.join("key.pem")).unwrap(),
    );
    let mut server = tonic::transport::Server::builder()
        .tls_config(tonic::transport::ServerTlsConfig::new().identity(identity))
        .unwrap();
    let task = tokio::spawn(async move {
        server
            .add_service(EdgeAgentServiceServer::new(EdgeIntake::new(
                store, registry,
            )))
            .serve_with_incoming_shutdown(
                futures_util::stream::unfold(listener, |l| async {
                    Some((l.accept().await.map(|p| p.0), l))
                }),
                stop.cancelled_owned(),
            )
            .await
            .unwrap();
    });
    (port, tokio_util::task::AbortOnDropHandle::new(task))
}

async fn enroll(pool: &sqlx::PgPool, store: &PostgresEdgeStore, target: DirectTarget) -> String {
    let id = target.id;
    let edge = if target.pool {
        sqlx::query(r#"INSERT INTO buildagentpools(id,name,normalizedname,createdbyactorid,provider,providerspec) VALUES($1,$2,$2,$3,'SelfManagedVm','{"$type":"SelfManagedVm","ConnectionMode":"EdgeAgent"}')"#)
            .bind(id).bind(id.to_string()).bind(citadel_identity::SYSTEM_ACTOR_ID).execute(pool).await.unwrap();
        EdgeTarget::build_pool(id)
    } else {
        sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$1::text,'EdgeAgent',0,0,0,$1::text,0,'{"$type":"Docker"}','Offline',0)"#)
            .bind(id).execute(pool).await.unwrap();
        EdgeTarget::platform(id)
    };
    store
        .create_enrollment(&edge, citadel_identity::SYSTEM_ACTOR_ID)
        .await
        .unwrap()
        .1
}

async fn edge_clients(registry: &EdgeRegistry, targets: &[DirectTarget]) -> Vec<Client> {
    let mut clients = vec![];
    for target in targets {
        let key = if target.pool {
            EdgeTarget::build_pool(target.id)
        } else {
            EdgeTarget::platform(target.id)
        };
        loop {
            if let Ok(session) = registry.get(&key) {
                clients.push(Client::Edge(EdgeRuntime { session }));
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    clients
}

pub(super) async fn run() {
    let mode = std::env::var("CITADEL_TEST_FLEET_MODE").unwrap();
    let inventory_first = mode == "inventory-renewal";
    let renewal = inventory_first || mode == "renewal";
    let mode = if renewal { "bound" } else { mode.as_str() };
    assert!(matches!(mode, "signed" | "bound" | "edge"));
    let edge = mode == "edge";
    let size: usize = std::env::var("CITADEL_TEST_FLEET_SIZE")
        .unwrap()
        .parse()
        .unwrap();
    assert!(matches!(size, 1 | 10 | 100));
    let cert = Certificates::new();
    let stop = CancellationToken::new();
    let _guard = stop.clone().drop_guard();
    let registry = EdgeRegistry::default();
    let seconds = super::idle_seconds();
    assert!(!renewal || seconds == 0);
    let count = size + usize::from(seconds == 0);
    let targets: Vec<_> = (0..count)
        .map(|i| DirectTarget {
            id: Uuid::now_v7(),
            pool: i == size,
        })
        .collect();
    let mut spec: Vec<_> = targets
        .iter()
        .map(|t| json!({"id":t.id,"pool":t.pool}))
        .collect();
    let mut io = Worker::start("io");
    let docker = io.receive().await;
    let mut server = None;
    let mut address = Value::Null;
    if edge {
        let url = std::env::var("CITADEL_AGENT_TEST_DATABASE_URL").unwrap();
        citadel_database::MigrationRunner::migrate(&url)
            .await
            .unwrap();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(8)
            .connect(&url)
            .await
            .unwrap();
        let store = PostgresEdgeStore::new(pool.clone());
        let start = Instant::now();
        for (row, target) in spec.iter_mut().zip(&targets) {
            row["token"] = json!(enroll(&pool, &store, *target).await);
        }
        eprintln!("enrollment_setup_us={}", start.elapsed().as_micros());
        let (port, task) = intake(store, registry.clone(), &cert, stop.clone()).await;
        server = Some(task);
        address = io.request(json!([port])).await[0].clone();
    }
    let mut agent = Worker::start("agent");
    let mut meter = Meter {
        io,
        agent: agent.child.id().unwrap(),
        edge,
        last: [0; 5],
    };
    if edge {
        meter.sample().await;
    }
    let start = Instant::now();
    let peers = agent
        .request(
            json!({"mode":mode,"directory":cert.0,"docker":docker,"intake":address,"targets":spec}),
        )
        .await;
    let mut clients = vec![];
    let mut direct = None;
    if edge {
        clients = edge_clients(&registry, &targets).await;
        meter.report("enroll", start, count, &[], Some(count)).await;
    } else {
        let listeners = peers.as_array().unwrap();
        let ports = meter
            .io
            .request(Value::Array(
                listeners.iter().map(|v| v["port"].clone()).collect(),
            ))
            .await;
        let mut signer = AgentRequestSigner::from_bytes(&[42; 32]).unwrap();
        if mode == "bound" {
            let pins = targets
                .iter()
                .zip(listeners)
                .map(|(t, v)| {
                    format!(
                        "{}{}={}",
                        if t.pool { "BuildAgentPool/" } else { "" },
                        t.id,
                        v["pin"].as_str().unwrap()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            signer = signer.with_enrollments(&pins).unwrap();
        }
        let base = AgentClient::lazy("https://localhost", signer, Duration::from_secs(10), false)
            .unwrap()
            .with_ca_certificate(Some(std::fs::read(cert.0.join("cert.pem")).unwrap().into()))
            .unwrap();
        direct = Some((base, ports));
    }
    let resolve = || {
        let (base, ports) = direct.as_ref().unwrap();
        let batch = base.target_batch();
        targets
            .iter()
            .enumerate()
            .map(|(i, t)| {
                Client::Direct(batch(&format!("https://localhost:{}", ports[i]), *t).unwrap())
            })
            .collect::<Vec<_>>()
    };
    meter.sample().await;
    let at = Instant::now();
    if !edge {
        clients = resolve();
    }
    if renewal {
        // Only Core's clock advances. Each new socket authenticates against
        // the real Agent, which retains its ordinary wall-clock deadlines.
        workload::cold(&clients).await;
        meter.report("cold", at, count, &[], Some(count)).await;
        for _ in 0..super::RENEWALS {
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(super::RENEWAL_STEP_SECS)).await;
            tokio::time::resume();
            let start = Instant::now();
            if inventory_first {
                workload::reconnect(&clients).await;
                // Require the old sockets to drain before another probe can
                // evict a stale cached stream and mask a retention bug.
                tokio::time::timeout(Duration::from_secs(2), meter.io.request(json!("drain")))
                    .await
                    .expect("retired connections still open before health probes");
                meter
                    .report("inventory-renewal", start, count, &[], Some(count))
                    .await;
                let start = Instant::now();
                workload::probes(&clients[..size]).await;
                meter.report("reprobe", start, size, &[], Some(0)).await;
            } else {
                workload::cold(&clients).await;
                meter
                    .report("renewal", start, count, &[], Some(count))
                    .await;
            }
        }
    } else if seconds > 0 {
        workload::probes(&clients).await;
        meter
            .report("cold", at, count, &[], Some(if edge { 0 } else { count }))
            .await;
        let mut cadence = tokio::time::interval(Duration::from_secs(5));
        cadence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        cadence.tick().await;
        let mut start = Instant::now();
        for round in 1..=seconds / 5 {
            cadence.tick().await;
            workload::probes(&clients).await;
            if round.is_multiple_of(2) {
                meter.report("idle", start, size * 2, &[], None).await;
                start = Instant::now();
            }
        }
    } else {
        workload::cold(&clients).await;
        meter
            .report("cold", at, count, &[], Some(if edge { 0 } else { count }))
            .await;
        let at = Instant::now();
        workload::inventory(&clients[0]).await;
        meter.report("inventory", at, 1024, &[], Some(0)).await;
        let at = Instant::now();
        let samples = workload::mixed(&clients, 400 / size).await;
        meter
            .report("mixed", at, samples.len() * 4 + 40, &samples, Some(0))
            .await;
        let at = Instant::now();
        meter.io.request(json!("disconnect")).await;
        if edge {
            for c in &clients {
                if let Client::Edge(c) = c {
                    c.session.closed().await;
                }
            }
            clients = edge_clients(&registry, &targets).await;
        }
        workload::reconnect(&clients).await;
        meter.report("reconnect", at, count, &[], Some(count)).await;
    }
    drop(clients);
    agent.finish().await;
    stop.cancel();
    if let Some(task) = server {
        task.await.unwrap();
    }
    meter.io.finish().await;
}
