use citadel_adapters::persistence::postgres::platforms::{
    PostgresPlatformReader, statistics::store::PostgresContainerStatsStore,
};
use citadel_database::MigrationRunner;
use citadel_identity::{ActorPrincipal, AuthenticatedPrincipalType};
use citadel_platforms::{ContainerStatsStore, PlatformReader, RuntimeContainerStat};
use citadel_primitives::ActorId;
use citadel_server::{
    api::resources::platforms::views::{
        ContainerView, PlatformCapabilitiesView, PlatformStatView, PlatformView,
        WorkloadStatusCounts,
    },
    config::RealtimeConfig,
    metrics::Metrics,
    realtime::{RealtimeHub, RealtimeReadError, RealtimeReadPort, RealtimeService},
};
use futures_util::{SinkExt, StreamExt, future::BoxFuture};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::broadcast;
use tokio_tungstenite::{
    MaybeTlsStream,
    tungstenite::{Error as WebSocketError, Message},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const TOKEN: &str = "realtime-test-token-with-at-least-32-characters";

#[tokio::test]
async fn host_stack_watch_follows_authorized_group_lifetime() {
    use citadel_server::realtime_groups::{
        ClientEvent, Group, GroupReadPort, GroupSnapshot, SnapshotScope,
    };
    struct Host(Uuid);
    impl GroupReadPort for Host {
        fn read<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            group: &'a Group,
            event: Option<&'a citadel_server::realtime::PublishedRuntimeEvent>,
        ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
            Box::pin(async move {
                if group.id() != Some(self.0) {
                    return Err(RealtimeReadError::Authorization);
                }
                let mut snapshot = GroupSnapshot {
                    scope: Some(SnapshotScope::HostStack(self.0)),
                    ..Default::default()
                };
                if event.is_some() {
                    snapshot.events.push(ClientEvent::new(
                        "StackInfoUpdated",
                        vec![json!({"id":self.0})],
                    ));
                }
                Ok(snapshot)
            })
        }
    }

    let id = Uuid::now_v7();
    let shutdown = CancellationToken::new();
    let _guard = shutdown.clone().drop_guard();
    let service = RealtimeService::new(
        &config(),
        Arc::new(FakeReader {
            platform: platform(Uuid::now_v7()),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    )
    .with_groups(Arc::new(Host(id)));
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":TOKEN}).to_string().into())).await.unwrap();
    assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
    for (index, (target, stack)) in [
        ("JoinGroup", Uuid::now_v7()),
        ("JoinGroup", id),
        ("JoinGroup", id),
        ("LeaveGroup", id),
        ("JoinGroup", id),
    ]
    .into_iter()
    .enumerate()
    {
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":index.to_string(),"target":target,"arguments":[format!("stack:{stack}")]}).to_string().into())).await.unwrap();
        let reply = receive_json(&mut socket).await;
        assert_eq!(reply["kind"], "completion");
        assert_eq!(reply["error"].is_null(), stack == id);
        if stack == id && target == "JoinGroup" {
            assert_eq!(hub.watched_host_stacks(), [id]);
            hub.publish_resource_change("Stack", id, "hostFiles");
            assert_eq!(
                receive_json(&mut socket).await["target"],
                "StackInfoUpdated"
            );
        } else {
            assert!(hub.watched_host_stacks().is_empty());
        }
    }
    socket.close(None).await.unwrap();
    shutdown.cancel();
    server.await.unwrap().unwrap();
    assert!(hub.watched_host_stacks().is_empty());
}

#[tokio::test]
async fn retained_byte_overflow_resynchronizes_both_subscription_modes() {
    use citadel_server::realtime_groups::{Group, GroupReadPort, GroupSnapshot};
    struct Groups;
    impl GroupReadPort for Groups {
        fn read<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            _: &'a Group,
            _: Option<&'a citadel_server::realtime::PublishedRuntimeEvent>,
        ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
            Box::pin(async { Ok(GroupSnapshot::default()) })
        }
    }
    for groups in [false, true] {
        let platform_id = Uuid::now_v7();
        let shutdown = CancellationToken::new();
        let _guard = shutdown.clone().drop_guard();
        let service = RealtimeService::new(
            &config(),
            Arc::new(FakeReader {
                platform: platform(platform_id),
                allowed: Arc::new(AtomicBool::new(true)),
            }),
            Arc::new(Metrics::default()),
            shutdown.clone(),
        )
        .with_groups(Arc::new(Groups));
        let hub = service.hub();
        let (address, server) = start_server(service, shutdown.clone()).await;
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
                .await
                .unwrap();
        if groups {
            socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":TOKEN}).to_string().into())).await.unwrap();
            assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
        } else {
            subscribe(&mut socket, platform_id, 0).await;
            assert_eq!(receive_json(&mut socket).await["eventKind"], "snapshot");
        }
        // One oversized event exceeds the byte budget without filling the count queue.
        hub.publish_runtime_change(
            platform_id,
            "container",
            "update",
            "x".repeat(32 * 1024 * 1024),
        );
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), socket.next())
                .await
                .unwrap(),
            Some(Ok(Message::Close(_))) | None
        ));
        shutdown.cancel();
        server.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn slow_process_reads_clear_only_the_process_panel_and_recover_without_reconnecting() {
    use citadel_server::realtime_groups::{ClientEvent, Group, GroupReadPort, GroupSnapshot};

    struct Processes {
        slow: AtomicBool,
        allowed: AtomicBool,
        cancelled: CancellationToken,
    }
    impl GroupReadPort for Processes {
        fn read<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            group: &'a Group,
            event: Option<&'a citadel_server::realtime::PublishedRuntimeEvent>,
        ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
            Box::pin(async move {
                if !self.allowed.load(Ordering::Acquire) {
                    return Err(RealtimeReadError::Authorization);
                }
                if event.is_none() {
                    return Ok(GroupSnapshot::default());
                }
                let update = if group.name.starts_with("container-processes:") {
                    if self.slow.load(Ordering::Acquire) {
                        // Model runtime I/O with the same cancellation-on-drop
                        // ownership as the application process reader.
                        let _guard = self.cancelled.clone().drop_guard();
                        std::future::pending::<()>().await;
                    }
                    ClientEvent::new(
                        "ContainerProcessesUpdated",
                        vec![json!({"resourceId": group.id(), "data": {
                            "running": true, "titles": ["PID"], "processes": [["42"]],
                            "truncated": false
                        }})],
                    )
                } else {
                    ClientEvent::new("PlatformsUpdated", vec![json!({"name": "still connected"})])
                };
                Ok(GroupSnapshot {
                    events: vec![update],
                    ..Default::default()
                })
            })
        }
    }

    let container = Uuid::now_v7();
    let platform_id = Uuid::now_v7();
    let groups = Arc::new(Processes {
        slow: AtomicBool::new(true),
        allowed: AtomicBool::new(true),
        cancelled: CancellationToken::new(),
    });
    let shutdown = CancellationToken::new();
    let mut settings = config();
    // Exercise the configured deadline, not only the production default.
    settings.subscribe_timeout = Duration::from_millis(200);
    let service = RealtimeService::new(
        &settings,
        Arc::new(FakeReader {
            platform: platform(platform_id),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    )
    .with_groups(groups.clone());
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":TOKEN}).to_string().into())).await.unwrap();
    assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
    for (index, group) in [
        format!("container-processes:{container}"),
        "platforms".into(),
    ]
    .into_iter()
    .enumerate()
    {
        let invocation = index.to_string();
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":invocation,"target":"JoinGroup","arguments":[group]}).to_string().into())).await.unwrap();
        let completion = receive_json(&mut socket).await;
        assert_eq!(completion["kind"], "completion");
        assert_eq!(completion["invocationId"], invocation);
        assert!(completion["error"].is_null());
    }

    // Both failures and subsequent recovery use the original socket/subscriptions.
    for slow in [true, false, true] {
        groups.slow.store(slow, Ordering::Release);
        hub.publish_runtime_change(platform_id, "container", "update", "docker-id");
        let processes = receive_json(&mut socket).await;
        assert_eq!(processes["target"], "ContainerProcessesUpdated");
        assert_eq!(
            processes["arguments"][0]["resourceId"],
            container.to_string()
        );
        let data = &processes["arguments"][0]["data"];
        if slow {
            assert!(data.is_null());
            assert!(
                groups.cancelled.is_cancelled(),
                "timed-out runtime read must be dropped"
            );
        } else {
            assert_eq!(data["processes"], json!([["42"]]));
        }
        let other = receive_json(&mut socket).await;
        assert_eq!(other["target"], "PlatformsUpdated");
        assert_eq!(other["arguments"][0]["name"], "still connected");
    }

    // A denied read must never be converted into a best-effort timeout snapshot.
    groups.allowed.store(false, Ordering::Release);
    hub.publish_runtime_change(platform_id, "container", "update", "docker-id");
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), socket.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None
    ));
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn large_health_history_keeps_the_shared_websocket_connected() {
    use citadel_server::realtime_groups::{ClientEvent, Group, GroupReadPort, GroupSnapshot};

    struct History(Value);
    impl GroupReadPort for History {
        fn read<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            group: &'a Group,
            _: Option<&'a citadel_server::realtime::PublishedRuntimeEvent>,
        ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
            Box::pin(async move {
                if group.name.starts_with("container-health:") {
                    Ok(GroupSnapshot {
                        events: vec![ClientEvent::new(
                            "ReceiveContainerHealthHistory",
                            vec![self.0.clone()],
                        )],
                        ..Default::default()
                    })
                } else {
                    Ok(GroupSnapshot::default())
                }
            })
        }
    }

    let container = Uuid::now_v7();
    let entries: Vec<_> = (0..2_000)
        .map(|index| {
            json!({
                "observedAt": 1_792_000_000 + index * 30,
                "firstObservedAt": 1_792_000_000 + index * 30,
                "sampleCount": 1,
                "state": "Running",
                "origin": "Sample",
                "health": {
                    "status": "Healthy",
                    "observedAt": (1_792_000_000_i64 + index * 30) * 1_000,
                    "lastCheckAt": null,
                    "failingStreak": 0,
                    "reason": "Recorded observation; not the current health result."
                },
                "exitCode": null,
                "oomKilled": false
            })
        })
        .collect();
    let history = json!({"resourceId": container, "entries": entries});
    let size = serde_json::to_vec(&history).unwrap().len();
    assert!(size > 128 * 1024 && size < 4 * 1024 * 1024);
    let shutdown = CancellationToken::new();
    let service = RealtimeService::new(
        &config(),
        Arc::new(FakeReader {
            platform: platform(Uuid::now_v7()),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    )
    .with_groups(Arc::new(History(history.clone())));
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket
        .send(Message::Text(
            json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":TOKEN})
                .to_string().into(),
        ))
        .await
        .unwrap();
    assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");

    // Closing/reopening details and using another group must reuse this socket.
    let health_group = format!("container-health:{container}");
    for (index, (target, group)) in [
        ("JoinGroup", health_group.as_str()),
        ("LeaveGroup", health_group.as_str()),
        ("JoinGroup", "platforms"),
        ("JoinGroup", health_group.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        let invocation = index.to_string();
        socket
            .send(Message::Text(
                json!({"protocolVersion":1,"kind":"invoke","invocationId":invocation,"target":target,"arguments":[group]})
                    .to_string().into(),
            ))
            .await
            .unwrap();
        let completion = receive_json(&mut socket).await;
        assert_eq!(completion["kind"], "completion");
        assert_eq!(completion["invocationId"], invocation);
        assert!(completion["error"].is_null());
        if target == "JoinGroup" && group == health_group {
            let snapshot = receive_json(&mut socket).await;
            assert_eq!(snapshot["target"], "ReceiveContainerHealthHistory");
            assert_eq!(snapshot["arguments"][0], history);
        }
    }
    socket.close(None).await.unwrap();
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn subscription_sequences_events_and_resynchronizes_after_reconnect() {
    let platform_id = Uuid::now_v7();
    let allowed = Arc::new(AtomicBool::new(true));
    let reader = Arc::new(FakeReader {
        platform: platform(platform_id),
        allowed,
    });
    let metrics = Arc::new(Metrics::default());
    let shutdown = CancellationToken::new();
    let service = RealtimeService::new(&config(), reader, metrics, shutdown.clone());
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;

    let (mut first, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    subscribe(&mut first, platform_id, 0).await;
    let snapshot = receive_json(&mut first).await;
    assert_eq!(snapshot["protocolVersion"], 1);
    assert_eq!(snapshot["sequence"], 1);
    assert_eq!(snapshot["resourceRevision"], 0);
    assert_eq!(snapshot["eventKind"], "snapshot");
    assert_eq!(snapshot["payload"]["containers"][0]["name"], "fixture");
    let first_connection = snapshot["connectionId"].as_str().unwrap().to_owned();

    hub.publish_runtime_change(Uuid::now_v7(), "container", "start", "other");
    let revision = hub.publish_runtime_change(platform_id, "container", "start", "container-1");
    assert_eq!(revision, 2);
    let event = receive_json(&mut first).await;
    assert_eq!(event["connectionId"], first_connection);
    assert_eq!(event["sequence"], 2);
    assert_eq!(event["resourceRevision"], 2);
    assert_eq!(event["eventKind"], "runtimeChanged");

    first
        .send(Message::Text(
            json!({
                "protocolVersion": 1,
                "kind": "resync",
                "lastSequence": 2,
                "lastResourceRevision": 2
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let resync = receive_json(&mut first).await;
    assert_eq!(resync["sequence"], 3);
    assert_eq!(resync["resourceRevision"], 2);
    assert_eq!(resync["eventKind"], "snapshot");
    first.close(None).await.unwrap();

    let (mut second, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    subscribe(&mut second, platform_id, 2).await;
    let reconnect = receive_json(&mut second).await;
    assert_ne!(reconnect["connectionId"], first_connection);
    assert_eq!(reconnect["sequence"], 1);
    assert_eq!(reconnect["resourceRevision"], 2);
    assert_eq!(reconnect["eventKind"], "snapshot");
    hub.publish_container_stats(platform_id, &[]);
    let scoped_stats = receive_json(&mut second).await;
    assert_eq!(scoped_stats["eventKind"], "runtimeChanged");
    assert_eq!(
        scoped_stats["payload"]["dockerResourceType"],
        "containerStats"
    );
    assert_eq!(scoped_stats["payload"]["stats"], json!([]));
    second.close(None).await.unwrap();

    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn global_subscription_receives_metadata_free_resource_invalidations() {
    let platform_id = Uuid::now_v7();
    let metrics = Arc::new(Metrics::default());
    let shutdown = CancellationToken::new();
    let service = RealtimeService::new(
        &config(),
        Arc::new(FakeReader {
            platform: platform(platform_id),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        metrics,
        shutdown.clone(),
    );
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket
        .send(Message::Text(
            json!({
                "protocolVersion": 1,
                "kind": "subscribe",
                "accessToken": TOKEN
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");

    for owner in [Uuid::nil(), Uuid::now_v7()] {
        hub.publish_resource_change("Registry", owner, "registryChanged");
        let event = receive_json(&mut socket).await;
        assert_eq!(event["resourceType"], "Registry");
        assert_eq!(event["resourceId"], Uuid::nil().to_string());
        assert_eq!(event["eventKind"], "registryChanged");
        assert_eq!(event["payload"], json!({}));
    }

    for resource in [
        "Deployment",
        "Stack",
        "SwarmService",
        "Volume",
        "Network",
        "Build",
        "BackupPolicy",
        "Script",
        "Alert",
        "User",
        "Team",
        "Role",
        "ServiceAccount",
    ] {
        hub.publish_resource_change(resource, Uuid::now_v7(), "resourceChanged");
        let event = receive_json(&mut socket).await;
        assert_eq!(event["resourceType"], resource);
        assert_eq!(
            event["resourceId"],
            Uuid::nil().to_string(),
            "global invalidations must not disclose private IDs"
        );
        assert_eq!(event["payload"], json!({}));
    }

    socket.close(None).await.unwrap();
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn global_platform_updates_use_authorized_aggregates_and_stop_after_revocation() {
    let platform_id = Uuid::now_v7();
    let allowed = Arc::new(AtomicBool::new(true));
    let mut view = platform(platform_id);
    view.mem_total = 4096;
    view.stats = Some(vec![PlatformStatView {
        container_io: None,
        rx_bytes_delta: None,
        tx_bytes_delta: None,
        block_read_bytes: None,
        block_write_bytes: None,
        block_read_bytes_delta: None,
        block_write_bytes_delta: None,
        rx_bytes_per_second: None,
        tx_bytes_per_second: None,
        block_read_bytes_per_second: None,
        block_write_bytes_per_second: None,

        created: 123,
        cpu_usage: Some(12.5),
        memory_usage: Some(25.0),
        rx_bytes: Some(10.0),
        tx_bytes: Some(20.0),
        disk_used_bytes: None,
        disk_total_bytes: None,
        disk_usage: None,
    }]);
    let shutdown = CancellationToken::new();
    let service = RealtimeService::new(
        &config(),
        Arc::new(FakeReader {
            platform: view,
            allowed: allowed.clone(),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    );
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket
        .send(Message::Text(
            json!({
                "protocolVersion": 1, "kind": "subscribe", "accessToken": TOKEN
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");

    hub.publish_container_stats(Uuid::now_v7(), &[]);
    hub.publish_container_stats(platform_id, &[]);
    let event = receive_json(&mut socket).await;
    assert_eq!(event["eventKind"], "platformStatsUpdated");
    assert_eq!(event["resourceId"], platform_id.to_string());
    assert_eq!(event["payload"]["stats"][0]["cpuUsage"], 12.5);
    assert_eq!(event["payload"]["stats"][0]["memoryUsage"], 25.0);
    assert_eq!(event["payload"]["memTotal"], 4096);
    assert!(event["payload"].get("runtimeResourceId").is_none());

    hub.publish_runtime_change(platform_id, "container", "start", "private-container-id");
    let event = receive_json(&mut socket).await;
    assert_eq!(event["eventKind"], "platformInventoryChanged");
    assert_eq!(event["payload"], json!({}));

    allowed.store(false, Ordering::Release);
    hub.publish_container_stats(platform_id, &[]);
    hub.publish_resource_change("Registry", Uuid::nil(), "registryChanged");
    // The sentinel proves the denied stats event was skipped, not merely delayed.
    assert_eq!(receive_json(&mut socket).await["resourceType"], "Registry");
    socket.close(None).await.unwrap();
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn global_subscription_streams_committed_platform_stats_after_store_recreation() {
    let database_url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let platform_id = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms (id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES ($1,$2,'Local',4,0,4096,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform_id).bind(format!("realtime-{platform_id}"))
        .execute(&pool).await.unwrap();
    for id in ["container-1", "container-2"] {
        sqlx::query("INSERT INTO containers (id,created,dockercontainerid,dockerimageid,name,platformid,ports,state,updated) VALUES ($1,1,$2,'image',$2,$3,'[]','running',1)")
            .bind(Uuid::now_v7()).bind(id).bind(platform_id).execute(&pool).await.unwrap();
    }
    let shutdown = CancellationToken::new();
    let reader = PersistedReader {
        authentication: FakeReader {
            platform: platform(platform_id),
            allowed: Arc::new(AtomicBool::new(true)),
        },
        store: PostgresPlatformReader::new(pool.clone()),
    };
    let service = RealtimeService::new(
        &config(),
        Arc::new(reader),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    );
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;
    for revision in 1..=2 {
        // A new writer and connection still see persisted aggregates, not connection-local history.
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
                .await
                .unwrap();
        socket
            .send(Message::Text(
                json!({
                    "protocolVersion": 1, "kind": "subscribe", "accessToken": TOKEN
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
        assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
        let created = chrono::Utc::now().timestamp() + revision;
        let stats: Vec<_> = ["container-1", "container-2"]
            .into_iter()
            .map(|id| RuntimeContainerStat {
                docker_container_id: id.into(),
                created,
                cpu_usage: 25.0 * revision as f64,
                memory_active: 512.0,
                memory_cache: 0.0,
                memory_active_cache: None,
                memory_limit: 4096.0,
                rx_bytes: 10.0,
                tx_bytes: 20.0,
                block_read_bytes: None,
                block_write_bytes: None,
            })
            .collect();
        assert_eq!(
            PostgresContainerStatsStore::new(pool.clone())
                .persist(platform_id, &stats)
                .await
                .unwrap(),
            2
        );
        hub.publish_container_stats(platform_id, &stats);
        let event = receive_json(&mut socket).await;
        assert_eq!(event["eventKind"], "platformStatsUpdated");
        assert_eq!(event["payload"]["stats"][0]["created"], created);
        assert_eq!(
            event["payload"]["stats"][0]["cpuUsage"],
            12.5 * revision as f64
        );
        assert_eq!(event["payload"]["stats"][0]["memoryUsage"], 25.0);
        assert_eq!(event["payload"]["stats"].as_array().unwrap().len(), 1);
        socket.close(None).await.unwrap();
    }
    shutdown.cancel();
    server.await.unwrap().unwrap();
    sqlx::query("DELETE FROM platforms WHERE id = $1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
async fn invalid_token_is_rejected_before_any_snapshot() {
    let platform_id = Uuid::now_v7();
    let metrics = Arc::new(Metrics::default());
    let shutdown = CancellationToken::new();
    let service = RealtimeService::new(
        &config(),
        Arc::new(FakeReader {
            platform: platform(platform_id),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        Arc::clone(&metrics),
        shutdown.clone(),
    );
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket
        .send(Message::Text(
            json!({
                "protocolVersion": 1,
                "kind": "subscribe",
                "accessToken": "wrong-token",
                "resourceType": "Platform",
                "resourceId": platform_id,
                "lastResourceRevision": 0
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    assert!(matches!(
        socket.next().await,
        Some(Ok(Message::Close(_))) | None
    ));
    tokio::time::timeout(Duration::from_secs(1), async {
        while metrics.realtime_active_connections() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn bounded_hub_reports_lag_instead_of_retaining_every_event() {
    let metrics = Arc::new(Metrics::default());
    let platform_id = Uuid::now_v7();
    let hub = RealtimeHub::new(2, metrics);
    let mut receiver = hub.subscribe();
    hub.publish_runtime_change(platform_id, "container", "one", "1");
    hub.publish_runtime_change(platform_id, "container", "two", "2");
    hub.publish_runtime_change(platform_id, "container", "three", "3");

    assert!(matches!(
        receiver.recv().await,
        Err(broadcast::error::RecvError::Lagged(1))
    ));
}

#[tokio::test]
async fn connection_limit_rejects_excess_clients_before_allocating_a_subscription() {
    let platform_id = Uuid::now_v7();
    let mut realtime_config = config();
    realtime_config.max_connections = 1;
    let shutdown = CancellationToken::new();
    let service = RealtimeService::new(
        &realtime_config,
        Arc::new(FakeReader {
            platform: platform(platform_id),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    );
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut first, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();

    let second = tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
        .await
        .unwrap_err();
    assert!(matches!(
        second,
        WebSocketError::Http(response)
            if response.status() == axum::http::StatusCode::SERVICE_UNAVAILABLE
    ));

    first.close(None).await.unwrap();
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn periodic_authorization_recheck_disconnects_a_revoked_actor() {
    let platform_id = Uuid::now_v7();
    let allowed = Arc::new(AtomicBool::new(true));
    let mut realtime_config = config();
    realtime_config.authorization_recheck_interval = Duration::from_millis(20);
    let shutdown = CancellationToken::new();
    let service = RealtimeService::new(
        &realtime_config,
        Arc::new(FakeReader {
            platform: platform(platform_id),
            allowed: Arc::clone(&allowed),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    );
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    subscribe(&mut socket, platform_id, 0).await;
    assert_eq!(receive_json(&mut socket).await["eventKind"], "snapshot");

    allowed.store(false, Ordering::Release);
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(1), socket.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None
    ));

    shutdown.cancel();
    server.await.unwrap().unwrap();
}

async fn start_server(
    service: RealtimeService,
    shutdown: CancellationToken,
) -> (
    std::net::SocketAddr,
    tokio::task::JoinHandle<Result<(), std::io::Error>>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, service.router())
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
    });
    (address, server)
}

async fn subscribe(
    socket: &mut tokio_tungstenite::WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    platform_id: Uuid,
    last_revision: u64,
) {
    socket
        .send(Message::Text(
            json!({
                "protocolVersion": 1,
                "kind": "subscribe",
                "accessToken": TOKEN,
                "resourceType": "Platform",
                "resourceId": platform_id,
                "lastResourceRevision": last_revision
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
}

async fn receive_json(
    socket: &mut tokio_tungstenite::WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Text(text) = message else {
        panic!("expected text message, got {message:?}");
    };
    serde_json::from_str(text.as_str()).unwrap()
}

fn config() -> RealtimeConfig {
    RealtimeConfig {
        queue_capacity: 4,
        max_connections: 4,
        subscribe_timeout: Duration::from_secs(1),
        send_timeout: Duration::from_secs(1),
        authorization_recheck_interval: Duration::from_secs(60),
        snapshot_limit: 16,
    }
}

fn platform(id: Uuid) -> PlatformView {
    PlatformView {
    policy_revision: None,
        tags: Vec::new(),
        id,
        name: "fixture".to_owned(),
        description: None,
        address: "unix:///var/run/docker.sock".to_owned(),
        network_count: 0,
        volume_count: 0,
        image_count: 0,
        cpu_count: 0,
        mem_total: 0,
        agent_version: None,
        server_version: None,
        platform_type: "Docker".to_owned(),
        status: citadel_primitives::PlatformStatus::Online,
        connector_type: citadel_server::api::resources::platforms::descriptor_views::PlatformConnectorType::Local,
        deployment_count: 0,
        stack_count: 0,
        deployment_status_counts: WorkloadStatusCounts::default(),
        stack_status_counts: WorkloadStatusCounts::default(),
        swarm_service_status_counts: WorkloadStatusCounts::default(),
        stats: None,
        platform_descriptor: None,
        cluster_id: None,
        prune_historical_swarm_task_containers: true,
        capabilities: Some(PlatformCapabilitiesView::default()),
    }
}

struct FakeReader {
    platform: PlatformView,
    allowed: Arc<AtomicBool>,
}

struct PersistedReader {
    authentication: FakeReader,
    store: PostgresPlatformReader,
}

impl RealtimeReadPort for PersistedReader {
    fn authenticate<'a>(
        &'a self,
        token: &'a str,
    ) -> BoxFuture<'a, Result<ActorPrincipal, RealtimeReadError>> {
        self.authentication.authenticate(token)
    }

    fn authorize_platform<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
        platform_id: Uuid,
    ) -> BoxFuture<'a, Result<PlatformView, RealtimeReadError>> {
        Box::pin(async move {
            self.authentication
                .authorize_platform(principal, platform_id)
                .await?;
            self.store
                .get_platform(platform_id)
                .await
                .map_err(|error| RealtimeReadError::Storage(error.to_string()))?
                .map(PlatformView::try_from)
                .transpose()
                .map_err(|error| RealtimeReadError::Storage(error.to_string()))?
                .ok_or(RealtimeReadError::Authorization)
        })
    }

    fn list_containers(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<ContainerView>, RealtimeReadError>> {
        self.authentication.list_containers(platform_id)
    }
}

impl RealtimeReadPort for FakeReader {
    fn authenticate<'a>(
        &'a self,
        token: &'a str,
    ) -> BoxFuture<'a, Result<ActorPrincipal, RealtimeReadError>> {
        Box::pin(async move {
            if token == TOKEN {
                Ok(ActorPrincipal {
                    subject_id: Uuid::now_v7(),
                    actor_id: ActorId::new(Uuid::now_v7()),
                    name: "fixture".to_owned(),
                    principal_type: AuthenticatedPrincipalType::User,
                    credential_id: None,
                    roles: vec!["Admin".to_owned()],
                })
            } else {
                Err(RealtimeReadError::Authentication)
            }
        })
    }

    fn authorize_platform<'a>(
        &'a self,
        _principal: &'a ActorPrincipal,
        platform_id: Uuid,
    ) -> BoxFuture<'a, Result<PlatformView, RealtimeReadError>> {
        Box::pin(async move {
            if self.allowed.load(Ordering::Acquire) && platform_id == self.platform.id {
                Ok(self.platform.clone())
            } else {
                Err(RealtimeReadError::Authorization)
            }
        })
    }

    fn list_containers(
        &self,
        platform_id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<ContainerView>, RealtimeReadError>> {
        Box::pin(async move {
            Ok(vec![ContainerView {
                health: None,
                owner_names: Vec::new(),
                image_view: None,
                deployment_view: None,
                id: Uuid::now_v7(),
                platform_id,
                container_id: "container-1".to_owned(),
                name: "fixture".to_owned(),
                docker_image_id: "sha256:fixture".to_owned(),
                created: 1,
                state: "running".to_owned(),
                control_state: citadel_primitives::ResourceControlState::Idle,
                updated: 1,
                stack: None,
                is_system: false,
                system_role: None,
                has_citadel_ownership_labels: false,
                is_swarm_task: false,
                docker_node_id: None,
                node_hostname: None,
                projection_observed_at: None,
                projection_stale_since: None,
                projection_stale_reason: None,
                last_stats: None,
                ports: serde_json::Value::Null,
                deployment_id: None,
                stack_id: None,
                capabilities: None,
                backup_coverage: None,
            }])
        })
    }
}

#[tokio::test]
async fn split_writer_answers_idle_ping_and_cleans_up_after_peer_close() {
    let platform_id = Uuid::now_v7();
    let shutdown = CancellationToken::new();
    let metrics = Arc::new(Metrics::default());
    let service = RealtimeService::new(
        &config(),
        Arc::new(FakeReader {
            platform: platform(platform_id),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        metrics.clone(),
        shutdown.clone(),
    );
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    subscribe(&mut socket, platform_id, 0).await;
    receive_json(&mut socket).await;
    socket
        .send(Message::Ping(vec![1, 2, 3].into()))
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        Message::Pong(vec![1, 2, 3].into())
    );
    socket.close(None).await.unwrap();
    // Receiving the close reply also ensures no duplicate Pong was queued.
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(1), socket.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None
    ));
    tokio::time::timeout(Duration::from_secs(1), async {
        while metrics.realtime_active_connections() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let revision = hub.current_revision();
    assert_eq!(
        hub.publish_resource_change("Platform", platform_id, "updated"),
        revision
    );
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn shutdown_cancels_a_pending_initial_authorization_and_joins_writer() {
    struct PendingReader(Arc<tokio::sync::Notify>);
    impl RealtimeReadPort for PendingReader {
        fn authenticate<'a>(
            &'a self,
            _: &'a str,
        ) -> BoxFuture<'a, Result<ActorPrincipal, RealtimeReadError>> {
            Box::pin(async move {
                self.0.notify_one();
                std::future::pending().await
            })
        }
        fn authorize_platform<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            _: Uuid,
        ) -> BoxFuture<'a, Result<PlatformView, RealtimeReadError>> {
            Box::pin(async { unreachable!() })
        }
        fn list_containers(
            &self,
            _: Uuid,
        ) -> BoxFuture<'_, Result<Vec<ContainerView>, RealtimeReadError>> {
            Box::pin(async { unreachable!() })
        }
    }
    let entered = Arc::new(tokio::sync::Notify::new());
    let shutdown = CancellationToken::new();
    let metrics = Arc::new(Metrics::default());
    let service = RealtimeService::new(
        &config(),
        Arc::new(PendingReader(entered.clone())),
        metrics.clone(),
        shutdown.clone(),
    );
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    subscribe(&mut socket, Uuid::now_v7(), 0).await;
    tokio::time::timeout(Duration::from_secs(1), entered.notified())
        .await
        .unwrap();
    shutdown.cancel();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(1), socket.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None
    ));
    tokio::time::timeout(Duration::from_secs(1), async {
        while metrics.realtime_active_connections() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn broadcasts_reach_each_subscriber_and_survive_one_peer_disconnecting() {
    let shutdown = CancellationToken::new();
    let metrics = Arc::new(Metrics::default());
    let service = RealtimeService::new(
        &config(),
        Arc::new(FakeReader {
            platform: platform(Uuid::now_v7()),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        metrics.clone(),
        shutdown.clone(),
    );
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;
    let mut clients = Vec::new();
    for _ in 0..2 {
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
                .await
                .unwrap();
        socket
            .send(Message::Text(
                json!({"protocolVersion":1,"kind":"subscribe","accessToken":TOKEN})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
        clients.push(socket);
    }
    hub.publish_resource_change("Deployment", Uuid::now_v7(), "updated");
    let first = receive_json(&mut clients[0]).await;
    let second = receive_json(&mut clients[1]).await;
    assert_eq!(first["eventKind"], "updated");
    assert_eq!(first["resourceRevision"], second["resourceRevision"]);
    assert_ne!(first["connectionId"], second["connectionId"]);
    clients[0].close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while metrics.realtime_active_connections() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    hub.publish_resource_change("Deployment", Uuid::now_v7(), "deleted");
    let next = receive_json(&mut clients[1]).await;
    assert_eq!(next["eventKind"], "deleted");
    assert_eq!(next["connectionId"], second["connectionId"]);
    assert_eq!(next["sequence"], 2);
    clients[1].close(None).await.unwrap();
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn actor_generation_change_disconnects_without_an_event_or_periodic_recheck() {
    struct WatchedReader {
        inner: FakeReader,
        actor: ActorId,
        generation: tokio::sync::watch::Sender<Uuid>,
    }
    impl RealtimeReadPort for WatchedReader {
        fn authorization_changes(&self, _: ActorId) -> Option<tokio::sync::watch::Receiver<Uuid>> {
            Some(self.generation.subscribe())
        }
        fn authenticate<'a>(
            &'a self,
            token: &'a str,
        ) -> BoxFuture<'a, Result<ActorPrincipal, RealtimeReadError>> {
            Box::pin(async move {
                let mut principal = self.inner.authenticate(token).await?;
                principal.actor_id = self.actor;
                Ok(principal)
            })
        }
        fn authorize_platform<'a>(
            &'a self,
            principal: &'a ActorPrincipal,
            id: Uuid,
        ) -> BoxFuture<'a, Result<PlatformView, RealtimeReadError>> {
            self.inner.authorize_platform(principal, id)
        }
        fn list_containers(
            &self,
            id: Uuid,
        ) -> BoxFuture<'_, Result<Vec<ContainerView>, RealtimeReadError>> {
            self.inner.list_containers(id)
        }
    }
    let platform_id = Uuid::now_v7();
    let (generation, _) = tokio::sync::watch::channel(Uuid::now_v7());
    let shutdown = CancellationToken::new();
    let service = RealtimeService::new(
        &config(),
        Arc::new(WatchedReader {
            inner: FakeReader {
                platform: platform(platform_id),
                allowed: Arc::new(AtomicBool::new(true)),
            },
            actor: ActorId::new(Uuid::now_v7()),
            generation: generation.clone(),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    );
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    subscribe(&mut socket, platform_id, 0).await;
    assert_eq!(receive_json(&mut socket).await["eventKind"], "snapshot");
    generation.send_replace(Uuid::now_v7());
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(1), socket.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None
    ));
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn tracked_group_connections_still_reauthenticate_on_the_safety_interval() {
    use citadel_server::realtime_groups::{Group, GroupReadPort, GroupSnapshot};
    struct SafetyReader {
        inner: FakeReader,
        actor: ActorId,
        generation: tokio::sync::watch::Sender<Uuid>,
        expired: AtomicBool,
    }
    impl RealtimeReadPort for SafetyReader {
        fn authorization_changes(&self, _: ActorId) -> Option<tokio::sync::watch::Receiver<Uuid>> {
            Some(self.generation.subscribe())
        }
        fn authenticate<'a>(
            &'a self,
            token: &'a str,
        ) -> BoxFuture<'a, Result<ActorPrincipal, RealtimeReadError>> {
            Box::pin(async move {
                if self.expired.load(Ordering::SeqCst) {
                    return Err(RealtimeReadError::Authentication);
                }
                let mut principal = self.inner.authenticate(token).await?;
                principal.actor_id = self.actor;
                Ok(principal)
            })
        }
        fn authorize_platform<'a>(
            &'a self,
            p: &'a ActorPrincipal,
            id: Uuid,
        ) -> BoxFuture<'a, Result<PlatformView, RealtimeReadError>> {
            self.inner.authorize_platform(p, id)
        }
        fn list_containers(
            &self,
            id: Uuid,
        ) -> BoxFuture<'_, Result<Vec<ContainerView>, RealtimeReadError>> {
            self.inner.list_containers(id)
        }
    }
    struct Groups(Arc<AtomicBool>);
    impl GroupReadPort for Groups {
        fn read<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            _: &'a Group,
            _: Option<&'a citadel_server::realtime::PublishedRuntimeEvent>,
        ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
            Box::pin(async {
                if self.0.load(Ordering::SeqCst) {
                    Ok(GroupSnapshot::default())
                } else {
                    Err(RealtimeReadError::Authorization)
                }
            })
        }
    }
    for expire_token in [false, true] {
        let allowed = Arc::new(AtomicBool::new(true));
        let reader = Arc::new(SafetyReader {
            inner: FakeReader {
                platform: platform(Uuid::now_v7()),
                allowed: Arc::new(AtomicBool::new(true)),
            },
            actor: ActorId::new(Uuid::now_v7()),
            generation: tokio::sync::watch::channel(Uuid::now_v7()).0,
            expired: AtomicBool::new(false),
        });
        let shutdown = CancellationToken::new();
        let mut settings = config();
        settings.authorization_recheck_interval = Duration::from_millis(100);
        let service = RealtimeService::new(
            &settings,
            reader.clone(),
            Arc::new(Metrics::default()),
            shutdown.clone(),
        )
        .with_groups(Arc::new(Groups(allowed.clone())));
        let (address, server) = start_server(service, shutdown.clone()).await;
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
                .await
                .unwrap();
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":TOKEN}).to_string().into())).await.unwrap();
        assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":"1","target":"JoinGroup","arguments":["platforms"]}).to_string().into())).await.unwrap();
        assert!(receive_json(&mut socket).await["error"].is_null());
        if expire_token {
            reader.expired.store(true, Ordering::SeqCst);
        } else {
            allowed.store(false, Ordering::SeqCst);
        }
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), socket.next())
                .await
                .unwrap(),
            Some(Ok(Message::Close(_))) | None
        ));
        shutdown.cancel();
        server.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn instance_changes_notify_only_the_principals_allowed_to_read_each_snapshot() {
    use citadel_server::realtime_groups::{Group, GroupReadPort, GroupSnapshot};
    struct Reader {
        inner: FakeReader,
        principal_type: AuthenticatedPrincipalType,
        admin: bool,
    }
    impl RealtimeReadPort for Reader {
        fn authenticate<'a>(
            &'a self,
            token: &'a str,
        ) -> BoxFuture<'a, Result<ActorPrincipal, RealtimeReadError>> {
            Box::pin(async move {
                let mut principal = self.inner.authenticate(token).await?;
                principal.principal_type = self.principal_type;
                if !self.admin {
                    principal.roles.clear();
                }
                Ok(principal)
            })
        }
        fn authorize_platform<'a>(
            &'a self,
            principal: &'a ActorPrincipal,
            id: Uuid,
        ) -> BoxFuture<'a, Result<PlatformView, RealtimeReadError>> {
            self.inner.authorize_platform(principal, id)
        }
        fn list_containers(
            &self,
            id: Uuid,
        ) -> BoxFuture<'_, Result<Vec<ContainerView>, RealtimeReadError>> {
            self.inner.list_containers(id)
        }
    }
    impl GroupReadPort for Reader {
        fn read<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            _: &'a Group,
            _: Option<&'a citadel_server::realtime::PublishedRuntimeEvent>,
        ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
            Box::pin(async { Ok(GroupSnapshot::default()) })
        }
    }
    for (principal_type, admin, notified) in [
        (AuthenticatedPrincipalType::User, true, true),
        (AuthenticatedPrincipalType::User, false, false),
        (AuthenticatedPrincipalType::ServiceAccount, true, false),
    ] {
        let reader = Arc::new(Reader {
            inner: FakeReader {
                platform: platform(Uuid::now_v7()),
                allowed: Arc::new(AtomicBool::new(true)),
            },
            principal_type,
            admin,
        });
        let shutdown = CancellationToken::new();
        let service = RealtimeService::new(
            &config(),
            reader.clone(),
            Arc::new(Metrics::default()),
            shutdown.clone(),
        )
        .with_groups(reader);
        let hub = service.hub();
        let (address, server) = start_server(service, shutdown.clone()).await;
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
                .await
                .unwrap();
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":TOKEN}).to_string().into())).await.unwrap();
        assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
        hub.publish_resource_change("ApplicationInfo", Uuid::nil(), "resourceChanged");
        hub.publish_resource_change("InstallationSettings", Uuid::nil(), "resourceChanged");
        hub.publish_resource_change("InstanceTools", Uuid::nil(), "resourceChanged");
        // A following event acts as a barrier: no timing-based absence assertion.
        hub.publish_resource_change("License", Uuid::nil(), "licenseStateChanged");
        if notified {
            let event = receive_json(&mut socket).await;
            assert_eq!(event["target"], "ApplicationInfoChanged");
            assert_eq!(event["arguments"], json!([]));
            let settings_event = receive_json(&mut socket).await;
            assert_eq!(settings_event["target"], "InstallationSettingsChanged");
            assert_eq!(settings_event["arguments"], json!([]));
        }
        if principal_type == AuthenticatedPrincipalType::User {
            let tools_event = receive_json(&mut socket).await;
            assert_eq!(tools_event["target"], "InstanceToolsChanged");
            assert_eq!(tools_event["arguments"], json!([]));
        }
        assert_eq!(
            receive_json(&mut socket).await["target"],
            "LicenseStateChanged"
        );
        socket.close(None).await.unwrap();
        shutdown.cancel();
        server.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn oversized_catalog_is_scoped_for_initial_join_rejoin_and_growth() {
    use citadel_server::realtime_groups::{
        Group, GroupReadPort, GroupRows, GroupSnapshot, RowStyle,
    };
    use std::sync::atomic::AtomicUsize;
    struct Catalog(AtomicUsize);
    impl GroupReadPort for Catalog {
        fn read<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            group: &'a Group,
            event: Option<&'a citadel_server::realtime::PublishedRuntimeEvent>,
        ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
            Box::pin(async move {
                if group.name != "platforms" {
                    return Ok(GroupSnapshot {
                        scope: None,
                        events: event
                            .map(|_| {
                                citadel_server::realtime_groups::ClientEvent::new(
                                    "OtherGroupUpdated",
                                    vec![],
                                )
                            })
                            .into_iter()
                            .collect(),
                        ..Default::default()
                    });
                }
                Ok(GroupSnapshot {
                    scope: None,
                    rows: vec![GroupRows {
                        target: "FixtureRow",
                        style: RowStyle::Notification { announce: true },
                        rows: (0..self.0.load(Ordering::Acquire))
                            .map(|i| json!({"id":i.to_string()}))
                            .collect(),
                    }],
                    ..Default::default()
                })
            })
        }
    }
    let platform_id = Uuid::now_v7();
    let shutdown = CancellationToken::new();
    let _guard = shutdown.clone().drop_guard();
    let reader = Arc::new(Catalog(AtomicUsize::new(1025)));
    let mut settings = config();
    settings.snapshot_limit = 1024;
    let service = RealtimeService::new(
        &settings,
        Arc::new(FakeReader {
            platform: platform(platform_id),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    )
    .with_groups(reader.clone());
    let hub = service.hub();
    let (addr, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/realtime"))
        .await
        .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":TOKEN}).to_string().into())).await.unwrap();
    assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
    async fn join(
        socket: &mut tokio_tungstenite::WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
        name: &str,
    ) -> Value {
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":"join","target":"JoinGroup","arguments":[name]}).to_string().into())).await.unwrap();
        let reply = receive_json(socket).await;
        assert_eq!(reply["kind"], "completion");
        if reply["error"] == "Realtime snapshot limit exceeded" {
            let event = receive_json(socket).await;
            assert_eq!(event["target"], "RealtimeGroupCapacity");
            assert_eq!(event["arguments"], json!([name]));
        }
        reply["error"].clone()
    }
    assert!(join(&mut socket, "alert-events").await.is_null());
    assert_eq!(
        join(&mut socket, "platforms").await,
        "Realtime snapshot limit exceeded"
    );
    reader.0.store(1024, Ordering::Release);
    assert!(join(&mut socket, "platforms").await.is_null());
    reader.0.store(1025, Ordering::Release);
    assert_eq!(
        join(&mut socket, "platforms").await,
        "Realtime snapshot limit exceeded"
    );
    reader.0.store(1024, Ordering::Release);
    assert!(join(&mut socket, "platforms").await.is_null());
    reader.0.store(1025, Ordering::Release);
    hub.publish_runtime_change(platform_id, "container", "update", "fixture");
    let capacity = receive_json(&mut socket).await;
    assert_eq!(capacity["target"], "RealtimeGroupCapacity");
    assert_eq!(capacity["arguments"], json!(["platforms"]));
    hub.publish_runtime_change(platform_id, "container", "update", "fixture");
    assert!(join(&mut socket, "alert-events").await.is_null());
    hub.publish_resource_changes("Alert", &[Uuid::now_v7()]);
    assert_eq!(
        receive_json(&mut socket).await["target"],
        "OtherGroupUpdated"
    );
    shutdown.cancel();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn dashboard_events_advance_a_distant_expiry_and_coalesce_before_the_next_one() {
    use citadel_server::realtime_groups::{
        ClientEvent, Group, GroupReadPort, GroupSnapshot, SnapshotScope,
    };
    use std::sync::atomic::AtomicUsize;

    struct Dashboard(AtomicUsize);
    impl GroupReadPort for Dashboard {
        fn read<'a>(
            &'a self,
            _: &'a ActorPrincipal,
            _: &'a Group,
            _: Option<&'a citadel_server::realtime::PublishedRuntimeEvent>,
        ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
            Box::pin(async move {
                let read = self.0.fetch_add(1, Ordering::SeqCst);
                let delay = match read {
                    0 => Some(Duration::from_secs(600)),
                    1 => Some(Duration::from_millis(250)),
                    _ => None,
                };
                Ok(GroupSnapshot {
                    scope: delay
                        .map(|d| SnapshotScope::DashboardExpiry(tokio::time::Instant::now() + d)),
                    // The second read has an unchanged digest but must still rearm the deadline.
                    events: vec![ClientEvent::new(
                        "DashboardSnapshot",
                        vec![json!({"security": if read < 2 { 1 } else { 0 }})],
                    )],
                    ..Default::default()
                })
            })
        }
    }

    let shutdown = CancellationToken::new();
    let _guard = shutdown.clone().drop_guard();
    let reader = Arc::new(Dashboard(AtomicUsize::new(0)));
    let platform_id = Uuid::now_v7();
    let service = RealtimeService::new(
        &config(),
        Arc::new(FakeReader {
            platform: platform(platform_id),
            allowed: Arc::new(AtomicBool::new(true)),
        }),
        Arc::new(Metrics::default()),
        shutdown.clone(),
    )
    .with_groups(reader.clone());
    let hub = service.hub();
    let (address, server) = start_server(service, shutdown.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":TOKEN}).to_string().into())).await.unwrap();
    assert_eq!(receive_json(&mut socket).await["kind"], "subscribed");
    let group = json!({"group":"dashboard","subscriptionId":Uuid::now_v7(),"projection":"getDashboardFleet","query":{"read":"Attention"}});
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":"join","target":"JoinGroup","arguments":[group]}).to_string().into())).await.unwrap();
    assert!(receive_json(&mut socket).await["error"].is_null());
    assert_eq!(
        receive_json(&mut socket).await["arguments"][0]["security"],
        1
    );
    for _ in 0..3 {
        hub.publish_resource_change("PlatformFindings", platform_id, "assessmentChanged");
    }
    // Allow the two-second coalescing window plus the replacement deadline.
    let frame = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let update: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(update["arguments"][0]["security"], 0);
    assert_eq!(reader.0.load(Ordering::SeqCst), 3);
    socket.close(None).await.unwrap();
    shutdown.cancel();
    server.await.unwrap().unwrap();
}
