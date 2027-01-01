//! Script execution tests over Axum, PostgreSQL
//! and real Deno: progress, permissions, cancellation, outcomes and audit state.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use citadel_adapters::{
    persistence::postgres::{
        identity::authentication::store::{PostgresIdentityStore, StaticEntitlementService},
        scripts::PostgresScriptRepository,
    },
    security::identity::{
        crypto::{Argon2PasswordHasher, JwtSessionTokenCodec, OpaqueServiceAccountTokenCodec},
        script_token::IdentityScriptRunTokenIssuer,
    },
};
use citadel_database::MigrationRunner;
use citadel_identity::{
    ADMIN_ROLE_ID, ActorPrincipal, AuthenticatedPrincipalType, IdentityService,
    NoopServiceAccountLastUsedTracker, SYSTEM_ACTOR_ID, SystemClock,
};
use citadel_primitives::ActorId;
use citadel_scripts::{ScriptRepository, ScriptRuntimeConfig, ScriptService};
use citadel_server::api::routes::{scripts as script_http, scripts::ScriptHttpState};
use futures_util::StreamExt;
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;
use uuid::Uuid;

#[path = "script_http_execution/placement_license.rs"]
mod placement_license;

#[path = "script_http_execution/queueing.rs"]
mod queueing;

#[path = "script_http_execution/lifecycle.rs"]
mod lifecycle;

#[path = "script_http_execution/drafts.rs"]
mod drafts;
#[path = "script_http_execution/patches.rs"]
mod patches;
#[path = "script_http_execution/security.rs"]
mod security;
#[path = "script_http_execution/webhooks.rs"]
mod webhooks;

#[tokio::test]
#[ignore = "requires disposable CITADEL_EXECUTION_DATABASE_URL and CITADEL_DENO_PATH"]
async fn script_http_streams_executes_cancels_and_persists_real_process_results() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let db = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .unwrap();
    let identity = Arc::new(IdentityService::new(
        Arc::new(PostgresIdentityStore::new(db.clone())),
        Arc::new(citadel_identity::CredentialWork::new(Arc::new(
            Argon2PasswordHasher::default(),
        ))),
        Arc::new(JwtSessionTokenCodec::new(&[93; 32], "fixture".into(), "fixture".into()).unwrap()),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        chrono::Duration::minutes(15),
        chrono::Duration::days(30),
    ));
    let root = std::env::temp_dir().join(format!("citadel-scripts-http-{}", Uuid::now_v7()));
    let store = Arc::new(
        PostgresScriptRepository::new(db.clone()).with_protector(std::sync::Arc::new(
            citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
                .unwrap(),
        )),
    );
    let webhook_license = Arc::new(webhooks::Entitlement::default());
    let script_shutdown = tokio_util::sync::CancellationToken::new();
    let script_tasks = citadel_runtime::DynamicTasks::new(script_shutdown.clone());

    let hub = citadel_server::realtime::RealtimeHub::new(
        128,
        Arc::new(citadel_server::metrics::Metrics::default()),
    );
    let service = Arc::new(
        ScriptService::new(
            std::sync::Arc::new(citadel_processes::SystemProcess),
            std::sync::Arc::new(
                citadel_adapters::filesystem::script_workspace::LocalScriptWorkspace::new(
                    citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
                ),
            ),
            Arc::new(citadel_server::tasks::scripts::TrackedScriptTasks::new(
                script_tasks.clone(),
            )),
            script_shutdown.clone(),
            store.clone(),
            Arc::new(IdentityScriptRunTokenIssuer::new(identity.clone())),
            ScriptRuntimeConfig {
                deno_path: std::env::var_os("CITADEL_DENO_PATH").unwrap(),
                work_root: root.clone(),
                internal_base_url: "http://127.0.0.1:8000".into(),
                maximum_log_bytes: 16 * 1024,
                stale_after: Duration::from_secs(600),
            },
        )
        .with_change_notifier(citadel_server::realtime::owner_change_callback(
            Some(hub.clone()),
            "Script",
        ))
        .with_entitlements(webhook_license.clone()),
    );
    let app = script_http::router(ScriptHttpState {
        identity,
        scripts: service.clone(),
    })
    .merge(webhooks::router(db.clone(), service.clone()))
    .layer(axum::Extension(hub.clone()));
    let admin = actor(&db, true).await;
    let denied = actor(&db, false).await;
    patches::verify(&app, &admin, &denied, &store).await;
    let code = r#"const tag: string = args.tag; const image = `nginx:${tag}`; run.setOutput("image", image); run.setOutput("ready", true); run.setOutput("version", 42);"#;
    let preview = "/api/v1/scripts/preview-outputs";
    let payload = json!({"code":code,"contract":{"inputs":{"tag":"string"}}});
    let refused = request(
        &app,
        Method::POST,
        preview,
        Some(denied.clone()),
        Some(payload.clone()),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let detected = request(
        &app,
        Method::POST,
        preview,
        Some(admin.clone()),
        Some(payload),
    )
    .await;
    assert_eq!(detected.status(), StatusCode::OK);
    let expected = json!({"image":"string","ready":"boolean","version":"number"});
    let detected = body(detected).await;
    assert_eq!(detected["outputs"], expected);
    assert_eq!(
        detected["analysis"]["inferredInputs"],
        json!({"tag":"string"})
    );
    assert_eq!(detected["analysis"]["references"][0]["name"], "tag");
    assert_eq!(detected["analysis"]["references"][1]["name"], "image");
    let discovered = create(&app, &admin, code, true, 10).await;
    assert_eq!(discovered["contract"]["outputs"], expected);
    assert_eq!(discovered["analysis"], detected["analysis"]);
    let path = format!("/api/v1/scripts/{}", discovered["id"].as_str().unwrap());
    let edited = request(
        &app,
        Method::PATCH,
        &path,
        Some(admin.clone()),
        Some(json!({"code":"run.setOutput('verified', true)", "contract":{"inputs":{"message":"string","ready":"boolean"}}})),
    )
    .await;
    assert_eq!(edited.status(), StatusCode::OK);
    assert_eq!(
        body(edited).await["contract"]["outputs"],
        json!({"verified":"boolean"})
    );
    let defaulted = request(&app, Method::POST, "/api/v1/scripts", Some(admin.clone()), Some(json!({
        "name":format!("default-timeout-{}",Uuid::now_v7()),"webhook":{},"code":"console.log('ok');","enabled":true,"scheduleEnabled":false,"alertOnFailure":false
    }))).await;
    assert_eq!(defaulted.status(), StatusCode::OK);
    let defaulted = body(defaulted).await;
    assert_eq!(defaulted["timeoutSeconds"], 300);
    let catalog = request(
        &app,
        Method::GET,
        "/api/v1/scripts",
        Some(admin.clone()),
        None,
    )
    .await;
    assert_eq!(catalog.status(), StatusCode::OK);
    let catalog = body(catalog).await;
    let configured = catalog["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == discovered["id"])
        .unwrap();
    assert_eq!(configured["createdAt"], discovered["createdAt"]);
    assert_eq!(
        configured["contract"],
        json!({
            "inputs":{"message":"string","ready":"boolean"},
            "defaults":["message"],"outputs":{"verified":"boolean"}
        })
    );
    let summary = catalog["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == defaulted["id"])
        .unwrap();
    for key in ["code", "defaultArgsJson", "webhook"] {
        assert!(summary.get(key).is_none(), "{key} leaked into catalog");
    }
    assert_eq!(summary["name"], defaulted["name"]);
    let detail = body(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/scripts/{}", defaulted["id"].as_str().unwrap()),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(detail["code"], "console.log('ok');");
    assert!(detail["webhook"].is_object());
    assert_eq!(defaulted["webhook"]["enabled"], false);
    assert_eq!(defaulted["webhook"]["provider"], "GitHub");
    assert_eq!(defaulted["webhook"]["authScheme"], "GitHubHmacSha256");
    let oversized = request(&app, Method::POST, "/api/v1/scripts", Some(admin.clone()), Some(json!({
        "name":format!("invalid-timeout-{}",Uuid::now_v7()),"code":"console.log('ok');","enabled":true,"scheduleEnabled":false,"alertOnFailure":false,"timeoutSeconds":1801
    }))).await;
    assert_eq!(oversized.status(), StatusCode::BAD_REQUEST);
    webhooks::verify(&app, &admin, &db, &store, &service, &webhook_license).await;
    placement_license::verify(&app, &admin, &store, &service, &webhook_license).await;
    // Manual/Test runs use the same durable workers as scheduled/webhook runs.
    let mut workers = tokio::task::JoinSet::new();
    for _ in 0..service.options().max_parallel_runs {
        let service = service.clone();
        let shutdown = script_shutdown.clone();
        workers.spawn(async move {
            while !shutdown.is_cancelled() {
                if !service.process_one(&shutdown).await.unwrap() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        });
    }

    queueing::verify(&app, &admin, &service, &store).await;
    let action = create(&app, &admin, "const value: string = await Promise.resolve(args.message); if (!Object.isFrozen(run) || !run.id || !run.scriptId || !run.scriptName || !run.trigger || !run.queuedAt || typeof citadel.platforms.listPlatforms !== 'function' || citadel.api.listPlatforms !== citadel.platforms.listPlatforms) throw Error('Script bindings changed'); console.log('first', value); console.log(__citadelToken); await new Promise(r=>setTimeout(r,1500)); console.log('last');", true, 10).await;
    let id = Uuid::parse_str(action["id"].as_str().unwrap()).unwrap();
    let path = format!("/api/v1/scripts/{id}/run");
    for (principal, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(denied.clone()), StatusCode::FORBIDDEN),
    ] {
        assert_eq!(
            request(&app, Method::POST, &path, principal, Some(json!({})))
                .await
                .status(),
            expected
        );
    }
    assert!(store.list_runs(id, 10).await.unwrap().is_empty());
    let response = request(
        &app,
        Method::POST,
        &path,
        Some(admin.clone()),
        Some(json!({})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let mut stream = response.into_body().into_data_stream();
    let mut wire = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(chunk) = stream.next().await {
            wire.extend_from_slice(&chunk.unwrap());
            if String::from_utf8_lossy(&wire).contains("first default") {
                break;
            }
        }
    })
    .await
    .unwrap();
    let running = store.list_runs(id, 1).await.unwrap().remove(0);
    assert_eq!(
        running.status,
        citadel_scripts::ScriptRunStatus::Running,
        "output must arrive before process exit"
    );
    // The same resource remains exclusively claimed while its HTTP stream is open.
    let rejected = body(
        request(
            &app,
            Method::POST,
            &path,
            Some(admin.clone()),
            Some(json!({})),
        )
        .await,
    )
    .await;
    assert_eq!(rejected[0]["error"]["code"], 409);
    while let Some(chunk) = stream.next().await {
        wire.extend_from_slice(&chunk.unwrap());
    }
    let progress: Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(progress[0]["status"], "Queued");
    assert_eq!(
        progress.as_array().unwrap().last().unwrap()["status"],
        "Succeeded"
    );
    assert!(String::from_utf8_lossy(&wire).contains("[redacted]"));
    let run = store.get_run(id, running.id).await.unwrap();
    let detail = request(
        &app,
        Method::GET,
        &format!("/api/v1/scripts/{id}/runs/{}", run.id),
        Some(admin.clone()),
        None,
    )
    .await;
    assert_eq!(detail.status(), StatusCode::OK);
    let detail = body(detail).await;
    assert_eq!(detail["status"], "Succeeded");
    assert_eq!(detail["trigger"], "Manual");
    assert_eq!(detail["exitCode"], 0);
    assert!(detail["logs"].as_str().unwrap().contains("last"));
    let listed = request(
        &app,
        Method::GET,
        &format!("/api/v1/scripts/{id}/runs"),
        Some(admin.clone()),
        None,
    )
    .await;
    assert_eq!(listed.status(), StatusCode::OK);
    let listed = body(listed).await;
    let listed_run = listed["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == detail["id"])
        .unwrap();
    for key in ["status", "trigger", "exitCode", "scriptId"] {
        assert_eq!(listed_run[key], detail[key]);
    }
    assert_eq!(run.exit_code, Some(0));
    assert!(run.logs.unwrap().contains("last"));
    assert_eq!(
        store.get(id).await.unwrap().control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    assert!(!root.join(run.id.to_string()).exists());

    for (code, expected, seconds) in [
        ("Deno.exit(7);", "Failed", 10),
        (
            "await new Promise(()=>setInterval(()=>{},1000));",
            "TimedOut",
            1,
        ),
    ] {
        let action = create(&app, &admin, code, true, seconds).await;
        let id = action["id"].as_str().unwrap();
        let result = body(
            request(
                &app,
                Method::POST,
                &format!("/api/v1/scripts/{id}/run"),
                Some(admin.clone()),
                Some(json!({})),
            )
            .await,
        )
        .await;
        let terminal = result.as_array().unwrap().last().unwrap();
        assert_eq!(terminal["status"], expected);
        assert!(terminal["error"]["code"].as_i64().unwrap() >= 400);
        let run = store
            .list_runs(Uuid::parse_str(id).unwrap(), 1)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(run.status.as_str(), expected);
        if expected == "Failed" {
            assert_eq!(run.exit_code, Some(7));
        }
    }

    let latest = body(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/scripts/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(latest["latestRun"]["status"], "Rejected");
    assert!(latest["latestRun"]["codeSnapshot"].is_null());
    assert!(latest["latestRun"]["logs"].is_null());
    assert_eq!(latest["capabilities"]["canExecute"], true);

    let disabled = create(&app, &admin, "console.log('disabled test');", false, 10).await;
    let id = disabled["id"].as_str().unwrap();
    let rejected = body(
        request(
            &app,
            Method::POST,
            &format!("/api/v1/scripts/{id}/run"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(rejected[0]["error"]["code"], 409);
    assert!(
        store
            .list_runs(Uuid::parse_str(id).unwrap(), 1)
            .await
            .unwrap()
            .is_empty()
    );
    let tested = body(
        request(
            &app,
            Method::POST,
            &format!("/api/v1/scripts/{id}/test"),
            Some(admin.clone()),
            Some(json!({"timeoutSeconds":1})),
        )
        .await,
    )
    .await;
    assert_eq!(
        tested.as_array().unwrap().last().unwrap()["status"],
        "Succeeded"
    );
    assert_eq!(
        store
            .list_runs(Uuid::parse_str(id).unwrap(), 1)
            .await
            .unwrap()[0]
            .timeout_seconds,
        10,
        ".NET Test uses the saved timeout, not a request override"
    );
    let draft_action = create(&app, &admin, "console.log('disabled test');", false, 10).await;
    drafts::verify(&app, &db, &admin, &store, &draft_action, &hub).await;
    security::verify(&app, &db, &admin, &store, &root).await;

    let action = create(
        &app,
        &admin,
        "console.log('cancel-ready'); await new Promise(()=>setInterval(()=>{},1000));",
        true,
        30,
    )
    .await;
    let id = Uuid::parse_str(action["id"].as_str().unwrap()).unwrap();
    let response = request(
        &app,
        Method::POST,
        &format!("/api/v1/scripts/{id}/run"),
        Some(admin.clone()),
        None,
    )
    .await;
    let mut stream = response.into_body().into_data_stream();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(chunk) = stream.next().await {
            if String::from_utf8_lossy(&chunk.unwrap()).contains("cancel-ready") {
                break;
            }
        }
    })
    .await
    .unwrap();
    let run = store.list_runs(id, 1).await.unwrap().remove(0);
    assert_eq!(run.status, citadel_scripts::ScriptRunStatus::Running);
    drop(stream);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        store.get_run(id, run.id).await.unwrap().status,
        citadel_scripts::ScriptRunStatus::Running,
        "Closing a viewer must not cancel durable work"
    );
    service.cancel(id, run.id).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while store.get_run(id, run.id).await.unwrap().status
            == citadel_scripts::ScriptRunStatus::Running
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        store.get_run(id, run.id).await.unwrap().status,
        citadel_scripts::ScriptRunStatus::Cancelled
    );
    assert!(!root.join(run.id.to_string()).exists());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='ScriptRunCancelled'").bind(id).fetch_one(&db).await.unwrap();
    assert_eq!(count, 1);
    let stalled = create(
        &app,
        &admin,
        "for(let n=0;n<100;n++){ console.log('progress',n); await new Promise(r=>setTimeout(r,10)); }",
        true,
        30,
    )
    .await;
    let stalled_id = Uuid::parse_str(stalled["id"].as_str().unwrap()).unwrap();
    let response = request(
        &app,
        Method::POST,
        &format!("/api/v1/scripts/{stalled_id}/run"),
        Some(admin.clone()),
        Some(json!({})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    // A stalled HTTP viewer must neither cancel nor block execution.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let runs = store.list_runs(stalled_id, 1).await.unwrap();
            if runs[0].status == citadel_scripts::ScriptRunStatus::Succeeded {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("A stalled viewer must allow success to be persisted");
    drop(response);
    lifecycle::verify_request_drop_during_claim(
        &service,
        &store,
        admin.actor_id,
        Uuid::parse_str(draft_action["id"].as_str().unwrap()).unwrap(),
        &db,
        &script_tasks,
    )
    .await;
    lifecycle::verify(
        &service,
        &store,
        admin.actor_id,
        Uuid::parse_str(draft_action["id"].as_str().unwrap()).unwrap(),
        &script_shutdown,
        &script_tasks,
    )
    .await;
    script_shutdown.cancel();
    script_tasks.drain(Duration::from_secs(10)).await.unwrap();
    assert_eq!(script_tasks.active(), 0);
    while let Some(result) = workers.join_next().await {
        result.unwrap();
    }
    std::fs::remove_dir_all(&root).unwrap();
}

async fn create(
    app: &Router,
    actor: &ActorPrincipal,
    code: &str,
    enabled: bool,
    timeout: i32,
) -> Value {
    let response = request(app, Method::POST, "/api/v1/scripts", Some(actor.clone()), Some(json!({
        "name":format!("stream-{}",Uuid::now_v7()),"code":code,"enabled":enabled,"scheduleEnabled":false,"alertOnFailure":false,"timeoutSeconds":timeout,"defaultArgsJson":"{\"message\":\"default\"}"
    }))).await;
    assert_eq!(response.status(), StatusCode::OK);
    body(response).await
}
async fn actor(db: &PgPool, admin: bool) -> ActorPrincipal {
    let id = Uuid::now_v7();
    let user = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdbyactorid,email,name) VALUES($1,$2,$3,$4,'Script HTTP')").bind(user).bind(id).bind(SYSTEM_ACTOR_ID).bind(format!("{user}@example.test")).execute(db).await.unwrap();
    if admin {
        sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
            .bind(id)
            .bind(ADMIN_ROLE_ID)
            .execute(db)
            .await
            .unwrap();
    }
    ActorPrincipal {
        subject_id: user,
        actor_id: ActorId::new(id),
        name: "Script HTTP".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: if admin { vec!["Admin".into()] } else { vec![] },
    }
}
async fn request(
    app: &Router,
    method: Method,
    path: &str,
    actor: Option<ActorPrincipal>,
    body: Option<Value>,
) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(path);
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    if let Some(actor) = actor {
        request = request.extension(actor);
    }
    app.clone()
        .oneshot(
            request
                .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                .unwrap(),
        )
        .await
        .unwrap()
}
async fn body(response: axum::response::Response) -> Value {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|error| panic!("{status}: {error}: {}", String::from_utf8_lossy(&bytes)))
}
