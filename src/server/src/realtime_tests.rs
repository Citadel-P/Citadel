//! Exercise the real composition graph without starting workers or accessing Docker.
use crate::composition::{ServerComponents, connect_database};
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_identity::{InitializeCitadel, SYSTEM_ACTOR_ID, SessionMetadata};
use citadel_server::config::Config;
use citadel_stacks::{StackDriftPolicy, StackSpec, StackUpdateState};
use citadel_swarm_services::SwarmServiceSpec;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use uuid::Uuid;

const SECRET: &str = "disposable-realtime-webhook";

#[tokio::test]
#[ignore = "requires an empty, disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn encrypted_webhooks_survive_subscription_updates_and_reconnect() {
    // Parse configuration with an isolated data root and no inherited credentials.
    if std::env::var_os("CITADEL_TEST_REALTIME_CHILD").is_none() {
        let root = std::env::temp_dir().join(format!("citadel-realtime-{}", Uuid::now_v7()));
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "encrypted_webhooks_survive_subscription_updates_and_reconnect",
                "--ignored",
                "--nocapture",
            ])
            .env_clear()
            .env("CITADEL_TEST_REALTIME_CHILD", "1")
            .env("CITADEL_DATA_ROOT", &root)
            .env("CITADEL_DOCKER_SOCKET", root.join("unused.sock"))
            .env(
                "CITADEL_DATABASE_URL",
                std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap(),
            )
            .env("CITADEL_TRANSPORT_MODE", "Disabled")
            .env("CITADEL_PUBLIC_URL", "http://localhost:8000")
            .status()
            .unwrap();
        let _ = std::fs::remove_dir_all(root);
        assert!(status.success());
        return;
    }
    let config = Config::from_env().unwrap();
    citadel_database::MigrationRunner::migrate(&config.database_url)
        .await
        .unwrap();
    let (core, _jobs) = ServerComponents::build(&config).await.unwrap();
    let (_, tokens) = core
        .identity
        .initialize(
            InitializeCitadel {
                name: "Operator".into(),
                email: "admin@example.test".into(),
                password: format!("Aa1!{}", Uuid::now_v7()),
                update_checks_enabled: Some(false),
                mfa_policy: None,
            },
            SessionMetadata {
                user_agent: None,
                ip_address: None,
            },
        )
        .await
        .unwrap();
    let pool = connect_database(&config).await.unwrap();
    let platform = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,'fixture','Local',1,0,1,'fixture',0,'{"$type":"DockerSwarm","clusterId":"fixture","controlAvailable":true}','Online',0)"#)
        .bind(platform).execute(&pool).await.unwrap();
    let key = AesGcmSecretProtector::new(config.identity.secret_encryption_key.expose()).unwrap();
    let encrypted = key.protect(SECRET.as_bytes()).unwrap();
    let mut groups = vec![(
        "managed-swarm-services".to_owned(),
        "ManagedSwarmServiceUpdated",
        2,
    )];
    let mut ids = Vec::new();
    for name in ["plain", "protected"] {
        let stack = Uuid::now_v7();
        let service = Uuid::now_v7();
        let release = Uuid::now_v7();
        let hook = (name == "protected")
            .then(|| json!({"enabled":true,"authScheme":"BearerToken","secret":encrypted}));
        let spec: StackSpec = serde_json::from_value(
            json!({"$type":"Git","gitRepoId":Uuid::now_v7(),"branch":"main","webhook":hook}),
        )
        .unwrap();
        sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,$2,$3,'Git',$4,$5)")
            .bind(stack).bind(name).bind(SYSTEM_ACTOR_ID).bind(StackDriftPolicy::default().to_storage_value().unwrap())
            .bind(StackUpdateState::new(&spec).to_storage_value().unwrap()).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,spec,status,version) VALUES($1,$2,$3,$4,$5,'Created','1')")
            .bind(release).bind(stack).bind(platform).bind(SYSTEM_ACTOR_ID).bind(spec.to_storage_value().unwrap()).execute(&pool).await.unwrap();
        sqlx::query("UPDATE stacks SET currentstackreleaseid=$2 WHERE id=$1")
            .bind(stack)
            .bind(release)
            .execute(&pool)
            .await
            .unwrap();
        let spec: SwarmServiceSpec = serde_json::from_value(json!({
            "image": {"$type": "External", "registryId": Uuid::now_v7(), "imageTag": "redis:7-alpine"},
            "updateBehavior": "Disabled", "schedulingMode": "Replicated", "replicas": 1,
            "webhook": hook,
        })).unwrap();
        sqlx::query("INSERT INTO swarmservices(id,platformid,name,dockername,spec,desiredspechash,health,synchronizationstate,createdbyactorid,updatedat,autoupdatestate_lastcheckedat,autoupdatestate_status)
            VALUES($1,$2,$3,$3,$4,'fixture','Created','NeverApplied',$5,now(),'-infinity','Unknown')")
            .bind(service).bind(platform).bind(name).bind(spec.to_storage_value().unwrap()).bind(SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
        groups.extend([
            (format!("stack:{stack}"), "StackInfoUpdated", 1),
            (
                format!("stack-info:{stack}"),
                "ReceiveStackContainersInfo",
                1,
            ),
            (
                format!("swarm-service:{service}"),
                "SwarmServiceInfoUpdated",
                1,
            ),
        ]);
        ids.push((stack, service));
    }
    let realtime = core.realtime.unwrap();
    let hub = realtime.hub();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/realtime", listener.local_addr().unwrap());
    let server =
        tokio::spawn(async move { axum::serve(listener, realtime.router()).await.unwrap() });
    for round in 0..2 {
        let (mut socket, _) = connect_async(&url).await.unwrap();
        let subscribe = json!({
            "protocolVersion": 1, "kind": "subscribe", "clientMode": "groups",
            "accessToken": tokens.access_token
        });
        socket
            .send(Message::text(subscribe.to_string()))
            .await
            .unwrap();
        assert_eq!(receive(&mut socket).await["kind"], "subscribed");
        for (group, target, count) in &groups {
            let join = json!({
                "protocolVersion": 1, "kind": "invoke", "invocationId": "1",
                "target": "JoinGroup", "arguments": [group]
            });
            socket.send(Message::text(join.to_string())).await.unwrap();
            let completion = receive(&mut socket).await;
            assert_eq!(completion["kind"], "completion");
            assert!(
                completion["error"].is_null(),
                "{group} {}",
                completion["error"]
            );
            // Drain every initial event so none can satisfy the update assertions.
            for _ in 0..*count {
                assert_eq!(receive(&mut socket).await["target"], *target);
            }
        }
        if round == 0 {
            let (stack, service) = ids[1];
            sqlx::query("UPDATE stacks SET description='updated' WHERE id=$1")
                .bind(stack)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("UPDATE swarmservices SET description='updated' WHERE id=$1")
                .bind(service)
                .execute(&pool)
                .await
                .unwrap();
            hub.publish_resource_change("Stack", stack, "Updated");
            hub.publish_resource_change("SwarmService", service, "Updated");
            let mut expected = vec![
                "StackInfoUpdated",
                "ReceiveStackContainersInfo",
                "SwarmServiceInfoUpdated",
                "ManagedSwarmServiceUpdated",
            ];
            while !expected.is_empty() {
                let message = receive(&mut socket).await;
                expected.retain(|name| message["target"] != *name);
            }
        }
        socket.close(None).await.unwrap();
    }
    server.abort();
    let _ = server.await;
}

async fn receive(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    assert!(!message.contains(SECRET) && !message.contains("cit_secret_v2."));
    serde_json::from_str(&message).unwrap()
}
