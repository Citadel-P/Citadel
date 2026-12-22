#[path = "secret_value_resolution/fixture.rs"]
mod fixture;
use citadel_adapters::persistence::postgres::bindings::PostgresBindingRepository;
use citadel_bindings::{
    BindingError, BindingRepository, SecretProviderTester, TestSecretProviderInput,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use citadel_adapters::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_credentials::ConfigureVault;
use citadel_database::MigrationRunner;
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn internal_and_vault_kv_v2_secrets_resolve_without_disclosing_stored_tokens() {
    let database_url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&database_url)
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let trap_requests = Arc::new(AtomicUsize::new(0));
    let received = trap_requests.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            axum::Router::new()
                .route("/trap/v1/sys/health", get(|| async { StatusCode::OK }))
                .route(
                    "/trap/v1/auth/token/lookup-self",
                    get(move |headers: HeaderMap| {
                        let received = received.clone();
                        async move {
                            received.fetch_add(1, Ordering::SeqCst);
                            assert_eq!(
                                headers.get("x-vault-token").unwrap(),
                                "explicit-test-token"
                            );
                            Json(json!({"data":{"id":"fixture"}}))
                        }
                    }),
                )
                .route(
                    "/v1/kv2/data/apps/citadel",
                    get(|| async { Json(json!({"data":{"data":{"TOKEN":"second-value"}}})) }),
                )
                .route(
                    "/v1/kv/data/apps/citadel",
                    get(|headers: HeaderMap| async move {
                        if headers.get("x-vault-token").and_then(|v| v.to_str().ok())
                            != Some("vault-token")
                        {
                            return (StatusCode::UNAUTHORIZED, Json(json!({"errors":[]})));
                        }
                        (
                            StatusCode::OK,
                            Json(json!({"data":{"data":{"TOKEN":"external-value"}}})),
                        )
                    }),
                ),
        )
        .await
        .unwrap();
    });

    let protector = Arc::new(AesGcmSecretProtector::new(&[97_u8; 32]).unwrap());
    let internal_id = Uuid::now_v7();
    let external_id = Uuid::now_v7();
    let (actor, service, provider_id) = fixture::vault(
        &pool,
        protector.clone(),
        format!("http://{address}"),
        "kv",
        "vault-token",
    )
    .await;
    let internal_envelope = protector.protect(b"internal-value").unwrap();
    let token_envelope: String =
        sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
            .bind(provider_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
    )
    .bind(internal_id)
    .bind(format!("INTERNAL_{}", internal_id.simple()))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2)")
        .bind(internal_id)
        .bind(&internal_envelope)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO secretdefinitions(id,name,providertype,credentialid,externalpath,externalkey,externalversion) VALUES($1,$2,'VaultCompatibleKvV2',$3,'apps/citadel','TOKEN',1)")
        .bind(external_id).bind(format!("EXTERNAL_{}", external_id.simple())).bind(provider_id).execute(&pool).await.unwrap();

    for id in [internal_id, external_id] {
        sqlx::query(
            "INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Global',$2)",
        )
        .bind(id)
        .bind(Uuid::nil())
        .execute(&pool)
        .await
        .unwrap();
    }
    let resolver = PostgresSecretValueResolver::new(pool.clone(), protector.clone()).unwrap();
    assert_eq!(
        resolver
            .resolve(internal_id, "Global", Uuid::nil())
            .await
            .unwrap()
            .as_str(),
        "internal-value"
    );
    assert_eq!(
        resolver
            .resolve(external_id, "Global", Uuid::nil())
            .await
            .unwrap()
            .as_str(),
        "external-value"
    );
    assert!(!token_envelope.contains("vault-token"));
    let probe = |len, token: &str| TestSecretProviderInput::Replacement {
        credential_id: provider_id,
        vault_scope: Some(fixture::scope(
            format!("http://{address}/trap"),
            &"m".repeat(len),
        )),
        material: fixture::material(token),
    };
    let test = probe(2, "");
    assert!(matches!(
        resolver.test_connection(&test).await,
        Err(BindingError::Validation(_))
    ));
    assert_eq!(trap_requests.load(Ordering::SeqCst), 0);
    let test = probe(129, "invalid token");
    assert!(matches!(
        resolver.test_connection(&test).await,
        Err(BindingError::Validation(_))
    ));
    let test = probe(129, "explicit-test-token");
    assert!(resolver.test_connection(&test).await.unwrap().success);
    assert_eq!(trap_requests.load(Ordering::SeqCst), 1);
    let test = probe(513, "explicit-test-token");
    assert!(matches!(
        resolver.test_connection(&test).await,
        Err(BindingError::Validation(_))
    ));
    assert!(
        resolver
            .test_external(&citadel_bindings::ExternalReference::VaultKvV2(
                citadel_bindings::VaultReference {
                    credential_id: provider_id,
                    external_path: " /apps/citadel/ ".into(),
                    external_key: " TOKEN ".into(),
                    external_version: Some(1),
                }
            ))
            .await
            .unwrap()
            .success
    );

    let repository = PostgresBindingRepository::new(pool.clone());
    let secrets =
        citadel_bindings::SecretService::new(Arc::new(repository.clone()), protector.clone());
    let scope = citadel_bindings::SecretUseScope::Global;
    let stack_id = Uuid::now_v7();
    let binding_id = Uuid::now_v7();
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,resourceid,secretid,secretdeliverymode) VALUES($1,'Secret','TOKEN','Stack',$2,$3,'EnvironmentVariable')")
        .bind(binding_id).bind(stack_id).bind(external_id).execute(&pool).await.unwrap();
    let resolve = async || {
        bindings::resolve(
            &pool,
            protector.clone(),
            "Stack",
            stack_id,
            &["TOKEN".into()],
        )
        .await
        .unwrap()
        .remove(0)
        .1
    };
    assert_eq!(resolve().await, "external-value");
    let baseline: serde_json::Value = sqlx::query_scalar(
        "SELECT jsonb_build_object('token',jsonb_build_object('source',revision,'linked',false))
         FROM workload_binding_sources('Stack',$1,ARRAY['token'])",
    )
    .bind(stack_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    for private in [
        "external-value",
        "vault-token",
        token_envelope.as_str(),
        "apps/citadel",
    ] {
        assert!(!baseline.to_string().contains(private));
    }
    let status = async || {
        sqlx::query_scalar::<_, Option<String>>("SELECT workload_binding_status('Stack',$1,$2)")
            .bind(stack_id)
            .bind(&baseline)
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    assert_eq!(status().await, None);
    let read_reference = async || {
        repository
            .list_secret_definitions(citadel_bindings::SecretUseScope::Global)
            .await
            .unwrap()
            .into_iter()
            .find(|secret| secret.id == external_id)
            .unwrap()
    };
    let original = read_reference().await;
    repository
        .update_external_secret(
            actor,
            external_id,
            &citadel_bindings::ExternalSecretPatch {
                expected: original.revision,
                confirm_impact: true,
                reference: Some(citadel_bindings::ExternalReference::VaultKvV2(
                    citadel_bindings::VaultReference {
                        credential_id: provider_id,
                        external_path: " /apps/citadel/ ".into(),
                        external_key: " TOKEN ".into(),
                        external_version: Some(1),
                    },
                )),
                name: Some(format!("RENAMED_{}", external_id.simple())),
            },
        )
        .await
        .unwrap();
    let before_rotation = read_reference().await;
    service
        .replace(
            actor,
            true,
            provider_id,
            1,
            fixture::material("vault-token"),
        )
        .await
        .unwrap();
    assert_ne!(before_rotation.revision, read_reference().await.revision);
    assert_eq!(status().await, None);
    for (mount, expected, value) in [
        ("kv2", Some("Changed"), "second-value"),
        ("kv", None, "external-value"),
    ] {
        let current = service.get(actor, true, provider_id).await.unwrap();
        let before = read_reference().await;
        let (reference, evidence) = secrets
            .saved_test_reference(scope, external_id)
            .await
            .unwrap();
        assert_eq!(reference.credential_id(), provider_id);
        secrets
            .verify_saved_test(scope, external_id, &evidence)
            .await
            .unwrap();
        service
            .configure_vault(
                actor,
                true,
                provider_id,
                ConfigureVault {
                    row_version: current.row_version,
                    scope: fixture::scope(format!("http://{address}"), mount),
                    material: None,
                    confirm_redirect: true,
                },
            )
            .await
            .unwrap();
        let after = read_reference().await;
        assert_eq!(before.updated_at, after.updated_at);
        assert_ne!(before.revision, after.revision);
        assert!(matches!(
            secrets
                .verify_saved_test(scope, external_id, &evidence)
                .await,
            Err(BindingError::Conflict(_))
        ));
        let stale = citadel_bindings::ExternalSecretPatch {
            expected: before.revision,
            confirm_impact: true,
            reference: Some(citadel_bindings::ExternalReference::VaultKvV2(
                citadel_bindings::VaultReference {
                    credential_id: provider_id,
                    external_path: " /apps/citadel/ ".into(),
                    external_key: "OTHER".into(),
                    external_version: Some(1),
                },
            )),
            ..Default::default()
        };
        assert!(matches!(
            repository
                .update_external_secret(actor, external_id, &stale)
                .await,
            Err(BindingError::Conflict(_))
        ));
        assert_eq!(resolve().await, value);
        assert_eq!(status().await.as_deref(), expected);
    }
    let current = service.get(actor, true, provider_id).await.unwrap();
    let changed = fixture::scope(format!("http://{address}/trap"), "kv");
    assert!(matches!(
        service
            .configure_vault(
                actor,
                true,
                provider_id,
                ConfigureVault {
                    row_version: current.row_version,
                    scope: changed.clone(),
                    material: None,
                    confirm_redirect: true
                },
            )
            .await,
        Err(citadel_credentials::CredentialError::Validation(_))
    ));
    assert_eq!(
        service.get(actor, true, provider_id).await.unwrap().scope,
        current.scope
    );
    service
        .configure_vault(
            actor,
            true,
            provider_id,
            ConfigureVault {
                row_version: current.row_version,
                scope: changed,
                material: Some(fixture::material("explicit-test-token")),
                confirm_redirect: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(status().await.as_deref(), Some("Changed"));
    sqlx::query("DELETE FROM resourcebindings WHERE id=$1")
        .bind(binding_id)
        .execute(&pool)
        .await
        .unwrap();
    let test = TestSecretProviderInput::Stored(provider_id);
    assert!(resolver.test_connection(&test).await.unwrap().success);
    assert_eq!(trap_requests.load(Ordering::SeqCst), 2);

    sqlx::query("DELETE FROM secretdefinitions WHERE id=ANY($1)")
        .bind([internal_id, external_id])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM credentials WHERE id=$1")
        .bind(provider_id)
        .execute(&pool)
        .await
        .unwrap();
    server.abort();
    let _ = server.await;
}

#[path = "secret_value_resolution/bindings.rs"]
mod bindings;
#[path = "secret_value_resolution/transport.rs"]
mod transport;

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn backup_password_pins_vault_destination_but_allows_token_rotation() {
    use citadel_adapters::persistence::postgres::backups::PostgresBackupPersistence;
    use citadel_backups::BackupPersistence;
    use citadel_credentials::CredentialError;

    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let endpoint = "https://vault.example.com";
    let (actor, service, id) = fixture::vault(
        &pool,
        Arc::new(AesGcmSecretProtector::new(&[21; 32]).unwrap()),
        endpoint.into(),
        "kv",
        "original",
    )
    .await;
    let secret = PostgresBindingRepository::new(pool.clone())
        .create_external_secret(
            actor,
            &citadel_bindings::ExternalSecretInput {
                name: format!("RESTIC_{}", id.simple()),
                reference: citadel_bindings::ExternalReference::VaultKvV2(
                    citadel_bindings::VaultReference {
                        credential_id: id,
                        external_path: "backups/restic".into(),
                        external_key: "password".into(),
                        external_version: None,
                    },
                ),
            },
        )
        .await
        .unwrap();
    let input = serde_json::from_value(json!({
        "name": format!("backup-{id}"),
        "spec": {"$type":"FileSystem","location":"Core","path":"/tmp/disposable-backup-fixture"},
        "passwordSecretId":secret.id
    }))
    .unwrap();
    let backups = PostgresBackupPersistence::new(pool.clone());
    // Pause the repository INSERT after it has authorized the password.
    let mut gate = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE backuprepositories IN SHARE MODE")
        .execute(&mut *gate)
        .await
        .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *gate)
        .await
        .unwrap();
    let attach = backups.create_repository(actor, &input);
    tokio::pin!(attach);
    let writer = tokio::select! {
        _ = &mut attach => panic!("backup attachment did not wait for the table"),
        writer = blocked_by(&pool, pid) => writer,
    };

    let current = service.get(actor, true, id).await.unwrap();
    let redirect = service.configure_vault(
        actor,
        true,
        id,
        ConfigureVault {
            row_version: current.row_version,
            scope: fixture::scope(endpoint.into(), "other"),
            material: None,
            confirm_redirect: true,
        },
    );
    tokio::pin!(redirect);
    tokio::select! {
        _ = &mut redirect => panic!("redirect bypassed the pending backup attachment"),
        _ = blocked_by(&pool, writer) => gate.commit().await.unwrap(),
    }
    let (backup, result) = tokio::join!(attach, redirect);
    assert!(
        matches!(result, Err(CredentialError::Validation(message)) if message.contains("backup repository"))
    );
    let backup = backup.unwrap();
    for archived in [false, true] {
        if archived {
            sqlx::query("UPDATE backuprepositories SET archivedat=now() WHERE id=$1")
                .bind(backup.id)
                .execute(&pool)
                .await
                .unwrap();
        }
        let current = service.get(actor, true, id).await.unwrap();
        for (scope, token) in [
            (fixture::scope(endpoint.into(), "other"), None),
            (
                fixture::scope("https://other.example.com".into(), "kv"),
                Some(fixture::material("new")),
            ),
        ] {
            let result = service
                .configure_vault(
                    actor,
                    true,
                    id,
                    ConfigureVault {
                        row_version: current.row_version,
                        scope,
                        material: token,
                        confirm_redirect: true,
                    },
                )
                .await;
            assert!(
                matches!(result, Err(CredentialError::Validation(message)) if message.contains("backup repository"))
            );
        }
        let rotated = service
            .configure_vault(
                actor,
                true,
                id,
                ConfigureVault {
                    row_version: current.row_version,
                    scope: current.scope.clone(),
                    material: Some(fixture::material("rotated")),
                    confirm_redirect: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(rotated.scope, current.scope);
        assert_eq!(rotated.material_revision, current.material_revision + 1);
    }
}

async fn blocked_by(pool: &sqlx::PgPool, pid: i32) -> i32 {
    use std::time::Duration;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let blocked = sqlx::query_scalar(
                "SELECT pid FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid))",
            ).bind(pid).fetch_optional(pool).await.unwrap();
            if let Some(pid) = blocked {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("expected a blocked transaction")
}

#[path = "secret_value_resolution/providers.rs"]
mod providers;
