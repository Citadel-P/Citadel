use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use citadel_adapters::connectors::agent::client::{AgentClient, AgentRequestSigner};
use citadel_agent::{app::Agent, config::AgentConfig};
use citadel_agent_auth::SigningKey;
use citadel_contracts::citadel::volumes::v1::{
    CreateVolumeRequest, volume_service_client::VolumeServiceClient,
};
use citadel_platforms::CreateRuntimeVolume;
use citadel_platforms::VolumeMutationPort;
use prost::Message;
use sha2::{Digest, Sha256};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use tonic::{metadata::MetadataValue, transport::Channel};

#[derive(Default)]
struct DockerState {
    calls: AtomicUsize,
    policy_memory_bytes: AtomicUsize,
    fail_network_inspection: std::sync::atomic::AtomicBool,
    hold_ping: std::sync::atomic::AtomicBool,
    hold_network: std::sync::atomic::AtomicBool,
    inspecting: tokio::sync::Notify,
    resume_inspect: tokio::sync::Notify,
    created: Mutex<Vec<serde_json::Value>>,
    requests: Mutex<Vec<(String, String, serde_json::Value)>>,
    registry_headers: Mutex<Vec<String>>,
}
struct Harness {
    id: String,
    address: String,
    state: Arc<DockerState>,
    stop: CancellationToken,
}
impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl Harness {
    async fn start() -> Self {
        let id = uuid::Uuid::now_v7().to_string();
        let state = Arc::new(DockerState::default());
        let daemon = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let daemon_address = daemon.local_addr().unwrap();
        let stop = CancellationToken::new();
        let router = Router::new()
            .fallback(mock_docker)
            .with_state(state.clone());
        let daemon_stop = stop.clone();
        tokio::spawn(async move {
            axum::serve(daemon, router)
                .with_graceful_shutdown(daemon_stop.cancelled_owned())
                .await
                .unwrap();
        });
        let mut config = AgentConfig::from_lookup(|name| match name {
            "CITADEL_AGENT_ID" => Some(id.clone()),
            "CITADEL_CORE_PUBLIC_KEY" => Some(
                STANDARD.encode(
                    SigningKey::from_bytes(&[42; 32])
                        .unwrap()
                        .verifying_key()
                        .as_bytes(),
                ),
            ),
            "DOCKER_HOST" => Some(format!("tcp://{daemon_address}")),
            _ => None,
        })
        .unwrap();
        // Let the Agent claim an ephemeral port in a single bind, even in parallel tests.
        config.port = 0;
        let agent = Agent::bind(config).await.unwrap();
        let address = format!("http://127.0.0.1:{}", agent.local_addr().unwrap().port());
        tokio::spawn(agent.serve(stop.clone()));
        Self {
            id,
            address,
            state,
            stop,
        }
    }
    async fn channel(&self) -> Channel {
        Channel::from_shared(self.address.clone())
            .unwrap()
            .connect()
            .await
            .unwrap()
    }
}
async fn mock_docker(
    State(state): State<Arc<DockerState>>,
    request: Request,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    use serde_json::json;
    state.calls.fetch_add(1, Ordering::SeqCst);
    if let Some(auth) = request.headers().get("X-Registry-Auth") {
        state
            .registry_headers
            .lock()
            .unwrap()
            .push(auth.to_str().unwrap().to_owned());
    }
    let uri = request.uri().to_string();
    let path = request.uri().path().to_owned();
    let method = request.method().to_string();
    let bytes = to_bytes(request.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    state
        .requests
        .lock()
        .unwrap()
        .push((method.clone(), uri.clone(), value.clone()));
    if path == "/v1.49/networks/net" && state.hold_network.swap(false, Ordering::SeqCst) {
        state.inspecting.notify_one();
        state.resume_inspect.notified().await;
    }
    let result=match path.as_str() {
        "/version"|"/v1.49/version" => json!({"Version":"28.0.0","ApiVersion":"1.49","MinAPIVersion":"1.41","Os":"linux","Arch":"amd64","Components":[{"Name":"BuildKit","Version":"v0.20.0"}]}),
        "/_ping"|"/v1.49/_ping"=> {
            if state.hold_ping.swap(false,Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            return "OK".into_response()
        },
        "/v1.49/info" => json!({"ID":"admission-fixture","MemoryLimit":true,"Swarm":{"NodeID":"manager","ControlAvailable":true}}),
        "/v1.49/nodes" => json!([{"ID":"manager", "Description":{"Platform":{"OS":"linux"},"Engine":{"EngineVersion":"28.0.0"}}}]),
        "/v1.49/volumes/create" => {
            state.created.lock().unwrap().push(value.clone());
            json!({"Name":value["Name"],"Driver":"local","Scope":"local","Labels":value["Labels"],"Options":value["DriverOpts"]})
        }
        "/v1.49/containers/create" if uri.contains("late-helper") => { tokio::time::sleep(Duration::from_secs(2)).await; json!({"Id":"late-helper","Warnings":[]}) },
        "/v1.49/containers/create" if uri.contains("name=port-conflict")=>json!({"Id":"blocked-container","Warnings":[]}),
        "/v1.49/containers/blocked-container/start"=>return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        "/v1.49/containers/blocked-container/json"=>json!({"Id":"blocked-container","State":{"Status":"created","Error":"Bind for 127.0.0.1:8085 failed: port is already allocated"}}),
        "/v1.49/containers/create"=>json!({"Id":"created-container","Warnings":[]}),
        "/v1.49/containers/created-container/start"=>return axum::http::StatusCode::NO_CONTENT.into_response(),
        "/v1.49/containers/created-container/json"=>json!({"Id":"created-container","HostConfig":{"CgroupnsMode":"private"},"State":{"Running":true,"Status":"running"}}),
        "/v1.49/containers/policy/json"=>json!({"Id":"policy","Config":{"User":"1000","Env":["PRIVATE=never-in-findings"]},"Mounts":[],"HostConfig":{"ReadonlyRootfs":false,"Memory":state.policy_memory_bytes.load(Ordering::SeqCst)}}),
        "/v1.49/services/policy"=>json!({"ID":"policy","Version":{"Index":21},"Spec":{"Name":"api","Mode":{"Replicated":{"Replicas":0}},"TaskTemplate":{"ContainerSpec":{"Image":"example","ReadOnly":false,"Env":["PRIVATE=never-in-findings"]}}}}),
        path if path.starts_with("/v1.49/services/volume-") => {
            let id = path.rsplit('/').next().unwrap();
            let mut mount = json!({"Type":"volume","Target":"/data"});
            match id {
                "volume-empty" => mount["Source"] = json!(""),
                "volume-custom" => mount["VolumeOptions"] = json!({"DriverConfig":{"Name":"custom"}}),
                "volume-options" => mount["VolumeOptions"] = json!({"DriverConfig":{"Name":"local","Options":{"size":"10m"}}}),
                _ => {}
            }
            json!({"ID":id,"Version":{"Index":21},"Spec":{"Name":"api","Mode":{"Replicated":{"Replicas":if id == "volume-empty" {0} else {1}}},"TaskTemplate":{"ContainerSpec":{"Image":"example","Mounts":[mount]}}}})
        }
        "/v1.49/services/stack-api"=>json!({"ID":"stack-api","Version":{"Index":21},"Spec":{"Name":"demo_api","Labels":{"com.docker.stack.namespace":"demo"},"TaskTemplate":{"ContainerSpec":{"Image":"example"}}}}),
        "/v1.49/containers/slow/json"=>json!({"Id":"slow","Config":{"Labels":{}}}),
        "/v1.49/containers/slow/start"=>{tokio::time::sleep(Duration::from_secs(5)).await;return axum::http::StatusCode::NO_CONTENT.into_response()},
        "/v1.49/containers/fixture/json"=>json!({"Id":"fixture","SizeRw":9007199254740993i64,"State":{"Status":"running","Running":true,"ExitCode":0},"Config":{"Image":"redis","Env":null,"Labels":null,"ExposedPorts":{"6379/tcp":{}}},"HostConfig":{"ReadonlyRootfs":false,"Memory":0,"PortBindings":{"6379/tcp":[{"HostIp":"127.0.0.1","HostPort":"6379"}]}},"NetworkSettings":{"HairpinMode":false,"Networks":{"frontend":{"NetworkID":"net","Aliases":null,"GlobalIPv6Address":"::1"}}}}),
        "/v1.49/containers/json" if uri.contains("volume") || uri.ends_with("all=true&size=false") => json!([{"Id":"web", "Mounts":[{"Type":"volume","Name":"data","Destination":"/data"}], "Names":["/web"], "Image":"alpine", "ImageID":"image", "State":"running", "NetworkSettings":{"Networks":{"Mixed.Network":{"NetworkID":"net"}}}, "Ports":[{"PrivatePort":80,"PublicPort":8080,"Type":"tcp","IP":"::"}]}]),
        "/v1.49/containers/json"=>json!([]),
        "/v1.49/containers/large/top"=>json!({"Titles":["USER","PID","PPID","TIME","COMMAND"],"Processes":vec![vec!["x".repeat(300); 5]; 1025]}),
        "/v1.49/containers/fixture/top"=>json!({"Titles":["USER","PID","PPID","TIME","COMMAND"],"Processes":[["root","42","1","00:00:01","server"]]}),
        "/v1.49/volumes/data" => json!({"Name":"data", "Scope":"local", "UsageData":{"Size":42,"RefCount":0}, "ClusterVolume":{"ID":"cluster", "Version":{"Index":9007199254740993_i64}, "Spec":{"Group":"g", "AccessMode":{"Scope":"multi", "Sharing":"readonly", "Availability":"active", "Secrets":[{"Key":"key","Secret":"secret"}], "CapacityRange":{"RequiredBytes":4096}}}, "Info":{"VolumeID":"csi", "CapacityBytes":8192, "VolumeContext":{"Mixed.Key":"v"}, "AccessibleTopology":[{"Zone.Name":"z"}]}, "PublishStatus":[{"NodeID":"node", "State":"published", "PublishContext":{"Mount.Path":"/data"}}]}}),
        "/v1.49/images/json"=>json!([{"Id":"sha256:fixture","ParentId":"parent","Created":123,"RepoTags":["redis:latest"],"RepoDigests":["redis@sha256:fixture"],"Size":9876543210i64,"SharedSize":-1,"VirtualSize":9876543210i64,"Containers":2,"Labels":{"test":"yes"}}]),
        "/v1.49/distribution/redis/json"=>json!({"Descriptor":{"digest":"sha256:fixture"},"Platforms":[{"os":"linux","architecture":"amd64"}]}),
        "/v1.49/images/redis/json"=>json!({"Id":"sha256:fixture","Created":"2026-01-01T00:00:00Z","Size":9876543210i64,"Os":"linux","Architecture":"amd64","Config":{"User":"1000","WorkingDir":"/data","Entrypoint":["redis-server"],"StopSignal":"SIGTERM","ExposedPorts":{"6379/tcp":{}}}}),
        "/v1.49/images/redis/history"=>json!([{"Id":"layer","Created":123,"Size":9007199254740993i64,"CreatedBy":"RUN true","Comment":"fixture"}]),
        "/v1.49/images/create"=>return ([("content-type","application/json")],"{\"status\":\"Downloading\",\"progressDetail\":{\"current\":0,\"total\":100}}\n{\"errorDetail\":{\"code\":123,\"message\":\"pull failed\"},\"error\":\"pull failed\"}\n").into_response(),
        "/v1.49/networks/create"=>json!({"Id":"net","Warning":""}),
        "/v1.49/networks/net" if state.fail_network_inspection.load(Ordering::SeqCst) => return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response(),
        "/v1.49/networks/net"=>json!({"Name":"frontend","Id":"net","Driver":"overlay","Scope":"swarm","EnableIPv4":false,"EnableIPv6":true,"Attachable":true,"IPAM":{"Driver":"default","Config":[{"Subnet":"2001:db8::/64","Gateway":"2001:db8::1"}]},"Containers":{},"Peers":[]}),
        "/v1.49/configs/config" if method=="GET"=>json!({"ID":"config","Version":{"Index":9007199254740993u64},"Spec":{"Name":"settings","Data":"AP8BAg==","Labels":{"old":"value"}}}),
        "/v1.49/configs/config/update"=>return axum::http::StatusCode::OK.into_response(),
        "/v1.49/secrets/create"=>json!({"ID":"secret"}),
        "/v1.49/services/create"=>json!({"ID":"service","Warnings":["fixture warning"]}),
        "/v1.49/services/service" if method=="GET"=>json!({"ID":"service","Version":{"Index":9007199254740993u64},"Spec":{"Name":"worker","TaskTemplate":{"ContainerSpec":{"Image":"redis","Init":true},"ForceUpdate":4},"Mode":{"Replicated":{"Replicas":1}},"RollbackConfig":{"Parallelism":2}}}),
        "/v1.49/services/service/update"=>json!({"Warnings":[]}),
        _=>return (axum::http::StatusCode::NOT_FOUND,Json(json!({"message":"fixture resource not found"}))).into_response(),
    };
    Json(result).into_response()
}

fn signed<T: Message>(
    audience: &str,
    message: T,
    method: &str,
    nonce: [u8; 16],
) -> tonic::Request<T> {
    let timestamp = chrono::Utc::now().timestamp().to_le_bytes();
    let hash = Sha256::digest(message.encode_to_vec());
    let audience = Sha256::digest(audience.as_bytes());
    let payload = [
        b"citadel-direct-v3\0".as_slice(),
        &audience,
        &timestamp[..],
        &nonce,
        method.as_bytes(),
        &hash,
    ]
    .concat();
    let signature = SigningKey::from_bytes(&[42; 32])
        .unwrap()
        .sign(&payload)
        .unwrap();
    let mut request = tonic::Request::new(message);
    for (name, bytes) in [
        ("x-audience-sha256-bin", &audience[..]),
        ("x-timestamp-bin", &timestamp[..]),
        ("x-nonce-bin", &nonce),
        ("x-content-sha256-bin", &hash),
        ("x-signature-bin", &signature),
    ] {
        request
            .metadata_mut()
            .insert_bin(name, MetadataValue::from_bytes(bytes));
    }
    request
}

#[tokio::test]
async fn health_stream_rechecks_docker_and_discards_stalled_probes() {
    use citadel_platforms::PlatformHealthPort;
    let host = Harness::start().await;
    let client = AgentClient::connect(
        &host.address,
        AgentRequestSigner::from_bytes(&[42; 32])
            .unwrap()
            .for_agent(host.id.parse().unwrap()),
        Duration::from_secs(2),
        true,
    )
    .await
    .unwrap();
    let token = CancellationToken::new();
    client.probe(&token).await.unwrap();
    host.state.hold_ping.store(true, Ordering::SeqCst);
    assert!(
        tokio::time::timeout(Duration::from_millis(250), client.probe(&token))
            .await
            .is_err()
    );
    assert!(!host.state.hold_ping.load(Ordering::SeqCst));
    client.probe(&token).await.unwrap();
    host.stop.cancel();
    assert!(client.probe(&token).await.is_err());
}

#[tokio::test]
async fn core_client_can_create_a_volume_with_maps_without_reserialization_failures() {
    let host = Harness::start().await;
    let client = AgentClient::connect(
        &host.address,
        AgentRequestSigner::from_bytes(&[42; 32])
            .unwrap()
            .for_agent(host.id.parse().unwrap()),
        Duration::from_secs(5),
        true,
    )
    .await
    .unwrap();
    for index in 0..8 {
        let input = CreateRuntimeVolume {
            name: format!("volume-{index}"),
            driver: "local".into(),
            labels: (0..12)
                .map(|i| (format!("label-{i}"), format!("value-{i}")))
                .collect(),
            options: [
                ("type".into(), "tmpfs".into()),
                ("device".into(), "tmpfs".into()),
            ]
            .into(),
        };
        let response = client
            .create_volume(&input, &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(response.name, input.name);
        assert_eq!(response.labels, input.labels);
    }
    assert_eq!(host.state.created.lock().unwrap().len(), 8);
}

#[tokio::test]
async fn unsigned_tampered_and_cross_method_requests_never_reach_docker() {
    let host = Harness::start().await;
    let mut client = VolumeServiceClient::new(host.channel().await);
    assert_eq!(
        client
            .create(CreateVolumeRequest::default())
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    let request = signed(
        &host.id,
        CreateVolumeRequest::default(),
        "/citadel.volumes.v1.VolumeService/Inspect",
        [1; 16],
    );
    assert_eq!(
        client.create(request).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    let mut request = signed(
        &host.id,
        CreateVolumeRequest::default(),
        "/citadel.volumes.v1.VolumeService/Create",
        [2; 16],
    );
    request.get_mut().name = "tampered".into();
    assert_eq!(
        client.create(request).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(host.state.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn replay_is_shared_between_requests_and_services() {
    let host = Harness::start().await;
    let mut client = VolumeServiceClient::new(host.channel().await);
    let request = CreateVolumeRequest {
        name: "once".into(),
        ..Default::default()
    };
    let path = "/citadel.volumes.v1.VolumeService/Create";
    client
        .create(signed(&host.id, request.clone(), path, [5; 16]))
        .await
        .unwrap();
    assert_eq!(
        client
            .create(signed(&host.id, request, path, [5; 16]))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    let mut network =
        citadel_contracts::citadel::networks::v1::network_service_client::NetworkServiceClient::new(
            host.channel().await,
        );
    let request = signed(
        &host.id,
        citadel_contracts::citadel::networks::v1::ListNetworksRequest::default(),
        "/citadel.networks.v1.NetworkService/List",
        [5; 16],
    );
    assert_eq!(
        network.list(request).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(host.state.created.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn host_files_require_matching_platform_before_decoding_private_input() {
    use citadel_contracts::citadel::stacks::v1::{
        HostFilesRequest, stack_service_client::StackServiceClient,
    };
    let h = Harness::start().await;
    let mut client = StackServiceClient::new(h.channel().await);
    for (platform_id, nonce, code) in [
        (
            uuid::Uuid::now_v7().to_string(),
            1,
            tonic::Code::PermissionDenied,
        ),
        (h.id.clone(), 2, tonic::Code::InvalidArgument),
    ] {
        let request = HostFilesRequest {
            platform_id,
            operation_json: b"private-invalid-body".to_vec(),
        };
        let result = client
            .host_files(signed(
                &h.id,
                request,
                "/citadel.stacks.v1.StackService/HostFiles",
                [nonce; 16],
            ))
            .await
            .unwrap_err();
        assert_eq!(result.code(), code);
        assert!(!result.message().contains("private-invalid-body"));
    }
    assert_eq!(h.state.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn every_direct_rpc_is_registered_and_requires_authentication() {
    let host = Harness::start().await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let protos = [
        include_str!("../../infrastructure/contracts/proto/script_service.proto"),
        include_str!("../../infrastructure/contracts/proto/container_service.proto"),
        include_str!("../../infrastructure/contracts/proto/deployment_service.proto"),
        include_str!("../../infrastructure/contracts/proto/image_service.proto"),
        include_str!("../../infrastructure/contracts/proto/network_service.proto"),
        include_str!("../../infrastructure/contracts/proto/platform_service.proto"),
        include_str!("../../infrastructure/contracts/proto/stack_service.proto"),
        include_str!("../../infrastructure/contracts/proto/swarm_service.proto"),
        include_str!("../../infrastructure/contracts/proto/volume_service.proto"),
    ];
    let mut count = 0;
    for proto in protos {
        let package = proto
            .lines()
            .find_map(|l| l.trim().strip_prefix("package "))
            .unwrap()
            .trim_end_matches(';');
        let service = proto
            .lines()
            .find_map(|l| l.trim().strip_prefix("service "))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        for line in proto.lines().filter_map(|l| l.trim().strip_prefix("rpc ")) {
            let method = line.split([' ', '(']).next().unwrap();
            let path = format!("/{package}.{service}/{method}");
            let response = client
                .post(format!("{}{path}", host.address))
                .header("content-type", "application/grpc")
                .body(vec![0; 5])
                .send()
                .await
                .unwrap();
            assert_eq!(
                response.headers().get("grpc-status").unwrap(),
                "16",
                "{path}"
            );
            count += 1;
        }
    }
    // Includes Agent update metadata, drain/resume and standalone replacement.
    assert_eq!(count, 85);
    assert_eq!(host.state.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn container_inspection_preserves_nulls_false_zero_large_numbers_and_networks() {
    use citadel_contracts::citadel::containers::v1::*;
    let host = Harness::start().await;
    let mut client = container_service_client::ContainerServiceClient::new(host.channel().await);
    let r = client
        .inspect(signed(
            &host.id,
            InspectContainerRequest {
                container_id: "fixture".into(),
                ..Default::default()
            },
            "/citadel.containers.v1.ContainerService/Inspect",
            [11; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.size_rw, Some(9007199254740993));
    assert_eq!(r.state.unwrap().exit_code, Some(0));
    let config = r.config.unwrap();
    assert!(config.env.is_empty());
    assert!(config.labels.is_empty());
    assert_eq!(config.exposed_ports, vec!["6379/tcp"]);
    let host = r.host_config.unwrap();
    assert_eq!(host.readonly_rootfs, Some(false));
    assert_eq!(host.memory, Some(0));
    assert_eq!(
        host.port_bindings["6379/tcp"].host_port_binding[0]
            .host_ip
            .as_deref(),
        Some("127.0.0.1")
    );
    let network = r.network_settings.unwrap();
    assert_eq!(network.hairpin_mode, Some(false));
    assert_eq!(network.networks[0].key, "frontend");
    assert_eq!(
        network.networks[0]
            .value
            .as_ref()
            .unwrap()
            .global_i_pv6_address
            .as_deref(),
        Some("::1")
    );
}

#[tokio::test]
async fn deployment_create_only_verifies_protection_without_starting() {
    use citadel_contracts::citadel::deployments::v1::*;
    let host = Harness::start().await;
    let mut client = deployment_service_client::DeploymentServiceClient::new(host.channel().await);
    let result = client
        .apply_with_admission(signed(
            &host.id,
            ApplyDeploymentRequest {
                create_only: true,
                private_cgroup_namespace: true,
                no_new_privileges: true,
                name: "cache".into(),
                image_id: "redis".into(),
                ..Default::default()
            },
            "/citadel.deployments.v1.DeploymentService/ApplyWithAdmission",
            [12; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        result.deployed_container_state,
        DeployedContainerState::Created as i32
    );
    assert!(result.start_error.is_none());
    let requests = host.state.requests.lock().unwrap();
    assert!(
        requests
            .iter()
            .any(|(_, path, _)| path.ends_with("/containers/created-container/json"))
    );
    assert!(!requests.iter().any(|(_, path, _)| path.contains("/start")));
}

#[tokio::test]
async fn deployment_apply_returns_start_failure_with_container_identity() {
    use citadel_contracts::citadel::deployments::v1::*;
    let host = Harness::start().await;
    let mut client = deployment_service_client::DeploymentServiceClient::new(host.channel().await);
    let result = client
        .apply_with_admission(signed(
            &host.id,
            ApplyDeploymentRequest {
                name: "port-conflict".into(),
                image_id: "nginx".into(),
                ..Default::default()
            },
            "/citadel.deployments.v1.DeploymentService/ApplyWithAdmission",
            [12; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(result.container_id, "blocked-container");
    assert_eq!(
        result.deployed_container_state,
        DeployedContainerState::Created as i32
    );
    assert!(
        result
            .start_error
            .unwrap()
            .contains("Host port 8085 is already in use")
    );
}

#[tokio::test]
async fn deployment_apply_passes_wire_resources_and_observes_the_started_container() {
    use citadel_contracts::citadel::deployments::v1::*;
    let host = Harness::start().await;
    let mut client = deployment_service_client::DeploymentServiceClient::new(host.channel().await);
    let r = ApplyDeploymentRequest {
        create_only: false,
        no_new_privileges: true,
        private_cgroup_namespace: true,
        image_id: "redis".into(),
        name: "cache".into(),
        spec: Some(DeploymentSpec {
            config_targets: Default::default(),
            life_cycle_spec: Some(LifeCycleSpec {
                run_as_uid: Some(1001),
                read_only_root: true,
                ..Default::default()
            }),
            ports: vec!["6379:6379".into()],
            volumes: vec!["cache:/data:ro".into()],
            resource_spec: Some(ResourceSpec {
                nano_cpus: Some(1000000000.0),
                memory_limit: Some(268435456.0),
            }),
            ..Default::default()
        }),
    };
    let result = client
        .apply_with_admission(signed(
            &host.id,
            r,
            "/citadel.deployments.v1.DeploymentService/ApplyWithAdmission",
            [12; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(result.container_id, "created-container");
    assert_eq!(
        result.deployed_container_state,
        DeployedContainerState::Running as i32
    );
    let requests = host.state.requests.lock().unwrap();
    let (_, _, body) = requests
        .iter()
        .find(|(_, path, _)| path.starts_with("/v1.49/containers/create"))
        .unwrap();
    assert_eq!(body["User"], "1001");
    assert_eq!(
        body["HostConfig"]["SecurityOpt"],
        serde_json::json!(["no-new-privileges:true"])
    );
    assert_eq!(body["HostConfig"]["CgroupnsMode"], "private");
    assert_eq!(body["HostConfig"]["ReadonlyRootfs"], true);
    assert_eq!(body["HostConfig"]["NanoCpus"], 1000000000);
    assert_eq!(body["HostConfig"]["Memory"], 268435456);
    assert_eq!(body["HostConfig"]["Mounts"][0]["ReadOnly"], true);
}

#[tokio::test]
async fn image_metadata_without_a_target_still_uses_daemon_distribution_inspect() {
    use citadel_contracts::citadel::images::v1::*;
    let host = Harness::start().await;
    let mut client = image_service_client::ImageServiceClient::new(host.channel().await);
    let result = client
        .distribution_inspect(signed(
            &host.id,
            DistributionInspectRequest {
                image_name: "redis".into(),
                ..Default::default()
            },
            "/citadel.images.v1.ImageService/DistributionInspect",
            [25; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(result.descriptor.unwrap().digest, "sha256:fixture");
    assert_eq!(result.platforms[0].architecture, "amd64");
    assert!(result.metadata.is_none());
    assert!(result.config_digest.is_empty());
    assert!(result.manifest_digest.is_empty());
}

#[tokio::test]
async fn image_inspection_history_build_host_and_pull_failures_round_trip() {
    use citadel_contracts::citadel::images::v1::*;
    let host = Harness::start().await;
    let mut client = image_service_client::ImageServiceClient::new(host.channel().await);
    let list = client
        .list(signed(
            &host.id,
            ListImagesRequest::default(),
            "/citadel.images.v1.ImageService/List",
            [21; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(list.images[0].parent_id, "parent");
    assert_eq!(list.images[0].shared_size, -1);
    assert_eq!(list.images[0].size, 9876543210.0);
    let result = client
        .inspect(signed(
            &host.id,
            InspectImageRequest {
                id: "redis".into(),
                identity_only: false,
            },
            "/citadel.images.v1.ImageService/Inspect",
            [22; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(result.user.as_deref(), Some("1000"));
    assert_eq!(result.entry_point, vec!["redis-server"]);
    assert_eq!(result.stop_signal.as_deref(), Some("SIGTERM"));
    assert_eq!(result.layers[0].size, 9007199254740993);
    assert_eq!(
        host.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, uri, _)| uri == "/v1.49/images/redis/json")
            .count(),
        1
    );
    let result = client
        .check_build_host(signed(
            &host.id,
            (),
            "/citadel.images.v1.ImageService/CheckBuildHost",
            [23; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(result.available);
    assert_eq!(result.build_kit_version, "v0.20.0");
    let mut stream = client
        .pull(signed(
            &host.id,
            PullImageRequest {
                from_image: "redis".into(),
                ..Default::default()
            },
            "/citadel.images.v1.ImageService/Pull",
            [24; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        stream
            .message()
            .await
            .unwrap()
            .unwrap()
            .progress
            .unwrap()
            .current,
        Some(0)
    );
    let error = stream.message().await.unwrap().unwrap();
    assert_eq!(error.error.unwrap().code, Some(123));
    assert_eq!(error.error_message.as_deref(), Some("pull failed"));
    assert!(stream.message().await.unwrap().is_none());
}

#[tokio::test]
async fn swarm_config_bytes_and_64_bit_versions_survive_metadata_updates() {
    use citadel_contracts::citadel::swarm::v1::*;
    let host = Harness::start().await;
    let mut client = swarm_service_client::SwarmServiceClient::new(host.channel().await);
    let result = client
        .get_config_data(signed(
            &host.id,
            InspectSwarmConfigRequest {
                config_id: "config".into(),
            },
            "/citadel.swarm.v1.SwarmService/GetConfigData",
            [31; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(result.data, vec![0, 255, 1, 2]);
    let r = UpdateSwarmResourceLabelsRequest {
        resource_id: "config".into(),
        version_index: 9007199254740993,
        labels: [("new".into(), "label".into())].into(),
    };
    client
        .update_config_labels(signed(
            &host.id,
            r,
            "/citadel.swarm.v1.SwarmService/UpdateConfigLabels",
            [32; 16],
        ))
        .await
        .unwrap();
    let r = UpdateSwarmNodeRequest {
        node_id: "node".into(),
        version_index: u64::MAX,
        availability: "active".into(),
        ..Default::default()
    };
    assert_eq!(
        client
            .update_node(signed(
                &host.id,
                r,
                "/citadel.swarm.v1.SwarmService/UpdateNode",
                [33; 16]
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    let calls = host.state.requests.lock().unwrap();
    let (_, path, body) = calls
        .iter()
        .find(|(_, path, _)| path.contains("/configs/config/update"))
        .unwrap();
    assert!(path.contains("version=9007199254740993"));
    assert_eq!(body["Data"], "AP8BAg==");
    assert_eq!(body["Labels"]["new"], "label");
}

#[tokio::test]
async fn request_deadline_interrupts_docker_and_releases_the_call() {
    use citadel_contracts::citadel::containers::v1::*;
    let host = Harness::start().await;
    let mut r = signed(
        &host.id,
        ContainerIds {
            ids: vec!["slow".into()],
        },
        "/citadel.containers.v1.ContainerService/Start",
        [41; 16],
    );
    r.metadata_mut()
        .insert("grpc-timeout", "50m".parse().unwrap());
    // Use raw HTTP here so the client library's own timeout cannot win the
    // race against the server and translate it to Cancelled.
    let mut body = vec![0];
    let encoded = r.get_ref().encode_to_vec();
    body.extend_from_slice(&(encoded.len() as u32).to_be_bytes());
    body.extend_from_slice(&encoded);
    let response = reqwest::Client::new()
        .post(format!(
            "{}/citadel.containers.v1.ContainerService/Start",
            host.address
        ))
        .headers(r.metadata().clone().into_headers())
        .header("content-type", "application/grpc")
        .body(body)
        .timeout(Duration::from_secs(1))
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers().get("grpc-status").unwrap(), "4");
}

#[tokio::test]
async fn duplex_open_is_authenticated_and_must_be_the_first_message() {
    use citadel_contracts::citadel::containers::v1::*;
    let host = Harness::start().await;
    let mut client = container_service_client::ContainerServiceClient::new(host.channel().await);
    let first = ExecClientMessage::default();
    let metadata = signed(
        &host.id,
        first.clone(),
        "/citadel.containers.v1.ContainerService/Exec",
        [51; 16],
    )
    .metadata()
    .clone();
    let mut request = tonic::Request::new(tokio_stream_for_test(first));
    *request.metadata_mut() = metadata;
    assert_eq!(
        client.exec(request).await.unwrap_err().code(),
        tonic::Code::InvalidArgument
    );
    assert_eq!(host.state.calls.load(Ordering::SeqCst), 0);
}
fn tokio_stream_for_test<T: Send + 'static>(
    value: T,
) -> impl futures_util::Stream<Item = T> + Send {
    futures_util::stream::iter([value])
}

#[tokio::test]
async fn swarm_storage_authorization_denial_is_separate_from_policy_findings() {
    use citadel_contracts::citadel::swarm::v1::*;
    use citadel_platforms::security::{PolicyMode, WorkloadAdmission};
    let host = Harness::start().await;
    let mut client = swarm_service_client::SwarmServiceClient::new(host.channel().await);
    let mut admission = WorkloadAdmission::default();
    admission.policy.mode = PolicyMode::Evaluate;
    let request = CreateManagedSwarmServiceRequest {
        workload_admission_json: serde_json::to_string(&admission).unwrap(),
        docker_name: "worker".into(),
        spec: Some(SwarmServiceMutationSpecMessage {
            image: "registry.example/worker".into(),
            scheduling_mode: "Replicated".into(),
            replicas: Some(0),
            mounts: vec![SwarmMountSpecMessage {
                kind: "bind".into(),
                source: "/var/workload".into(),
                target: "/data".into(),
                read_only: true,
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let reply = client
        .prepare_or_create_service(signed(
            &host.id,
            request,
            "/citadel.swarm.v1.SwarmService/PrepareOrCreateService",
            [75; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(
        reply
            .authorization_denial
            .unwrap()
            .contains("Host bind mounts require an administrator")
    );
    assert!(reply.policy_denial.is_none());
    assert!(reply.prepared.is_none());
    assert!(
        host.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|(method, _, _)| method != "POST")
    );
}

#[tokio::test]
async fn unmanaged_swarm_service_restart_requires_adoption_before_docker_dispatch() {
    use citadel_contracts::citadel::swarm::v1::*;
    let host = Harness::start().await;
    let mut client = swarm_service_client::SwarmServiceClient::new(host.channel().await);
    let status = client
        .restart_service(signed(
            &host.id,
            RestartSwarmServiceRequest {
                service_id: "external".into(),
            },
            "/citadel.swarm.v1.SwarmService/RestartService",
            [1; 16],
        ))
        .await
        .unwrap_err();
    assert!(status.message().contains("Adopt"));
    assert!(
        host.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|(method, _, _)| method != "POST")
    );
}
#[tokio::test]
async fn managed_swarm_preparation_checks_the_resolved_memory_ceiling() {
    use citadel_contracts::citadel::swarm::v1::*;
    use citadel_platforms::security::{Protection, WorkloadAdmission};
    async fn dispatch(
        host: &Harness,
        update: bool,
        admission: &WorkloadAdmission,
        prepared: Option<PreparedSwarmAdmission>,
        nonce: u8,
    ) -> SwarmServiceMutationResponse {
        let mut client = swarm_service_client::SwarmServiceClient::new(host.channel().await);
        let spec = Some(SwarmServiceMutationSpecMessage {
            image: "redis".into(),
            scheduling_mode: "Replicated".into(),
            replicas: Some(0),
            network_ids: vec!["net".into()],
            resources: Some(SwarmResourceSpecMessage {
                limit_memory_bytes: Some(128 << 20),
                ..Default::default()
            }),
            ..Default::default()
        });
        let workload_admission_json = serde_json::to_string(admission).unwrap();
        if update {
            let request = UpdateManagedSwarmServiceRequest {
                service_id: "service".into(),
                version_index: 9007199254740993,
                spec,
                workload_admission_json,
                prepared,
                ..Default::default()
            };
            client
                .prepare_or_update_service(signed(
                    &host.id,
                    request,
                    "/citadel.swarm.v1.SwarmService/PrepareOrUpdateService",
                    [nonce; 16],
                ))
                .await
                .unwrap()
                .into_inner()
        } else {
            let request = CreateManagedSwarmServiceRequest {
                docker_name: "worker".into(),
                spec,
                workload_admission_json,
                prepared,
                ..Default::default()
            };
            client
                .prepare_or_create_service(signed(
                    &host.id,
                    request,
                    "/citadel.swarm.v1.SwarmService/PrepareOrCreateService",
                    [nonce; 16],
                ))
                .await
                .unwrap()
                .into_inner()
        }
    }
    let host = Harness::start().await;
    for (nonce, update) in [(81, false), (83, true)] {
        let mut admission = WorkloadAdmission::default();
        admission.policy.protections = [Protection::HostNamespaces].into_iter().collect();
        admission.policy.restrict_limits = true;
        admission.policy.max_memory_bytes = Some(64 << 20);
        let denied = dispatch(&host, update, &admission, None, nonce).await;
        assert!(denied.policy_denial.is_some(), "{denied:?}");
        admission.policy.max_memory_bytes = Some(128 << 20);
        let allowed = dispatch(&host, update, &admission, None, nonce + 1).await;
        assert!(allowed.prepared.is_some(), "{allowed:?}");
    }
    assert!(
        host.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|(method, path, _)| method != "POST" || !path.starts_with("/v1.49/services/"))
    );
}

#[tokio::test]
async fn swarm_evaluate_keeps_the_new_warning_and_executes_the_prepared_target_once() {
    use citadel_contracts::citadel::swarm::v1::*;
    use citadel_platforms::security::{PolicyMode, WorkloadAdmission};
    let host = Harness::start().await;
    let mut client = swarm_service_client::SwarmServiceClient::new(host.channel().await);
    let mut admission = WorkloadAdmission::default();
    admission.policy.mode = PolicyMode::Evaluate;
    let mut request = CreateManagedSwarmServiceRequest {
        workload_admission_json: serde_json::to_string(&admission).unwrap(),
        docker_name: "worker".into(),
        spec: Some(SwarmServiceMutationSpecMessage {
            image: "registry.example/worker".into(),
            scheduling_mode: "Replicated".into(),
            replicas: Some(0),
            network_ids: vec!["net".into()],
            ..Default::default()
        }),
        ..Default::default()
    };
    let method = "/citadel.swarm.v1.SwarmService/PrepareOrCreateService";
    let original = client
        .prepare_or_create_service(signed(&host.id, request.clone(), method, [73; 16]))
        .await
        .unwrap()
        .into_inner()
        .prepared
        .unwrap();
    assert!(original.findings.is_empty());
    host.state
        .fail_network_inspection
        .store(true, Ordering::SeqCst);
    request.prepared = Some(original.clone());
    let committed = client
        .prepare_or_create_service(signed(&host.id, request, method, [74; 16]))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(committed.service_id, "service");
    let latest = committed.prepared.unwrap();
    assert_eq!(latest.target_hash, original.target_hash);
    assert_eq!(latest.findings.len(), 1);
    let calls = host.state.requests.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(
                |(method, path, _)| method == "POST" && path.starts_with("/v1.49/services/create")
            )
            .count(),
        1
    );
}

#[tokio::test]
async fn swarm_mutations_forward_registry_auth_and_preserve_unknown_live_fields() {
    use citadel_contracts::citadel::swarm::v1::*;
    let host = Harness::start().await;
    let mut client = swarm_service_client::SwarmServiceClient::new(host.channel().await);
    let spec = SwarmServiceMutationSpecMessage {
        image: "registry.example/worker".into(),
        read_only_root: true,
        scheduling_mode: "Replicated".into(),
        replicas: Some(0),
        ..Default::default()
    };
    let mut r = CreateManagedSwarmServiceRequest {
        workload_admission_json: serde_json::to_string(
            &citadel_platforms::security::WorkloadAdmission::default(),
        )
        .unwrap(),
        docker_name: "worker".into(),
        spec: Some(spec.clone()),
        registry_auth: "fixture-auth".into(),
        ..Default::default()
    };
    r.prepared = client
        .prepare_or_create_service(signed(
            &host.id,
            r.clone(),
            "/citadel.swarm.v1.SwarmService/PrepareOrCreateService",
            [71; 16],
        ))
        .await
        .unwrap()
        .into_inner()
        .prepared;
    assert!(r.prepared.is_some());
    let created = client
        .prepare_or_create_service(signed(
            &host.id,
            r,
            "/citadel.swarm.v1.SwarmService/PrepareOrCreateService",
            [61; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(created.service_id, "service");
    assert_eq!(created.warnings, vec!["fixture warning"]);
    let mut r = UpdateManagedSwarmServiceRequest {
        workload_admission_json: serde_json::to_string(
            &citadel_platforms::security::WorkloadAdmission::default(),
        )
        .unwrap(),
        service_id: "service".into(),
        version_index: 9007199254740993,
        spec: Some(spec),
        registry_auth: "fixture-auth".into(),
        ..Default::default()
    };
    r.prepared = client
        .prepare_or_update_service(signed(
            &host.id,
            r.clone(),
            "/citadel.swarm.v1.SwarmService/PrepareOrUpdateService",
            [72; 16],
        ))
        .await
        .unwrap()
        .into_inner()
        .prepared;
    assert!(r.prepared.is_some());
    client
        .prepare_or_update_service(signed(
            &host.id,
            r,
            "/citadel.swarm.v1.SwarmService/PrepareOrUpdateService",
            [62; 16],
        ))
        .await
        .unwrap();
    assert_eq!(
        *host.state.registry_headers.lock().unwrap(),
        vec!["fixture-auth", "fixture-auth"]
    );
    let calls = host.state.requests.lock().unwrap();
    let (_, path, body) = calls
        .iter()
        .find(|(_, p, _)| p.contains("/services/service/update"))
        .unwrap();
    assert!(path.contains("registryAuthFrom=spec"));
    assert!(!path.contains("rollback="));
    assert_eq!(body["TaskTemplate"]["ContainerSpec"]["Init"], true);
    assert_eq!(body["TaskTemplate"]["ContainerSpec"]["ReadOnly"], true);
    assert_eq!(
        body["TaskTemplate"]["ContainerSpec"]["Privileges"]["NoNewPrivileges"],
        true
    );
    assert_eq!(body["RollbackConfig"]["Parallelism"], 2);
    assert_eq!(body["Mode"]["Replicated"]["Replicas"], 0);
}

#[tokio::test]
async fn oversized_and_incomplete_openings_do_not_reach_docker() {
    let host = Harness::start().await;
    let client = reqwest::Client::new();
    let path = "/citadel.volumes.v1.VolumeService/Create";
    let headers = signed(&host.id, CreateVolumeRequest::default(), path, [71; 16])
        .metadata()
        .clone()
        .into_headers();
    let mut body = vec![0];
    body.extend_from_slice(&(16 * 1024 * 1024 + 1u32).to_be_bytes());
    let response = client
        .post(format!("{}{path}", host.address))
        .headers(headers.clone())
        .header("content-type", "application/grpc")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers().get("grpc-status").unwrap(), "8");
    let response = client
        .post(format!("{}{path}", host.address))
        .headers(headers)
        .header("content-type", "application/grpc")
        .body(vec![0, 0, 0, 0, 2, 0])
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers().get("grpc-status").unwrap(), "16");
    assert_eq!(host.state.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn container_batch_attempts_each_id_and_reports_partial_failure() {
    use citadel_contracts::citadel::containers::v1::*;
    let host = Harness::start().await;
    let mut client = container_service_client::ContainerServiceClient::new(host.channel().await);
    let request = ContainerIds {
        ids: vec!["missing".into(), "created-container".into()],
    };
    let error = client
        .start(signed(
            &host.id,
            request,
            "/citadel.containers.v1.ContainerService/Start",
            [81; 16],
        ))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::FailedPrecondition);
    assert!(error.message().contains("Failed (1/2)"));
    let calls = host.state.requests.lock().unwrap();
    assert!(
        calls
            .iter()
            .any(|(_, p, _)| p == "/v1.49/containers/created-container/start")
    );
    assert!(
        calls
            .iter()
            .any(|(_, p, _)| p == "/v1.49/containers/missing/json")
    );
}

#[tokio::test]
async fn core_volume_inspection_keeps_cluster_metadata_and_attached_container_ports() {
    use citadel_platforms::VolumeObservationPort;
    let host = Harness::start().await;
    let client = AgentClient::connect(
        &host.address,
        AgentRequestSigner::from_bytes(&[42; 32])
            .unwrap()
            .for_agent(host.id.parse().unwrap()),
        Duration::from_secs(5),
        true,
    )
    .await
    .unwrap();
    let volume = client
        .inspect_volume("data", &CancellationToken::new())
        .await
        .unwrap();
    assert!(volume.in_use);
    assert_eq!(volume.containers[0]["state"], "Running");
    assert_eq!(volume.containers[0]["networks"]["Mixed.Network"], "net");
    assert_eq!(volume.containers[0]["ports"]["80/tcp"][0]["hostIP"], "::");
    let cluster = volume.cluster_volume.unwrap();
    assert_eq!(cluster["Version"]["Index"], 9007199254740993_i64);
    assert_eq!(cluster["Spec"]["AccessMode"]["Secrets"][0]["Key"], "key");
    assert_eq!(cluster["Info"]["AccessibleTopology"][0]["Zone.Name"], "z");
    assert_eq!(
        cluster["PublishStatus"][0]["PublishContext"]["Mount.Path"],
        "/data"
    );
    let requests = host.state.requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|(_, uri, _)| uri.starts_with("/v1.49/containers/json?"))
            .count(),
        1
    );
    assert!(!requests.iter().any(|(_, uri, _)| uri.contains("/stats")));
}

#[tokio::test]
async fn core_image_inspection_keeps_launch_fields_with_one_inspection() {
    use citadel_platforms::images::ImageInspectionPort;
    let host = Harness::start().await;
    let client = AgentClient::connect(
        &host.address,
        AgentRequestSigner::from_bytes(&[42; 32])
            .unwrap()
            .for_agent(host.id.parse().unwrap()),
        Duration::from_secs(5),
        true,
    )
    .await
    .unwrap();
    let image = client
        .inspect_image("redis", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(image.user.as_deref(), Some("1000"));
    assert_eq!(image.working_dir.as_deref(), Some("/data"));
    assert_eq!(image.entry_point, ["redis-server"]);
    assert_eq!(image.stop_signal.as_deref(), Some("SIGTERM"));
    assert_eq!(
        host.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, uri, _)| uri == "/v1.49/images/redis/json")
            .count(),
        1
    );
}

#[tokio::test]
async fn container_processes_use_signed_read_only_request() {
    use citadel_contracts::citadel::containers::v1::*;
    let host = Harness::start().await;
    let mut client = container_service_client::ContainerServiceClient::new(host.channel().await);
    assert_eq!(
        client
            .processes(InspectContainerRequest {
                container_id: "fixture".into(),
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    let core = AgentClient::connect(
        &host.address,
        AgentRequestSigner::from_bytes(&[42; 32])
            .unwrap()
            .for_agent(host.id.parse().unwrap()),
        Duration::from_secs(5),
        true,
    )
    .await
    .unwrap();
    let value = citadel_platforms::containers::ContainerInspectionPort::processes(
        &core,
        "fixture",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(value.running);
    assert_eq!(
        value.processes[0],
        ["root", "42", "1", "00:00:01", "server"]
    );
    let large = citadel_platforms::containers::ContainerInspectionPort::processes(
        &core,
        "large",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(large.truncated);
    assert_eq!(large.processes.len(), 1024);
    assert!(
        large
            .processes
            .iter()
            .flatten()
            .all(|cell| cell.chars().count() <= 128)
    );
    let requests = host.state.requests.lock().unwrap();
    assert!(requests.iter().any(|(method, uri, _)| method == "GET"
        && uri == "/v1.49/containers/fixture/top?ps_args=-eo+user%2Cpid%2Cppid%2Ctime%2Ccomm"));
}

#[tokio::test]
async fn captured_request_for_another_agent_is_rejected_before_docker() {
    let a = Harness::start().await;
    let b = Harness::start().await;
    let path = "/citadel.volumes.v1.VolumeService/Create";
    let message = CreateVolumeRequest {
        name: "target-bound".into(),
        ..Default::default()
    };
    let mut first = VolumeServiceClient::new(a.channel().await);
    let mut second = VolumeServiceClient::new(b.channel().await);
    first
        .create(signed(&a.id, message.clone(), path, [91; 16]))
        .await
        .unwrap();
    let replay = signed(&a.id, message.clone(), path, [91; 16]);
    assert_eq!(
        second.create(replay).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(b.state.calls.load(Ordering::SeqCst), 0);
    second
        .create(signed(&b.id, message, path, [91; 16]))
        .await
        .unwrap();
    assert_eq!(b.state.created.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn signed_build_validation_failures_release_capacity_and_keep_control_available() {
    use citadel_contracts::citadel::images::v1::{
        BuildAdmissionResult, BuildImageRequest, image_service_client::ImageServiceClient,
    };
    let host = Harness::start().await;
    let mut images = ImageServiceClient::new(host.channel().await);
    let initial = images
        .check_build_host(signed(
            &host.id,
            (),
            "/citadel.images.v1.ImageService/CheckBuildHost",
            [10; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    let calls = host.state.calls.load(Ordering::SeqCst);
    for nonce in 1..=3 {
        let request = BuildImageRequest {
            admission_authority_id: initial.admission_authority_id.clone(),
            admission_generation: initial.admission_generation,
            run_id: uuid::Uuid::now_v7().to_string(),
            attempt_id: uuid::Uuid::now_v7().to_string(),
            // Fails before invoking Docker, without relying on a host CLI binary.
            context_directory: format!("/citadel-admission-missing-{}", uuid::Uuid::now_v7()),
            timeout_seconds: 5,
            ..Default::default()
        };
        let mut stream = images
            .build(signed(
                &host.id,
                request,
                "/citadel.images.v1.ImageService/Build",
                [nonce; 16],
            ))
            .await
            .unwrap()
            .into_inner();
        let first = stream.message().await.unwrap().unwrap();
        assert_eq!(
            first.admission,
            BuildAdmissionResult::BuildAdmissionAccepted as i32
        );
        let failure = stream.message().await.unwrap().unwrap();
        assert_eq!(failure.status.as_deref(), Some("error"));
        assert!(failure.error_message.is_some());
        assert!(stream.message().await.unwrap().is_none());
    }
    assert_eq!(host.state.calls.load(Ordering::SeqCst), calls);
    let capacity = images
        .check_build_host(signed(
            &host.id,
            (),
            "/citadel.images.v1.ImageService/CheckBuildHost",
            [4; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (
            capacity.build_capacity,
            capacity.occupied_builds,
            capacity.uncertain_builds
        ),
        (2, 0, 0)
    );
    assert_eq!(capacity.docker_daemon_id, "admission-fixture");
    assert!(uuid::Uuid::parse_str(&capacity.admission_authority_id).is_ok());
}

#[tokio::test]
async fn signed_cleanup_checks_identity_and_fences_a_delayed_build() {
    use citadel_contracts::citadel::images::v1::*;
    let host = Harness::start().await;
    let mut images = image_service_client::ImageServiceClient::new(host.channel().await);
    let capacity = images
        .check_build_host(signed(
            &host.id,
            (),
            "/citadel.images.v1.ImageService/CheckBuildHost",
            [30; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    let request = ReconcileBuildRequest {
        run_id: uuid::Uuid::now_v7().to_string(),
        attempt_id: uuid::Uuid::now_v7().to_string(),
        admission_authority_id: capacity.admission_authority_id.clone(),
        admission_generation: capacity.admission_generation,
        docker_daemon_id: capacity.docker_daemon_id.clone(),
    };
    let mut wrong = request.clone();
    wrong.docker_daemon_id = "wrong-daemon".into();
    assert_eq!(
        images
            .reconcile_build(signed(
                &host.id,
                wrong,
                "/citadel.images.v1.ImageService/ReconcileBuild",
                [31; 16]
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::FailedPrecondition
    );
    let mut wrong = request.clone();
    wrong.admission_authority_id = uuid::Uuid::now_v7().to_string();
    assert_eq!(
        images
            .reconcile_build(signed(
                &host.id,
                wrong,
                "/citadel.images.v1.ImageService/ReconcileBuild",
                [32; 16]
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::FailedPrecondition
    );
    for nonce in [33, 34] {
        let receipt = images
            .reconcile_build(signed(
                &host.id,
                request.clone(),
                "/citadel.images.v1.ImageService/ReconcileBuild",
                [nonce; 16],
            ))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(
            receipt.state,
            BuildCleanupState::BuildCleanupConfirmed as i32
        );
    }
    let calls = host.state.calls.load(Ordering::SeqCst);
    let mut stream = images
        .build(signed(
            &host.id,
            BuildImageRequest {
                run_id: request.run_id,
                attempt_id: request.attempt_id,
                admission_authority_id: request.admission_authority_id,
                admission_generation: request.admission_generation,
                ..Default::default()
            },
            "/citadel.images.v1.ImageService/Build",
            [35; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        stream.message().await.unwrap().unwrap().admission,
        BuildAdmissionResult::BuildAdmissionFencedNotStarted as i32
    );
    assert!(stream.message().await.unwrap().is_none());
    assert_eq!(host.state.calls.load(Ordering::SeqCst), calls);
}

#[tokio::test]
async fn independent_direct_agents_admit_six_data_operations_and_fence_cleanup() {
    use citadel_contracts::citadel::images::v1::{image_service_client::ImageServiceClient, *};
    let mut hosts = Vec::new();
    let mut accepted = Vec::new();
    for _ in 0..3 {
        let host = Harness::start().await;
        let mut client = ImageServiceClient::new(host.channel().await);
        let info = client
            .check_build_host(signed(
                &host.id,
                (),
                "/citadel.images.v1.ImageService/CheckBuildHost",
                [101; 16],
            ))
            .await
            .unwrap()
            .into_inner();
        assert_eq!((info.data_capacity, info.heavy_capacity), (2, 2));
        let mut operations = Vec::new();
        for index in 0..3 {
            let request = DataOperationRequest {
                run_id: uuid::Uuid::now_v7().to_string(),
                attempt_id: uuid::Uuid::now_v7().to_string(),
                operation_id: uuid::Uuid::now_v7().to_string(),
                admission_authority_id: info.admission_authority_id.clone(),
                docker_daemon_id: info.docker_daemon_id.clone(),
                admission_generation: info.admission_generation,
            };
            let response = client
                .reserve_data(signed(
                    &host.id,
                    request.clone(),
                    "/citadel.images.v1.ImageService/ReserveData",
                    [102 + index; 16],
                ))
                .await
                .unwrap()
                .into_inner();
            assert_eq!(
                response.admission,
                if index < 2 {
                    BuildAdmissionResult::BuildAdmissionAccepted
                } else {
                    BuildAdmissionResult::BuildAdmissionCapacityBusyNotStarted
                } as i32
            );
            if index < 2 {
                operations.push(request);
            }
        }
        accepted.push(operations);
        hosts.push(host);
    }
    assert_eq!(accepted.iter().map(Vec::len).sum::<usize>(), 6);
    for (host, operations) in hosts.iter().zip(accepted) {
        let mut client = ImageServiceClient::new(host.channel().await);
        let info = client
            .check_build_host(signed(
                &host.id,
                (),
                "/citadel.images.v1.ImageService/CheckBuildHost",
                [110; 16],
            ))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(info.occupied_data, 2);
        for (index, operation) in operations.into_iter().enumerate() {
            let response = client
                .reconcile_data(signed(
                    &host.id,
                    operation.clone(),
                    "/citadel.images.v1.ImageService/ReconcileData",
                    [111 + index as u8; 16],
                ))
                .await
                .unwrap()
                .into_inner();
            assert_eq!(
                response.state,
                BuildCleanupState::BuildCleanupConfirmed as i32
            );
            let response = client
                .reserve_data(signed(
                    &host.id,
                    operation,
                    "/citadel.images.v1.ImageService/ReserveData",
                    [113 + index as u8; 16],
                ))
                .await
                .unwrap()
                .into_inner();
            assert_eq!(
                response.admission,
                BuildAdmissionResult::BuildAdmissionFencedNotStarted as i32
            );
        }
    }
}

#[tokio::test]
async fn a_cancelled_helper_create_cannot_be_released_on_an_absent_name() {
    use citadel_contracts::citadel::{containers::v1::*, images::v1::*};
    let host = Harness::start().await;
    let mut images = image_service_client::ImageServiceClient::new(host.channel().await);
    let info = images
        .check_build_host(signed(
            &host.id,
            (),
            "/citadel.images.v1.ImageService/CheckBuildHost",
            [121; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    let operation = DataOperationRequest {
        run_id: uuid::Uuid::now_v7().to_string(),
        attempt_id: uuid::Uuid::now_v7().to_string(),
        operation_id: uuid::Uuid::now_v7().to_string(),
        admission_authority_id: info.admission_authority_id.clone(),
        docker_daemon_id: info.docker_daemon_id,
        admission_generation: info.admission_generation,
    };
    images
        .reserve_data(signed(
            &host.id,
            operation.clone(),
            "/citadel.images.v1.ImageService/ReserveData",
            [122; 16],
        ))
        .await
        .unwrap();
    let mut containers =
        container_service_client::ContainerServiceClient::new(host.channel().await);
    let mut create = signed(
        &host.id,
        CreateContainerRequest {
            name: "late-helper".into(),
            image_id: "fixture".into(),
            labels: [
                (
                    "citadel.data-operation".into(),
                    operation.operation_id.clone(),
                ),
                (
                    "citadel.data-authority".into(),
                    operation.admission_authority_id.clone(),
                ),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        },
        "/citadel.containers.v1.ContainerService/Create",
        [123; 16],
    );
    create.set_timeout(Duration::from_millis(100));
    assert!(containers.create(create).await.is_err());
    let result = images
        .reconcile_data(signed(
            &host.id,
            operation,
            "/citadel.images.v1.ImageService/ReconcileData",
            [124; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        BuildCleanupState::try_from(result.state).unwrap(),
        BuildCleanupState::BuildCleanupUncertain | BuildCleanupState::BuildCleanupActive
    ));
    let info = images
        .check_build_host(signed(
            &host.id,
            (),
            "/citadel.images.v1.ImageService/CheckBuildHost",
            [125; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(info.occupied_data, 1);
}

#[tokio::test]
async fn read_only_policy_observations_preserve_rules_modes_and_service_version() {
    use citadel_contracts::citadel::{
        containers::v1::container_service_client::ContainerServiceClient,
        shared_models::v1::WorkloadObservationRequest,
        swarm::v1::swarm_service_client::SwarmServiceClient,
    };
    let host = Harness::start().await;
    let mut containers = ContainerServiceClient::new(host.channel().await);
    let mut services = SwarmServiceClient::new(host.channel().await);
    let mut reports = Vec::new();
    for (nonce, mode) in [(1, "Evaluate"), (5, "Enforced")] {
        let request=WorkloadObservationRequest { id:"policy".into(), policy_json:serde_json::json!({"mode":mode,"protections":["ReadOnlyRoot"],"restrictLimits":false}).to_string(), ..Default::default() };
        let observed = containers
            .observe_policy(signed(
                &host.id,
                request.clone(),
                "/citadel.containers.v1.ContainerService/ObservePolicy",
                [nonce; 16],
            ))
            .await
            .unwrap()
            .into_inner();
        assert!(observed.complete);
        assert_eq!(observed.daemon_id, "admission-fixture");
        assert_eq!(observed.findings.len(), 1);
        assert!(observed.findings[0].contains("writable"));
        let template = services
            .observe_policy(signed(
                &host.id,
                request,
                "/citadel.swarm.v1.SwarmService/ObservePolicy",
                [nonce + 1; 16],
            ))
            .await
            .unwrap()
            .into_inner();
        assert!(template.complete);
        assert_eq!(template.service_version, Some(21));
        assert_eq!(template.findings.len(), 1);
        assert!(template.findings[0].contains("writable"));
        reports.push((
            observed.findings,
            template.findings,
            observed.fingerprint,
            template.fingerprint,
        ));
    }
    assert_eq!(reports[0], reports[1]);
    for (nonce, id, project, mode, remedy) in [
        (
            7,
            "policy",
            None,
            "Evaluate",
            "No-new-privileges is off in the Service template.",
        ),
        (
            9,
            "policy",
            None,
            "Enforced",
            "Select Apply to enable it on supported nodes.",
        ),
        (
            8,
            "stack-api",
            Some("demo"),
            "Evaluate",
            "Use a native Swarm Service",
        ),
    ] {
        let report = services
            .observe_policy(signed(
                &host.id,
                WorkloadObservationRequest {
                    id: id.into(),
                    project: project.map(str::to_owned),
                    compose_service: project.map(|_| "api".into()),
                    policy_json: serde_json::json!({"mode":mode,"protections":["NoNewPrivileges"],"restrictLimits":false}).to_string(),
                },
                "/citadel.swarm.v1.SwarmService/ObservePolicy",
                [nonce; 16],
            ))
            .await
            .unwrap()
            .into_inner();
        assert!(
            report
                .findings
                .iter()
                .any(|message| message.contains(remedy)),
            "{report:?}"
        );
    }
    let mut fingerprints = Vec::new();
    for (nonce, memory, expected) in [(12, 32 << 20, 0), (13, 128 << 20, 1)] {
        host.state
            .policy_memory_bytes
            .store(memory, Ordering::SeqCst);
        let sample = containers
            .observe_policy(signed(
                &host.id,
                WorkloadObservationRequest {
                    id: "policy".into(),
                    policy_json: serde_json::json!({"mode":"Evaluate","protections":[],
            "restrictLimits":true,"maxMemoryBytes":64 << 20})
                    .to_string(),
                    ..Default::default()
                },
                "/citadel.containers.v1.ContainerService/ObservePolicy",
                [nonce; 16],
            ))
            .await
            .unwrap()
            .into_inner();
        assert!(sample.complete);
        assert_eq!(sample.findings.len(), expected);
        fingerprints.push(sample.fingerprint);
    }
    assert_ne!(fingerprints[0], fingerprints[1]);
    let missing = containers
        .observe_policy(signed(
            &host.id,
            WorkloadObservationRequest {
                id: "policy".into(),
                policy_json:
                    r#"{"mode":"Evaluate","protections":["HostDevices"],"restrictLimits":false}"#
                        .into(),
                ..Default::default()
            },
            "/citadel.containers.v1.ContainerService/ObservePolicy",
            [23; 16],
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(!missing.complete);
    assert!(
        host.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|(method, _, _)| method == "GET" || method == "HEAD")
    );
}

#[tokio::test]
async fn read_only_service_observation_checks_anonymous_volume_templates_without_node_storage() {
    use citadel_contracts::citadel::{
        shared_models::v1::WorkloadObservationRequest,
        swarm::v1::swarm_service_client::SwarmServiceClient,
    };
    let host = Harness::start().await;
    let mut services = SwarmServiceClient::new(host.channel().await);
    for (nonce, id, valid) in [
        (1, "volume-absent", true),
        (2, "volume-empty", true),
        (3, "volume-custom", false),
        (4, "volume-options", false),
    ] {
        let report = services.observe_policy(signed(&host.id, WorkloadObservationRequest {
            id: id.into(), policy_json: r#"{"mode":"Evaluate","protections":["HostStorage"],"restrictLimits":false}"#.into(), ..Default::default()
        }, "/citadel.swarm.v1.SwarmService/ObservePolicy",[nonce;16])).await.unwrap().into_inner();
        assert_eq!(report.complete, valid, "{id}");
        assert_eq!(report.findings.is_empty(), valid, "{id}");
    }
    assert!(
        host.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|(_, path, _)| !path.contains("/volumes") && !path.contains("/nodes"))
    );
}
