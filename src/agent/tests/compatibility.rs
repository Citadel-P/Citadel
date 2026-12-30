//! Real protocol operations on the disposable daemon supplied by test-agent-compatibility.sh.
#[path = "compatibility/scaling.rs"]
mod scaling;
#[path = "compatibility/swarm.rs"]
mod swarm;
use base64::{Engine, engine::general_purpose::STANDARD};
use citadel_adapters::{
    connectors::{
        agent::client::{AgentClient, AgentRequestSigner},
        edge::{EdgeIntake, EdgeRegistry, EdgeSession, EdgeTarget},
    },
    persistence::postgres::platforms::edge::store::PostgresEdgeStore,
};
use citadel_agent_auth::SigningKey;
use citadel_contracts::citadel::{
    edge::v1::{EdgeCommandKind as Kind, edge_agent_service_server::EdgeAgentServiceServer},
    images::v1::*,
    stacks::v1::*,
    swarm::v1::*,
};
use citadel_platforms::security::PolicyMode;
use futures_util::{StreamExt, stream::BoxStream};
use prost::Message;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use tonic::{Request, Status, metadata::MetadataValue, transport::Channel};
use uuid::Uuid;

const PASSWORD: &str = "compatibility-password";
const SECRET: &str = "compatibility-build-secret";

fn sign<T: Message>(audience: &str, value: T, path: &'static str) -> Request<T> {
    let time = chrono::Utc::now().timestamp().to_le_bytes();
    let nonce = *Uuid::now_v7().as_bytes();
    let hash = Sha256::digest(value.encode_to_vec());
    let audience = Sha256::digest(audience.as_bytes());
    let signature = SigningKey::from_bytes(&[42; 32])
        .unwrap()
        .sign(
            &[
                b"citadel-direct-v3\0".as_slice(),
                &audience,
                &time[..],
                &nonce,
                path.as_bytes(),
                &hash,
            ]
            .concat(),
        )
        .unwrap();
    let mut request = Request::new(value);
    for (key, value) in [
        ("x-audience-sha256-bin", &audience[..]),
        ("x-timestamp-bin", &time[..]),
        ("x-nonce-bin", &nonce),
        ("x-content-sha256-bin", &hash),
        ("x-signature-bin", &signature),
    ] {
        request
            .metadata_mut()
            .insert_bin(key, MetadataValue::from_bytes(value));
    }
    request
}

enum Wire {
    Direct(Channel, String),
    Edge(Arc<EdgeSession>),
}
impl Wire {
    async fn stream<Q, R>(
        &self,
        kind: Kind,
        path: &'static str,
        value: Q,
    ) -> BoxStream<'static, Result<R, Status>>
    where
        Q: Message + Default + Send + Sync + 'static,
        R: Message + Default + Send + Sync + 'static,
    {
        match self {
            Self::Direct(channel, audience) => {
                let mut client = tonic::client::Grpc::new(channel.clone());
                client.ready().await.unwrap();
                client
                    .server_streaming(
                        sign(audience, value, path),
                        axum::http::uri::PathAndQuery::from_static(path),
                        tonic_prost::ProstCodec::default(),
                    )
                    .await
                    .unwrap()
                    .into_inner()
                    .boxed()
            }
            Self::Edge(session) => {
                let mut command = session
                    .command(kind, value.encode_to_vec(), Duration::from_secs(90), true)
                    .unwrap();
                Box::pin(async_stream::try_stream! {
                    while let Some(bytes) = command.next(&CancellationToken::new()).await.map_err(|e| Status::unknown(e.to_string()))? {
                        yield R::decode(bytes.as_slice()).map_err(|e| Status::internal(e.to_string()))?;
                    }
                })
            }
        }
    }
    async fn unary<Q, R>(&self, kind: Kind, path: &'static str, value: Q) -> R
    where
        Q: Message + Default + Send + Sync + 'static,
        R: Message + Default + Send + Sync + 'static,
    {
        match self {
            Self::Direct(channel, audience) => {
                let mut client = tonic::client::Grpc::new(channel.clone());
                client.ready().await.unwrap();
                client
                    .unary(
                        sign(audience, value, path),
                        axum::http::uri::PathAndQuery::from_static(path),
                        tonic_prost::ProstCodec::default(),
                    )
                    .await
                    .unwrap()
                    .into_inner()
            }
            Self::Edge(session) => {
                let mut command = session
                    .command(kind, value.encode_to_vec(), Duration::from_secs(30), false)
                    .unwrap();
                let bytes = command
                    .next(&CancellationToken::new())
                    .await
                    .unwrap()
                    .unwrap();
                assert!(
                    command
                        .next(&CancellationToken::new())
                        .await
                        .unwrap()
                        .is_none()
                );
                R::decode(bytes.as_slice()).unwrap()
            }
        }
    }
}

async fn docker_output(args: &[&str]) -> std::process::Output {
    tokio::time::timeout(
        Duration::from_secs(60),
        tokio::process::Command::new("docker")
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .unwrap()
    .unwrap()
}

async fn docker(args: &[&str]) -> String {
    let output = docker_output(args).await;
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

struct Fixture {
    root: PathBuf,
    stop: CancellationToken,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.cancel();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn auth(password: &str) -> String {
    STANDARD.encode(serde_json::json!({"serveraddress":"registry:5000","username":"fixture","password":password}).to_string())
}
async fn image_result(
    mut stream: BoxStream<'static, Result<ImageBuildResponse, Status>>,
    success: bool,
) -> Vec<String> {
    tokio::time::timeout(Duration::from_secs(90), async {
        let mut completed = 0;
        let mut errors = Vec::new();
        while let Some(item) = stream.next().await {
            let item = item.unwrap();
            assert!(
                !format!("{item:?}").contains(SECRET),
                "Build secret leaked into progress"
            );
            if let Some(error) = item.error_message.filter(|v| !v.is_empty()) {
                assert!(!success, "unexpected build failure: {error}");
                errors.push(error);
            }
            if item.status.as_deref() == Some("completed") {
                completed += 1;
            }
        }
        assert_eq!(completed, usize::from(success));
        assert_eq!(!errors.is_empty(), !success);
        errors
    })
    .await
    .unwrap()
}
async fn current_session(
    registry: &EdgeRegistry,
    target: &EdgeTarget,
    previous: Option<Uuid>,
) -> Arc<EdgeSession> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Ok(session) = registry.get(target)
                && Some(session.id) != previous
            {
                // Core registers its session before Agent persists SessionAccepted.
                // A completed command proves that Agent finished accepting it.
                let mut health = session
                    .command(
                        Kind::PlatformCheckHealth,
                        Vec::new(),
                        Duration::from_secs(5),
                        false,
                    )
                    .unwrap();
                health
                    .next(&CancellationToken::new())
                    .await
                    .unwrap()
                    .unwrap();
                return session;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Agent must enroll/reconnect to the real Core intake")
}

async fn start_agent(values: &HashMap<&str, String>) -> (tokio::process::Child, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let address = format!("http://127.0.0.1:{port}");
    let mut child =
        tokio::process::Command::new(if std::path::Path::new("/app/citadel-agent").exists() {
            "/app/citadel-agent"
        } else {
            env!("CARGO_BIN_EXE_citadel-agent")
        })
        .envs(values)
        .env("CITADEL_AGENT_ID", "7fb4c244-485a-4b80-9611-b29e456adf65")
        .env("CITADEL_AGENT_PORT", port.to_string())
        .kill_on_drop(true)
        .spawn()
        .expect("packaged Agent executable");
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            assert!(
                child.try_wait().unwrap().is_none(),
                "Agent exited during startup"
            );
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Agent listener startup");
    (child, address)
}

#[tokio::test]
#[ignore = "requires test-agent-compatibility.sh; never run on a shared Docker daemon"]
async fn direct_and_edge_build_pools_execute_real_docker_operations() {
    check_profiles(false).await;
}

#[tokio::test]
#[ignore = "requires an isolated compatibility daemon with redis:7-alpine and a disposable database"]
async fn direct_and_edge_mount_managed_files() {
    check_profiles(true).await;
}

async fn release_profile(
    pool: &sqlx::PgPool,
    store: &PostgresEdgeStore,
    profile: &str,
    target: &EdgeTarget,
) {
    if profile == "direct" {
        return;
    }
    store.revoke(target).await.unwrap();
    if profile == "edge-agent" {
        // Revocation retains the platform's daemon identity. The next test uses the
        // same daemon with a fresh platform, so retire this fixture owner as well.
        let deleted =
            sqlx::query("DELETE FROM platforms WHERE id=$1 AND connectortype='EdgeAgent'")
                .bind(target.platform_id)
                .execute(pool)
                .await
                .unwrap();
        assert_eq!(deleted.rows_affected(), 1);
    }
}

async fn check_profiles(files_only: bool) {
    assert!(
        docker(&["info", "--format", "{{.Name}}"])
            .await
            .starts_with("citadel-agent-compat-"),
        "refusing a non-fixture Docker daemon"
    );
    let docker_host = std::env::var("DOCKER_HOST").unwrap();
    let database = std::env::var("CITADEL_AGENT_TEST_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&database)
        .await
        .unwrap();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&database)
        .await
        .unwrap();
    let fixture = Fixture {
        root: std::env::temp_dir().join(format!("compatibility-{}", Uuid::now_v7())),
        stop: CancellationToken::new(),
    };
    std::fs::create_dir(&fixture.root).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core_url = format!("http://{}", listener.local_addr().unwrap());
    let registry = EdgeRegistry::default();
    let store = PostgresEdgeStore::new(pool.clone());
    let intake = EdgeIntake::new(store.clone(), registry.clone());
    let stop = fixture.stop.clone();
    let core = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(EdgeAgentServiceServer::new(intake))
            .serve_with_incoming_shutdown(
                futures_util::stream::unfold(listener, |listener| async {
                    Some((listener.accept().await.map(|v| v.0), listener))
                }),
                stop.cancelled_owned(),
            )
            .await
            .unwrap();
    });

    for profile in ["direct", "edge-agent", "edge-build-agent"] {
        if files_only && profile == "edge-build-agent" {
            continue;
        }
        let id = Uuid::now_v7();
        let target = if profile == "edge-build-agent" {
            EdgeTarget::build_pool(id)
        } else {
            EdgeTarget::platform(id)
        };
        let token = if profile != "direct" {
            if profile == "edge-build-agent" {
                sqlx::query("INSERT INTO buildagentpools(id,name,normalizedname,createdbyactorid,provider,providerspec) VALUES($1,$2,$2,$3,'SelfManagedVm','{\"$type\":\"SelfManagedVm\",\"ConnectionMode\":\"EdgeAgent\"}')")
                    .bind(id).bind(id.to_string()).bind(citadel_identity::SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
            } else {
                sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$1::text,'EdgeAgent',0,0,0,$1::text,0,'{\"$type\":\"Docker\"}','Offline',0)")
                    .bind(id).execute(&pool).await.unwrap();
            }
            Some(
                store
                    .create_enrollment(&target, citadel_identity::SYSTEM_ACTOR_ID)
                    .await
                    .unwrap()
                    .1,
            )
        } else {
            None
        };
        let mut values = HashMap::from([
            // Fault probes intentionally retain uncertain attempts until fixture teardown.
            ("CITADEL_AGENT_BUILD_SLOTS", "4".into()),
            (
                "CITADEL_AGENT_ID",
                "7fb4c244-485a-4b80-9611-b29e456adf65".into(),
            ),
            ("DOCKER_HOST", docker_host.clone()),
            (
                "CITADEL_CORE_PUBLIC_KEY",
                AgentRequestSigner::from_bytes(&[42; 32])
                    .unwrap()
                    .public_key_base64(),
            ),
        ]);
        if let Some(token) = token {
            values.extend([
                ("CITADEL_AGENT_MODE", "edge".into()),
                ("CITADEL_CORE_URL", core_url.clone()),
                ("CITADEL_EDGE_AGENT_PROFILE", profile.into()),
                ("CITADEL_EDGE_ENROLLMENT_TOKEN", token),
                (
                    "CITADEL_EDGE_AGENT_KEY_PATH",
                    fixture
                        .root
                        .join(format!("{profile}.key"))
                        .display()
                        .to_string(),
                ),
                (
                    "CITADEL_EDGE_IDENTITY_PATH",
                    fixture
                        .root
                        .join(format!("{profile}.identity"))
                        .display()
                        .to_string(),
                ),
            ]);
        }
        let (mut running, address) = start_agent(&values).await;
        let wire = if profile == "direct" {
            let client = AgentClient::connect(
                &address,
                AgentRequestSigner::from_bytes(&[42; 32])
                    .unwrap()
                    .for_agent("7fb4c244-485a-4b80-9611-b29e456adf65".parse().unwrap()),
                Duration::from_secs(30),
                true,
            )
            .await
            .unwrap();
            client.handshake(&CancellationToken::new()).await.unwrap();
            assert!(
                client
                    .check_build_host(&CancellationToken::new())
                    .await
                    .unwrap()
                    .available
            );
            Wire::Direct(
                Channel::from_shared(address.clone())
                    .unwrap()
                    .connect()
                    .await
                    .unwrap(),
                "7fb4c244-485a-4b80-9611-b29e456adf65".into(),
            )
        } else {
            let first = current_session(&registry, &target, None).await;
            let key = std::fs::read(values["CITADEL_EDGE_AGENT_KEY_PATH"].as_str()).unwrap();
            // Restart without the enrollment credential; the durable Build Pool identity must survive.
            running.kill().await.unwrap();
            values.remove("CITADEL_EDGE_ENROLLMENT_TOKEN");
            (running, _) = start_agent(&values).await;
            let next = current_session(&registry, &target, Some(first.id)).await;
            assert_eq!(first.agent_id, next.agent_id);
            assert_eq!(
                key,
                std::fs::read(values["CITADEL_EDGE_AGENT_KEY_PATH"].as_str()).unwrap()
            );
            Wire::Edge(next)
        };
        if files_only {
            check_files(&wire, id).await;
            running.kill().await.unwrap();
            release_profile(&pool, &store, profile, &target).await;
            println!("{profile} verified managed files after restart");
            continue;
        }
        let ready: CheckBuildHostResponse = wire
            .unary(
                Kind::ImageCheckBuildHost,
                "/citadel.images.v1.ImageService/CheckBuildHost",
                (),
            )
            .await;
        assert!(ready.available);
        let process =
            std::fs::read_to_string(format!("/proc/{}/status", running.id().unwrap())).unwrap();
        let resident = process
            .lines()
            .find(|line| line.starts_with("VmRSS:"))
            .unwrap();
        println!("{profile}: idle Agent {resident}");
        let image = format!("registry:5000/compat-{profile}:{}", id.simple());
        let context = fixture.root.join(profile);
        std::fs::create_dir(&context).unwrap();
        std::fs::write(
            context.join("Dockerfile"),
            "FROM compatibility-base:local\nRUN exit 7\n",
        )
        .unwrap();
        image_result(
            wire.stream(
                Kind::ImageBuildStream,
                "/citadel.images.v1.ImageService/Build",
                BuildImageRequest {
                    admission_authority_id: ready.admission_authority_id.clone(),
                    admission_generation: ready.admission_generation,
                    run_id: Uuid::now_v7().to_string(),
                    attempt_id: Uuid::now_v7().to_string(),
                    context_directory: context.display().to_string(),
                    dockerfile_path: context.join("Dockerfile").display().to_string(),
                    timeout_seconds: 60,
                    ..Default::default()
                },
            )
            .await,
            false,
        )
        .await;
        let after_failure: CheckBuildHostResponse = wire
            .unary(
                Kind::ImageCheckBuildHost,
                "/citadel.images.v1.ImageService/CheckBuildHost",
                (),
            )
            .await;
        assert_eq!(
            (
                after_failure.occupied_builds,
                after_failure.uncertain_builds
            ),
            (0, 0),
            "a confirmed failed Dockerfile must release capacity without Agent restart"
        );
        std::fs::write(context.join("Dockerfile"), "FROM compatibility-base:local\nRUN --mount=type=secret,id=fixture,required=true test -s /run/secrets/fixture && echo built > /marker\nCMD [\"sleep\",\"300\"]\n").unwrap();
        let archive = tokio::process::Command::new("tar")
            .args(["-C", context.to_str().unwrap(), "-cf", "-", "."])
            .output()
            .await
            .unwrap();
        assert!(archive.status.success());
        let mut build = BuildImageRequest {
            admission_authority_id: ready.admission_authority_id.clone(),
            admission_generation: ready.admission_generation,
            run_id: uuid::Uuid::now_v7().to_string(),
            attempt_id: uuid::Uuid::now_v7().to_string(),
            push_to_registry: true,
            context_archive: archive.stdout,
            dockerfile_archive_path: Some("Dockerfile".into()),
            tags: vec![image.clone()],
            timeout_seconds: 60,
            build_secrets: vec![BuildImageSecret {
                id: "fixture".into(),
                value: SECRET.into(),
            }],
            ..Default::default()
        };
        image_result(
            wire.stream(
                Kind::ImageBuildStream,
                "/citadel.images.v1.ImageService/Build",
                build.clone(),
            )
            .await,
            true,
        )
        .await;
        assert_eq!(
            docker(&[
                "run",
                "--rm",
                &image,
                "sh",
                "-c",
                "test ! -e /run/secrets/fixture && cat /marker"
            ])
            .await,
            "built"
        );
        assert!(!docker(&["image", "inspect", &image]).await.contains(SECRET));
        for password in ["wrong-password", PASSWORD] {
            if password == PASSWORD {
                build.run_id = uuid::Uuid::now_v7().to_string();
                build.attempt_id = uuid::Uuid::now_v7().to_string();
                image_result(
                    wire.stream(
                        Kind::ImageBuildStream,
                        "/citadel.images.v1.ImageService/Build",
                        build.clone(),
                    )
                    .await,
                    true,
                )
                .await;
            }
            image_result(
                wire.stream(
                    Kind::ImagePushStream,
                    "/citadel.images.v1.ImageService/Push",
                    PushImageRequest {
                        admission_authority_id: build.admission_authority_id.clone(),
                        run_id: build.run_id.clone(),
                        attempt_id: build.attempt_id.clone(),
                        image_reference: image.clone(),
                        registry_auth: Some(auth(password)),
                    },
                )
                .await,
                password == PASSWORD,
            )
            .await;
        }
        docker(&["image", "rm", &image]).await;
        let mut pull: BoxStream<'_, Result<PullImageResponse, Status>> = wire
            .stream(
                Kind::ImagePullStream,
                "/citadel.images.v1.ImageService/Pull",
                PullImageRequest {
                    from_image: image.clone(),
                    auth: Some(auth(PASSWORD)),
                    ..Default::default()
                },
            )
            .await;
        while let Some(item) = pull.next().await {
            assert!(item.unwrap().error_message.is_none());
        }
        assert!(
            !docker(&[
                "image",
                "inspect",
                &image,
                "--format",
                "{{json .RepoDigests}}"
            ])
            .await
            .is_empty()
        );

        for swarm in [false, true] {
            let project = format!(
                "compat-{}-{}",
                if swarm { "swarm" } else { "compose" },
                id.simple()
            );
            let request = StackApplyRequest {
                workload_admission_json: serde_json::to_string(
                    &citadel_platforms::security::WorkloadAdmission {
                        policy: citadel_platforms::security::WorkloadPolicy {
                            mode: citadel_platforms::security::PolicyMode::Evaluate,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                )
                .unwrap(),
                stack_name: project.clone(),
                project_name: Some(project.clone()),
                registry_auth: Some(STANDARD.encode(format!("fixture:{PASSWORD}"))),
                registry_host: Some("registry:5000".into()),
                orchestration_mode: i32::from(swarm),
                compose_file_content: Some(format!(
                    "services:\n  fixture:\n    image: {image}\n    command: ['sleep', '300']\n"
                )),
                ..Default::default()
            };
            let mut stack: BoxStream<'_, Result<StackApplyResponse, Status>> = wire
                .stream(
                    Kind::StackApplyWithAdmissionStream,
                    "/citadel.stacks.v1.StackService/ApplyWithAdmission",
                    request,
                )
                .await;
            let mut completed = 0;
            let mut final_statuses = Vec::new();
            while let Some(item) = stack.next().await {
                let item = item.unwrap();
                if item.r#type == 4 {
                    assert_eq!(item.exit_code, Some(0), "{profile}: {item:?}");
                    completed += 1;
                    if let Some(status) = item.stack_status {
                        final_statuses.push(status);
                    }
                }
            }
            assert!(completed > 0, "{profile}: stack stream never completed");
            assert_eq!(final_statuses, ["Healthy"], "{profile}");
            if swarm {
                tokio::time::timeout(Duration::from_secs(45), async {
                    loop {
                        if docker(&["stack", "services", &project, "--format", "{{.Replicas}}"])
                            .await
                            == "1/1"
                        {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                })
                .await
                .expect("Swarm stack must run its authenticated image");
                swarm::remove_stack(&project).await;
            } else {
                let ids = docker(&[
                    "ps",
                    "-aq",
                    "--filter",
                    &format!("label=com.docker.compose.project={project}"),
                ])
                .await;
                assert!(!ids.is_empty());
                for id in ids.lines() {
                    docker(&["rm", "-f", id]).await;
                }
                docker(&["network", "rm", &format!("{project}_default")]).await;
            }
        }
        let nodes: ListSwarmNodesResponse = wire
            .unary(
                Kind::SwarmNodeList,
                "/citadel.swarm.v1.SwarmService/ListNodes",
                ListSwarmNodesRequest::default(),
            )
            .await;
        assert_eq!(nodes.nodes.len(), 2);
        let created: SwarmResourceCreateResponse = wire
            .unary(
                Kind::SwarmSecretCreate,
                "/citadel.swarm.v1.SwarmService/CreateSecret",
                CreateSwarmSecretRequest {
                    name: format!("compat-{}", id.simple()),
                    data: b"fixture".to_vec(),
                    labels: HashMap::from([("fixture".into(), profile.into())]),
                },
            )
            .await;
        let _: () = wire
            .unary(
                Kind::SwarmSecretDelete,
                "/citadel.swarm.v1.SwarmService/DeleteSecret",
                DeleteSwarmSecretRequest {
                    secret_id: created.resource_id,
                },
            )
            .await;

        std::fs::write(
            context.join("Dockerfile"),
            "FROM compatibility-base:local\nRUN echo compatibility-waiting; sleep 120\n",
        )
        .unwrap();
        let slow = BuildImageRequest {
            admission_authority_id: ready.admission_authority_id.clone(),
            admission_generation: ready.admission_generation,
            run_id: uuid::Uuid::now_v7().to_string(),
            attempt_id: uuid::Uuid::now_v7().to_string(),
            context_directory: context.display().to_string(),
            dockerfile_path: context.join("Dockerfile").display().to_string(),
            timeout_seconds: 1,
            ..Default::default()
        };
        let timeout_errors = image_result(
            wire.stream(
                Kind::ImageBuildStream,
                "/citadel.images.v1.ImageService/Build",
                slow.clone(),
            )
            .await,
            false,
        )
        .await;
        assert!(
            timeout_errors
                .iter()
                .any(|error| error.contains("timed out")),
            "{timeout_errors:?}"
        );
        let mut slow = slow;
        slow.timeout_seconds = 60;
        slow.run_id = uuid::Uuid::now_v7().to_string();
        slow.attempt_id = uuid::Uuid::now_v7().to_string();
        let mut cancelled: BoxStream<'_, Result<ImageBuildResponse, Status>> = wire
            .stream(
                Kind::ImageBuildStream,
                "/citadel.images.v1.ImageService/Build",
                slow,
            )
            .await;
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let item = cancelled
                    .next()
                    .await
                    .expect("build stream ended before running")
                    .unwrap();
                assert!(item.error_message.is_none(), "{item:?}");
                if item
                    .stream
                    .as_deref()
                    .is_some_and(|line| line.contains("compatibility-waiting"))
                {
                    break;
                }
            }
        })
        .await
        .expect("build must start before cancellation");
        drop(cancelled);
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if !std::fs::read_dir("/tmp").unwrap().any(|v| {
                    v.unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("citadel-build-config-")
                }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("cancelled build must release its private credentials and process");
        running.kill().await.unwrap();
        release_profile(&pool, &store, profile, &target).await;
        println!(
            "{profile}: build, secret, auth push/pull, stacks, Swarm mutation, timeout and cancellation passed"
        );
    }
    if !files_only {
        swarm::check(&pool, &store, &registry, &core_url, &fixture.root).await;
    }
    fixture.stop.cancel();
    core.await.unwrap();
    pool.close().await;
}

async fn check_files(wire: &Wire, id: Uuid) {
    let project = format!("files-{}", id.simple());
    let name = format!("citadel-file-{}-{}", id.simple(), Uuid::now_v7().simple());
    let compose = format!(
        r#"services:
  cache:
    image: redis:${{TAG}}
    network_mode: none
    cgroup: private
    security_opt: ["no-new-privileges:true"]
    command: ["sleep","300"]
    env_file: [.env, ./env/web.env]
    environment:
      APP_MODE: production
    volumes:
      - type: volume
        source: {name}
        target: /etc/example.conf
        read_only: true
        volume:
          nocopy: true
          subpath: content
volumes:
  {name}:
    external: true
"#
    );
    let mut admission = citadel_platforms::security::WorkloadAdmission::default();
    admission.storage.read_existing = true;
    let request = StackApplyRequest {
        stack_name: project.clone(),
        project_name: Some(project.clone()),
        workload_admission_json: serde_json::to_string(&admission).unwrap(),
        source_working_directory: Some(".".into()),
        source_compose_file_paths: vec!["compose.yml".into()],
        source_env_file_paths: vec![".env".into()],
        config_volumes: [("example.conf".into(), name.clone())].into(),
        protected_dotenv: false,
        private_environment: true,
        source_files: [
            ("compose.yml", compose.as_str()),
            (".env", "TAG=7-alpine\nSITE_NAME=demo"),
            ("env/web.env", "TAG=service-only\nAPP_MODE=dev"),
            ("example.conf", "revision-one"),
        ]
        .into_iter()
        .map(|(path, text)| StackSourceFile {
            relative_path: path.into(),
            content: text.as_bytes().into(),
        })
        .collect(),
        ..Default::default()
    };
    let mut stream: BoxStream<'_, Result<StackApplyResponse, Status>> = wire
        .stream(
            Kind::StackApplyWithAdmissionStream,
            "/citadel.stacks.v1.StackService/ApplyWithAdmission",
            request.clone(),
        )
        .await;
    let mut healthy = false;
    let mut clean_checks = 0;
    while let Some(item) = stream.next().await {
        let item = item.unwrap();
        assert!(!format!("{item:?}").contains("service-only"));
        if item.r#type == StackApplyEventType::PolicyFinding as i32 {
            assert!(item.policy_rule_json.is_none());
            assert!(item.policy_service.is_none());
            assert!(item.message.is_none());
            clean_checks += 1;
        }
        if item.r#type == 4 {
            assert_eq!(item.exit_code, Some(0), "{item:?}");
            healthy |= item.stack_status.as_deref() == Some("Healthy");
        }
    }
    assert!(healthy);
    assert_eq!(clean_checks, 1);
    let container = docker(&[
        "ps",
        "-q",
        "--filter",
        &format!("label=com.docker.compose.project={project}"),
    ])
    .await;
    let container = container.trim();
    docker(&["restart", "-t", "1", container]).await;
    docker(&["exec",container,"sh","-ec",r#"test -f /etc/passwd && test "$(cat /etc/example.conf)" = revision-one && test "$TAG" = service-only && test "$SITE_NAME" = demo && test "$APP_MODE" = production"#]).await;
    // A scoped preflight rejection leaves the original container in place.
    let mut invalid = request.clone();
    invalid.service_names = vec!["cache".into()];
    invalid.source_files[0].content = compose
        .replace(
            "    volumes:",
            "    tmpfs: [/etc/example.conf/nested]\n    volumes:",
        )
        .into_bytes();
    check_failed_apply(wire, invalid, StackApplyEventType::PreflightRejected, None).await;
    docker(&[
        "exec",
        container,
        "sh",
        "-ec",
        r#"test "$APP_MODE" = production"#,
    ])
    .await;

    // The same private input is denied before execution in Enforced mode,
    // but Evaluate lets cache change before the dependent worker fails.
    let mut partial = request;
    partial.source_files[2].content = b"TAG=service-only-changed".to_vec();
    partial.source_files[0].content = compose
        .replace(
            "\nvolumes:",
            r#"
  worker:
    image: redis:7-alpine
    network_mode: none
    cgroup: private
    depends_on: [cache]
    entrypoint: ["/missing-worker"]
volumes:"#,
        )
        .into_bytes();
    check_failed_apply(
        wire,
        partial.clone(),
        StackApplyEventType::CommandCompleted,
        Some(PolicyMode::Enforced),
    )
    .await;
    docker(&[
        "exec",
        container,
        "sh",
        "-ec",
        r#"test "$TAG" = service-only"#,
    ])
    .await;
    admission.policy.mode = PolicyMode::Evaluate;
    partial.workload_admission_json = serde_json::to_string(&admission).unwrap();
    check_failed_apply(
        wire,
        partial,
        StackApplyEventType::CommandCompleted,
        Some(PolicyMode::Evaluate),
    )
    .await;
    let project_filter = format!("label=com.docker.compose.project={project}");
    let cache = docker(&[
        "ps",
        "-q",
        "--filter",
        &project_filter,
        "--filter",
        "label=com.docker.compose.service=cache",
    ])
    .await;
    docker(&[
        "exec",
        &cache,
        "sh",
        "-ec",
        r#"test "$TAG" = service-only-changed"#,
    ])
    .await;
    for member in docker(&["ps", "-aq", "--filter", &project_filter])
        .await
        .lines()
    {
        docker(&["rm", "-fv", member]).await;
    }
    use citadel_contracts::citadel::deployments::v1::{
        ApplyDeploymentRequest, ApplyDeploymentResponse, DeploymentSpec,
    };
    let deployed: ApplyDeploymentResponse = wire
        .unary(
            Kind::DeploymentApplyWithAdmission,
            "/citadel.deployments.v1.DeploymentService/ApplyWithAdmission",
            ApplyDeploymentRequest {
                name: format!("deploy-{id}"),
                image_id: "redis:7-alpine".into(),
                spec: Some(DeploymentSpec {
                    command: vec!["sleep".into(), "300".into()],
                    networks: vec!["none".into()],
                    config_targets: [
                        ("/etc/one.conf".into(), name.clone()),
                        ("/etc/two.conf".into(), name.clone()),
                    ]
                    .into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    docker(&["exec",&deployed.container_id,"sh","-ec",r#"test "$(cat /etc/one.conf)" = revision-one && test "$(cat /etc/two.conf)" = revision-one"#]).await;
    docker(&["rm", "-fv", &deployed.container_id]).await;
    docker(&["volume", "rm", &name]).await;

    if docker(&["info", "--format", "{{.Swarm.ControlAvailable}}"]).await == "true" {
        // The second service cannot reserve the first service's ingress port.
        let project = format!("swarm-files-{}", id.simple());
        let service = "{image: redis:7-alpine, ports: ['39481:80'], deploy: {replicas: 0}}";
        admission.policy = citadel_platforms::security::WorkloadPolicy::for_new_platform(true);
        let request = StackApplyRequest {
            stack_name: project.clone(),
            orchestration_mode: StackOrchestrationMode::DockerSwarm as i32,
            protected_dotenv: false,
            private_environment: true,
            workload_admission_json: serde_json::to_string(&admission).unwrap(),
            compose_file_content: Some(format!(
                "services:\n  web: {service}\n  other: {service}\n"
            )),
            ..Default::default()
        };
        check_failed_apply(wire, request, StackApplyEventType::CommandCompleted, None).await;
        let services = docker(&["stack", "services", "-q", &project]).await;
        assert_eq!(services.lines().count(), 1);
        swarm::remove_stack(&project).await;
    }
}

async fn check_failed_apply(
    wire: &Wire,
    request: StackApplyRequest,
    expected: StackApplyEventType,
    finding_mode: Option<PolicyMode>,
) {
    let swarm = request.orchestration_mode == StackOrchestrationMode::DockerSwarm as i32;
    let mut stream: BoxStream<'_, Result<StackApplyResponse, Status>> = wire
        .stream(
            Kind::StackApplyWithAdmissionStream,
            "/citadel.stacks.v1.StackService/ApplyWithAdmission",
            request,
        )
        .await;
    let mut last = None;
    let mut findings = Vec::new();
    let mut port_conflict = false;
    while let Some(frame) = stream.next().await {
        let frame = frame.unwrap();
        if swarm {
            assert!(!format!("{frame:?}").contains("39481"));
            port_conflict |= frame.r#type == StackApplyEventType::SystemMessage as i32
                && frame
                    .message
                    .as_deref()
                    .is_some_and(|s| s.contains("published port is already in use"));
        }
        assert!(!format!("{frame:?}").contains("service-only"));
        assert!(frame.policy_service.is_none());
        if frame.r#type == StackApplyEventType::PolicyFinding as i32 {
            findings.push(frame.policy_rule_json.clone().unwrap());
        }
        last = Some(frame);
    }
    let completion = last.unwrap();
    assert!(!swarm || port_conflict);
    assert_eq!(completion.r#type, expected as i32, "{completion:?}");
    assert_eq!(completion.stack_status.as_deref(), Some("Failed"));
    assert_eq!(completion.exit_code, Some(1));
    let rule = serde_json::to_string(&citadel_stacks::StackPolicyRule::NoNewPrivileges).unwrap();
    assert_eq!(
        findings,
        vec![rule.clone(); usize::from(finding_mode.is_some())]
    );
    assert_eq!(
        completion.policy_rule_json,
        (finding_mode == Some(PolicyMode::Enforced)).then_some(rule)
    );
}
