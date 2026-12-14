use super::*;
use axum::{Json, response::IntoResponse};
use citadel_contracts::citadel::{
    containers::v1::{
        StreamContainerStatsRequest, StreamContainersStatsRequest,
        container_service_server::ContainerService,
    },
    platforms::v1::{PlatformStatsRequest, platform_service_server::PlatformService},
};
use futures_util::StreamExt;
use std::{sync::Mutex, time::Duration};
use tonic::Request;

async fn fixture(
    fail: Arc<std::sync::atomic::AtomicBool>,
) -> (
    Runtime,
    Arc<Mutex<Vec<String>>>,
    tokio::task::JoinHandle<()>,
) {
    fixture_with_options(fail, Duration::ZERO, false).await
}

async fn fixture_with_options(
    fail: Arc<std::sync::atomic::AtomicBool>,
    metadata_delay: Duration,
    include_stopped: bool,
) -> (
    Runtime,
    Arc<Mutex<Vec<String>>>,
    tokio::task::JoinHandle<()>,
) {
    let calls = Arc::new(Mutex::new(vec![]));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let docker = DockerClient::with_endpoint(
        format!("http://{}", listener.local_addr().unwrap())
            .parse()
            .unwrap(),
        Duration::from_secs(3),
        std::env::temp_dir(),
    )
    .unwrap();
    let router=Router::new().fallback({ let calls=calls.clone(); move |req:axum::extract::Request| { let calls=calls.clone(); let fail=fail.clone(); async move {
        calls.lock().unwrap().push(req.uri().to_string());
        if req.uri().path().ends_with("/system/df") { tokio::time::sleep(metadata_delay).await; }
        if req.uri().path().ends_with("/c0/stats") && fail.load(std::sync::atomic::Ordering::SeqCst) { return (axum::http::StatusCode::INTERNAL_SERVER_ERROR,"unavailable").into_response(); }
        if req.uri().path() == "/_ping" { return "OK".into_response(); }
        if req.uri().path().ends_with("/networks/create") { return (axum::http::StatusCode::CONFLICT,Json(serde_json::json!({"message":"network already exists"}))).into_response(); }
        if req.method()==axum::http::Method::POST {return axum::http::StatusCode::NO_CONTENT.into_response();}
        let body=match req.uri().path() {
            "/version"=>serde_json::json!({"Version":"27","ApiVersion":"1.49","MinAPIVersion":"1.41"}),
            "/v1.49/info"=>serde_json::json!({"ID":"daemon","NCPU":2,"MemTotal":1024,"Driver":"overlay2","OperatingSystem":"fixture"}),
            "/v1.49/containers/json" if include_stopped && req.uri().query().is_some_and(|q| q.contains("all=true")) => serde_json::json!([
                {"Id":"stopped","State":"exited","NetworkSettings":{"Networks":{"backend":{},"frontend":{"NetworkID":""},"other":{"NetworkID":"different"}}}}
            ]),
            "/v1.49/networks" if include_stopped => serde_json::json!([
                {"Id":"one","Name":"backend"},{"Id":"two","Name":"frontend"},{"Id":"three","Name":"other"}
            ]),
            "/v1.49/containers/json"=>serde_json::Value::Array((0..6).map(|i|serde_json::json!({"Id":format!("c{i}"),"State":"running","ImageID":"sha256:image"})).collect()),
            "/v1.49/volumes" if req.uri().query().is_some() => serde_json::json!({"Volumes":[{"Name":"backup","Driver":"local"}]}),
            "/v1.49/volumes"=>serde_json::json!({"Volumes":[]}),
            "/v1.49/system/df"=>serde_json::json!({"LayersSize":0,"Volumes":[]}),
            "/v1.49/images/json"|"/v1.49/networks"=>serde_json::json!([]),
            p if p.starts_with("/v1.49/containers/c") && p.ends_with("/json") => serde_json::json!({"Id":p.split('/').nth(3).unwrap(),"State":{"Status":"running","Health":{"Status":"healthy"}},"Config":{"Healthcheck":{"Test":["CMD","probe"]}}}),
            p if p.ends_with("/stats")=>serde_json::json!({"read":"2026-09-27T00:00:00Z"}),
            _=>panic!("unexpected request {}",req.uri()),
        };
        Json(body).into_response()
    }}});
    let stop = CancellationToken::new();
    let server_stop = stop.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(server_stop.cancelled_owned())
            .await
            .unwrap();
    });
    (Runtime::new(docker, stop, None), calls, server)
}
#[tokio::test]
async fn both_stats_rpcs_share_one_six_container_cycle_and_cancel_independently() {
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (runtime, calls, server) = fixture(fail.clone()).await;
    let mut containers = runtime
        .stream_containers_stats(Request::new(StreamContainersStatsRequest {
            fetch_interval_ms: 10_000,
        }))
        .await
        .unwrap()
        .into_inner();
    let mut platform = runtime
        .stream_platform_stats(Request::new(PlatformStatsRequest {
            fetch_interval_ms: 10_000,
        }))
        .await
        .unwrap()
        .into_inner();
    let (a, b) = tokio::join!(containers.next(), platform.next());
    assert_eq!(a.unwrap().unwrap().containers.len(), 6);
    b.unwrap().unwrap();
    let count = |part: &str| {
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.contains(part))
            .count()
    };
    assert_eq!(count("/containers/json"), 1);
    assert_eq!(count("/stats?"), 6);
    drop(containers);
    let cached = runtime
        .samples
        .sample(std::time::Duration::from_secs(6), &runtime.shutdown)
        .await
        .unwrap();
    assert_eq!(cached.containers.stats.len(), 6);
    assert_eq!(count("/containers/json"), 1);
    runtime.samples.invalidate();
    runtime
        .samples
        .sample(std::time::Duration::from_secs(6), &runtime.shutdown)
        .await
        .unwrap();
    assert_eq!(count("/containers/json"), 2);
    runtime.docker.invalidate_daemon().await;
    runtime
        .samples
        .sample(std::time::Duration::from_secs(6), &runtime.shutdown)
        .await
        .unwrap();
    assert_eq!(count("/containers/json"), 3);
    assert_eq!(count("/stats?"), 18);
    runtime.samples.invalidate();
    fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let failed = runtime
        .samples
        .sample(std::time::Duration::from_secs(6), &runtime.shutdown)
        .await
        .unwrap();
    assert_eq!(failed.containers.failed_samples, 1);
    assert_eq!(failed.containers.stats.len(), 5);
    let shared = runtime
        .samples
        .sample(Duration::from_secs(6), &runtime.shutdown)
        .await
        .unwrap();
    assert_eq!(shared.captured_at, failed.captured_at);
    assert_eq!(shared.containers.failed_samples, 1);
    assert!(
        shared
            .containers
            .stats
            .iter()
            .all(|s| s.docker_container_id != "c0")
    );
    assert_eq!(count("/stats?"), 24);
    let inventory = runtime
        .list(Request::new(
            citadel_contracts::citadel::containers::v1::ListContainersRequest {
                all: Some(true),
                ..Default::default()
            },
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(inventory.containers["c0"].container_stat_message.is_none());
    assert_eq!(
        count("/stats?"),
        25,
        "only the failed identity needs a live list read"
    );
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(7)).await;
    tokio::time::resume();
    fail.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        runtime
            .samples
            .sample(std::time::Duration::from_secs(6), &runtime.shutdown)
            .await
            .unwrap()
            .containers
            .stats
            .len(),
        6
    );
    assert_eq!(
        count("/containers/json"),
        6,
        "fresh generation recovers the missing measurement"
    );
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(7)).await;
    tokio::time::resume();
    runtime
        .samples
        .sample(std::time::Duration::from_secs(6), &runtime.shutdown)
        .await
        .unwrap();
    assert_eq!(count("/containers/json"), 7);
    drop(platform);
    runtime.shutdown.cancel();
    server.await.unwrap();
}
#[tokio::test]
async fn persistent_container_failure_keeps_platform_metadata_and_successful_readings_flowing() {
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (runtime, _, server) = fixture(fail.clone()).await;
    let mut containers = runtime
        .stream_containers_stats(Request::new(StreamContainersStatsRequest {
            fetch_interval_ms: 200,
        }))
        .await
        .unwrap()
        .into_inner();
    let mut platform = runtime
        .stream_platform_stats(Request::new(PlatformStatsRequest {
            fetch_interval_ms: 200,
        }))
        .await
        .unwrap()
        .into_inner();

    tokio::time::timeout(Duration::from_secs(5), async {
        for _ in 0..6 {
            let (batch, metadata) = tokio::join!(containers.next(), platform.next());
            let batch = batch.unwrap().unwrap();
            assert_eq!(batch.containers.len(), 5);
            assert!(!batch.containers.contains_key("c0"));
            let metadata = metadata.unwrap().unwrap();
            assert_eq!(metadata.containers_running, 6);
            assert_eq!(metadata.image_used_bytes, Some(0));
            assert_eq!(metadata.volume_used_bytes, Some(0));
            let stat = metadata.stat.unwrap();
            assert_eq!(stat.container_count, 6);
            #[cfg(target_os = "linux")]
            assert!(stat.disk_usage.is_some() && stat.disk_total_bytes.unwrap() > 0);
        }
        fail.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            containers.next().await.unwrap().unwrap().containers.len(),
            6
        );
    })
    .await
    .expect("both streams must continue during partial collection");
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn metadata_reads_info_once_and_single_stats_does_not_request_sizes() {
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (runtime, calls, server) = fixture(fail.clone()).await;
    let info = runtime
        .get_platform_info(Request::new(()))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(info.operating_system, "fixture");
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.ends_with("/info"))
            .count(),
        1
    );
    let mut stream = runtime
        .stream_container_stats(Request::new(StreamContainerStatsRequest {
            container_id: "c5".into(),
            fetch_interval_ms: 10_000,
        }))
        .await
        .unwrap()
        .into_inner();
    stream.next().await.unwrap().unwrap();
    for uri in calls
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p.contains("/containers/json"))
    {
        assert!(!uri.contains("size=true"), "{uri}");
    }
    drop(stream);
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn agent_command_defaults_match_local_and_invalidate_shared_samples() {
    use citadel_contracts::citadel::containers::v1::ContainerIds;
    let (runtime, calls, server) =
        fixture(Arc::new(std::sync::atomic::AtomicBool::new(false))).await;
    runtime
        .samples
        .sample(std::time::Duration::from_secs(6), &runtime.shutdown)
        .await
        .unwrap();
    runtime
        .stop(Request::new(ContainerIds {
            ids: vec!["c0".into()],
        }))
        .await
        .unwrap();
    runtime
        .restart(Request::new(ContainerIds {
            ids: vec!["c0".into()],
        }))
        .await
        .unwrap();
    runtime
        .samples
        .sample(std::time::Duration::from_secs(6), &runtime.shutdown)
        .await
        .unwrap();
    {
        let calls = calls.lock().unwrap();
        assert!(
            calls
                .iter()
                .any(|uri| uri == "/v1.49/containers/c0/stop?signal=SIGTERM&t=10")
        );
        assert!(
            calls
                .iter()
                .any(|uri| uri == "/v1.49/containers/c0/restart?signal=SIGINT&t=5")
        );
        assert_eq!(
            calls
                .iter()
                .filter(|uri| uri.contains("/containers/json"))
                .count(),
            2
        );
    }
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn inventory_metadata_mode_avoids_stats_and_legacy_default_keeps_them() {
    use citadel_contracts::citadel::containers::v1::ListContainersRequest;
    let (runtime, calls, server) =
        fixture(Arc::new(std::sync::atomic::AtomicBool::new(false))).await;
    let response = runtime
        .list(Request::new(ListContainersRequest {
            all: Some(true),
            metadata_only: true,
            ..Default::default()
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(response.containers.len(), 6);
    assert!(
        response
            .containers
            .values()
            .all(|c| c.container_stat_message.is_none())
    );
    assert!(!calls.lock().unwrap().iter().any(|p| p.contains("/stats?")));
    runtime
        .list(Request::new(ListContainersRequest {
            all: Some(true),
            ..Default::default()
        }))
        .await
        .unwrap();
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.contains("/stats?"))
            .count(),
        6
    );
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn requested_freshness_expires_shared_sample_before_six_seconds() {
    let (runtime, calls, server) =
        fixture(Arc::new(std::sync::atomic::AtomicBool::new(false))).await;
    runtime
        .samples
        .sample(Duration::from_secs(1), &runtime.shutdown)
        .await
        .unwrap();
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(2)).await;
    tokio::time::resume();
    runtime
        .samples
        .sample(Duration::from_secs(1), &runtime.shutdown)
        .await
        .unwrap();
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.contains("/containers/json"))
            .count(),
        2
    );
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn slow_metadata_never_blocks_fast_container_cycles() {
    let (runtime, calls, server) = fixture_with_options(
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
        Duration::from_secs(5),
        false,
    )
    .await;
    let first = tokio::time::timeout(
        Duration::from_secs(2),
        runtime
            .samples
            .sample(Duration::from_secs(1), &runtime.shutdown),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(first.containers.stats.len(), 6);
    tokio::time::timeout(Duration::from_secs(2), async {
        while !calls
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.contains("/system/df"))
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    runtime.samples.invalidate();
    let second = tokio::time::timeout(
        Duration::from_secs(2),
        runtime
            .samples
            .sample(Duration::from_secs(1), &runtime.shutdown),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(second.containers.stats.len(), 6);
    assert!(second.platform.is_none());
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn agent_mutations_share_daemon_permits_and_do_not_block_health() {
    use citadel_contracts::citadel::containers::v1::ContainerIds;
    let (runtime, calls, server) =
        fixture(Arc::new(std::sync::atomic::AtomicBool::new(false))).await;
    let permits = runtime.mutations.acquire_many(8).await.unwrap();
    let task = tokio::spawn({
        let runtime = runtime.clone();
        async move {
            runtime
                .start(Request::new(ContainerIds {
                    ids: vec!["c0".into()],
                }))
                .await
        }
    });
    tokio::task::yield_now().await;
    assert!(!task.is_finished());
    runtime.check_health(Request::new(())).await.unwrap();
    assert!(!calls.lock().unwrap().iter().any(|p| p.contains("/start")));
    drop(permits);
    task.await.unwrap().unwrap();
    assert_eq!(runtime.mutations.available_permits(), 8);
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn command_contexts_share_capacity_without_sharing_cancellation() {
    use citadel_contracts::citadel::containers::v1::ContainerIds;
    let (runtime, calls, server) =
        fixture(Arc::new(std::sync::atomic::AtomicBool::new(false))).await;
    let first_stop = CancellationToken::new();
    let first = runtime.for_command(first_stop.clone());
    let replacement = runtime.for_command(CancellationToken::new());
    assert!(Arc::ptr_eq(&first.mutations, &replacement.mutations));
    assert!(Arc::ptr_eq(&first.samples, &replacement.samples));
    let permits = first.mutations.acquire_many(8).await.unwrap();
    first_stop.cancel();
    assert!(!replacement.shutdown.is_cancelled());
    // Keep polling the command while probing health: pausing it during Docker
    // API negotiation can otherwise hold the shared negotiation lock forever.
    let mut operation = tokio::spawn({
        let replacement = replacement.clone();
        async move {
            replacement
                .start(Request::new(ContainerIds {
                    ids: vec!["c0".into()],
                }))
                .await
        }
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(10), &mut operation)
            .await
            .is_err()
    );
    replacement.check_health(Request::new(())).await.unwrap();
    assert!(!calls.lock().unwrap().iter().any(|p| p.contains("/start")));
    drop(permits);
    tokio::time::timeout(Duration::from_secs(5), operation)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn health_collection_is_explicit_read_only_and_does_not_sample_stats() {
    use citadel_contracts::citadel::containers::v1::ListContainersRequest;
    let (runtime, calls, server) =
        fixture(Arc::new(std::sync::atomic::AtomicBool::new(false))).await;
    let response = runtime
        .list(Request::new(ListContainersRequest {
            all: Some(true),
            metadata_only: true,
            observe_health: true,
            ..Default::default()
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(response.containers.len(), 6);
    for container in response.containers.values() {
        assert_eq!(
            container
                .health_observation
                .as_ref()
                .unwrap()
                .result
                .as_deref(),
            Some("Healthy")
        );
        assert!(container.container_stat_message.is_none());
    }
    let requests = calls.lock().unwrap().clone();
    assert_eq!(
        requests
            .iter()
            .filter(|p| p.starts_with("/v1.49/containers/c") && p.ends_with("/json"))
            .count(),
        6
    );
    assert!(
        !requests
            .iter()
            .any(|p| p.contains("/stats") || p.contains("/exec") || p.contains("/restart"))
    );
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn name_only_volume_list_keeps_filters_without_usage_or_protection_reads() {
    use citadel_contracts::citadel::volumes::v1::{
        ListVolumesRequest, volume_service_server::VolumeService,
    };
    let (runtime, calls, server) = fixture(Default::default()).await;
    let response = VolumeService::list(
        &runtime,
        Request::new(ListVolumesRequest {
            names_only: true,
            name: Some("backup".into()),
            ..Default::default()
        }),
    )
    .await
    .unwrap()
    .into_inner();
    assert_eq!(
        response.volumes,
        [
            citadel_contracts::citadel::shared_models::v1::VolumeResponse {
                name: "backup".into(),
                ..Default::default()
            }
        ]
    );
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], "/version");
        assert!(calls[1].starts_with("/v1.49/volumes?filters="));
        assert!(calls[1].contains("backup"));
    }
    runtime.shutdown.cancel();
    server.await.unwrap();
}

#[test]
fn docker_failures_retain_their_semantics_on_the_agent_wire() {
    use tonic::Code;
    for (http, code, retry) in [
        (400, Code::InvalidArgument, false),
        (401, Code::Unauthenticated, false),
        (403, Code::PermissionDenied, false),
        (404, Code::NotFound, false),
        (409, Code::Aborted, false),
        (413, Code::ResourceExhausted, false),
        (429, Code::ResourceExhausted, false),
        (503, Code::Unavailable, true),
    ] {
        let status = docker_error(DockerError::Api {
            status: reqwest::StatusCode::from_u16(http).unwrap(),
            message: r#"{"message":"fixture","detail":"private"}"#.into(),
        });
        assert_eq!(status.code(), code);
        assert_eq!(status.message(), "fixture");
        assert_eq!(
            status
                .metadata()
                .get(citadel_contracts::RUNTIME_RETRYABLE)
                .unwrap()
                .as_bytes(),
            if retry {
                b"true".as_slice()
            } else {
                b"false".as_slice()
            }
        );
    }
    let invalid = docker_error(DockerError::InvalidJson(
        serde_json::from_str::<serde_json::Value>("{").unwrap_err(),
    ));
    assert_eq!(invalid.code(), Code::DataLoss);
    assert_eq!(
        docker_error(DockerError::ResponseTooLarge { limit: 1 }).code(),
        Code::ResourceExhausted
    );
}

#[tokio::test]
async fn local_and_agent_inventory_protect_stopped_networks_without_creating_attachments() {
    use citadel_contracts::citadel::networks::v1::{
        ListNetworksRequest, network_service_server::NetworkService,
    };
    let (runtime, calls, server) =
        fixture_with_options(Default::default(), Duration::ZERO, true).await;
    let local = citadel_platforms::NetworkInventoryPort::list_networks(
        &runtime.docker,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let remote = NetworkService::list(&runtime, Request::new(ListNetworksRequest::default()))
        .await
        .unwrap()
        .into_inner()
        .networks;
    server.abort();
    assert_eq!(local.len(), 3);
    assert_eq!(remote.len(), 3);
    for (local, remote) in local.iter().zip(remote) {
        assert_eq!(remote.id, local.id);
        let used = local.name != "other";
        assert_eq!(local.container_count, usize::from(used));
        assert_eq!(remote.in_use, used);
        assert!(local.containers.is_empty() && remote.containers.is_empty());
    }
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|url| url.contains("/containers/"))
            .count(),
        2
    );
}

#[tokio::test]
async fn network_create_conflicts_take_one_docker_call_on_each_path() {
    use citadel_contracts::citadel::networks::v1::{
        CreateNetworkRequest, network_service_server::NetworkService,
    };
    let (runtime, calls, server) = fixture(Default::default()).await;
    let input=serde_json::from_value(serde_json::json!({"name":"fixture","driver":"bridge","scope":"local","options":{},"labels":{}})).unwrap();
    let local = citadel_platforms::NetworkMutationPort::create_network(
        &runtime.docker,
        &input,
        &tokio_util::sync::CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(local.kind, citadel_platforms::RuntimeErrorKind::Conflict);
    let direct = NetworkService::create(
        &runtime,
        Request::new(CreateNetworkRequest {
            name: "fixture".into(),
            ..Default::default()
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(direct.code(), tonic::Code::Aborted);
    assert_eq!(direct.message(), local.message);
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.ends_with("/networks/create"))
            .count(),
        2
    );
    server.abort();
}
