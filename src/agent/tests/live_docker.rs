//! Opt-in tests create only uniquely named, disposable Docker resources.
use base64::{Engine, engine::general_purpose::STANDARD};
use citadel_adapters::connectors::agent::client::{AgentClient, AgentRequestSigner};
use citadel_agent::{app::Agent, config::AgentConfig};
use citadel_agent_auth::SigningKey;
use citadel_contracts::citadel::{
    containers::v1::*, deployments::v1::*, images::v1::*, networks::v1::*, volumes::v1::*,
};
use citadel_platforms::{ContainerInventoryPort, PlatformInfoPort, PlatformStatsPort};
use futures_util::StreamExt;
use prost::Message;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tonic::{Request, metadata::MetadataValue, transport::Channel};
struct Cleanup {
    prefix: String,
    stop: CancellationToken,
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        self.stop.cancel();
        for kind in ["container", "network", "volume"] {
            let names = if kind == "container" {
                vec![self.prefix.clone(), format!("{}-deployment", self.prefix)]
            } else {
                vec![self.prefix.clone()]
            };
            for name in names {
                let mut command = std::process::Command::new("docker");
                command.args([kind, "rm"]);
                if kind == "container" {
                    command.arg("-f");
                }
                let _ = command.arg(name).output();
            }
        }
    }
}
fn sign<T: Message>(audience: &str, v: T, path: &str) -> Request<T> {
    let time = chrono::Utc::now().timestamp().to_le_bytes();
    let nonce = *uuid::Uuid::now_v7().as_bytes();
    let hash = Sha256::digest(v.encode_to_vec());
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
    let mut r = Request::new(v);
    for (k, v) in [
        ("x-audience-sha256-bin", &audience[..]),
        ("x-timestamp-bin", &time[..]),
        ("x-nonce-bin", &nonce),
        ("x-content-sha256-bin", &hash),
        ("x-signature-bin", &signature),
    ] {
        r.metadata_mut().insert_bin(k, MetadataValue::from_bytes(v));
    }
    r
}
#[tokio::test]
#[ignore = "requires Docker and a locally available redis:latest image"]
async fn core_and_direct_clients_manage_disposable_resources_on_docker() {
    let prefix = format!("citadel-agent-test-{}", uuid::Uuid::now_v7().simple());
    let stop = CancellationToken::new();
    let _cleanup = Cleanup {
        prefix: prefix.clone(),
        stop: stop.clone(),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut config = AgentConfig::from_lookup(|key| match key {
        "CITADEL_AGENT_ID" => Some("7fb4c244-485a-4b80-9611-b29e456adf65".into()),
        "CITADEL_CORE_PUBLIC_KEY" => Some(
            STANDARD.encode(
                SigningKey::from_bytes(&[42; 32])
                    .unwrap()
                    .verifying_key()
                    .as_bytes(),
            ),
        ),
        "DOCKER_HOST" => std::env::var("DOCKER_HOST").ok(),
        _ => None,
    })
    .unwrap();
    config.port = port;
    let agent = Agent::bind(config).await.unwrap();
    let address = format!("http://127.0.0.1:{}", agent.local_addr().unwrap().port());
    tokio::spawn(agent.serve(stop));
    let core = AgentClient::connect(
        &address,
        AgentRequestSigner::from_bytes(&[42; 32])
            .unwrap()
            .for_agent("7fb4c244-485a-4b80-9611-b29e456adf65".parse().unwrap()),
        Duration::from_secs(30),
        true,
    )
    .await
    .unwrap();
    let info = core.get_info(&CancellationToken::new()).await.unwrap();
    assert!(!info.daemon_id.is_empty());
    let channel = Channel::from_shared(address.clone())
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut volumes = volume_service_client::VolumeServiceClient::new(channel.clone());
    let volume = volumes
        .create(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            CreateVolumeRequest {
                name: prefix.clone(),
                driver: "local".into(),
                ..Default::default()
            },
            "/citadel.volumes.v1.VolumeService/Create",
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(volume.name, prefix);
    volumes
        .inspect(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            InspectVolumeRequest {
                name: prefix.clone(),
                ..Default::default()
            },
            "/citadel.volumes.v1.VolumeService/Inspect",
        ))
        .await
        .unwrap();
    let mut networks = network_service_client::NetworkServiceClient::new(channel.clone());
    let network = networks
        .create(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            CreateNetworkRequest {
                name: prefix.clone(),
                driver: Some("bridge".into()),
                ..Default::default()
            },
            "/citadel.networks.v1.NetworkService/Create",
        ))
        .await
        .unwrap()
        .into_inner();
    networks
        .inspect(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            InspectNetworkRequest {
                id: network.id.clone(),
            },
            "/citadel.networks.v1.NetworkService/Inspect",
        ))
        .await
        .unwrap();
    let mut containers = container_service_client::ContainerServiceClient::new(channel.clone());
    let created = containers
        .create(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            CreateContainerRequest {
                name: prefix.clone(),
                image_id: "redis:latest".into(),
                command: vec![
                    "sh".into(),
                    "-c".into(),
                    "printf 'agent fixture\n'; exec sleep 300".into(),
                ],
                ..Default::default()
            },
            "/citadel.containers.v1.ContainerService/Create",
        ))
        .await
        .unwrap()
        .into_inner();
    let id = created.container_id;
    containers
        .start(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            ContainerIds {
                ids: vec![id.clone()],
            },
            "/citadel.containers.v1.ContainerService/Start",
        ))
        .await
        .unwrap();
    let inspect = containers
        .inspect(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            InspectContainerRequest {
                container_id: id.clone(),
                ..Default::default()
            },
            "/citadel.containers.v1.ContainerService/Inspect",
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(inspect.state.unwrap().running, Some(true));
    let mut exec = containers
        .exec_binary(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            ExecBinaryRequest {
                container_id: id.clone(),
                cmd: vec![
                    "sh".into(),
                    "-c".into(),
                    "printf '\\000\\377A'; printf 'err' >&2; exit 3".into(),
                ],
                ..Default::default()
            },
            "/citadel.containers.v1.ContainerService/ExecBinary",
        ))
        .await
        .unwrap()
        .into_inner();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut exits = 0;
    while let Some(v) = exec.message().await.unwrap() {
        match v.msg.unwrap() {
            exec_server_message::Msg::Output(v) => {
                if v.stream == 0 {
                    stdout.extend(v.data)
                } else {
                    stderr.extend(v.data)
                }
            }
            exec_server_message::Msg::Exit(v) => {
                assert_eq!(v.exit_code, 3);
                exits += 1;
            }
            exec_server_message::Msg::Error(e) => panic!("{e:?}"),
        }
    }
    assert_eq!(stdout, vec![0, 255, 65]);
    assert_eq!(stderr, b"err");
    assert_eq!(exits, 1);
    let open = ExecClientMessage {
        msg: Some(exec_client_message::Msg::Open(ExecOpen {
            container_id: id.clone(),
            cmd: vec![
                "sh".into(),
                "-c".into(),
                "read line; printf 'reply:%s' \"$line\"; exit 4".into(),
            ],
            tty: true,
        })),
    };
    let metadata = sign(
        "7fb4c244-485a-4b80-9611-b29e456adf65",
        open.clone(),
        "/citadel.containers.v1.ContainerService/Exec",
    )
    .metadata()
    .clone();
    let mut input = Request::new(futures_util::stream::iter([
        open,
        ExecClientMessage {
            msg: Some(exec_client_message::Msg::Stdin(ExecStdin {
                data: b"hello\n".to_vec(),
            })),
        },
    ]));
    *input.metadata_mut() = metadata;
    let mut output = containers.exec(input).await.unwrap().into_inner();
    let mut data = Vec::new();
    let mut exits = 0;
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(v) = output.message().await.unwrap() {
            match v.msg.unwrap() {
                exec_server_message::Msg::Output(v) => data.extend(v.data),
                exec_server_message::Msg::Exit(v) => {
                    assert_eq!(v.exit_code, 4);
                    exits += 1;
                }
                exec_server_message::Msg::Error(e) => panic!("{e:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert!(
        String::from_utf8_lossy(&data).contains("reply:hello"),
        "terminal output: {:?}",
        String::from_utf8_lossy(&data)
    );
    assert_eq!(exits, 1);
    let cancel = CancellationToken::new();
    // Both gRPC exec streams must clean up Docker processes when their output
    // is dropped, including output that was never polled.
    for binary in [false, true] {
        if binary {
            let stream = containers
                .exec_binary(sign(
                    "7fb4c244-485a-4b80-9611-b29e456adf65",
                    ExecBinaryRequest {
                        container_id: id.clone(),
                        cmd: vec!["sleep".into(), "300".into()],
                        attach_stdout: Some(true),
                        ..Default::default()
                    },
                    "/citadel.containers.v1.ContainerService/ExecBinary",
                ))
                .await
                .unwrap()
                .into_inner();
            drop(stream);
        } else {
            let terminal = citadel_platforms::terminal::ContainerTerminalPort::container_terminal(
                &core,
                &id,
                citadel_platforms::terminal::TerminalShell::Sh,
                &cancel,
            )
            .await
            .unwrap();
            drop(terminal.output);
        }
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let result = std::process::Command::new("docker")
                    .args(["inspect", &id, "--format", "{{json .ExecIDs}}"])
                    .output()
                    .unwrap();
                assert!(result.status.success());
                let execs: Option<Vec<String>> = serde_json::from_slice(&result.stdout).unwrap();
                if execs.is_none_or(|ids| ids.is_empty()) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("Direct exec survived disconnect");
    }
    let listed = core.list_containers(&cancel).await.unwrap();
    assert!(listed.iter().any(|v| v.id == id));
    let mut stats = core
        .stream_stats(Duration::from_secs(1), &cancel)
        .await
        .unwrap();
    let sample = tokio::time::timeout(Duration::from_secs(10), stats.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(sample.mem_total > 0);
    drop(stats);
    let mut events = core.stream_daemon_events(&cancel).await.unwrap();
    containers
        .pause(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            ContainerIds {
                ids: vec![id.clone()],
            },
            "/citadel.containers.v1.ContainerService/Pause",
        ))
        .await
        .unwrap();
    containers
        .unpause(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            ContainerIds {
                ids: vec![id.clone()],
            },
            "/citadel.containers.v1.ContainerService/Unpause",
        ))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = events.next().await.unwrap().unwrap();
            if event.container_id.as_deref() == Some(&id) && event.action == "pause" {
                break;
            }
        }
    })
    .await
    .unwrap();
    drop(events);
    let mut logs = containers
        .stream_container_logs(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            ContainerLogRequest {
                container_id: id,
                follow: Some(false),
                tail: 20,
            },
            "/citadel.containers.v1.ContainerService/StreamContainerLogs",
        ))
        .await
        .unwrap()
        .into_inner();
    let mut text = Vec::new();
    while let Some(v) = logs.message().await.unwrap() {
        text.extend(v.log);
    }
    assert!(String::from_utf8_lossy(&text).contains("agent fixture"));
    let mut images = image_service_client::ImageServiceClient::new(channel.clone());
    let inspect = images
        .inspect(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            InspectImageRequest {
                id: "redis:latest".into(),
                identity_only: false,
            },
            "/citadel.images.v1.ImageService/Inspect",
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(!inspect.id.is_empty());
    assert!(!inspect.layers.is_empty());
    let mut deployment = deployment_service_client::DeploymentServiceClient::new(channel);
    let result = deployment
        .apply_with_admission(sign(
            "7fb4c244-485a-4b80-9611-b29e456adf65",
            ApplyDeploymentRequest {
                create_only: false,
                no_new_privileges: false,
                private_cgroup_namespace: false,
                image_id: "redis:latest".into(),
                name: format!("{prefix}-deployment"),
                spec: Some(DeploymentSpec {
                    config_targets: Default::default(),
                    command: vec!["sleep".into(), "300".into()],
                    ..Default::default()
                }),
            },
            "/citadel.deployments.v1.DeploymentService/ApplyWithAdmission",
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        result.deployed_container_state,
        DeployedContainerState::Running as i32
    );
}
