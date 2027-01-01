#[path = "realtime_groups/workload_stats.rs"]
mod workload_stats;

#[path = "realtime_groups/dashboard.rs"]
mod dashboard;

#[path = "realtime_groups/builds.rs"]
mod builds;

use super::*;
use citadel_adapters::persistence::postgres::identity::users::repository::PostgresUserRepository;
use citadel_adapters::persistence::postgres::{
    activities::store::PostgresActivityStore, alerts::PostgresAlertRepository,
    backups::PostgresBackupPersistence, builds::PostgresBuildRepository,
    deployments::PostgresDeploymentRepository, scripts::PostgresScriptRepository,
    stacks::PostgresStackRepository, swarm_services::PostgresSwarmServiceRepository,
};
use citadel_identity::{
    AccessTokenClaims, ResourceAccessInput, SessionTokenCodec, UserPatchMutation, UserReader,
    UserRepository,
};
use citadel_primitives::ResourceType;
use citadel_server::{
    config::RealtimeConfig,
    metrics::Metrics,
    realtime::{IdentityRealtimeReader, RealtimeService},
    realtime_groups::{ApplicationGroupReader, Group, GroupReadPort},
};
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};
use tokio_util::sync::CancellationToken;
type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

pub(super) fn reader(f: &Fixture) -> ApplicationGroupReader {
    ApplicationGroupReader {
        snapshot_limit: 1000,
            snapshot_timeout: std::time::Duration::from_secs(5),
        instance: None,
        admission: citadel_runtime::admission::AdmissionGate::default(),
        image_store: f.lookup_state.platforms.image_store.clone(),
        image_updates: f.lookup_state.platforms.image_updates.clone(),
        credentials:Arc::new(citadel_credentials::CredentialService::new(Arc::new(citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository::new(f.pool.clone())),Arc::new(citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17;32]).unwrap()))),
        bindings: Arc::new(citadel_adapters::persistence::postgres::bindings::PostgresBindingRepository::new(f.pool.clone())),
        registries: f.lookup_state.platforms.registries.clone(),
        copy_eligibility: None,
        backup_coverage: None,
        git_repositories: Arc::new(
            citadel_adapters::persistence::postgres::git::repositories::PostgresGitRepositoryPersistence::new(
                f.pool.clone(),
            ),
        ),
        identity: f.lookup_state.platforms.identity.clone(),
        platforms: f.lookup_state.platforms.platforms.clone(),
        deployments: Arc::new(PostgresDeploymentRepository::new(f.pool.clone())),
        stacks: Arc::new(PostgresStackRepository::new(f.pool.clone())),
        services: Arc::new(PostgresSwarmServiceRepository::new(f.pool.clone())),
        scripts: Arc::new(PostgresScriptRepository::new(f.pool.clone())),
        workflows: Arc::new(
            citadel_adapters::persistence::postgres::workflows::PostgresWorkflows(f.pool.clone()),
        ),
        builds: Arc::new(PostgresBuildRepository::new(f.pool.clone())),
        backups: Arc::new(PostgresBackupPersistence::new(f.pool.clone())),
        dashboards: Arc::new(citadel_adapters::persistence::postgres::dashboards::PostgresDashboardRepository::new(f.pool.clone())),
        activities: Arc::new(citadel_activities::ActivityService::new(Arc::new(
            PostgresActivityStore::new(f.pool.clone()),
        ))),
        alerts: Arc::new(PostgresAlertRepository::new(f.pool.clone())),
        runtime: f.lookup_state.platforms.runtime.clone(),
                    statistics: f.lookup_state.platforms.statistics.clone(),
                    realtime: f.lookup_state.platforms.realtime.clone(),
    }
}
pub(super) async fn token(f: &Fixture, p: &ActorPrincipal) -> String {
    let session_id = Uuid::now_v7();
    sqlx::query("INSERT INTO refreshtokens (id,createdat,expiresat,lastseenat,userid) VALUES ($1,NOW(),NOW()+INTERVAL '1 hour',NOW(),$2)")
        .bind(session_id).bind(p.subject_id).execute(&f.pool).await.unwrap();
    JwtSessionTokenCodec::new(&[7; 32], "fixture".into(), "fixture".into())
        .unwrap()
        .encode_access(&AccessTokenClaims {
            script_attempt_id: None,
            session_id: Some(session_id),
            subject_id: p.subject_id,
            actor_id: p.actor_id,
            principal_type: p.principal_type,
            issued_at: Utc::now(),
            expires_at: Utc::now() + Duration::minutes(5),
            script_run_id: None,
        })
        .unwrap()
}
pub(super) async fn receive(socket: &mut Socket) -> Value {
    let frame = tokio::time::timeout(StdDuration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

// Local counterpart to ExecSessionManagerTests and the browser's Join -> Start
// -> Resize -> typed-array stdin sequence. Uses a Docker socket fixture by
// default; optional environment variables target a disposable real container.
#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL; optional CITADEL_TERMINAL_TEST_CONTAINER/SOCKET enable live Docker"]
async fn local_terminal_browser_sequence_streams_output_and_reconnects() {
    let (docker_id, docker_socket, fixture_server) = match (
        std::env::var("CITADEL_TERMINAL_TEST_CONTAINER").ok(),
        std::env::var("CITADEL_TERMINAL_TEST_SOCKET").ok(),
    ) {
        (Some(id), Some(socket)) => (id, PathBuf::from(socket), None),
        (None, None) => {
            let id = format!("{}{}", Uuid::now_v7().simple(), Uuid::now_v7().simple());
            let path = std::env::temp_dir().join(format!("terminal-{}.sock", Uuid::now_v7()));
            let listener = UnixListener::bind(&path).unwrap();
            let target = id.clone();
            (
                id,
                path,
                Some(tokio::spawn(async move {
                    local_terminal_fixture(listener, &target).await;
                })),
            )
        }
        _ => panic!("Set both terminal fixture environment variables or neither"),
    };
    let f = fixture().await;
    let id: Uuid = sqlx::query_scalar("UPDATE containers SET dockernodeid=NULL,dockercontainerid=$2 WHERE platformid=$1 RETURNING id")
        .bind(f.platform_id).bind(&docker_id).fetch_one(&f.pool).await.unwrap();
    let deployment = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,$2,$3,'{}','Healthy',$4)")
        .bind(deployment).bind(format!("terminal-{deployment}")).bind(f.platform_id)
        .bind(SYSTEM_ACTOR_ID).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE containers SET deploymentid=$2 WHERE id=$1")
        .bind(id)
        .bind(deployment)
        .execute(&f.pool)
        .await
        .unwrap();
    let mut reader = reader(&f);
    let terminal_tasks = citadel_runtime::DynamicTasks::new(CancellationToken::new());
    let docker = DockerClient::new(&docker_socket, StdDuration::from_secs(5))
        .unwrap()
        .with_terminal_tasks(terminal_tasks.clone());
    reader.runtime = Arc::new(
        citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter::new(
            f.pool.clone(),
            docker.clone(),
            f.agent.clone(),
            f.edge.clone(),
        ),
    );
    let cancellation = CancellationToken::new();
    let _guard = cancellation.clone().drop_guard();
    let service = RealtimeService::new(
        &RealtimeConfig {
            queue_capacity: 32,
            max_connections: 4,
            subscribe_timeout: StdDuration::from_secs(5),
            send_timeout: StdDuration::from_secs(2),
            authorization_recheck_interval: StdDuration::from_secs(30),
            snapshot_limit: 1000,
        },
        Arc::new(IdentityRealtimeReader::new(
            f.lookup_state.platforms.identity.clone(),
            f.lookup_state.platforms.platforms.clone(),
        )),
        Arc::new(Metrics::default()),
        cancellation.clone(),
    )
    .with_groups(Arc::new(reader));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown = cancellation.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, service.router())
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap();
    });
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, &f.administrator).await}).to_string().into())).await.unwrap();
    assert_eq!(receive(&mut socket).await["kind"], "subscribed");
    for (reference, owner, start, resize, send, shell) in [
        (
            id.to_string(),
            id,
            "StartExecProcess",
            "ResizeExec",
            "SendExecInput",
            "bash",
        ),
        (
            docker_id[..12].to_owned(),
            deployment,
            "StartDeploymentExecProcess",
            "ResizeDeploymentExec",
            "SendDeploymentExecInput",
            "sh",
        ),
    ] {
        let group = format!("container-exec:{reference}:browser-session");
        let mut output = Vec::new();
        for (target, args) in [
            ("JoinGroup", json!([group])),
            (start, json!([owner, "browser-session", shell])),
            (resize, json!([owner, "browser-session", 100, 30])),
            (
                send,
                json!([
                    owner,
                    "browser-session",
                    "printf 'citadel-%s\\n' terminal-ok\n"
                        .bytes()
                        .enumerate()
                        .map(|(i, b)| (i.to_string(), json!(b)))
                        .collect::<serde_json::Map<_, _>>()
                ]),
            ),
        ] {
            socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":target,"target":target,"arguments":args}).to_string().into())).await.unwrap();
            loop {
                let frame = receive(&mut socket).await;
                if frame["kind"] == "completion" {
                    assert_eq!(frame["invocationId"], target);
                    assert!(frame["error"].is_null(), "{target}: {frame}");
                    break;
                }
                append_terminal_output(&frame, &mut output);
            }
        }
        while !String::from_utf8_lossy(&output).contains("citadel-terminal-ok") {
            append_terminal_output(&receive(&mut socket).await, &mut output);
        }
        // Ignore pending output until Leave completes. The next iteration must
        // create a new session on the same shared realtime connection.
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":"leave","target":"LeaveGroup","arguments":[group]}).to_string().into())).await.unwrap();
        loop {
            let frame = receive(&mut socket).await;
            if frame["kind"] == "completion" {
                assert!(frame["error"].is_null());
                break;
            }
        }
        // Disconnect must release the Docker exec, not just acknowledge LeaveGroup.
        tokio::time::timeout(StdDuration::from_secs(5), async {
            while terminal_tasks.active() != 0 {
                tokio::time::sleep(StdDuration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        if fixture_server.is_none() {
            let state = docker.inspect_container_document(&docker_id).await.unwrap();
            assert!(
                state["ExecIDs"].as_array().is_none_or(Vec::is_empty),
                "terminal survived Disconnect: {}",
                state["ExecIDs"]
            );
            assert_eq!(state["State"]["Running"], true);
        }
    }
    socket.close(None).await.unwrap();
    cancellation.cancel();
    server.await.unwrap();
    if let Some(server) = fixture_server {
        tokio::time::timeout(StdDuration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
        std::fs::remove_file(docker_socket).unwrap();
    }
    cleanup(f).await;
}

async fn local_terminal_fixture(listener: UnixListener, docker_id: &str) {
    for shell in ["/bin/bash", "/bin/sh"] {
        if shell == "/bin/bash" {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (headers, _) = read_terminal_request(&mut socket).await;
            assert!(headers.starts_with("GET /version "));
            let body = r#"{"ApiVersion":"1.49","MinAPIVersion":"1.41"}"#;
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
        let (mut create, _) = listener.accept().await.unwrap();
        let (headers, body) = read_terminal_request(&mut create).await;
        assert!(headers.starts_with(&format!("POST /v1.49/containers/{docker_id}/exec ")));
        assert_eq!(body["Cmd"][0], "/bin/sh");
        assert_eq!(body["Cmd"][4], shell);
        let body = r#"{"Id":"exec-1"}"#;
        create
            .write_all(
                format!(
                    "HTTP/1.1 201 Created\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let (mut terminal, _) = listener.accept().await.unwrap();
        let (headers, _) = read_terminal_request(&mut terminal).await;
        assert!(headers.starts_with("POST /v1.49/exec/exec-1/start "));
        terminal
            .write_all(b"HTTP/1.1 101 UPGRADED\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n")
            .await
            .unwrap();
        terminal
            .write_all(b"CITADEL_TERMINAL 42 1234\r\n")
            .await
            .unwrap();
        // Opening now waits for an identity-checked approval helper before
        // accepting browser resize/input. Model that separate Docker exec.
        let (mut approval, _) = listener.accept().await.unwrap();
        let (headers, body) = read_terminal_request(&mut approval).await;
        assert!(headers.starts_with(&format!("POST /v1.49/containers/{docker_id}/exec ")));
        assert_eq!(body["Cmd"][0], "/bin/sh");
        assert_eq!(body["Cmd"][3], "citadel-exec-control");
        assert_eq!(body["Cmd"][4], "42");
        assert_eq!(body["Cmd"][5], "1234");
        assert_eq!(body["Cmd"][6], "approve");
        let body = r#"{"Id":"approval-1"}"#;
        approval
            .write_all(
                format!(
                    "HTTP/1.1 201 Created\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let (mut approval_start, _) = listener.accept().await.unwrap();
        let (headers, _) = read_terminal_request(&mut approval_start).await;
        assert!(headers.starts_with("POST /v1.49/exec/approval-1/start "));
        approval_start
            .write_all(b"HTTP/1.1 101 UPGRADED\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n")
            .await
            .unwrap();
        drop(approval_start);
        let (mut approval_inspect, _) = listener.accept().await.unwrap();
        let (headers, _) = read_terminal_request(&mut approval_inspect).await;
        assert!(headers.starts_with("GET /v1.49/exec/approval-1/json "));
        let body = r#"{"Running":false,"ExitCode":0}"#;
        approval_inspect
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let (mut resize, _) = listener.accept().await.unwrap();
        let (headers, _) = read_terminal_request(&mut resize).await;
        assert!(headers.starts_with("POST /v1.49/exec/exec-1/resize?h=30&w=100 "));
        resize
            .write_all(b"HTTP/1.1 409 Conflict\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut input = vec![0; "printf 'citadel-%s\\n' terminal-ok\n".len()];
        terminal.read_exact(&mut input).await.unwrap();
        assert_eq!(input, b"printf 'citadel-%s\\n' terminal-ok\n");
        terminal
            .write_all(b"citadel-terminal-ok\r\n")
            .await
            .unwrap();
        let (mut inspect, _) = listener.accept().await.unwrap();
        let (headers, _) = read_terminal_request(&mut inspect).await;
        assert!(headers.starts_with("GET /v1.49/exec/exec-1/json "));
        let body = r#"{"Running":false,"ExitCode":0}"#;
        inspect
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        assert_eq!(terminal.read(&mut input).await.unwrap(), 0);
    }
}

async fn read_terminal_request(socket: &mut tokio::net::UnixStream) -> (String, Value) {
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        headers.push(socket.read_u8().await.unwrap());
        assert!(headers.len() < 16384);
    }
    let headers = String::from_utf8(headers).unwrap();
    let length = headers
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    assert!(length < 16384);
    let mut body = vec![0; length];
    socket.read_exact(&mut body).await.unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (headers, body)
}

fn append_terminal_output(frame: &Value, output: &mut Vec<u8>) {
    assert_eq!(frame["target"], "SendContainerExec", "{frame}");
    output.extend(
        frame["arguments"][0]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| u8::try_from(v.as_u64().unwrap()).unwrap()),
    );
    assert!(output.len() < 65536);
}
pub(super) async fn invoke(socket: &mut Socket, target: &str, group: &str) -> Value {
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":"1","target":target,"arguments":[group]}).to_string().into())).await.unwrap();
    let completion = receive(socket).await;
    assert_eq!(completion["kind"], "completion");
    completion
}
pub(super) async fn cleanup(f: Fixture) {
    f.docker_server.abort();
    f.pool.close().await;
    std::fs::remove_file(f.docker_socket).unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn container_batch_shares_one_projection_but_rechecks_each_readers_authorization() {
    let f = fixture().await;
    let mut inventory = snapshot(f.platform_id);
    let template = inventory.containers[0].clone();
    inventory.containers = (0..6)
        .map(|i| {
            let mut container = template.clone();
            container.id = format!("batch-{i}");
            container.name = format!("batch-{i}");
            container
        })
        .collect();
    PostgresInventoryProjectionStore::new(f.pool.clone())
        .persist(&inventory)
        .await
        .unwrap();
    f.docker_server.abort();
    let reader = reader(&f);
    let ids: Vec<_> = (0..5).map(|i| format!("batch-{i}")).collect();
    let hub = citadel_server::realtime::RealtimeHub::new(16, Arc::new(Metrics::default()));
    let mut first = hub.subscribe();
    let mut second = hub.subscribe();
    hub.publish_container_changes(f.platform_id, "update", &ids);
    let change = first.recv().await.unwrap();
    let shared = second.recv().await.unwrap();
    let daemon = Group::parse(&format!("docker-daemon:{}", f.platform_id)).unwrap();
    let containers = Group::parse(&format!("containers:{}", f.platform_id)).unwrap();
    let initial = reader
        .read(&f.administrator, &daemon, Some(&change))
        .await
        .unwrap();
    assert_eq!(initial.rows.len(), 5);
    assert!(
        initial
            .rows
            .iter()
            .all(|row| row.rows.len() == 1 && row.rows[0]["containerId"] != "batch-5")
    );
    let original_state = initial.rows[0].rows[0]["state"].clone();
    sqlx::query("UPDATE containers SET state='Exited' WHERE platformid=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    // Another group on another socket reuses this invalidation's projection.
    // The next invalidation must get fresh rows, rather than a timed cache.
    let reused = reader
        .read(&f.administrator, &containers, Some(&shared))
        .await
        .unwrap();
    assert_eq!(reused.events.len(), 5);
    assert_eq!(
        reused.events[0].arguments[0]["containers"][0]["state"],
        original_state
    );
    let denied = ActorPrincipal {
        subject_id: Uuid::now_v7(),
        actor_id: ActorId::new(Uuid::now_v7()),
        name: "denied".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec![],
    };
    assert!(matches!(
        reader.read(&denied, &containers, Some(&shared)).await,
        Err(RealtimeReadError::Authorization)
    ));
    for name in ["deployments", "stacks"] {
        let result = reader
            .read(
                &f.administrator,
                &Group::parse(name).unwrap(),
                Some(&change),
            )
            .await
            .unwrap();
        assert!(
            result.rows.is_empty() && result.events.is_empty(),
            "unmanaged containers should not refresh {name}"
        );
    }
    hub.publish_container_changes(f.platform_id, "update", &ids);
    let fresh = first.recv().await.unwrap();
    let refreshed = reader
        .read(&f.administrator, &containers, Some(&fresh))
        .await
        .unwrap();
    assert_eq!(
        refreshed.events[0].arguments[0]["containers"][0]["state"],
        "Exited"
    );
    let deployment = Uuid::now_v7();
    let spec: citadel_deployments::DeploymentSpec = serde_json::from_value(json!({"image":{"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx"}})).unwrap();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,controlstate,createdbyactorid) VALUES($1,$2,$3,$4,'Healthy','Idle',$5)").bind(deployment).bind(format!("batch-{deployment}")).bind(f.platform_id).bind(spec.to_storage_value().unwrap()).bind(SYSTEM_ACTOR_ID).execute(&f.pool).await.unwrap();
    let stack = Uuid::now_v7();
    let spec: citadel_stacks::StackSpec =
        serde_json::from_value(json!({"$type":"WebEditor","composeFile":"services: {}"})).unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,controlstate) VALUES($1,$2,$3,'WebEditor',$5,$4,'Idle')").bind(stack).bind(format!("batch-{stack}")).bind(SYSTEM_ACTOR_ID).bind(citadel_stacks::StackUpdateState::new(&spec).to_storage_value().unwrap()).bind(citadel_stacks::StackDriftPolicy::default().to_storage_value().unwrap()).execute(&f.pool).await.unwrap();
    let release = Uuid::now_v7();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,spec,status,version) VALUES($1,$2,$3,$4,$5,'Healthy','1')").bind(release).bind(stack).bind(f.platform_id).bind(SYSTEM_ACTOR_ID).bind(spec.to_storage_value().unwrap()).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$1 WHERE id=$2")
        .bind(release)
        .bind(stack)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE containers SET deploymentid=$2 WHERE platformid=$1 AND dockercontainerid='batch-0'",
    )
    .bind(f.platform_id)
    .bind(deployment)
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE containers SET stackid=$2 WHERE platformid=$1 AND dockercontainerid='batch-1'",
    )
    .bind(f.platform_id)
    .bind(stack)
    .execute(&f.pool)
    .await
    .unwrap();
    for removed in [false, true] {
        if removed {
            sqlx::query("DELETE FROM containers WHERE platformid=$1 AND dockercontainerid IN ('batch-0','batch-1')").bind(f.platform_id).execute(&f.pool).await.unwrap();
        }
        hub.publish_container_changes(f.platform_id, "update", &ids);
        let change = first.recv().await.unwrap();
        for (name, owner) in [("deployments", deployment), ("stacks", stack)] {
            let result = reader
                .read(
                    &f.administrator,
                    &Group::parse(name).unwrap(),
                    Some(&change),
                )
                .await
                .unwrap();
            assert!(
                result
                    .rows
                    .iter()
                    .flat_map(|batch| &batch.rows)
                    .any(|row| row["id"] == json!(owner)),
                "{name} must refresh on owned container changes, including deletion"
            );
        }
    }
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn container_changes_read_only_the_scoped_projection_without_contacting_docker() {
    let f = fixture().await;
    let reader = reader(&f);
    // Any accidental network/volume inventory refresh now fails instead of
    // allowing this regression to hide behind a working Docker endpoint.
    f.docker_server.abort();
    let docker_id: String =
        sqlx::query_scalar("SELECT dockercontainerid FROM containers WHERE platformid=$1 LIMIT 1")
            .bind(f.platform_id)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    let hub = citadel_server::realtime::RealtimeHub::new(16, Arc::new(Metrics::default()));
    let mut changes = hub.subscribe();
    hub.publish_runtime_change(f.platform_id, "container", "start", &docker_id);
    let change = changes.recv().await.unwrap();
    let daemon = Group::parse(&format!("docker-daemon:{}", f.platform_id)).unwrap();
    let snapshot = reader
        .read(&f.administrator, &daemon, Some(&change))
        .await
        .unwrap();
    assert!(
        snapshot.events.is_empty(),
        "container changes must not refresh Swarm inventory"
    );
    assert_eq!(snapshot.rows.len(), 1);
    assert_eq!(snapshot.rows[0].target, "ContainerEventReceived");
    assert_eq!(snapshot.rows[0].rows.len(), 1);
    assert_eq!(snapshot.rows[0].rows[0]["containerId"], docker_id);
    let containers = Group::parse(&format!("containers:{}", f.platform_id)).unwrap();
    let snapshot = reader
        .read(&f.administrator, &containers, Some(&change))
        .await
        .unwrap();
    assert!(snapshot.rows.is_empty());
    assert_eq!(snapshot.events.len(), 1);
    assert_eq!(snapshot.events[0].target, "ContainersChanged");
    assert_eq!(
        snapshot.events[0].arguments[0]["containers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let other = Group::parse(&format!("docker-daemon:{}", Uuid::now_v7())).unwrap();
    assert!(
        reader
            .read(&f.administrator, &other, Some(&change))
            .await
            .unwrap()
            .rows[0]
            .rows
            .is_empty()
    );
    // A disappeared container produces an empty scoped patch, not a full refresh.
    hub.publish_runtime_change(f.platform_id, "container", "destroy", "missing-container");
    let missing = changes.recv().await.unwrap();
    assert!(
        reader
            .read(&f.administrator, &daemon, Some(&missing))
            .await
            .unwrap()
            .rows[0]
            .rows
            .is_empty()
    );
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn container_logs_flow_while_another_group_snapshot_is_pending() {
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_contracts::citadel::containers::v1::ContainerLogResponse;
    use prost::Message as _;
    let f = fixture().await;
    let id: Uuid = sqlx::query_scalar(
        "UPDATE containers SET dockernodeid='node-1' WHERE platformid=$1 RETURNING id",
    )
    .bind(f.platform_id)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    let (session, mut commands) = f
        .edge
        .register(
            EdgeTarget::node(f.platform_id, "node-1".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let cancellation = CancellationToken::new();
    let _guard = cancellation.clone().drop_guard();
    let service = RealtimeService::new(
        &RealtimeConfig {
            queue_capacity: 32,
            max_connections: 4,
            subscribe_timeout: StdDuration::from_secs(5),
            send_timeout: StdDuration::from_secs(2),
            authorization_recheck_interval: StdDuration::from_secs(30),
            snapshot_limit: 1000,
        },
        Arc::new(IdentityRealtimeReader::new(
            f.lookup_state.platforms.identity.clone(),
            f.lookup_state.platforms.platforms.clone(),
        )),
        Arc::new(Metrics::default()),
        cancellation.clone(),
    )
    .with_groups(Arc::new(reader(&f)));
    let hub = service.hub();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown = cancellation.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, service.router())
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap();
    });
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, &f.administrator).await}).to_string().into())).await.unwrap();
    assert_eq!(receive(&mut socket).await["kind"], "subscribed");
    let group = format!("container-log:{id}");
    assert!(invoke(&mut socket, "JoinGroup", &group).await["error"].is_null());
    assert!(invoke(&mut socket, "StartContainerLogs", &id.to_string()).await["error"].is_null());
    let command = commands.recv().await.unwrap();
    let command_id = Uuid::parse_str(&command.command_id).unwrap();
    let info = format!("container-info:{id}");
    assert!(invoke(&mut socket, "JoinGroup", &info).await["error"].is_null());
    assert_eq!(receive(&mut socket).await["target"], "ReceiveContainerInfo");

    let mut writer = f.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE containers IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *writer)
        .await
        .unwrap();
    hub.publish_runtime_change(f.platform_id, "container", "update", id.to_string());
    // Wait for the snapshot read to actually block before producing a log.
    tokio::time::timeout(StdDuration::from_secs(2), async {
        loop {
            let blocked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock')")
                .fetch_one(&f.pool).await.unwrap();
            if blocked { break; }
            tokio::time::sleep(StdDuration::from_millis(10)).await;
        }
    }).await.expect("the shared connection must be reading its snapshot");
    let bytes = b"2026-09-08T12:00:00Z live during inventory read\n".to_vec();
    session.output(
        command_id,
        ContainerLogResponse { log: bytes.clone() }.encode_to_vec(),
    );
    let output = tokio::time::timeout(StdDuration::from_secs(1), receive(&mut socket))
        .await
        .expect("a pending snapshot must not block live log delivery");
    assert_eq!(output["target"], "SendContainerLogs");
    assert_eq!(output["arguments"][0], json!(bytes));
    writer.rollback().await.unwrap();
    assert_eq!(receive(&mut socket).await["target"], "ReceiveContainerInfo");
    socket.close(None).await.unwrap();
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}

// Ports ExecSessionManagerTests and the Terminal-specific Swarm permission contract.
#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn terminal_websocket_requires_join_and_terminal_permission_and_owns_its_session() {
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_contracts::citadel::{
        containers::v1::*,
        edge::v1::{EdgeCommandKind, core_envelope},
    };
    use citadel_primitives::SpecificPermission;
    use prost::Message as _;
    let f = fixture().await;
    let id:Uuid=sqlx::query_scalar("UPDATE containers SET dockernodeid='node-1',dockercontainerid=$2 WHERE platformid=$1 RETURNING id")
        .bind(f.platform_id).bind("a4c05df3937c5d2479d48cbf6b15eb85e719c27c30205fc7c9b2f82b9b973750").fetch_one(&f.pool).await.unwrap();
    let principal = super::lookup::subject(&f).await;
    grant(
        &f,
        principal.actor_id.value(),
        ResourceType::Platform,
        f.platform_id,
        0,
    )
    .await;
    let group = format!("container-exec:{id}:browser-session");
    let reader = reader(&f);
    let admission = reader.admission.clone();
    let fence = Uuid::now_v7();
    assert!(
        reader
            .read(&principal, &Group::parse(&group).unwrap(), None)
            .await
            .is_err()
    );
    replace_specific_permissions(&f, &principal, vec![SpecificPermission::Terminal]).await;
    // Terminal grants cover workloads, not Citadel's own privileged containers.
    for (is_system, role) in [
        (true, Some("core")),
        (true, Some("agent")),
        (true, Some("database")),
        (true, None),
        (false, Some("core")),
    ] {
        sqlx::query("UPDATE containers SET issystem=$2,systemrole=$3 WHERE id=$1")
            .bind(id)
            .bind(is_system)
            .bind(role)
            .execute(&f.pool)
            .await
            .unwrap();
        assert!(
            reader
                .read(&principal, &Group::parse(&group).unwrap(), None)
                .await
                .is_err()
        );
        assert!(
            reader
                .read(&f.administrator, &Group::parse(&group).unwrap(), None)
                .await
                .is_ok()
        );
        for (actor, allowed) in [(&principal, false), (&f.administrator, true)] {
            let response = send(&f, &format!("/api/v1/containers/{id}"), Some(actor.clone())).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                json_body(response).await["capabilities"]["canOpenTerminal"],
                allowed
            );
        }
    }
    let registry = f.edge.clone();
    let (session, mut commands) = registry
        .register(
            EdgeTarget::node(f.platform_id, "node-1".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let (_, mut other_node) = registry
        .register(
            EdgeTarget::node(f.platform_id, "other-node".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let cancellation = CancellationToken::new();
    let service = RealtimeService::new(
        &RealtimeConfig {
            queue_capacity: 32,
            max_connections: 4,
            subscribe_timeout: StdDuration::from_secs(5),
            send_timeout: StdDuration::from_secs(2),
            authorization_recheck_interval: StdDuration::from_millis(100),
            snapshot_limit: 1000,
        },
        Arc::new(IdentityRealtimeReader::new(
            f.lookup_state.platforms.identity.clone(),
            f.lookup_state.platforms.platforms.clone(),
        )),
        Arc::new(Metrics::default()),
        cancellation.clone(),
    )
    .with_groups(Arc::new(reader));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown = cancellation.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, service.router())
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap()
    });
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, &principal).await}).to_string().into())).await.unwrap();
    receive(&mut socket).await;
    let start = json!([id, "browser-session", "sh"]);
    assert!(invoke_args(&mut socket, "StartExecProcess", start.clone()).await["error"].is_string());
    assert!(commands.try_recv().is_err());
    assert!(invoke(&mut socket, "JoinGroup", &group).await["error"].is_string());
    assert!(
        commands.try_recv().is_err(),
        "system container must not receive exec"
    );
    sqlx::query("UPDATE containers SET issystem=false,systemrole=NULL WHERE id=$1")
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(invoke(&mut socket, "JoinGroup", &group).await["error"].is_null());
    admission.close(fence).unwrap();
    assert!(invoke_args(&mut socket, "StartExecProcess", start.clone()).await["error"].is_string());
    assert!(
        commands.try_recv().is_err(),
        "maintenance must not open an Edge terminal"
    );
    admission.reopen(fence).unwrap();
    // Only the owning daemon knows whether this running container still has host privileges.
    for restricted in [Some(true), None, Some(false)] {
        let (reply, ()) = tokio::join!(
            invoke_args(&mut socket, "StartExecProcess", start.clone()),
            async {
                let frame = tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
                    .await
                    .unwrap()
                    .unwrap();
                let command_id = Uuid::parse_str(&frame.command_id).unwrap();
                let Some(core_envelope::Body::Command(check)) = frame.body else {
                    panic!("expected container inspection")
                };
                assert_eq!(check.kind, EdgeCommandKind::ContainerInspect as i32);
                assert_eq!(check.node_id, "node-1");
                let request = InspectContainerRequest::decode(check.payload.as_slice()).unwrap();
                session.output(
                    command_id,
                    citadel_contracts::citadel::shared_models::v1::InspectContainerResponse {
                        id: request.container_id,
                        terminal_requires_administrator: restricted,
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
                session.complete(command_id, true);
            }
        );
        assert_eq!(
            reply["error"].is_null(),
            restricted == Some(false),
            "{reply}"
        );
        if restricted != Some(false) {
            assert!(
                commands.try_recv().is_err(),
                "denied terminal must not dispatch exec"
            );
        }
    }
    admission.close(fence).unwrap();
    assert!(matches!(
        admission
            .drain(fence, StdDuration::from_millis(10), &cancellation)
            .await,
        Err(citadel_runtime::admission::AdmissionError::Busy(_))
    ));
    assert!(!cancellation.is_cancelled());
    let command = commands.recv().await.unwrap();
    let command_id = Uuid::parse_str(&command.command_id).unwrap();
    let Some(core_envelope::Body::Command(open)) = command.body else {
        panic!("exec command")
    };
    assert_eq!(open.kind, EdgeCommandKind::ContainerExec as i32);
    assert_eq!(open.node_id, "node-1");
    assert!(
        matches!(ExecClientMessage::decode(open.payload.as_slice()).unwrap().msg,Some(exec_client_message::Msg::Open(open)) if open.cmd==["/bin/sh"])
    );
    assert!(invoke_args(&mut socket, "StartExecProcess", start).await["error"].is_null());
    assert!(commands.try_recv().is_err());
    assert!(
        invoke_args(
            &mut socket,
            "SendExecInput",
            json!([id, "different-session", [65]])
        )
        .await["error"]
            .is_string()
    );
    // Knowing another connection's group/session name does not grant control.
    let (mut second, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    second.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, &principal).await}).to_string().into())).await.unwrap();
    receive(&mut second).await;
    assert!(invoke(&mut second, "JoinGroup", &group).await["error"].is_null());
    assert!(
        invoke_args(
            &mut second,
            "SendExecInput",
            json!([id, "browser-session", [66]])
        )
        .await["error"]
            .is_string()
    );
    assert!(commands.try_recv().is_err());
    second.close(None).await.unwrap();
    assert!(
        invoke_args(
            &mut socket,
            "SendExecInput",
            json!([id,"browser-session",{"0":65,"1":10}])
        )
        .await["error"]
            .is_null()
    );
    let input = tokio::time::timeout(StdDuration::from_secs(2), commands.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(input.command_id, command.command_id);
    assert!(matches!(
        input.body,
        Some(core_envelope::Body::StreamInput(_))
    ));
    session.output(
        command_id,
        ExecServerMessage {
            msg: Some(exec_server_message::Msg::Output(ExecOutput {
                data: b"hello".to_vec(),
                stream: 0,
            })),
        }
        .encode_to_vec(),
    );
    let event = receive(&mut socket).await;
    assert_eq!(event["target"], "SendContainerExec");
    assert_eq!(event["arguments"][0], json!(b"hello".to_vec()));
    assert!(other_node.try_recv().is_err());
    replace_specific_permissions(&f, &principal, vec![]).await;
    let closed = tokio::time::timeout(StdDuration::from_secs(3), socket.next())
        .await
        .unwrap();
    assert!(matches!(closed, Some(Ok(Message::Close(_))) | None));
    assert!(matches!(
        tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
            .await
            .unwrap()
            .unwrap()
            .body,
        Some(core_envelope::Body::CancelCommand(_))
    ));
    admission
        .drain(fence, StdDuration::from_secs(3), &cancellation)
        .await
        .unwrap();
    assert!(admission.is_closed());
    registry.remove(&session);
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn terminal_cancels_when_the_container_identity_changes_without_retargeting() {
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_contracts::citadel::edge::v1::core_envelope;
    use citadel_platforms::terminal::TerminalShell;
    let f = fixture().await;
    let id:Uuid=sqlx::query_scalar("UPDATE containers SET dockernodeid='node-1',dockercontainerid=$2 WHERE platformid=$1 RETURNING id")
        .bind(f.platform_id).bind("a4c05df3937c5d2479d48cbf6b15eb85e719c27c30205fc7c9b2f82b9b973750").fetch_one(&f.pool).await.unwrap();
    let registry = &f.edge;
    let (session, mut commands) = registry
        .register(
            EdgeTarget::node(f.platform_id, "node-1".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let hub = citadel_server::realtime::RealtimeHub::new(32, Arc::new(Metrics::default()));
    let mut reader = reader(&f);
    reader.realtime = Some(hub.clone());
    let group = Group::parse(&format!("container-exec:{id}:identity-fence")).unwrap();
    let cancel = CancellationToken::new();
    let mut terminal = reader
        .terminal(&f.administrator, &group, TerminalShell::Sh, &cancel)
        .await
        .unwrap();
    let open = commands.recv().await.unwrap();
    sqlx::query("UPDATE containers SET dockercontainerid=$2 WHERE id=$1")
        .bind(id)
        .bind("b4c05df3937c5d2479d48cbf6b15eb85e719c27c30205fc7c9b2f82b9b973750")
        .execute(&f.pool)
        .await
        .unwrap();
    hub.publish_runtime_change(f.platform_id, "container", "update", id.to_string());
    assert!(
        tokio::time::timeout(StdDuration::from_secs(3), terminal.output.next())
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    drop(terminal);
    let canceled = tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(canceled.command_id, open.command_id);
    assert!(matches!(
        canceled.body,
        Some(core_envelope::Body::CancelCommand(_))
    ));
    assert!(commands.try_recv().is_err());
    registry.remove(&session);
    cleanup(f).await;
}

async fn invoke_args(socket: &mut Socket, target: &str, args: Value) -> Value {
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"invoke","invocationId":"1","target":target,"arguments":args}).to_string().into())).await.unwrap();
    let result = receive(socket).await;
    assert_eq!(result["kind"], "completion");
    result
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn jobs_stream_starts_after_join_updates_and_rejoins_over_websocket() {
    use citadel_runtime::jobs::{JobCatalog, JobOutcome, JobOwnership};
    let f = fixture().await;
    let catalog = JobCatalog::new(Uuid::now_v7());
    let job = catalog.register("fixture-job", "Other", JobOwnership::Coordinator);
    let mut reader = reader(&f);
    reader.instance = Some(Arc::new(
        citadel_instance::InstanceService::new(
            Arc::new(
                citadel_adapters::persistence::postgres::instance::PostgresInstanceRepository::new(
                    f.pool.clone(),
                ),
            ),
            Arc::new(SystemClock),
        )
        .with_jobs(Arc::new(
            citadel_adapters::external::instance_jobs::RuntimeInstanceJobs(catalog),
        )),
    ));
    let mut denied = f.administrator.clone();
    denied.roles.clear();
    assert!(
        reader
            .invocation_group(&denied, "StartInstanceJobs", &[])
            .await
            .is_err()
    );
    assert!(
        reader
            .invocation_group(
                &f.administrator,
                "StartInstanceJobs",
                &[json!("unexpected")]
            )
            .await
            .is_err()
    );
    let cancellation = CancellationToken::new();
    let _guard = cancellation.clone().drop_guard();
    let service = RealtimeService::new(
        &RealtimeConfig {
            queue_capacity: 32,
            max_connections: 4,
            subscribe_timeout: StdDuration::from_secs(5),
            send_timeout: StdDuration::from_secs(2),
            authorization_recheck_interval: StdDuration::from_secs(30),
            snapshot_limit: 1000,
        },
        Arc::new(IdentityRealtimeReader::new(
            f.lookup_state.platforms.identity.clone(),
            f.lookup_state.platforms.platforms.clone(),
        )),
        Arc::new(Metrics::default()),
        cancellation.clone(),
    )
    .with_groups(Arc::new(reader));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown = cancellation.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, service.router())
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap();
    });
    let access_token = token(&f, &f.administrator).await;
    // A fresh connection must join, start and receive the current state each time.
    for completed in 0..2 {
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
                .await
                .unwrap();
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":access_token}).to_string().into())).await.unwrap();
        assert_eq!(receive(&mut socket).await["kind"], "subscribed");
        assert!(
            invoke_args(&mut socket, "StartInstanceJobs", json!([])).await["error"].is_string()
        );
        assert!(invoke(&mut socket, "JoinGroup", "instance-jobs").await["error"].is_null());
        assert!(invoke_args(&mut socket, "StartInstanceJobs", json!([])).await["error"].is_null());
        let initial = receive(&mut socket).await;
        assert_eq!(initial["target"], "InstanceJobsUpdated");
        assert_eq!(initial["arguments"][0]["jobs"][0]["iterations"], completed);
        // Starting twice must not create a second producer.
        assert!(invoke_args(&mut socket, "StartInstanceJobs", json!([])).await["error"].is_null());
        job.begin()
            .finish(JobOutcome::Productive, Some((1, "rows")));
        let changed = receive(&mut socket).await;
        assert_eq!(changed["target"], "InstanceJobsUpdated");
        assert_eq!(
            changed["arguments"][0]["jobs"][0]["iterations"],
            completed + 1
        );
        assert!(invoke(&mut socket, "LeaveGroup", "instance-jobs").await["error"].is_null());
        job.waiting("Awaiting next check", None);
        assert!(
            tokio::time::timeout(StdDuration::from_millis(1100), socket.next())
                .await
                .is_err()
        );
        socket.close(None).await.unwrap();
    }
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn stack_logs_follow_committed_container_replacement_without_replaying_unchanged_streams() {
    verify_stack_log_replacement(false).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn stack_logs_survive_removed_member_until_committed_replacement() {
    verify_stack_log_replacement(true).await;
}

async fn verify_stack_log_replacement(removed: bool) {
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_contracts::citadel::{
        containers::v1::{ContainerLogRequest, ContainerLogResponse},
        edge::v1::core_envelope,
    };
    use prost::Message as _;
    let f = fixture().await;
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    let spec: citadel_stacks::StackSpec =
        serde_json::from_value(json!({"$type":"WebEditor","composeFile":"services: {}"})).unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,controlstate) VALUES($1,$2,$3,'WebEditor',$5,$4,'Idle')").bind(stack).bind(format!("logs-{stack}")).bind(SYSTEM_ACTOR_ID).bind(citadel_stacks::StackUpdateState::new(&spec).to_storage_value().unwrap()).bind(citadel_stacks::StackDriftPolicy::default().to_storage_value().unwrap()).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,spec,status,version) VALUES($1,$2,$3,$4,$5,'Healthy','1')").bind(release).bind(stack).bind(f.platform_id).bind(SYSTEM_ACTOR_ID).bind(spec.to_storage_value().unwrap()).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$1 WHERE id=$2")
        .bind(release)
        .bind(stack)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE containers SET stackid=$1,dockernodeid='node-1' WHERE platformid=$2")
        .bind(stack)
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    let (session, mut commands) = f
        .edge
        .register(
            EdgeTarget::node(f.platform_id, "node-1".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let hub = citadel_server::realtime::RealtimeHub::new(32, Arc::new(Metrics::default()));
    let mut reader = reader(&f);
    reader.realtime = Some(hub.clone());
    let cancellation = CancellationToken::new();
    let group = Group::parse(&format!("stack-log:{stack}")).unwrap();
    let mut logs = reader
        .stream(&f.administrator, &group, &cancellation)
        .await
        .unwrap()
        .unwrap();
    let command = commands.recv().await.unwrap();
    let original = Uuid::parse_str(&command.command_id).unwrap();
    // A ready log must not wait behind an inventory refresh. Model a busy
    // projection writer while both the log frame and its invalidation are ready.
    let mut projection_write = f.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE containers IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *projection_write)
        .await
        .unwrap();
    hub.publish_runtime_change(f.platform_id, "platformInventory", "reconciled", "");
    session.output(
        original,
        ContainerLogResponse {
            log: b"2026-09-06T12:00:00Z first\n".to_vec(),
        }
        .encode_to_vec(),
    );
    let event = tokio::time::timeout(StdDuration::from_secs(1), logs.next())
        .await
        .expect("ready logs must not wait for inventory projection reads")
        .unwrap()
        .unwrap();
    assert_eq!(event.target, "SendStackLogs");
    assert_eq!(
        event.arguments[0],
        json!(b"2026-09-06T12:00:00Z [web] first\n".to_vec())
    );
    session.output(
        original,
        ContainerLogResponse {
            log: b"2026-09-06T12:00:00Z second\n".to_vec(),
        }
        .encode_to_vec(),
    );
    let event = tokio::time::timeout(StdDuration::from_secs(1), logs.next())
        .await
        .expect("subsequent logs must flow while a projection refresh is pending")
        .unwrap()
        .unwrap();
    assert_eq!(
        event.arguments[0],
        json!(b"2026-09-06T12:00:00Z [web] second\n".to_vec())
    );
    projection_write.rollback().await.unwrap();
    hub.publish_runtime_change(f.platform_id, "platformInventory", "reconciled", "");
    session.output(
        original,
        ContainerLogResponse {
            log: b"2026-09-06T12:00:00Z unchanged\n".to_vec(),
        }
        .encode_to_vec(),
    );
    logs.next().await.unwrap().unwrap();
    assert!(commands.try_recv().is_err());
    if removed {
        session.fail(original, "not_found");
        assert!(
            tokio::time::timeout(StdDuration::from_millis(100), logs.next())
                .await
                .is_err(),
            "removing one member must not terminate Stack logs or publish LogStreamError"
        );
        hub.publish_runtime_change(f.platform_id, "platformInventory", "reconciled", "");
        assert!(
            tokio::time::timeout(StdDuration::from_millis(100), logs.next())
                .await
                .is_err()
        );
        assert!(
            commands.try_recv().is_err(),
            "stale membership must not reopen the retired container"
        );
    }
    sqlx::query("UPDATE containers SET dockercontainerid='replacement' WHERE platformid=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    hub.publish_runtime_change(f.platform_id, "platformInventory", "reconciled", "");
    let (event, ()) = tokio::join!(logs.next(), async {
        if !removed {
            let cancel = commands.recv().await.unwrap();
            assert_eq!(cancel.command_id, original.to_string());
            assert!(matches!(
                cancel.body,
                Some(core_envelope::Body::CancelCommand(_))
            ));
        }
        let command = commands.recv().await.unwrap();
        let id = Uuid::parse_str(&command.command_id).unwrap();
        let Some(core_envelope::Body::Command(request)) = command.body else {
            panic!("expected replacement command")
        };
        assert_eq!(
            ContainerLogRequest::decode(request.payload.as_slice())
                .unwrap()
                .container_id,
            "replacement"
        );
        session.output(
            id,
            ContainerLogResponse {
                log: b"2026-09-06T12:00:01Z replaced\n".to_vec(),
            }
            .encode_to_vec(),
        );
    });
    assert_eq!(
        event.unwrap().unwrap().arguments[0],
        json!(b"2026-09-06T12:00:01Z [web] replaced\n".to_vec())
    );
    drop(logs);
    assert!(matches!(
        commands.recv().await.unwrap().body,
        Some(core_envelope::Body::CancelCommand(_))
    ));
    f.edge.remove(&session);
    cleanup(f).await;
}

// Ports ContainerLogStreamManagerTests' resource-ID/exact-node cases through
// the actual WebSocket protocol, PostgreSQL projections and Edge command queue.
#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn container_logs_route_to_the_owning_node_and_cancel_on_leave_or_permission_revocation() {
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_contracts::citadel::{
        containers::v1::{ContainerLogRequest, ContainerLogResponse},
        edge::v1::{EdgeCommandKind, core_envelope},
    };
    use citadel_primitives::SpecificPermission;
    use prost::Message as _;
    let f = fixture().await;
    let docker_id = format!("{}{}", Uuid::now_v7().simple(), Uuid::now_v7().simple());
    let id:Uuid=sqlx::query_scalar("UPDATE containers SET dockernodeid='node-1',dockercontainerid=$2 WHERE platformid=$1 RETURNING id")
        .bind(f.platform_id).bind(&docker_id).fetch_one(&f.pool).await.unwrap();
    let principal = super::lookup::subject(&f).await;
    grant(
        &f,
        principal.actor_id.value(),
        ResourceType::Platform,
        f.platform_id,
        0,
    )
    .await;
    let group = format!("container-log:{id}");
    let reader = reader(&f);
    assert!(
        reader
            .read(&principal, &Group::parse(&group).unwrap(), None)
            .await
            .is_err(),
        "Read alone must not permit logs"
    );
    replace_specific_permissions(&f, &principal, vec![SpecificPermission::Logs]).await;
    let resolved = reader
        .invocation_group(&principal, "StartContainerLogs", &[json!(&docker_id)])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resolved.name, format!("container-log:{}", &docker_id[..12]));
    reader.read(&principal, &resolved, None).await.unwrap();
    let deployment = Uuid::now_v7();
    let spec:citadel_deployments::DeploymentSpec=serde_json::from_value(json!({"image":{"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx"}})).unwrap();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,controlstate,createdbyactorid) VALUES($1,$2,$3,$4,'Healthy','Idle',$5)").bind(deployment).bind(format!("logs-{deployment}")).bind(f.platform_id).bind(spec.to_storage_value().unwrap()).bind(SYSTEM_ACTOR_ID).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE containers SET deploymentid=$1,state='Exited' WHERE id=$2")
        .bind(deployment)
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    let deployment_group = reader
        .invocation_group(
            &f.administrator,
            "StartDeploymentLogs",
            &[json!(deployment)],
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        deployment_group.name,
        format!("container-log:{}", &docker_id[..12]),
        "the unchanged Deployment viewer joins a short Docker-ID group"
    );
    let group = deployment_group.name;
    grant(
        &f,
        principal.actor_id.value(),
        ResourceType::Deployment,
        deployment,
        0,
    )
    .await;
    replace_specific_permissions(&f, &principal, vec![SpecificPermission::Logs]).await;
    let registry = &f.edge;
    let (session, mut commands) = registry
        .register(
            EdgeTarget::node(f.platform_id, "node-1".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let (_other, mut other_commands) = registry
        .register(
            EdgeTarget::node(f.platform_id, "other-node".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let cancellation = CancellationToken::new();
    let service = RealtimeService::new(
        &RealtimeConfig {
            queue_capacity: 32,
            max_connections: 4,
            subscribe_timeout: StdDuration::from_secs(5),
            send_timeout: StdDuration::from_secs(2),
            authorization_recheck_interval: StdDuration::from_millis(100),
            snapshot_limit: 1000,
        },
        Arc::new(IdentityRealtimeReader::new(
            f.lookup_state.platforms.identity.clone(),
            f.lookup_state.platforms.platforms.clone(),
        )),
        Arc::new(Metrics::default()),
        cancellation.clone(),
    )
    .with_groups(Arc::new(reader));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown = cancellation.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, service.router())
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap()
    });
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, &principal).await}).to_string().into())).await.unwrap();
    assert_eq!(receive(&mut socket).await["kind"], "subscribed");
    assert!(
        invoke(&mut socket, "StartDeploymentLogs", &deployment.to_string()).await["error"]
            .is_string(),
        "must join an authorized group first"
    );
    for revoke in [false, true] {
        assert!(invoke(&mut socket, "JoinGroup", &group).await["error"].is_null());
        assert!(
            invoke(&mut socket, "StartDeploymentLogs", &deployment.to_string()).await["error"]
                .is_null()
        );
        let command = tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
            .await
            .unwrap()
            .unwrap();
        let command_id = Uuid::parse_str(&command.command_id).unwrap();
        let Some(core_envelope::Body::Command(request)) = command.body else {
            panic!("expected log command")
        };
        assert_eq!(request.kind, EdgeCommandKind::ContainerLogsStream as i32);
        let request = ContainerLogRequest::decode(request.payload.as_slice()).unwrap();
        assert_eq!(request.container_id, docker_id);
        assert_eq!(request.tail, 100);
        assert_eq!(request.follow, Some(true));
        assert!(other_commands.try_recv().is_err());
        assert!(
            invoke(&mut socket, "StartDeploymentLogs", &deployment.to_string()).await["error"]
                .is_null()
        );
        assert!(
            commands.try_recv().is_err(),
            "idempotent start must not duplicate a daemon subscription"
        );
        let bytes = b"2026-09-06T12:00:00Z hello\n".to_vec();
        session.output(
            command_id,
            ContainerLogResponse { log: bytes.clone() }.encode_to_vec(),
        );
        let output = receive(&mut socket).await;
        assert_eq!(output["target"], "SendContainerLogs");
        assert_eq!(output["arguments"][0], json!(bytes));
        if revoke {
            replace_specific_permissions(&f, &principal, vec![]).await;
            let closed = tokio::time::timeout(StdDuration::from_secs(3), socket.next())
                .await
                .unwrap();
            assert!(matches!(closed, Some(Ok(Message::Close(_))) | None));
        } else {
            assert!(invoke(&mut socket, "LeaveGroup", &group).await["error"].is_null());
        }
        let cancel = tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cancel.command_id, command_id.to_string());
        assert!(matches!(
            cancel.body,
            Some(core_envelope::Body::CancelCommand(_))
        ));
    }
    registry.remove(&session);
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn managed_service_group_requires_parent_platform_and_preserves_persisted_spec() {
    let f = fixture().await;
    let principal = super::lookup::subject(&f).await;
    let id = Uuid::now_v7();
    let spec: citadel_swarm_services::SwarmServiceSpec = serde_json::from_value(json!({
        "image":{"$type":"External","registryId":Uuid::now_v7(),"imageTag":"redis","resolvedDigest":"sha256:applied"},
        "replicas":2
    })).unwrap();
    sqlx::query("INSERT INTO swarmservices(id,name,dockername,platformid,createdbyactorid,desiredspechash,health,spec,synchronizationstate,updatedat,autoupdatestate_status) VALUES($1,$2,$2,$3,$4,'hash','Unknown',$5,'NeverApplied',now(),'Unknown')")
        .bind(id).bind(format!("service-{id}")).bind(f.platform_id).bind(SYSTEM_ACTOR_ID).bind(spec.to_storage_value().unwrap()).execute(&f.pool).await.unwrap();
    let groups = reader(&f);
    let group = Group::parse(&format!("swarm-service:{id}")).unwrap();
    assert!(groups.read(&principal, &group, None).await.is_err());
    grant(
        &f,
        principal.actor_id.value(),
        ResourceType::SwarmService,
        id,
        0,
    )
    .await;
    assert!(
        groups.read(&principal, &group, None).await.is_err(),
        "Service Read alone must not bypass parent Platform visibility"
    );
    grant(
        &f,
        principal.actor_id.value(),
        ResourceType::Platform,
        f.platform_id,
        0,
    )
    .await;
    let snapshot = groups.read(&principal, &group, None).await.unwrap();
    assert_eq!(snapshot.rows[0].target, "SwarmServiceInfoUpdated");
    let row = &snapshot.rows[0].rows[0];
    assert_eq!(row["spec"]["image"]["$type"], "External");
    assert_eq!(row["spec"]["image"]["resolvedDigest"], "sha256:applied");
    assert_eq!(row["spec"]["replicas"], 2);
    sqlx::query("UPDATE swarmservices SET spec=jsonb_set(spec,'{Replicas}','3') WHERE id=$1")
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    let changed = groups.read(&principal, &group, None).await.unwrap();
    assert_eq!(changed.rows[0].rows[0]["spec"]["replicas"], 3);
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn workload_file_bodies_stay_off_the_shared_socket() {
    use citadel_primitives::config_file::ConfigFile;
    let f = fixture().await;
    let mut subscriptions = Vec::new();
    for (resource, group, event) in [
        ("Deployment", "deployment", "DeploymentInfoUpdated"),
        ("SwarmService", "swarm-service", "SwarmServiceInfoUpdated"),
    ] {
        let id = Uuid::now_v7();
        let deployment = resource == "Deployment";
        let files = (0..9)
            .map(|i| ConfigFile {
                path: format!("f{i}"),
                target: format!("/app/f{i}"),
                revision: Some(Uuid::now_v7()),
                content: None,
                bindings: None,
            })
            .collect::<Vec<_>>();
        if deployment {
            let spec = json!({"Image":{"$type":"External","RegistryId":Uuid::now_v7(),"ImageTag":"nginx"},"UpdateBehavior":"Disabled","ConfigFiles":files});
            sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,$2,$3,$4,'Created',$5)")
                .bind(id).bind(format!("deploy-{id}")).bind(f.platform_id).bind(spec).bind(SYSTEM_ACTOR_ID).execute(&f.pool).await.unwrap();
        } else {
            let spec:citadel_swarm_services::SwarmServiceSpec=serde_json::from_value(json!({
                "image":{"$type":"External","registryId":Uuid::now_v7(),"imageTag":"nginx"},"configFiles":files
            })).unwrap();
            sqlx::query("INSERT INTO swarmservices(id,name,dockername,platformid,createdbyactorid,desiredspechash,health,spec,synchronizationstate,updatedat,autoupdatestate_status) VALUES($1,$2,$2,$3,$4,'hash','Unknown',$5,'NeverApplied',now(),'Unknown')")
                .bind(id).bind(format!("service-{id}")).bind(f.platform_id).bind(SYSTEM_ACTOR_ID).bind(spec.to_storage_value().unwrap()).execute(&f.pool).await.unwrap();
        }
        for (i, file) in files.iter().enumerate() {
            let content = "\"\\".repeat(if i < 8 { 250 * 1024 } else { 48 * 1024 });
            sqlx::query("INSERT INTO workloadconfigfiles(id,deploymentid,swarmserviceid,content) VALUES($1,$2,$3,$4)")
                .bind(file.revision).bind(deployment.then_some(id)).bind((!deployment).then_some(id)).bind(content).execute(&f.pool).await.unwrap();
        }
        subscriptions.push((resource, group, event, id, files));
    }
    let (hub, _, address, cancel, server) = scoped_fixture::serve(&f).await;
    let mut socket = scoped_fixture::connect(&f, &f.administrator, address).await;
    let deployment_id = subscriptions[0].3;
    for (resource, group, event, id, files) in subscriptions {
        let deployment = resource == "Deployment";
        let completion = invoke(&mut socket, "JoinGroup", &format!("{group}:{id}")).await;
        assert!(completion["error"].is_null(), "{group}: {completion}");
        let snapshot = receive(&mut socket).await;
        assert_eq!(snapshot["target"], event);
        assert_eq!(
            snapshot["arguments"][0]["spec"]["configFiles"],
            json!(files)
        );
        let sql = if deployment {
            "UPDATE deployments SET rowversion=rowversion+1 WHERE id=$1"
        } else {
            "UPDATE swarmservices SET rowversion=rowversion+1 WHERE id=$1"
        };
        sqlx::query(sql).bind(id).execute(&f.pool).await.unwrap();
        hub.publish_resource_change(resource, id, "updated");
        let update = receive(&mut socket).await;
        assert_eq!(update["target"], event);
        assert_eq!(update["arguments"][0]["spec"]["configFiles"], json!(files));
        assert_ne!(
            snapshot["arguments"][0]["rowVersion"],
            update["arguments"][0]["rowVersion"]
        );
    }
    // The first subscription still works after joining and updating the second.
    hub.publish_resource_change("Deployment", deployment_id, "updated");
    let frame = receive(&mut socket).await;
    assert_eq!(frame["target"], "DeploymentInfoUpdated");
    assert_eq!(frame["arguments"][0]["id"], json!(deployment_id));
    drop(socket);
    cancel.cancel();
    server.await.unwrap();
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn dotnet_group_permission_matrix_uses_current_database_permissions() {
    let f = fixture().await;
    let principal = super::lookup::subject(&f).await;
    let groups = reader(&f);
    for name in [
        format!("containers:{}", f.platform_id),
        format!("activity:User:{}", principal.subject_id),
    ] {
        assert!(
            groups
                .read(&principal, &Group::parse(&name).unwrap(), None)
                .await
                .is_err(),
            "{name}"
        );
    }
    for name in ["platforms", "deployments", "scripts"] {
        let snapshot = groups
            .read(&principal, &Group::parse(name).unwrap(), None)
            .await
            .unwrap();
        assert!(
            snapshot.rows.iter().all(|batch| batch.rows.is_empty()),
            "{name}"
        );
    }
    grant(
        &f,
        principal.actor_id.value(),
        ResourceType::Platform,
        f.platform_id,
        0,
    )
    .await;
    let catalog = groups
        .read(&principal, &Group::parse("platforms").unwrap(), None)
        .await
        .unwrap();
    assert_eq!(catalog.rows[0].rows.len(), 1);
    assert_eq!(catalog.rows[0].rows[0]["id"], json!(f.platform_id));
    let group = Group::parse(&format!("containers:{}", f.platform_id)).unwrap();
    let snapshot = groups.read(&principal, &group, None).await.unwrap();
    assert_eq!(snapshot.events[0].target, "ContainersInfoUpdated");
    assert_eq!(
        snapshot.events[0].arguments[0]["containers"][0]["name"],
        "web"
    );
    let daemon = groups
        .read(
            &principal,
            &Group::parse(&format!("docker-daemon:{}", f.platform_id)).unwrap(),
            None,
        )
        .await
        .unwrap();
    let inventory = daemon
        .events
        .iter()
        .find(|event| event.target == "SwarmInventoryUpdated")
        .unwrap();
    for kind in [
        "nodes", "services", "tasks", "networks", "configs", "secrets",
    ] {
        assert!(
            inventory.arguments[0][kind]["items"].is_array(),
            "{kind} must use the existing SwarmItemsView wrapper"
        );
    }
    assert!(
        daemon
            .rows
            .iter()
            .any(|batch| batch.target == "VolumeEventReceived")
    );
    assert!(
        daemon
            .rows
            .iter()
            .any(|batch| batch.target == "NetworkEventReceived")
    );
    remove_platform_access(&f, &principal).await;
    assert!(groups.read(&principal, &group, None).await.is_err());
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn group_wire_acceptance_joins_once_delivers_committed_rows_and_leaves_without_refetch() {
    let f = fixture().await;
    let cancellation = CancellationToken::new();
    let service = RealtimeService::new(
        &RealtimeConfig {
            queue_capacity: 32,
            max_connections: 4,
            subscribe_timeout: StdDuration::from_secs(5),
            send_timeout: StdDuration::from_secs(2),
            authorization_recheck_interval: StdDuration::from_secs(1),
            snapshot_limit: 1000,
        },
        Arc::new(IdentityRealtimeReader::new(
            f.lookup_state.platforms.identity.clone(),
            f.lookup_state.platforms.platforms.clone(),
        )),
        Arc::new(Metrics::default()),
        cancellation.clone(),
    )
    .with_groups(Arc::new(reader(&f)));
    let hub = service.hub();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown = cancellation.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, service.router())
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap()
    });
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, &f.administrator).await}).to_string().into())).await.unwrap();
    assert_eq!(receive(&mut socket).await["kind"], "subscribed");
    tag_scopes::check_platform_scopes(&f, &mut socket, &hub).await;
    let group = format!("containers:{}", f.platform_id);
    assert!(invoke(&mut socket, "JoinGroup", &group).await["error"].is_null());
    let restricted = super::lookup::subject(&f).await;
    let (mut second, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    second.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, &restricted).await}).to_string().into())).await.unwrap();
    assert_eq!(receive(&mut second).await["kind"], "subscribed");
    assert!(invoke(&mut second, "JoinGroup", &group).await["error"].is_string());
    grant(
        &f,
        restricted.actor_id.value(),
        ResourceType::Platform,
        f.platform_id,
        0,
    )
    .await;
    assert!(matches!(
        tokio::time::timeout(StdDuration::from_secs(2), second.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None
    ));
    let (mut second, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
            .await
            .unwrap();
    second.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, &restricted).await}).to_string().into())).await.unwrap();
    assert_eq!(receive(&mut second).await["kind"], "subscribed");
    // Clearing a tag filter keeps the same resource-specific grant live.
    let tag: String = sqlx::query_scalar("SELECT name FROM tags WHERE id=$1")
        .bind(f.tag_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let subscription = Uuid::now_v7();
    let scope = json!([{"subscriptionId": subscription, "group": "platforms", "tags": [tag]}]);
    assert!(invoke_args(&mut second, "JoinGroup", scope).await["error"].is_null());
    assert_eq!(
        receive(&mut second).await["target"],
        "CollectionSnapshotStarted"
    );
    let tagged = receive(&mut second).await;
    assert_eq!(tagged["subscriptionId"], json!(subscription));
    assert_eq!(tagged["arguments"][0]["id"], json!(f.platform_id));
    assert!(invoke(&mut second, "LeaveGroup", &subscription.to_string()).await["error"].is_null());
    assert!(invoke(&mut second, "JoinGroup", "platforms").await["error"].is_null());
    let unfiltered = receive(&mut second).await;
    assert_eq!(unfiltered["target"], "PlatformUpdated");
    assert_eq!(
        unfiltered["arguments"][0]["id"],
        tagged["arguments"][0]["id"]
    );
    assert!(invoke(&mut second, "LeaveGroup", "platforms").await["error"].is_null());
    assert!(invoke(&mut second, "JoinGroup", &group).await["error"].is_null());
    assert_eq!(
        receive(&mut second).await["target"],
        "ContainersInfoUpdated"
    );
    let initial = receive(&mut socket).await;
    assert_eq!(initial["target"], "ContainersInfoUpdated");
    assert!(initial["arguments"][0]["containers"].is_array());
    assert!(invoke(&mut socket, "JoinGroup", &group).await["error"].is_null());
    sqlx::query("UPDATE containers SET name='renamed-live' WHERE platformid=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    hub.publish_runtime_change(f.platform_id, "container", "rename", "container-1");
    let changed = receive(&mut socket).await;
    assert_eq!(
        changed["arguments"][0]["containers"][0]["name"],
        "renamed-live"
    );
    let mut restricted_changed = receive(&mut second).await;
    assert_eq!(restricted_changed["target"], changed["target"]);
    let mut shared_arguments = changed["arguments"].clone();
    // Both subscribers receive the same committed data, with their own permissions.
    for (arguments, administrator) in [
        (&mut shared_arguments, true),
        (&mut restricted_changed["arguments"], false),
    ] {
        let capabilities = arguments[0]["containers"][0]
            .as_object_mut()
            .unwrap()
            .remove("capabilities")
            .unwrap();
        assert_eq!(
            capabilities,
            json!({
                "canRead": true,
                "canWrite": administrator,
                "canExecute": administrator,
                "canInspect": administrator,
                "canViewLogs": administrator,
                "canOpenTerminal": administrator,
                "canPull": administrator,
                "canManageNodeAgents": administrator,
                "canManageHostStackFiles": administrator,
            })
        );
    }
    assert_eq!(restricted_changed["arguments"], shared_arguments);
    // A resource ACL removal must affect an existing authenticated socket,
    // including a repeated join. A cached token role is insufficient.
    remove_platform_access(&f, &restricted).await;
    // Existing statistics handlers require Citadel IDs, not Docker IDs.
    hub.publish_container_stats(
        f.platform_id,
        &[citadel_platforms::RuntimeContainerStat {
            docker_container_id: "container-1".into(),
            cpu_usage: 42.0,
            memory_active: 10.0,
            memory_cache: 2.0,
            memory_active_cache: None,
            memory_limit: 128.0,
            rx_bytes: 0.0,
            tx_bytes: 0.0,
            block_read_bytes: None,
            block_write_bytes: None,
            created: 2,
        }],
    );
    let stats = receive(&mut socket).await;
    let revoked = tokio::time::timeout(StdDuration::from_secs(5), second.next())
        .await
        .unwrap();
    assert!(
        matches!(revoked, Some(Ok(Message::Close(_))) | None),
        "revoked subscriber received {revoked:?}"
    );
    assert_eq!(stats["target"], "ContainersStatsUpdated");
    assert_eq!(
        stats["arguments"][0][0]["containerId"],
        initial["arguments"][0]["containers"][0]["id"]
    );
    assert_eq!(stats["arguments"][0][0]["cpuUsage"], 42.0);
    assert!(invoke(&mut socket, "LeaveGroup", &group).await["error"].is_null());
    hub.publish_runtime_change(f.platform_id, "container", "stop", "container-1");
    // A completion acts as an ordering barrier: no event from the left group.
    assert!(invoke(&mut socket, "LeaveGroup", &group).await["error"].is_null());
    for denied in [
        "unknown",
        "activity:User",
        "alert-events:private",
        "container-log:container-1",
    ] {
        assert!(invoke(&mut socket, "JoinGroup", denied).await["error"].is_string());
    }
    socket.close(None).await.unwrap();
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}

// Authorization mutations in live-connection fixtures use the same commit hook
// as the API. Raw SQL setup is safe only before the actor has been read/cached.
async fn grant(f: &Fixture, actor: Uuid, kind: ResourceType, id: Uuid, specific: i32) {
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE actorid=$1")
        .bind(actor)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let access = ResourceAccessInput {
        resource_type: kind,
        resource_id: id,
        permission_level: citadel_primitives::PermissionLevel::Read,
        specific_permissions: citadel_primitives::SpecificPermission::ALL
            .into_iter()
            .filter(|p| specific & (*p as i32) != 0)
            .collect(),
    };
    PostgresUserRepository::new(f.pool.clone())
        .add_resource_access(
            user,
            &access,
            ActorId::new(SYSTEM_ACTOR_ID),
            Utc::now(),
            true,
        )
        .await
        .unwrap();
}

pub(super) async fn replace_specific_permissions(
    f: &Fixture,
    p: &ActorPrincipal,
    specifics: Vec<citadel_primitives::SpecificPermission>,
) {
    let users = PostgresUserRepository::new(f.pool.clone());
    let accesses = users
        .get(p.subject_id)
        .await
        .unwrap()
        .unwrap()
        .resource_accesses
        .unwrap_or_default()
        .into_iter()
        .map(|a| ResourceAccessInput {
            resource_type: a.resource_type,
            resource_id: a.resource_id,
            permission_level: a.permission_level,
            specific_permissions: specifics.clone(),
        })
        .collect();
    users
        .patch(
            p.subject_id,
            &UserPatchMutation {
                resource_accesses: Some(accesses),
                ..Default::default()
            },
            ActorId::new(SYSTEM_ACTOR_ID),
            Utc::now(),
            true,
        )
        .await
        .unwrap();
}

async fn remove_platform_access(f: &Fixture, p: &ActorPrincipal) {
    let access = ResourceAccessInput {
        resource_type: ResourceType::Platform,
        resource_id: f.platform_id,
        permission_level: citadel_primitives::PermissionLevel::Read,
        specific_permissions: vec![],
    };
    PostgresUserRepository::new(f.pool.clone())
        .remove_resource_access(
            p.subject_id,
            &access,
            ActorId::new(SYSTEM_ACTOR_ID),
            Utc::now(),
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn committed_resource_notifications_do_not_reopen_docker_or_cross_authorization() {
    use citadel_platforms::{RuntimeNetworkSummary, RuntimeVolumeSummary, jobs::ResourceDelta};
    let f = fixture().await;
    let groups = reader(&f);
    f.docker_server.abort();
    let hub = citadel_server::realtime::RealtimeHub::new(16, Arc::new(Metrics::default()));
    let mut changes = hub.subscribe();
    let daemon = Group::parse(&format!("docker-daemon:{}", f.platform_id)).unwrap();
    let unauthorized = super::lookup::subject(&f).await;
    for delta in [
        ResourceDelta::Network {
            id: "network-one".into(),
            value: Some(RuntimeNetworkSummary {
                id: "network-one".into(),
                name: "one".into(),
                ..Default::default()
            }),
        },
        ResourceDelta::Volume {
            id: "volume-one".into(),
            value: Some(RuntimeVolumeSummary {
                name: "volume-one".into(),
                ..Default::default()
            }),
        },
        ResourceDelta::Volume {
            id: "volume-one".into(),
            value: None,
        },
        ResourceDelta::Image {
            id: "image".into(),
            value: None,
        },
    ] {
        hub.publish_resource_observation(f.platform_id, None, "update", &delta);
        let event = changes.recv().await.unwrap();
        for _ in 0..2 {
            let value = groups
                .read(&f.administrator, &daemon, Some(&event))
                .await
                .unwrap();
            assert_eq!(value.rows.len(), 1);
            assert_eq!(
                value.rows[0].target,
                match delta {
                    ResourceDelta::Network { .. } => "NetworkEventReceived",
                    ResourceDelta::Volume { .. } => "VolumeEventReceived",
                    ResourceDelta::Image { .. } => "ImageEventReceived",
                }
            );
        }
        assert!(
            groups
                .read(&unauthorized, &daemon, Some(&event))
                .await
                .is_err()
        );
    }
    cleanup(f).await;
}

#[path = "realtime_review.rs"]
mod review;

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn platform_realtime_capabilities_match_http_and_remain_actor_specific() {
    use citadel_primitives::SpecificPermission;
    let f = fixture().await;
    let puller = super::lookup::subject(&f).await;
    let viewer = super::lookup::subject(&f).await;
    // The platforms catalog requires global Read; Pull remains a separate,
    // resource-specific grant. Set up the role before caching either actor.
    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO roles(id,name,roletype) VALUES($1,'platform-reader','Custom')")
        .bind(role)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO permissions(id,permissionlevel,resourcetype,roleid,specificpermissions) VALUES($1,$2,$3,$4,0)")
        .bind(Uuid::now_v7()).bind(citadel_primitives::PermissionLevel::Read as i32)
        .bind(ResourceType::Platform as i32).bind(role).execute(&f.pool).await.unwrap();
    for principal in [&puller, &viewer] {
        sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
            .bind(principal.actor_id.value())
            .bind(role)
            .execute(&f.pool)
            .await
            .unwrap();
    }
    grant(
        &f,
        puller.actor_id.value(),
        ResourceType::Platform,
        f.platform_id,
        SpecificPermission::Pull as i32,
    )
    .await;
    grant(
        &f,
        viewer.actor_id.value(),
        ResourceType::Platform,
        f.platform_id,
        0,
    )
    .await;
    let groups = reader(&f);
    let group = Group::parse("platforms").unwrap();
    let mut expected = Vec::new();
    for (principal, can_pull) in [(&f.administrator, true), (&puller, true), (&viewer, false)] {
        let response = f
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/platforms/{}", f.platform_id))
                    .extension(principal.clone())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let http = json_body(response).await;
        assert_eq!(http["capabilities"]["canPull"], can_pull);
        let snapshot = groups.read(principal, &group, None).await.unwrap();
        let row = snapshot.rows[0]
            .rows
            .iter()
            .find(|row| row["id"] == f.platform_id.to_string())
            .unwrap();
        assert_eq!(row["capabilities"], http["capabilities"]);
        expected.push(http["capabilities"].clone());
    }
    let cancellation = CancellationToken::new();
    let _guard = cancellation.clone().drop_guard();
    let service = RealtimeService::new(
        &RealtimeConfig {
            queue_capacity: 32,
            max_connections: 4,
            subscribe_timeout: StdDuration::from_secs(5),
            send_timeout: StdDuration::from_secs(2),
            authorization_recheck_interval: StdDuration::from_secs(3600),
            snapshot_limit: 1000,
        },
        Arc::new(IdentityRealtimeReader::new(
            f.lookup_state.platforms.identity.clone(),
            f.lookup_state.platforms.platforms.clone(),
        )),
        Arc::new(Metrics::default()),
        cancellation.clone(),
    )
    .with_groups(Arc::new(groups));
    let hub = service.hub();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown = cancellation.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, service.router())
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .unwrap();
    });
    let mut clients = Vec::new();
    for (principal, capabilities) in [&f.administrator, &puller, &viewer]
        .into_iter()
        .zip(&expected)
    {
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
                .await
                .unwrap();
        socket.send(Message::Text(json!({"protocolVersion":1,"kind":"subscribe","clientMode":"groups","accessToken":token(&f, principal).await}).to_string().into())).await.unwrap();
        assert_eq!(receive(&mut socket).await["kind"], "subscribed");
        assert!(invoke(&mut socket, "JoinGroup", "platforms").await["error"].is_null());
        let initial = receive(&mut socket).await;
        assert_eq!(initial["target"], "PlatformUpdated");
        assert_eq!(initial["arguments"][0]["capabilities"], *capabilities);
        clients.push(socket);
    }
    // All three actors receive the same shared observation with their own permissions.
    sqlx::query("UPDATE platforms SET name='capabilities-live' WHERE id=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    hub.publish_resource_change("Platform", f.platform_id, "updated");
    for (client, capabilities) in clients.iter_mut().zip(&expected) {
        let changed = receive(client).await;
        assert_eq!(changed["target"], "PlatformUpdated");
        assert_eq!(changed["arguments"][0]["name"], "capabilities-live");
        assert_eq!(changed["arguments"][0]["capabilities"], *capabilities);
    }
    sqlx::query("UPDATE platforms SET name='capabilities-patch' WHERE id=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    hub.publish_runtime_change(f.platform_id, "image", "pull", "image-1");
    for (client, capabilities) in clients.iter_mut().zip(&expected) {
        let changed = receive(client).await;
        assert_eq!(changed["target"], "PlatformUpdated");
        assert_eq!(changed["arguments"][0]["name"], "capabilities-patch");
        assert_eq!(changed["arguments"][0]["capabilities"], *capabilities);
    }
    // Image snapshots use the same lease and carry the decorated list directly.
    let images_group = format!("images:{}", f.platform_id);
    for (client, capabilities) in clients.iter_mut().zip(&expected) {
        assert!(invoke(client, "LeaveGroup", "platforms").await["error"].is_null());
        assert!(invoke(client, "JoinGroup", &images_group).await["error"].is_null());
        let snapshot = receive(client).await;
        assert_eq!(snapshot["target"], "ImagesInfoUpdated");
        let payload = &snapshot["arguments"][0];
        assert_eq!(payload["platformId"], json!(f.platform_id));
        assert_eq!(payload["capabilities"]["canPull"], capabilities["canPull"]);
        assert_eq!(payload["images"][0]["updates"][0]["status"], "NotChecked");
        assert!(payload["images"][0]["usedBy"].is_object());
    }
    sqlx::query("INSERT INTO imageupdateobservations(imageid,reference,registrykey,registryrevision,result,attemptedat) SELECT id,'nginx:latest',$2,'anonymous',$3,now() FROM images WHERE platformid=$1 AND dockerimageid='sha256:image-1'")
        .bind(f.platform_id).bind(Uuid::nil())
        .bind(json!({"reference":"nginx:latest","status":"UpToDate","isStale":false,"lastAttemptAt":Utc::now(),"lastSuccessAt":Utc::now()}))
        .execute(&f.pool).await.unwrap();
    hub.publish_runtime_change(f.platform_id, "image", "update", "sha256:image-1");
    for (client, capabilities) in clients.iter_mut().zip(&expected) {
        let snapshot = receive(client).await;
        assert_eq!(snapshot["target"], "ImagesInfoUpdated");
        let payload = &snapshot["arguments"][0];
        assert_eq!(payload["images"][0]["updates"][0]["status"], "UpToDate");
        assert_eq!(payload["capabilities"]["canPull"], capabilities["canPull"]);
    }
    replace_specific_permissions(&f, &puller, vec![]).await;
    let next = tokio::time::timeout(StdDuration::from_secs(2), clients[1].next())
        .await
        .unwrap();
    assert!(
        matches!(next, Some(Ok(Message::Close(_))) | None),
        "revoked lease must close: {next:?}"
    );
    let snapshot = reader(&f).read(&puller, &group, None).await.unwrap();
    assert_eq!(snapshot.rows[0].rows[0]["capabilities"]["canPull"], false);
    for client in &mut clients {
        let _ = client.close(None).await;
    }
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn script_run_snapshots_authorize_and_reconcile_status_and_cleanup() {
    use citadel_scripts::{ScriptConfiguration, ScriptRepository};
    let f = fixture().await;
    let reader = reader(&f);
    let store = PostgresScriptRepository::new(f.pool.clone());
    let actor = f.administrator.actor_id;
    let mut input: ScriptConfiguration = serde_json::from_value(json!({
        "name": "Realtime scripts", "code": "console.log('fixture')",
        "enabled": true, "scheduleEnabled": false, "alertOnFailure": false
    }))
    .unwrap();
    input.validate(actor).unwrap();
    let action = store.create(actor, &input).await.unwrap();
    let group = Group::parse(&format!("scripts-runs:{}", action.id)).unwrap();
    let mut denied = f.administrator.clone();
    denied.actor_id = ActorId::new(f.actor_id);
    denied.roles.clear();
    assert!(matches!(
        reader.read(&denied, &group, None).await,
        Err(citadel_server::realtime::RealtimeReadError::Authorization)
    ));
    let initial = reader.read(&f.administrator, &group, None).await.unwrap();
    assert_eq!(initial.events[0].target, "ScriptRunWindow");
    assert_eq!(
        initial.events[0].arguments[0],
        json!({"scriptId": action.id, "ids": []})
    );

    let run = store
        .enqueue(actor, action.id, "Manual", &json!({}), None)
        .await
        .unwrap();
    let queued = reader.read(&f.administrator, &group, None).await.unwrap();
    assert_eq!(queued.rows[0].rows[0]["status"], "Queued");
    assert!(queued.rows[0].rows[0]["codeSnapshot"].is_null());
    assert!(queued.rows[0].rows[0]["logs"].is_null());
    store.cancel(action.id, run.id).await.unwrap();
    let daemon = Uuid::now_v7().to_string();
    let authority = Uuid::now_v7();
    sqlx::query("INSERT INTO buildexecutors(daemonid,authorityid,buildcapacity) VALUES($1,$2,1)")
        .bind(&daemon)
        .bind(authority)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO scriptexecutorreservations(attemptid,runid,daemonid,authorityid,admissiongeneration,agentid,agenttype) VALUES($1,$2,$3,$4,1,$5,$6)")
        .bind(Uuid::now_v7()).bind(run.id).bind(daemon).bind(authority).bind(f.platform_id)
        .bind(ResourceType::Platform as i32).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE scripts SET controlstate='Processing',currentrunid=$2 WHERE id=$1")
        .bind(action.id)
        .bind(run.id)
        .execute(&f.pool)
        .await
        .unwrap();
    citadel_adapters::persistence::postgres::maintenance::reconcile(&f.pool)
        .await
        .unwrap();
    assert_eq!(
        store.get(action.id).await.unwrap().current_run_id,
        Some(run.id),
        "maintenance must preserve retained cleanup ownership"
    );
    let retained = reader.read(&f.administrator, &group, None).await.unwrap();
    assert_eq!(retained.rows[0].rows[0]["status"], "Cancelled");
    assert_eq!(retained.rows[0].rows[0]["cleanupPending"], true);
    sqlx::query("DELETE FROM scriptexecutorreservations WHERE runid=$1")
        .bind(run.id)
        .execute(&f.pool)
        .await
        .unwrap();
    citadel_adapters::persistence::postgres::maintenance::reconcile(&f.pool)
        .await
        .unwrap();
    assert_eq!(store.get(action.id).await.unwrap().current_run_id, None);
    let recovered = reader.read(&f.administrator, &group, None).await.unwrap();
    assert_eq!(recovered.rows[0].rows[0]["cleanupPending"], false);
    // A valid window can exceed one frame when arguments need JSON escaping.
    let args = json!({"value": "\\".repeat(32_000)});
    sqlx::query("INSERT INTO scriptruns(id,scriptid,scriptname,trigger,status,runasactorid,argsjson,codehash,codesnapshot,timeoutseconds,queuedat,finishedat) SELECT gen_random_uuid(),$1,'Large args','Manual','Succeeded',$2,$3,'fixture','export default async () => {};',30,now()-make_interval(secs=>n),now() FROM generate_series(1,51) n")
        .bind(action.id).bind(actor.value()).bind(args).execute(&f.pool).await.unwrap();
    let window = reader.read(&f.administrator, &group, None).await.unwrap();
    assert_eq!(window.rows[0].rows.len(), 50);
    assert_eq!(
        window.events[0].arguments[0]["ids"]
            .as_array()
            .unwrap()
            .len(),
        50
    );
    assert!(serde_json::to_vec(&window.rows[0].rows).unwrap().len() > 4 * 1024 * 1024);
    for row in &window.rows[0].rows {
        assert!(serde_json::to_vec(row).unwrap().len() < 4 * 1024 * 1024);
    }
    sqlx::query("DELETE FROM scriptruns WHERE scriptid=$1")
        .bind(action.id)
        .execute(&f.pool)
        .await
        .unwrap();
    let rejoined = reader.read(&f.administrator, &group, None).await.unwrap();
    assert_eq!(rejoined.events[0].arguments[0]["ids"], json!([]));
}

#[path = "realtime_groups/backup_changes.rs"]
mod backup_changes;
#[path = "realtime_groups/scoped_fixture.rs"]
mod scoped_fixture;

#[path = "realtime_groups/workflow_changes.rs"]
mod workflow_changes;

#[path = "realtime_groups/git_changes.rs"]
mod git_changes;

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn workload_capacity_is_reported_before_mapping_rows_beyond_the_bound() {
    use citadel_server::realtime::RealtimeReadError;
    let f = fixture().await;
    let spec: citadel_deployments::DeploymentSpec = serde_json::from_value(json!({
        "image":{"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx"}
    })).unwrap();
    let valid = spec.to_storage_value().unwrap();
    // A broken third row would make unbounded domain mapping fail before the capacity check.
    for (name, value) in [("a", valid.clone()), ("b", valid), ("c", json!({}))] {
        sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdat,createdbyactorid) VALUES($1,$2,$3,$4,'Healthy','2025-01-01',$5)")
            .bind(Uuid::now_v7()).bind(name).bind(f.platform_id).bind(value).bind(SYSTEM_ACTOR_ID).execute(&f.pool).await.unwrap();
    }
    let mut reader = reader(&f);
    reader.snapshot_limit = 1;
    assert!(matches!(
        reader
            .read(
                &f.administrator,
                &Group::parse("deployments").unwrap(),
                None
            )
            .await,
        Err(RealtimeReadError::SnapshotCapacity)
    ));
    cleanup(f).await;
}

#[path = "realtime_groups/tag_scopes.rs"]
mod tag_scopes;

#[path = "realtime_groups/registry_changes.rs"]
mod registry_changes;

#[path = "realtime_groups/catalog_changes.rs"]
mod catalog_changes;
