#[path = "support/tag_filters.rs"]
mod tag_filters;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use chrono::{Duration, Utc};
use citadel_adapters::{
    persistence::postgres::{
        bindings::PostgresBindingRepository,
        git::repositories::{
            PostgresGitRepositoryExecutionPersistence, PostgresGitRepositoryPersistence,
        },
        identity::authentication::store::{PostgresIdentityStore, StaticEntitlementService},
        scripts::PostgresScriptRepository,
    },
    security::identity::{
        crypto::{
            AesGcmSecretProtector, Argon2PasswordHasher, JwtSessionTokenCodec,
            OpaqueServiceAccountTokenCodec,
        },
        script_token::IdentityScriptRunTokenIssuer,
    },
};
use citadel_bindings::SecretService;
use citadel_database::MigrationRunner;
use citadel_git::{GitCli, GitRepositoryExecutionService};
use citadel_identity::{
    ADMIN_ROLE_ID, ActorPrincipal, AuthenticatedPrincipalType, IdentityService,
    NoopServiceAccountLastUsedTracker, SYSTEM_ACTOR_ID, SystemClock,
};
use citadel_primitives::{ActorId, PermissionLevel, ResourceType};
use citadel_scripts::{ScriptRepository, ScriptRuntimeConfig, ScriptService};
use citadel_server::api::routes::{
    bindings, credentials as credentials_http,
    credentials::CredentialsHttpState,
    git_repositories as git_repositories_http,
    git_repositories::{GitCatalogHttpState, GitRepositoriesHttpState},
    registries, scripts as script_http,
    scripts::ScriptHttpState,
    tags, webhooks as webhooks_http,
    webhooks::WebhooksHttpState,
};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

#[path = "resources_http/tag_visibility.rs"]
mod tag_visibility;

#[path = "resources_http/workload_tags.rs"]
mod workload_tags;

#[tokio::test]
#[ignore = "requires CITADEL_METADATA_DATABASE_URL"]
async fn metadata_endpoints_enforce_authorization_and_persist_complete_lifecycles() {
    let database_url = std::env::var("CITADEL_METADATA_DATABASE_URL")
        .expect("CITADEL_METADATA_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let identity = Arc::new(IdentityService::new(
        Arc::new(PostgresIdentityStore::new(pool.clone())),
        Arc::new(citadel_identity::CredentialWork::new(Arc::new(
            Argon2PasswordHasher::default(),
        ))),
        Arc::new(
            JwtSessionTokenCodec::new(&[23_u8; 32], "fixture".into(), "fixture".into()).unwrap(),
        ),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        Duration::minutes(15),
        Duration::days(30),
    ));
    let secret_protector = Arc::new(AesGcmSecretProtector::new(&[29_u8; 32]).unwrap());
    let resources = Arc::new(
        SecretService::new(
            Arc::new(PostgresBindingRepository::new(pool.clone())),
            secret_protector.clone(),
        )
        .with_secret_provider_tester(Arc::new(
            citadel_adapters::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver::new(
                pool.clone(),
                secret_protector.clone(),
            )
            .unwrap(),
        )),
    );
    let credentials = Arc::new(citadel_credentials::CredentialService::new(
        Arc::new(
            citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository::new(
                pool.clone(),
            ),
        ),
        secret_protector.clone(),
    ));
    let git_cache = std::env::temp_dir().join(format!("citadel-execution-{}", Uuid::now_v7()));
    let git_repositories = Arc::new(
        PostgresGitRepositoryPersistence::new(pool.clone())
            .with_protector(secret_protector.clone()),
    );
    let git_execution = Arc::new(GitRepositoryExecutionService::new(
        Arc::new(
            PostgresGitRepositoryExecutionPersistence::new(pool.clone())
                .with_protector(secret_protector.clone()),
        ),
        Arc::clone(&credentials),
        Arc::new(GitCli::new(
            std::sync::Arc::new(citadel_processes::SystemProcess),
            std::sync::Arc::new(
                citadel_adapters::filesystem::git_workspace::LocalGitWorkspace::new(
                    citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
                ),
            ),
            std::time::Duration::from_secs(5),
        )),
        git_cache.clone(),
        std::time::Duration::from_secs(60),
    ));
    let cancellation = tokio_util::sync::CancellationToken::new();
    let script_shutdown = tokio_util::sync::CancellationToken::new();
    let script_tasks = citadel_runtime::DynamicTasks::new(script_shutdown.clone());

    let scripts = Arc::new(ScriptService::new(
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
        Arc::new(PostgresScriptRepository::new(pool.clone())),
        Arc::new(IdentityScriptRunTokenIssuer::new(Arc::clone(&identity))),
        ScriptRuntimeConfig {
            deno_path: "deno".into(),
            work_root: std::env::temp_dir()
                .join(format!("citadel-scripts-http-{}", Uuid::now_v7())),
            internal_base_url: "http://127.0.0.1:8000".to_owned(),
            maximum_log_bytes: 64 * 1024,
            stale_after: std::time::Duration::from_secs(60),
        },
    ));
    let tag_hub = citadel_server::realtime::RealtimeHub::new(32, Arc::default());
    let app = tags::router(tags::TagsHttpState {
        identity: Arc::clone(&identity),
        tags: Arc::new(
            citadel_adapters::persistence::postgres::tags::PostgresTagRepository::new(pool.clone()),
        ),
        realtime: Some(tag_hub.clone()),
    })
    .merge(registries::router(registries::RegistriesHttpState {
        registry_connections: Arc::new(
            citadel_adapters::connectors::registries::browser::RegistryBrowser::with_endpoints(
                "http://127.0.0.1:1",
                "http://127.0.0.1:1",
            )
            .unwrap(),
        ),
        identity: Arc::clone(&identity),
        registries: Arc::new(
            citadel_adapters::persistence::postgres::registries::PostgresRegistryRepository::new(
                pool.clone(),
            ),
        ),
        realtime: None,
    }))
    .merge(bindings::router(bindings::BindingsHttpState {
        identity: Arc::clone(&identity),
        secrets: Arc::clone(&resources),
        realtime: None,
    }))
    .merge(git_repositories_http::catalog_router(GitCatalogHttpState {
        identity: Arc::clone(&identity),
        git_repositories: git_repositories.clone(),
        realtime: None,
    }))
    .merge(credentials_http::router(CredentialsHttpState {
        git: git_execution.clone(),
        registries: Arc::new(
            citadel_adapters::persistence::postgres::registries::PostgresRegistryRepository::new(
                pool.clone(),
            ),
        ),
        checker: Arc::new(
            citadel_adapters::connectors::registries::browser::RegistryBrowser::with_endpoints(
                "http://127.0.0.1:1",
                "http://127.0.0.1:1",
            )
            .unwrap()
            .with_credentials(credentials.clone()),
        ),
        cancellation: cancellation.clone(),
        identity: Arc::clone(&identity),
        credentials,
        realtime: None,
    }))
    .merge(git_repositories_http::router(GitRepositoriesHttpState {
        identity: Arc::clone(&identity),
        repository: git_repositories,
        execution: Arc::clone(&git_execution),
        cancellation,
    }))
    .merge(webhooks_http::router(WebhooksHttpState {
        git: Arc::clone(&git_execution),
        scripts: Arc::clone(&scripts),
        backups: None,
        builds: None,
        stacks: None,
        services: None,
        audit: None,
        alerts: None,
    }))
    .merge(script_http::router(ScriptHttpState {
        identity: identity.clone(),
        scripts,
    }));
    assert_eq!(
        request(&app, Method::GET, "/api/v1/tags", None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let administrator_actor_id = Uuid::now_v7();
    let administrator_user_id = Uuid::now_v7();
    let administrator_name = format!("metadata-admin-{}", administrator_user_id.simple());
    let mut transaction = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO actors (id, isenabled, type) VALUES ($1, TRUE, 'User')")
        .bind(administrator_actor_id)
        .execute(&mut *transaction)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users (id, actorid, createdat, createdbyactorid, email, name) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(administrator_user_id)
        .bind(administrator_actor_id)
        .bind(Utc::now())
        .bind(SYSTEM_ACTOR_ID)
        .bind(format!("{administrator_name}@example.test"))
        .bind(&administrator_name)
        .execute(&mut *transaction)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorroles (actorid, roleid) VALUES ($1, $2)")
        .bind(administrator_actor_id)
        .bind(ADMIN_ROLE_ID)
        .execute(&mut *transaction)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    let administrator = ActorPrincipal {
        subject_id: administrator_user_id,
        actor_id: ActorId::new(administrator_actor_id),
        name: administrator_name,
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec!["Admin".into()],
    };
    let suffix = Uuid::now_v7().simple().to_string();

    // Port ScriptTags_ShouldCreateFilterByTagNameAndReplace.
    let mut action_tags = Vec::new();
    for color in ["blue", "green"] {
        let response = request(
            &app,
            Method::POST,
            "/api/v1/tags",
            Some(administrator.clone()),
            Some(json!({"name":format!("scripts-{color}-{suffix}"),"color":"#3366FF"})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        action_tags.push(response_json(response).await);
    }

    workload_tags::verify(&app, &pool, &administrator, &action_tags).await;

    let script_response = request(
        &app,
        Method::POST,
        "/api/v1/scripts",
        Some(administrator.clone()),
        Some(json!({
            "name":format!("execution-action-{suffix}"),
            "description":"integration action",
            "code":"console.log(args);",
            "defaultArgsJson":"{}",
            "enabled":true,
            "scheduleEnabled":false,
            "scheduleCron":null,
            "scheduleTimeZone":"UTC",
            "webhook":null,
            "timeoutSeconds":30,
            "alertOnFailure":true,
            "runAsActorId":administrator_actor_id,
            "tagIds":[action_tags[0]["id"]]
        })),
    )
    .await;
    assert_eq!(script_response.status(), StatusCode::OK);
    let script = response_json(script_response).await;
    let script_id = script["id"].as_str().unwrap();
    let script_uuid = Uuid::parse_str(script_id).unwrap();
    assert_eq!(script["tags"][0]["id"], action_tags[0]["id"]);
    assert_eq!(script["capabilities"]["canExecute"], true);
    assert!(script["latestRun"].is_null());
    let duplicate_path = format!("/api/v1/scripts/{script_id}/duplicate-draft");
    assert_eq!(
        request(&app, Method::GET, &duplicate_path, None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let response = request(
        &app,
        Method::GET,
        &duplicate_path,
        Some(administrator.clone()),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let draft_response = response_json(response).await;
    let mut draft = draft_response["draft"].clone();
    assert_eq!(draft["duplicateSourceId"], script_id);
    assert_eq!(draft["enabled"], false);
    assert_eq!(draft["scheduleEnabled"], false);
    assert!(draft["webhook"].is_null());
    assert!(draft["runAsActorId"].is_null());
    let mut forged = draft.clone();
    forged["enabled"] = json!(true);
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/scripts",
            Some(administrator.clone()),
            Some(forged)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    draft["name"] = json!(format!("copy-{suffix}"));
    let response = request(
        &app,
        Method::POST,
        "/api/v1/scripts",
        Some(administrator.clone()),
        Some(draft),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let copied = response_json(response).await;
    assert_eq!(copied["enabled"], false);
    assert_eq!(copied["runAsActorId"], administrator_actor_id.to_string());
    assert!(copied["latestRun"].is_null());
    assert_ne!(copied["id"], script_id);
    assert_eq!(
        request(
            &app,
            Method::DELETE,
            &format!("/api/v1/scripts/{}", copied["id"].as_str().unwrap()),
            Some(administrator.clone()),
            None
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    // Paid triggers cannot be enabled by an
    // unlicensed administrator; ordinary manual Actions remain available.
    assert_eq!(
        request(
            &app,
            Method::PATCH,
            &format!("/api/v1/scripts/{script_id}"),
            Some(administrator.clone()),
            Some(
                json!({"scheduleEnabled":true,"scheduleCron":"* * * * *","scheduleTimeZone":"UTC"})
            )
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let schedule: bool = sqlx::query_scalar("SELECT scheduleenabled FROM scripts WHERE id=$1")
        .bind(script_uuid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!schedule);
    tag_filters::verify(
        &app,
        &pool,
        citadel_tags::TaggableResourceType::Script,
        script_uuid,
    )
    .await;
    for (index, expected) in [(0, 1), (1, 0)] {
        let response = request(
            &app,
            Method::GET,
            &format!(
                "/api/v1/scripts?tags={}",
                action_tags[index]["name"].as_str().unwrap()
            ),
            Some(administrator.clone()),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response_json(response).await["scripts"]
                .as_array()
                .unwrap()
                .len(),
            expected
        );
    }
    let tags_path = format!("/api/v1/scripts/{script_id}/tags");
    let response = request(
        &app,
        Method::PUT,
        &tags_path,
        Some(administrator.clone()),
        Some(json!({"tagIds":[action_tags[1]["id"]]})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response_json(response).await["tags"][0]["id"],
        action_tags[1]["id"]
    );
    let response = request(
        &app,
        Method::PUT,
        &tags_path,
        Some(administrator.clone()),
        Some(json!({"tagIds":[Uuid::now_v7()]})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = request(
        &app,
        Method::GET,
        &tags_path,
        Some(administrator.clone()),
        None,
    )
    .await;
    assert_eq!(
        response_json(response).await["tags"][0]["id"],
        action_tags[1]["id"]
    );
    let metadata_response = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/scripts/{script_id}/_metadata"),
        Some(administrator.clone()),
        Some(json!({"description":"metadata only"})),
    )
    .await;
    assert_eq!(metadata_response.status(), StatusCode::OK);
    assert_eq!(
        response_json(metadata_response).await["description"],
        "metadata only"
    );
    let activity_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1")
            .bind(script_uuid)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        activity_count, 1,
        "metadata must not add a configuration activity"
    );
    let renamed = request(
        &app,
        Method::POST,
        "/api/v1/scripts/rename",
        Some(administrator.clone()),
        Some(json!({"id":script_id,"name":format!("execution-renamed-{suffix}")})),
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let updated = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/scripts/{script_id}"),
        Some(administrator.clone()),
        Some(json!({"description":null,"timeoutSeconds":45})),
    )
    .await;
    assert_eq!(updated.status(), StatusCode::OK);
    let updated = response_json(updated).await;
    assert_eq!(updated["timeoutSeconds"], 45);
    assert!(updated["description"].is_null());
    let unsupported_update = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/scripts/{script_id}"),
        Some(administrator.clone()),
        Some(json!({"name":"bypass-rename"})),
    )
    .await;
    assert_eq!(unsupported_update.status(), StatusCode::BAD_REQUEST);
    // Keep this fixture's run queued for the cancellation endpoint. Actual HTTP
    // execution/progress is covered with real Deno by script_http_execution.
    let queued = PostgresScriptRepository::new(pool.clone())
        .enqueue(
            administrator.actor_id,
            script_uuid,
            "Manual",
            &json!({"mode":"manual"}),
            None,
        )
        .await
        .unwrap();
    let run_id = queued.id.to_string();
    let persisted_run = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/scripts/{script_id}/runs/{run_id}"),
            Some(administrator.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(persisted_run["argsJson"], "{\"mode\":\"manual\"}");
    assert_eq!(
        request(
            &app,
            Method::POST,
            &format!("/api/v1/scripts/{script_id}/runs/{run_id}/cancel"),
            Some(administrator.clone()),
            None,
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let deleted = request(
        &app,
        Method::DELETE,
        &format!("/api/v1/scripts/{script_id}"),
        Some(administrator.clone()),
        None,
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    let events: Vec<(String, Value)> = sqlx::query_as(
        "SELECT eventtype,info::jsonb FROM activityevents WHERE resourceid=$1 ORDER BY createdat,id",
    )
    .bind(script_uuid)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        events
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        [
            "ScriptCreated",
            "ScriptRenamed",
            "ScriptUpdated",
            "ScriptRunQueued",
            "ScriptRunCancelled",
            "ScriptDeleted"
        ]
    );
    assert_eq!(
        events[1].1["NewName"],
        format!("execution-renamed-{suffix}")
    );
    assert_eq!(events[2].1["NewScript"]["TimeoutSeconds"], 45);
    assert_eq!(events[4].1["RunId"], run_id);
    let malformed = request_raw(
        &app,
        Method::POST,
        "/api/v1/tags",
        Some(administrator.clone()),
        "{".into(),
    )
    .await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        malformed
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/problem+json")
    );

    let (credential_id,basic_credential_id)=Box::pin(async {
    let input=json!({"name":format!("token-{suffix}"),"method":"Token","destination":"https://git.example.test","material":{"secret":"execution-secret-token"}});
    let credential=response_json(request(&app,Method::POST,"/api/v1/credentials",Some(administrator.clone()),Some(input.clone())).await).await;
    let credential_id=credential["id"].as_str().unwrap();
    let path=format!("/api/v1/credentials/{credential_id}");
    assert_eq!(credential["method"],"Token");
    assert_eq!(credential["rowVersion"],1);
    assert!(credential.get("material").is_none());
    let basic_credential=response_json(request(&app,Method::POST,"/api/v1/credentials",Some(administrator.clone()),Some(json!({"name":format!("basic-{suffix}"),"method":"Basic","destination":"https://git.example.test","material":{"username":"operator","secret":"execution-secret-password"}}))).await).await;
    let basic_credential_id=basic_credential["id"].as_str().unwrap();
    for invalid in [json!({"method":"Token","destination":"ssh://git.example.test","material":{"secret":"fixture"}}),json!({"method":"Basic","destination":"https://git.example.test","material":{"secret":"fixture"}}),json!({"method":"SshKey","destination":"ssh://git.example.test","material":{"username":"git","secret":"ENCRYPTED"}})]{
        let mut payload=invalid;
        payload["name"]=json!(format!("invalid-{suffix}"));
        assert_eq!(request(&app,Method::POST,"/api/v1/credentials",Some(administrator.clone()),Some(payload)).await.status(),StatusCode::BAD_REQUEST);
    }
    assert_eq!(request(&app,Method::POST,"/api/v1/credentials",Some(administrator.clone()),Some(input)).await.status(),StatusCode::CONFLICT);
    let sealed="SELECT protectedconfiguration FROM credentials WHERE id=$1";
    let key=Uuid::parse_str(credential_id).unwrap();
    let original:String=sqlx::query_scalar(sealed).bind(key).fetch_one(&pool).await.unwrap();
    assert!(!original.contains("execution-secret-token"));
    let cfg=response_json(request(&app,Method::GET,&format!("{path}/_cfg"),Some(administrator.clone()),None).await).await;
    assert_eq!(cfg["configured"],true);
    assert!(!cfg.to_string().contains("execution-secret-token"));
    assert!(cfg.get("material").is_none());
    let renamed=response_json(request(&app,Method::PATCH,&path,Some(administrator.clone()),Some(json!({"rowVersion":1,"name":format!("renamed-{suffix}")}))).await).await;
    assert_eq!(renamed["materialRevision"],1);
    assert_eq!(renamed["rowVersion"],2);
    assert_eq!(original,sqlx::query_scalar::<_,String>(sealed).bind(key).fetch_one(&pool).await.unwrap());
    let replace=format!("{path}/replace");
    let payload=json!({"rowVersion":2,"material":{"secret":"rotated-private-token"}});
    let rotated=response_json(request(&app,Method::POST,&replace,Some(administrator.clone()),Some(payload.clone())).await).await;
    assert_eq!(rotated["materialRevision"],2);
    assert!(!rotated.to_string().contains("rotated-private-token"));
    assert_ne!(original,sqlx::query_scalar::<_,String>(sealed).bind(key).fetch_one(&pool).await.unwrap());
    assert_eq!(request(&app,Method::POST,&replace,Some(administrator.clone()),Some(payload)).await.status(),StatusCode::CONFLICT);
    let missing=Uuid::now_v7();
    assert_eq!(request(&app,Method::GET,&format!("/api/v1/credentials/{missing}"),Some(administrator.clone()),None).await.status(),StatusCode::NOT_FOUND);
    assert_eq!(request(&app,Method::DELETE,"/api/v1/credentials",Some(administrator.clone()),Some(json!({"ids":[missing]}))).await.status(),StatusCode::NOT_FOUND);
    (credential_id.to_owned(),basic_credential_id.to_owned())
    }).await;
    let (credential_id, basic_credential_id) =
        (credential_id.as_str(), basic_credential_id.as_str());
    let tag_response = request(
        &app,
        Method::POST,
        "/api/v1/tags",
        Some(administrator.clone()),
        Some(json!({"name":format!("http-{suffix}"),"color":"#334455"})),
    )
    .await;
    assert_eq!(tag_response.status(), StatusCode::OK);
    let tag = response_json(tag_response).await;
    let tag_id = tag["id"].as_str().unwrap();

    let registry_response = request(
        &app,
        Method::POST,
        "/api/v1/registries",
        Some(administrator.clone()),
        Some(json!({
            "name":format!("registry-{suffix}"),
            "registryHost":"registry.example.test",
            "status":"Active",
            "configuration":{"$type":"Custom"},"authentication":{"kind":"Anonymous"},
            "tagIds":[tag_id]
        })),
    )
    .await;
    assert_eq!(registry_response.status(), StatusCode::OK);
    let registry = response_json(registry_response).await;
    let registry_id = registry["id"].as_str().unwrap();
    assert!(registry.get("configuration").is_none());

    let repository_response = request(
        &app,
        Method::POST,
        "/api/v1/gitRepositories",
        Some(administrator.clone()),
        Some(json!({
            "name":format!("repository-{suffix}"),
            "url":"https://git.example.test/team/repository.git",
            "defaultBranch":"main",
            "authentication":{"kind":"Credential","credentialId":credential_id},
            "syncMode":"Manual",
            "webhook":{
                "enabled":true,
                "provider":"Generic",
                "authScheme":"BearerToken",
                "secret":"execution-shared-secret",
                "branchFilter":"main"
            },
            "tagIds":[tag_id]
        })),
    )
    .await;
    assert_eq!(repository_response.status(), StatusCode::OK);
    let repository = response_json(repository_response).await;
    let repository_id = repository["id"].as_str().unwrap();
    let refs = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/gitRepositories/{repository_id}/refs"),
            Some(administrator.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(refs["refs"][0]["branch"], "main");
    assert_eq!(refs["refs"][0]["status"], "Pending");

    let actor_id = Uuid::now_v7();
    sqlx::query("INSERT INTO actors (id, isenabled, type) VALUES ($1, TRUE, 'User')")
        .bind(actor_id)
        .execute(&pool)
        .await
        .unwrap();
    for (resource_type, resource_id, permission) in [
        (
            ResourceType::Tag,
            Uuid::parse_str(tag_id).unwrap(),
            PermissionLevel::Write,
        ),
        (
            ResourceType::Registry,
            Uuid::parse_str(registry_id).unwrap(),
            PermissionLevel::Execute,
        ),
        (
            ResourceType::GitRepository,
            Uuid::parse_str(repository_id).unwrap(),
            PermissionLevel::Execute,
        ),
        (
            ResourceType::Credential,
            Uuid::parse_str(credential_id).unwrap(),
            PermissionLevel::Read,
        ),
        (
            ResourceType::Credential,
            Uuid::parse_str(basic_credential_id).unwrap(),
            PermissionLevel::Write,
        ),
    ] {
        sqlx::query(
            "INSERT INTO resourceaccesses (id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES ($1,$2,$3,$4,$5,0)",
        )
        .bind(Uuid::now_v7())
        .bind(actor_id)
        .bind(permission as i32)
        .bind(resource_id)
        .bind(resource_type as i32)
        .execute(&pool)
        .await
        .unwrap();
    }
    let resource_actor = ActorPrincipal {
        subject_id: actor_id,
        actor_id: ActorId::new(actor_id),
        name: "resource operator".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: Vec::new(),
    };

    let sync_response = request(
        &app,
        Method::POST,
        &format!("/api/v1/gitRepositories/{repository_id}/sync?branch=main"),
        Some(resource_actor.clone()),
        None,
    )
    .await;
    assert_eq!(sync_response.status(), StatusCode::OK);
    let queued: (String, String) =
        sqlx::query_as("SELECT status,controlstate FROM gitrepositories WHERE id=$1")
            .bind(Uuid::parse_str(repository_id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(queued, ("Pending".to_owned(), "Queued".to_owned()));

    let webhook_response = request_with_header(
        &app,
        Method::POST,
        &format!("/listener/generic/repo/{repository_id}/pull"),
        "authorization",
        "Bearer execution-shared-secret",
        Some(json!({})),
    )
    .await;
    assert_eq!(webhook_response.status(), StatusCode::ACCEPTED);
    let repository_uuid = Uuid::parse_str(repository_id).unwrap();
    let version_before: i64 =
        sqlx::query_scalar("SELECT rowversion FROM gitrepositories WHERE id=$1")
            .bind(repository_uuid)
            .fetch_one(&pool)
            .await
            .unwrap();
    for payload in [
        json!({"branch":"unrelated"}),
        json!({"repository":"https://example.test/not-this-repository.git"}),
    ] {
        let ignored = request_with_header(
            &app,
            Method::POST,
            &format!("/listener/generic/repo/{repository_id}/pull"),
            "authorization",
            "Bearer execution-shared-secret",
            Some(payload),
        )
        .await;
        assert_eq!(ignored.status(), StatusCode::ACCEPTED);
        assert_eq!(response_json(ignored).await["status"], "noop");
        let version: i64 = sqlx::query_scalar("SELECT rowversion FROM gitrepositories WHERE id=$1")
            .bind(repository_uuid)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            version, version_before,
            "ignored delivery cannot enqueue or change repository state"
        );
    }
    assert_eq!(
        request(
            &app,
            Method::POST,
            &format!("/listener/generic/repo/{repository_id}/pull"),
            None,
            Some(json!({})),
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );

    let listed_tags = response_json(
        request(
            &app,
            Method::GET,
            "/api/v1/tags",
            Some(resource_actor.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(listed_tags["tags"].as_array().unwrap().len(), 1);
    let listed_registries = response_json(
        request(
            &app,
            Method::GET,
            "/api/v1/registries?includeDisabled=true",
            Some(resource_actor.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(listed_registries["registries"].as_array().unwrap().len(), 1);
    assert_eq!(
        listed_registries["registries"][0]["capabilities"]["canExecute"],
        true
    );
    Box::pin(tag_visibility::verify(
        &app,
        &pool,
        &resource_actor,
        &administrator,
        &tag,
        action_tags[0]["name"].as_str().unwrap(),
        (registry_id, repository_id),
    ))
    .await;
    let cold_queries = resource_permission_queries();
    let listed_credentials = response_json(
        request(
            &app,
            Method::GET,
            "/api/v1/credentials",
            Some(resource_actor.clone()),
            None,
        )
        .await,
    )
    .await;
    let visible_credentials = listed_credentials["credentials"].as_array().unwrap();
    assert_eq!(resource_permission_queries() - cold_queries, 1);
    assert_eq!(visible_credentials.len(), 2);
    for (id, can_write) in [(credential_id, false), (basic_credential_id, true)] {
        let account = visible_credentials
            .iter()
            .find(|row| row["id"] == id)
            .unwrap();
        assert_eq!(account["capabilities"]["canRead"], true);
        assert_eq!(account["capabilities"]["canWrite"], can_write);
        assert!(account.get("configuration").is_none());
    }
    let reader_config = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/credentials/{credential_id}/_cfg"),
            Some(resource_actor.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(reader_config["configured"], true);
    assert!(reader_config.get("material").is_none());
    assert_eq!(reader_config["canUse"], false);
    assert_eq!(reader_config["canReplace"], false);
    Box::pin(async {
        let uses=response_json(request(&app, Method::GET,&format!("/api/v1/credentials/{credential_id}/usage"),Some(resource_actor.clone()),None).await).await;
        assert_eq!(uses[0]["id"],repository_id);
        assert_eq!(uses[0]["canWrite"],true);
        for (route,payload) in [
            ("replace",json!({"rowVersion":1,"material":{"username":"operator","secret":"forbidden-material"}})),
            ("test",json!({"targetId":repository_id})),
        ] {
            let response=request(&app,Method::POST,&format!("/api/v1/credentials/{basic_credential_id}/{route}"),Some(resource_actor.clone()),Some(payload)).await;
            assert_eq!(response.status(),StatusCode::FORBIDDEN);
        }
    }).await;
    assert!(reader_config["configuration"].get("token").is_none());
    assert!(reader_config["configuration"].get("password").is_none());
    assert!(reader_config["configuration"].get("privateKey").is_none());

    assert_eq!(
        request(
            &app,
            Method::PATCH,
            &format!("/api/v1/registries/{registry_id}"),
            Some(resource_actor.clone()),
            Some(json!({"description":"resource-scoped update"})),
        )
        .await
        .status(),
        StatusCode::OK
    );
    let repository_detail = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/gitRepositories/{repository_id}"),
            Some(resource_actor.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        repository_detail["latestActivityView"]["eventType"],
        "GitRepoCreated"
    );

    Box::pin(async {
    let binding_response = request(
        &app,
        Method::POST,
        "/api/v1/resourceBindings/global",
        Some(administrator.clone()),
        Some(json!({"name":format!("REGION_{suffix}").to_uppercase(),"source":{"kind":"Variable","value":"eu-west"}})),
    )
    .await;
    assert_eq!(binding_response.status(), StatusCode::OK);
    let binding = response_json(binding_response).await;
    assert!(
        binding["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |entry| entry["name"] == format!("REGION_{suffix}").to_uppercase()
                    && entry["value"] == "eu-west"
            )
    );

    let internal_secret_response = request(
        &app,
        Method::POST,
        "/api/v1/resourceBindings/secrets",
        Some(administrator.clone()),
        Some(json!({"name":format!("INTERNAL_{suffix}").to_uppercase(),"value":"protected-value"})),
    )
    .await;
    assert_eq!(internal_secret_response.status(), StatusCode::OK);
    let internal_secret = response_json(internal_secret_response).await;
    let internal_secret_id = internal_secret["id"].as_str().unwrap();
    Box::pin(check_value_replacement(&app, &administrator, &internal_secret, &pool, secret_protector.as_ref())).await;

    let provider_response = request(
        &app,
        Method::POST,
        "/api/v1/credentials",
        Some(administrator.clone()),
        Some(json!({
            "name":format!("provider-{suffix}"),
            "method":"VaultKvV2","destination":"https://vault.example.test/",
            "mountPath":"/secret/",
            "material":{"secret":"provider-token"}
        })),
    )
    .await;
    assert_eq!(provider_response.status(), StatusCode::OK);
    let provider = response_json(provider_response).await;
    let provider_id = provider["id"].as_str().unwrap();
    Box::pin(check_script_credentials(&app,&pool,identity.clone(),administrator.actor_id,credential_id,provider_id)).await;
    for uri in [
        "/api/v1/credentials/secret-provider/test",
        "/api/v1/resourceBindings/secrets/external/test",
    ] {
        assert_eq!(
            request(&app, Method::POST, uri, None, Some(json!({})))
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(
                &app,
                Method::POST,
                uri,
                Some(resource_actor.clone()),
                Some(if uri.contains("/credentials/"){json!({"kind":"Stored","credentialId":provider_id})}else{json!({"method":"VaultKvV2","credentialId":provider_id,"externalPath":"a","externalKey":"b"})})
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            request(
                &app,
                Method::POST,
                uri,
                Some(administrator.clone()),
                Some(json!({}))
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let no_token = request(
        &app,
        Method::POST,
        "/api/v1/credentials/secret-provider/test",
        Some(administrator.clone()),
        Some(json!({"kind":"New","scope":{"method":"VaultKvV2","destination":"https://vault.example.test","mountPath":"secret"}})),
    )
    .await;
    assert_eq!(no_token.status(), StatusCode::BAD_REQUEST);
    let missing_provider = request(
        &app,
        Method::POST,
        "/api/v1/resourceBindings/secrets/external/test",
        Some(administrator.clone()),
        Some(
            json!({"method":"VaultKvV2","credentialId":Uuid::now_v7(),"externalPath":"apps/test","externalKey":"token"}),
        ),
    )
    .await;
    assert_eq!(missing_provider.status(), StatusCode::NOT_FOUND);
    assert_eq!(provider["destination"], "https://vault.example.test");
    assert!(provider.get("token").is_none());

    let provider_patch = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/credentials/{provider_id}"),
        Some(administrator.clone()),
        Some(json!({"name":format!("provider-updated-{suffix}"),"rowVersion":1})),
    )
    .await;
    assert_eq!(provider_patch.status(), StatusCode::OK);
    let provider = response_json(provider_patch).await;
    assert_eq!(provider["mountPath"], "secret");

    let external_secret_response = request(
        &app,
        Method::POST,
        "/api/v1/resourceBindings/secrets/external",
        Some(administrator.clone()),
        Some(json!({
            "name":format!("EXTERNAL_{suffix}").to_uppercase(),
            "reference":{"method":"VaultKvV2","credentialId":provider_id,
            "externalPath":"services/citadel",
            "externalKey":"token",
            "externalVersion":3}
        })),
    )
    .await;
    assert_eq!(external_secret_response.status(), StatusCode::OK);
    let external_secret = response_json(external_secret_response).await;
    let external_secret_id = external_secret["id"].as_str().unwrap();
    for source in [
        json!({"kind":"Existing","secretId":external_secret_id,"externalPath":"different"}),
        json!({"kind":"Encrypted","value":"sentinel","credentialId":provider_id}),
        json!({"kind":"Unknown","value":"sentinel"}),
    ]{
        let bad=request(&app,Method::POST,"/api/v1/resourceBindings/global",Some(administrator.clone()),Some(json!({"name":"INVALID_SOURCE","source":source}))).await;
        assert_eq!(bad.status(),StatusCode::BAD_REQUEST);
        assert!(!response_json(bad).await.to_string().contains("sentinel"));
    }
    let substituted=request(&app,Method::POST,"/api/v1/resourceBindings/secrets/external/test",Some(administrator.clone()),Some(json!({"secretId":external_secret_id,"externalPath":"changed"}))).await;
    assert_eq!(substituted.status(),StatusCode::BAD_REQUEST);
    let null_reference = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/resourceBindings/secrets/external/{external_secret_id}"),
        Some(administrator.clone()),
        Some(json!({
            "reference": null,
            "confirmImpact": true,
            "expected": external_secret["revision"]
        })),
    ).await;
    assert_eq!(null_reference.status(), StatusCode::BAD_REQUEST);
    let unconfirmed=request(&app,Method::PATCH,&format!("/api/v1/resourceBindings/secrets/external/{external_secret_id}"),Some(administrator.clone()),Some(json!({"confirmImpact":false,"reference":{"method":"VaultKvV2","credentialId":provider_id,"externalPath":"services/citadel","externalKey":"different","externalVersion":3},"expected":external_secret["revision"]}))).await;
    assert_eq!(unconfirmed.status(),StatusCode::CONFLICT);
    Box::pin(check_build_usage(&pool, administrator.actor_id, repository_uuid, internal_secret_id)).await;
    Box::pin(check_backup_secret_guards(&app, &pool, &administrator, internal_secret_id, &external_secret, &provider)).await;
    let external_secret_patch = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/resourceBindings/secrets/external/{external_secret_id}"),
        Some(administrator.clone()),
        Some(json!({"reference":{"method":"VaultKvV2","credentialId":provider_id,"externalPath":"services/citadel","externalKey":"rotated-token","externalVersion":3},"confirmImpact":true,"expected":external_secret["revision"]})),
    )
    .await;
    assert_eq!(external_secret_patch.status(), StatusCode::OK);
    let external_secret = response_json(external_secret_patch).await;
    assert_eq!(external_secret["externalKey"], "rotated-token");
    assert_eq!(external_secret["externalVersion"], 3);

    let secret_binding_response = request(
        &app,
        Method::POST,
        "/api/v1/resourceBindings/global",
        Some(administrator.clone()),
        Some(json!({
            "name":"EXTERNAL_TOKEN",
            "source":{"kind":"Existing","secretId":external_secret_id}
        })),
    )
    .await;
    assert_eq!(secret_binding_response.status(), StatusCode::OK);
    let secret_bindings = response_json(secret_binding_response).await;
    Box::pin(check_global_binding_roles(&app, &pool, &resource_actor, provider_id, external_secret_id)).await;
    let secret_binding_id = secret_bindings["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["secretId"] == external_secret_id)
        .and_then(|entry| entry["id"].as_str())
        .unwrap()
        .to_owned();

    Box::pin(check_binding_usage(&app, &pool, &secret_binding_id, external_secret_id)).await;
    let mut changes = tag_hub.subscribe();
    let tagged = request(
        &app,
        Method::PUT,
        &format!("/api/v1/credentials/{provider_id}/tags"),
        Some(administrator.clone()),
        Some(json!({"tagIds":[tag_id]})),
    ).await;
    assert_eq!(tagged.status(), StatusCode::OK);
    assert_eq!(changes.try_recv().unwrap().resource_type(), "Credential");
    assert!(changes.is_empty());

    let secret_list = response_json(
        request(
            &app,
            Method::GET,
            "/api/v1/resourceBindings/secrets",
            Some(administrator.clone()),
            None,
        )
        .await,
    )
    .await;
    assert!(
        secret_list["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|secret| secret["id"] == external_secret_id && secret["revision"] == external_secret["revision"])
    );

    assert_eq!(
        request(
            &app,
            Method::DELETE,
            &format!("/api/v1/resourceBindings/global/{secret_binding_id}"),
            Some(administrator.clone()),
            Some(json!({"expected":secret_bindings["entries"].as_array().unwrap().iter().find(|e|e["id"]==secret_binding_id).unwrap()["revision"]})),
        )
        .await
        .status(),
        StatusCode::OK
    );

    assert_eq!(
        request(
            &app,
            Method::DELETE,
            &format!("/api/v1/resourceBindings/secrets/{external_secret_id}"),
            Some(administrator.clone()),
            None,
        )
        .await
        .status(),
        StatusCode::NO_CONTENT,
        "a standalone secret remains available after unbinding"
    );
    assert_eq!(
        request(
            &app,
            Method::DELETE,
            &format!("/api/v1/resourceBindings/secrets/{internal_secret_id}"),
            Some(administrator.clone()),
            None,
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(
            &app,
            Method::DELETE,
            "/api/v1/credentials",
            Some(administrator.clone()),
            Some(json!({"ids":[credential_id,basic_credential_id]})),
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(
            &app,
            Method::DELETE,
            "/api/v1/credentials",
            Some(administrator.clone()),
            Some(json!({"ids":[provider_id]})),
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );

    }).await;
    assert_eq!(
        request(
            &app,
            Method::DELETE,
            "/api/v1/registries",
            Some(resource_actor.clone()),
            Some(json!({"ids":[registry_id]})),
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(
            &app,
            Method::DELETE,
            "/api/v1/gitRepositories",
            Some(resource_actor),
            Some(json!({"ids":[repository_id]})),
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(
            &app,
            Method::DELETE,
            "/api/v1/credentials",
            Some(administrator.clone()),
            Some(json!({"ids":[credential_id,basic_credential_id]})),
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(
            &app,
            Method::DELETE,
            &format!("/api/v1/tags/{tag_id}"),
            Some(administrator),
            None,
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let _ = tokio::fs::remove_dir_all(git_cache).await;
}

fn resource_permission_queries() -> u64 {
    let mut metrics = String::new();
    citadel_runtime::runtime_metrics::render_runtime_metrics(&mut metrics);
    metrics
        .lines()
        .find_map(|line| {
            line.strip_prefix(
                r#"citadel_runtime_iterations_total{family="AuthorizationResourceQuery"} "#,
            )
        })
        .unwrap()
        .parse()
        .unwrap()
}

async fn request_raw(
    app: &Router,
    method: Method,
    uri: &str,
    principal: Option<ActorPrincipal>,
    body: Vec<u8>,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    if let Some(principal) = principal {
        request.extensions_mut().insert(principal);
    }
    app.clone().oneshot(request).await.unwrap()
}

async fn request(
    app: &Router,
    method: Method,
    uri: &str,
    principal: Option<ActorPrincipal>,
    body: Option<Value>,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.map_or_else(Vec::new, |value| {
            serde_json::to_vec(&value).unwrap()
        })))
        .unwrap();
    if let Some(principal) = principal {
        request.extensions_mut().insert(principal);
    }
    app.clone().oneshot(request).await.unwrap()
}

async fn request_with_header(
    app: &Router,
    method: Method,
    uri: &str,
    header: &str,
    value: &str,
    body: Option<Value>,
) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .header(header, value)
                .body(Body::from(body.map_or_else(Vec::new, |value| {
                    serde_json::to_vec(&value).unwrap()
                })))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn response_json(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap()).unwrap()
}

async fn check_value_replacement(
    app: &Router,
    actor: &ActorPrincipal,
    secret: &Value,
    pool: &sqlx::PgPool,
    protector: &dyn citadel_bindings::SecretProtector,
) {
    let path = format!(
        "/api/v1/resourceBindings/secrets/internal/{}",
        secret["id"].as_str().unwrap()
    );
    for (confirmed, expected) in [
        (false, StatusCode::CONFLICT),
        (true, StatusCode::NO_CONTENT),
        (true, StatusCode::CONFLICT),
    ] {
        let response = request(app, Method::PATCH, &path, Some(actor.clone()),
            Some(json!({"expected":secret["revision"],"confirmImpact":confirmed,"value":"new-private-value"}))).await;
        assert_eq!(response.status(), expected);
    }
    let body = response_json(
        request(
            app,
            Method::GET,
            "/api/v1/resourceBindings/secrets",
            Some(actor.clone()),
            None,
        )
        .await,
    )
    .await;
    assert!(!body.to_string().contains("new-private-value"));
    let current = body["secrets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == secret["id"])
        .unwrap();
    assert_ne!(current["revision"], secret["revision"]);
    let envelope: String =
        sqlx::query_scalar("SELECT encryptedvalue FROM internalsecretvalues WHERE secretid=$1")
            .bind(Uuid::parse_str(secret["id"].as_str().unwrap()).unwrap())
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        protector.unprotect(&envelope).unwrap().as_slice(),
        b"new-private-value"
    );
}

async fn check_build_usage(pool: &sqlx::PgPool, actor: ActorId, repository: Uuid, secret: &str) {
    use citadel_bindings::BindingRepository;
    let platform = Uuid::now_v7();
    let build = Uuid::now_v7();
    sqlx::query(r#"WITH target AS (
        INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,'http://localhost/' || $1::text,'Local',0,0,0,$2,0,'{"$type":"Docker"}','Online',0) RETURNING id)
        INSERT INTO buildprojects(id,name,normalizedname,branch,gitrepositoryid,platformid,imagerepository,createdbyactorid,buildsecrets)
        SELECT $3,$2,upper($2),'main',$4,id,'example/app',$5,$6 FROM target"#)
        .bind(platform).bind(format!("build-{build}")).bind(build).bind(repository)
        .bind(actor.value()).bind(json!([{"id":"TOKEN","secretId":secret}])).execute(pool).await.unwrap();
    let store = PostgresBindingRepository::new(pool.clone());
    let usage = store.global_usage(actor, Some(build)).await.unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].secret_id, Some(Uuid::parse_str(secret).unwrap()));
    sqlx::query("UPDATE buildprojects SET archivedat=now() WHERE id=$1")
        .bind(build)
        .execute(pool)
        .await
        .unwrap();
    assert!(
        store
            .global_usage(actor, Some(build))
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("DELETE FROM buildprojects WHERE id=$1")
        .bind(build)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform)
        .execute(pool)
        .await
        .unwrap();
}

async fn check_backup_secret_guards(
    app: &Router,
    pool: &sqlx::PgPool,
    actor: &ActorPrincipal,
    password: &str,
    external: &Value,
    provider: &Value,
) {
    use citadel_bindings::BindingRepository;
    let secrets = "/api/v1/resourceBindings/secrets";
    let list =
        response_json(request(app, Method::GET, secrets, Some(actor.clone()), None).await).await;
    let current = list["secrets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == password)
        .unwrap();
    let repository = Uuid::now_v7();
    let key = external["id"].as_str().unwrap();
    sqlx::query("INSERT INTO backuprepositories(id,name,normalizedname,type,spec,passwordsecretid,status,createdbyactorid)
        VALUES($1,$2,upper($2),'S3Compatible',$3,$4,'Ready',$5)")
        .bind(repository).bind(format!("backup-{repository}")).bind(json!({"accessKeySecretId":key}))
        .bind(Uuid::parse_str(password).unwrap()).bind(actor.actor_id.value()).execute(pool).await.unwrap();
    let store = PostgresBindingRepository::new(pool.clone());
    for archived in [false, true] {
        if archived {
            sqlx::query("UPDATE backuprepositories SET archivedat=now() WHERE id=$1")
                .bind(repository)
                .execute(pool)
                .await
                .unwrap();
        }
        let uses = store
            .global_usage(actor.actor_id, Some(repository))
            .await
            .unwrap();
        assert_eq!(uses.len(), if archived { 0 } else { 2 });
        let redirect = request(
            app,
            Method::POST,
            &format!(
                "/api/v1/credentials/{}/replace",
                provider["id"].as_str().unwrap()
            ),
            Some(actor.clone()),
            Some(json!({
                "rowVersion":provider["rowVersion"], "destination":provider["destination"],
                "mountPath":"changed", "confirmRedirect":true
            })),
        )
        .await;
        assert_eq!(redirect.status(), StatusCode::BAD_REQUEST);
        assert!(
            response_json(redirect)
                .await
                .to_string()
                .contains("backup repository")
        );
        for (path, body) in [
            (
                format!("{secrets}/internal/{password}"),
                json!({"expected":current["revision"],"confirmImpact":true,"value":"blocked"}),
            ),
            (
                format!("{secrets}/external/{key}"),
                json!({"expected":external["revision"],"confirmImpact":true,"reference":{"method":"VaultKvV2","credentialId":provider["id"],"externalPath":"services/citadel","externalKey":"blocked","externalVersion":3}}),
            ),
        ] {
            let response =
                request(app, Method::PATCH, &path, Some(actor.clone()), Some(body)).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let error = response_json(response).await.to_string();
            assert!(error.contains("backup repository"));
            assert!(!error.contains(&repository.to_string()));
        }
    }
    sqlx::query("DELETE FROM backuprepositories WHERE id=$1")
        .bind(repository)
        .execute(pool)
        .await
        .unwrap();
    let list =
        response_json(request(app, Method::GET, secrets, Some(actor.clone()), None).await).await;
    assert!(list["secrets"].as_array().unwrap().contains(current));
}

async fn check_binding_usage(app: &Router, pool: &sqlx::PgPool, binding: &str, secret: &str) {
    let actor = Uuid::now_v7();
    let role = Uuid::now_v7();
    sqlx::query("WITH actor AS (INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')),
        role AS (INSERT INTO roles(id,name,roletype) VALUES($2,$3,'Custom')),
        assigned AS (INSERT INTO actorroles(actorid,roleid) VALUES($1,$2))
        INSERT INTO permissions(id,roleid,resourcetype,permissionlevel,specificpermissions) VALUES($4,$2,11,1,0)")
        .bind(actor).bind(role).bind(format!("reader-{role}")).bind(Uuid::now_v7()).execute(pool).await.unwrap();
    let visible = Uuid::now_v7();
    for (id, bits, applied_secret) in [
        (visible, 32, secret.to_string()),
        (Uuid::now_v7(), 0, secret.to_string()),
        (Uuid::now_v7(), 32, Uuid::now_v7().to_string()),
    ] {
        sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,driftpolicy,stacksource,stackupdatestate,lastappliedbindings)
          VALUES($1,$2,$3,'{}','WebEditor','{}',$4)")
          .bind(id).bind(format!("stack-{id}")).bind(SYSTEM_ACTOR_ID)
          .bind(json!({"external_token":{"source":{"id":binding,"secret":applied_secret}}})).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
            VALUES($1,$2,1,$3,2,$4)").bind(Uuid::now_v7()).bind(actor).bind(id).bind(bits).execute(pool).await.unwrap();
    }
    let principal = ActorPrincipal {
        subject_id: actor,
        actor_id: ActorId::new(actor),
        name: "reader".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec![],
    };
    let response = request(
        app,
        Method::GET,
        "/api/v1/resourceBindings/global",
        Some(principal),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(
        body["usage"],
        json!([{"bindingId":binding,"secretId":secret,"resourceId":visible,"resourceType":"Stack","name":format!("stack-{visible}")}])
    );
}

async fn check_global_binding_roles(
    app: &Router,
    pool: &sqlx::PgPool,
    resource_actor: &ActorPrincipal,
    provider_id: &str,
    secret_id: &str,
) {
    let global = "/api/v1/resourceBindings/global";
    let secrets = "/api/v1/resourceBindings/secrets";
    for uri in [global, secrets] {
        let response = request(app, Method::GET, uri, Some(resource_actor.clone()), None).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    for role in ["Operator", "Viewer"] {
        let id = Uuid::now_v7();
        sqlx::query(
            "WITH actor AS (INSERT INTO actors (id, isenabled, type) VALUES ($1, TRUE, 'User') RETURNING id)
             INSERT INTO actorroles (actorid, roleid) SELECT actor.id, roles.id FROM actor, roles
             WHERE roles.name = $2 AND roles.roletype = 'System'",
        )
        .bind(id)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
        let actor = ActorPrincipal {
            subject_id: id,
            actor_id: ActorId::new(id),
            name: role.into(),
            principal_type: AuthenticatedPrincipalType::User,
            credential_id: None,
            roles: vec![role.into()],
        };
        let replace = request(
            app,
            Method::PATCH,
            &format!("{secrets}/internal/{secret_id}"),
            Some(actor.clone()),
            Some(json!({"value":"fixture","expected":"revision","confirmImpact":true})),
        )
        .await;
        assert_eq!(replace.status(), StatusCode::FORBIDDEN);
        for uri in [global, secrets] {
            let response = request(app, Method::GET, uri, Some(actor.clone()), None).await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            assert_eq!(body["capabilities"]["canRead"], true);
            assert_eq!(body["capabilities"]["canWrite"], false);
            assert_eq!(body["capabilities"]["canExecute"], false);
            assert!(!body.to_string().contains("protected-value"));
            assert!(!body.to_string().contains("new-private-value"));
            assert!(!body.to_string().contains("provider-token"));
            if uri == global {
                let entries = body["entries"].as_array().unwrap();
                assert!(entries.iter().any(|entry| entry["value"] == "eu-west"));
                assert!(
                    entries.iter().any(|entry| {
                        entry["secretId"] == secret_id && entry["value"].is_null()
                    })
                );
            } else {
                let secret = body["secrets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|s| s["id"] == secret_id)
                    .unwrap();
                assert_eq!(secret["providerType"], "VaultCompatibleKvV2");
                for field in [
                    "credentialId",
                    "credentialName",
                    "externalPath",
                    "externalKey",
                    "externalVersion",
                ] {
                    assert!(secret[field].is_null(), "{field} must stay hidden");
                }
            }
        }
        for (uri, payload) in [
            (
                global,
                json!({"name":"BLOCKED","source":{"kind":"Variable","value":"no"}}),
            ),
            (
                "/api/v1/resourceBindings/secrets/external/test",
                json!({"method":"VaultKvV2","credentialId":provider_id,"externalPath":"a","externalKey":"b"}),
            ),
        ] {
            let response =
                request(app, Method::POST, uri, Some(actor.clone()), Some(payload)).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
    }
}

async fn check_script_credentials(
    app: &Router,
    pool: &sqlx::PgPool,
    identity: Arc<IdentityService>,
    actor: ActorId,
    git: &str,
    provider: &str,
) {
    let script = Uuid::now_v7();
    let run = Uuid::now_v7();
    let attempt = Uuid::now_v7();
    sqlx::query("INSERT INTO scripts(id,name,code,createdbyactorid,runasactorid,alertonfailure,enabled,scheduleenabled,scheduletimezone,timeoutseconds) VALUES($1,$1::text,'fixture',$2,$2,false,true,false,'UTC',30)")
        .bind(script).bind(actor.value()).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO scriptruns(id,scriptid,scriptname,argsjson,codehash,codesnapshot,queuedat,runasactorid,status,timeoutseconds,trigger,attemptid) VALUES($1,$2,'fixture','{}','hash','fixture',now(),$3,'Running',30,'Manual',$4)")
        .bind(run).bind(script).bind(actor.value()).bind(attempt).execute(pool).await.unwrap();
    let token = identity
        .issue_script_access_token(actor, run, attempt, Duration::minutes(1))
        .await
        .unwrap();
    let app = app.clone().layer(axum::middleware::from_fn_with_state(
        identity,
        citadel_server::api::routes::authentication::authentication_middleware,
    ));
    let call = async |method: Method, path: &str, data: Value| {
        app.clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(data.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    };
    let base = "/api/v1/credentials";
    assert_eq!(
        call(
            Method::PATCH,
            &format!("/api/v1/resourceBindings/secrets/internal/{git}"),
            json!({"value":"fixture","expected":"revision","confirmImpact":true})
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    for (id, expected) in [(git, StatusCode::OK), (provider, StatusCode::NOT_FOUND)] {
        assert_eq!(
            call(Method::GET, &format!("{base}/{id}/tags"), Value::Null)
                .await
                .status(),
            expected
        );
    }
    let listed = response_json(call(Method::GET, base, Value::Null).await).await;
    assert!(listed.to_string().contains(git));
    assert!(!listed.to_string().contains(provider));
    assert_eq!(
        call(Method::GET, &format!("{base}/{provider}"), Value::Null)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(Method::DELETE, base, json!({"ids":[git,provider]}))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(Method::GET, &format!("{base}/{git}"), Value::Null)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(call(Method::POST,base,json!({"name":"blocked","method":"VaultKvV2","destination":"https://vault.example.test","mountPath":"kv","material":{"secret":"fixture"}})).await.status(),StatusCode::FORBIDDEN);
    assert_eq!(
        call(
            Method::POST,
            "/api/v1/resourceBindings/global",
            json!({"name":"BLOCKED","source":{"kind":"Encrypted","value":"fixture"}})
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
}
