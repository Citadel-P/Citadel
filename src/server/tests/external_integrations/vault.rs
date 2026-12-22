use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use citadel_adapters::{
    persistence::postgres::{
        bindings::{PostgresBindingRepository, secret_resolver::PostgresSecretValueResolver},
        identity::authentication::store::{PostgresIdentityStore, StaticEntitlementService},
    },
    security::identity::crypto::{
        AesGcmSecretProtector, Argon2PasswordHasher, JwtSessionTokenCodec,
        OpaqueServiceAccountTokenCodec,
    },
};
use citadel_bindings::SecretService;
use citadel_identity::{
    ADMIN_ROLE_ID, ActorPrincipal, AuthenticatedPrincipalType, IdentityService, Login,
    NoopServiceAccountLastUsedTracker, PasswordHasher, SYSTEM_ACTOR_ID, SessionMetadata,
    SystemClock,
};
use citadel_primitives::ActorId;
use citadel_server::api::routes::{bindings, git_repositories as git_catalog, registries, tags};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

async fn request(
    app: &Router,
    actor: &ActorPrincipal,
    method: Method,
    path: &str,
    input: Value,
) -> Value {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(input.to_string()))
        .unwrap();
    request.extensions_mut().insert(actor.clone());
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    for secret in [super::TOKEN, super::VALUE] {
        assert!(!body.to_string().contains(secret));
    }
    body
}

/// Ports VaultKvV2_ShouldValidateResolveInjectAndRedactSecret through real HTTP
/// handlers, PostgreSQL and Vault; the enclosing fixture proves runtime injection.
pub struct VerifiedProvider {
    pub id: Uuid,
    pub identity: Arc<IdentityService>,
    pub bearer: String,
}

pub async fn verify(
    pool: &PgPool,
    protector: Arc<AesGcmSecretProtector>,
    address: &str,
) -> VerifiedProvider {
    let actor_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(actor_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdat,createdbyactorid,email,name) VALUES($1,$2,now(),$3,$4,$4)")
        .bind(user_id).bind(actor_id).bind(SYSTEM_ACTOR_ID).bind(format!("vault-{user_id}@example.test")).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(actor_id)
        .bind(ADMIN_ROLE_ID)
        .execute(pool)
        .await
        .unwrap();
    let actor = ActorPrincipal {
        subject_id: user_id,
        actor_id: ActorId::new(actor_id),
        name: "Vault acceptance".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec!["Admin".into()],
    };
    let identity = Arc::new(IdentityService::new(
        Arc::new(PostgresIdentityStore::new(pool.clone())),
        Arc::new(citadel_identity::CredentialWork::new(Arc::new(
            Argon2PasswordHasher::default(),
        ))),
        Arc::new(JwtSessionTokenCodec::new(&[23; 32], "fixture".into(), "fixture".into()).unwrap()),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        chrono::Duration::minutes(15),
        chrono::Duration::days(30),
    ));
    let password = Argon2PasswordHasher::default()
        .hash(super::PASSWORD)
        .unwrap();
    sqlx::query("UPDATE users SET password=$1 WHERE id=$2")
        .bind(password)
        .bind(user_id)
        .execute(pool)
        .await
        .unwrap();
    let (_, session) = identity
        .login(
            Login {
                email_or_name: format!("vault-{user_id}@example.test"),
                password: super::PASSWORD.into(),
            },
            SessionMetadata {
                user_agent: None,
                ip_address: None,
            },
        )
        .await
        .unwrap();
    let resources = Arc::new(
        SecretService::new(
            Arc::new(PostgresBindingRepository::new(pool.clone())),
            protector.clone(),
        )
        .with_secret_provider_tester(Arc::new(
            PostgresSecretValueResolver::new(pool.clone(), protector.clone()).unwrap(),
        )),
    );
    let app = tags::router(tags::TagsHttpState {
        identity: identity.clone(),
        tags: Arc::new(citadel_adapters::persistence::postgres::tags::PostgresTagRepository::new(pool.clone())),
        realtime: None,
    })
    .merge(registries::router(registries::RegistriesHttpState {
        registry_connections: Arc::new(citadel_adapters::connectors::registries::browser::RegistryBrowser::with_endpoints("http://127.0.0.1:1", "http://127.0.0.1:1").unwrap()),
        identity: identity.clone(),
        registries: Arc::new(
            citadel_adapters::persistence::postgres::registries::PostgresRegistryRepository::new(pool.clone()),
        ),
        realtime: None,
    }))
    .merge(bindings::router(bindings::BindingsHttpState {
        identity: identity.clone(),
        secrets: resources,
        realtime: None,
    }))
    .merge(git_catalog::catalog_router(git_catalog::GitCatalogHttpState {
        identity: identity.clone(),
        git_repositories: Arc::new(
            citadel_adapters::persistence::postgres::git::repositories::PostgresGitRepositoryPersistence::new(
                pool.clone(),
            ),
        ),
        realtime: None,
    }));
    let connection = "/api/v1/credentials/secret-provider/test";
    for (token, success) in [(super::TOKEN, true), ("invalid-token", false)] {
        let result = request(
            &app,
            &actor,
            Method::POST,
            connection,
            json!({"kind":"New","scope":{"method":"VaultKvV2","destination":address,"mountPath":"secret"},"material":{"secret":token}}),
        )
        .await;
        assert_eq!(result["success"], success);
    }
    let service = citadel_credentials::CredentialService::new(
        Arc::new(
            citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository::new(
                pool.clone(),
            ),
        ),
        protector,
    );
    let id = service
        .create(
            actor.actor_id,
            true,
            citadel_credentials::CreateCredential {
                name: format!("vault-{user_id}"),
                description: None,
                tag_ids: vec![],
                scope: citadel_credentials::Scope {
                    method: citadel_credentials::Method::VaultKvV2,
                    destination: address.into(),
                    project: None,
                    environment: None,
                    config: None,
                    mount_path: Some("secret".into()),
                },
                material: citadel_credentials::Material {
                    username: None,
                    secret: super::TOKEN.into(),
                },
            },
        )
        .await
        .unwrap()
        .id;
    for (path, key, version, success) in [
        ("citadel/acceptance", "api_key", 1, true),
        ("missing", "api_key", 1, false),
        ("citadel/acceptance", "missing", 1, false),
        ("citadel/acceptance", "api_key", 99, false),
    ] {
        let result = request(&app,&actor,Method::POST,"/api/v1/resourceBindings/secrets/external/test",json!({"method":"VaultKvV2","credentialId":id,"externalPath":path,"externalKey":key,"externalVersion":version})).await;
        assert_eq!(result["success"], success);
    }
    let before: String =
        sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    service
        .update(
            actor.actor_id,
            true,
            id,
            citadel_credentials::UpdateCredential {
                row_version: 1,
                name: Some(format!("changed-{user_id}")),
                description: citadel_primitives::PatchField::Missing,
                tag_ids: None,
            },
        )
        .await
        .unwrap();
    let after: String =
        sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(before, after);
    let stored = request(
        &app,
        &actor,
        Method::POST,
        connection,
        json!({"credentialId":id,"address":address,"mountPath":"secret"}),
    )
    .await;
    assert_eq!(stored["success"], true);
    assert!(stored["message"].as_str().unwrap().contains("stored token"));
    let replaced = request(
        &app,
        &actor,
        Method::POST,
        connection,
        json!({"credentialId":id,"address":address,"mountPath":"secret","token":"invalid-token"}),
    )
    .await;
    assert_eq!(replaced["success"], false);
    assert!(!after.contains(super::TOKEN));
    VerifiedProvider {
        id,
        identity,
        bearer: session.access_token,
    }
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL and Vault fixtures"]
async fn inline_kv_references_cover_global_and_all_three_workloads() {
    let database = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    let vault = std::env::var("CITADEL_TEST_VAULT_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&database)
        .await
        .unwrap();
    let pool = PgPool::connect(&database).await.unwrap();
    reqwest::Client::new()
        .post(format!("{vault}/v1/secret/data/citadel/acceptance"))
        .header("X-Vault-Token", super::TOKEN)
        .json(&json!({"data":{"api_key":super::VALUE}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let protector = Arc::new(AesGcmSecretProtector::new(&[21; 32]).unwrap());
    let provider = Box::pin(verify(&pool, protector.clone(), &vault)).await;
    let actor_id: Uuid = sqlx::query_scalar("SELECT createdbyactorid FROM credentials WHERE id=$1")
        .bind(provider.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let actor = ActorPrincipal {
        subject_id: sqlx::query_scalar("SELECT id FROM users WHERE actorid=$1")
            .bind(actor_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        actor_id: ActorId::new(actor_id),
        name: "Binding operator".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec!["Admin".into()],
    };
    let resolver = PostgresSecretValueResolver::new(pool.clone(), protector.clone()).unwrap();
    let hub = citadel_server::realtime::RealtimeHub::new(32, Arc::default());
    let mut notifications = hub.subscribe();
    let app = bindings::router(bindings::BindingsHttpState {
        identity: provider.identity,
        secrets: Arc::new(
            SecretService::new(
                Arc::new(PostgresBindingRepository::new(pool.clone())),
                protector,
            )
            .with_secret_provider_tester(Arc::new(resolver.clone())),
        ),
        realtime: Some(hub),
    });
    let platform = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',0,0,0,$2,0,'{"$type":"DockerStandalone"}','Online',0)"#)
      .bind(platform).bind(platform.to_string()).execute(&pool).await.unwrap();
    let stack = Uuid::now_v7();
    let deployment = Uuid::now_v7();
    let service = Uuid::now_v7();
    for (target,sql) in [stack,deployment,service].into_iter().zip([
        "INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,$2,$3,'WebEditor','{}','{}')",
        "INSERT INTO deployments(id,name,createdbyactorid,platformid,spec,status) VALUES($1,$2,$3,$4,'{}','Stopped')",
        "INSERT INTO swarmservices(id,name,dockername,platformid,createdbyactorid,desiredspechash,health,spec,synchronizationstate,updatedat) VALUES($1,$2,$2,$4,$3,'hash','Stopped','{}','InSync',now())",
    ]) {
        let mut query=sqlx::query(sql)
            .bind(target)
            .bind(format!("fixture-{target}"))
            .bind(actor_id);
        if target != stack {
            query=query.bind(platform);
        }
        query.execute(&pool)
            .await
            .unwrap();
    }
    let mut expect_change = |external: bool| {
        if external {
            assert_eq!(
                notifications.try_recv().unwrap().resource_type(),
                "Credential"
            );
        }
        assert_eq!(notifications.try_recv().unwrap().resource_type(), "Binding");
        assert!(notifications.is_empty());
    };
    for (scope, target) in [
        ("Global", Uuid::nil()),
        ("Stack", stack),
        ("Deployment", deployment),
        ("SwarmService", service),
    ] {
        let (url, query) = if scope == "Global" {
            ("global".into(), String::new())
        } else {
            (
                format!("{scope}/{target}"),
                format!("?scope={scope}&resourceId={target}"),
            )
        };
        let endpoint = format!("/api/v1/resourceBindings/{url}");
        for (src, expected) in [
            (
                json!({"kind":"External","reference":{"method":"VaultKvV2","credentialId":provider.id,"externalPath":"citadel/acceptance","externalKey":"api_key","externalVersion":1}}),
                super::VALUE,
            ),
            (
                json!({"kind":"Encrypted","value":"inline-local-fixture"}),
                "inline-local-fixture",
            ),
        ] {
            let result = request(
                &app,
                &actor,
                Method::POST,
                &endpoint,
                json!({"name":"INLINE_TEST","source":src}),
            )
            .await;
            expect_change(src["kind"] == "External");
            assert!(!result.to_string().contains(expected));
            let row = result["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == "INLINE_TEST")
                .unwrap();
            let id: Uuid = serde_json::from_value(row["secretId"].clone()).unwrap();
            let definitions = request(
                &app,
                &actor,
                Method::GET,
                &format!("/api/v1/resourceBindings/secrets{query}"),
                Value::Null,
            )
            .await;
            let source = definitions["secrets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["id"] == row["secretId"])
                .unwrap();
            assert!(row["secretRevision"].is_string());
            assert_eq!(row["secretRevision"], source["revision"]);
            let value = resolver.resolve(id, scope, target).await.unwrap();
            assert!(value.as_str() == expected);
            if scope != "Global" {
                assert!(resolver.resolve(id, scope, Uuid::now_v7()).await.is_err())
            }
            if src["kind"] == "External" {
                let probe = request(
                    &app,
                    &actor,
                    Method::POST,
                    &format!("/api/v1/resourceBindings/secrets/external/test{query}"),
                    json!({"secretId":id}),
                )
                .await;
                assert_eq!(probe["success"], true);
            }
            request(
                &app,
                &actor,
                Method::DELETE,
                &format!("{endpoint}/{}", row["id"].as_str().unwrap()),
                json!({"expected":row["revision"]}),
            )
            .await;
            expect_change(src["kind"] == "External");
            assert!(resolver.resolve(id, scope, target).await.is_err());
        }
    }
}
