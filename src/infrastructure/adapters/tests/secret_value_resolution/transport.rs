use super::*;
use citadel_adapters::persistence::postgres::{
    backups, builds, deployments, stacks, swarm_services,
};
use citadel_backups::BackupSecretResolver;
use citadel_builds::BuildSecretResolver;
use citadel_deployments::DeploymentBindingResolverPort;
use citadel_stacks::StackBindingResolverPort;
use citadel_swarm_services::SwarmServiceBindingResolverPort;

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn shared_resolvers_reuse_vault_transport_without_caching_tokens_values_or_grants() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&url)
        .await
        .unwrap();
    let observations = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = observations.clone();
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let app = axum::Router::new().fallback(
            move |axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<
                std::net::SocketAddr,
            >,
                  request: axum::http::Request<axum::body::Body>| {
                let observed = observed.clone();
                let barrier = barrier.clone();
                async move {
                    let token = request
                        .headers()
                        .get("x-vault-token")
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned();
                    observed.lock().unwrap().push((peer, token.clone()));
                    let path = request.uri().path();
                    if path.ends_with("concurrent") {
                        barrier.wait().await;
                    }
                    if path.ends_with("redirect") {
                        return axum::http::Response::builder()
                            .status(302)
                            .header("Location", "/trap")
                            .body(axum::body::Body::empty())
                            .unwrap();
                    }
                    if path.ends_with("oversize") {
                        return axum::http::Response::new(axum::body::Body::from(vec![
                            b'x';
                            1024 * 1024
                                + 1
                        ]));
                    }
                    assert!(!path.ends_with("trap"), "redirect must not be followed");
                    axum::http::Response::new(axum::body::Body::from(
                        json!({"data":{"data":{"TOKEN":token,"OTHER":"from-same-record"}}})
                            .to_string(),
                    ))
                }
            },
        );
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let protector = Arc::new(AesGcmSecretProtector::new(&[97; 32]).unwrap());
    let shared = PostgresSecretValueResolver::new(pool.clone(), protector.clone()).unwrap();
    let backup = backups::secrets::PostgresBackupSecretResolver::with_resolver(shared.clone());
    let build = builds::credentials::PostgresBuildSecretResolver::with_resolver(shared.clone());
    let stack = stacks::bindings::PostgresStackBindingResolver::with_resolver(shared.clone());
    let deployment =
        deployments::bindings::PostgresDeploymentBindingResolver::with_resolver(shared.clone());
    let service = swarm_services::bindings::PostgresSwarmServiceBindingResolver::with_resolver(
        shared.clone(),
    );
    let ids = [Uuid::now_v7(), Uuid::now_v7()];
    let (actor, credentials, first) = fixture::vault(
        &pool,
        protector.clone(),
        format!("http://{address}"),
        "kv",
        "token-one",
    )
    .await;
    let (_, _, second) = fixture::vault(
        &pool,
        protector.clone(),
        format!("http://{address}"),
        "kv",
        "token-two",
    )
    .await;
    let providers = [first, second];
    let name = format!("SHARED_{}", ids[0].simple());
    for (id, provider) in ids.into_iter().zip(providers) {
        sqlx::query("INSERT INTO secretdefinitions(id,name,providertype,credentialid,externalpath,externalkey) VALUES($1,$1::text,'VaultCompatibleKvV2',$2,'fixture','TOKEN')")
            .bind(id).bind(provider).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Global',$2)",
        )
        .bind(id)
        .bind(Uuid::nil())
        .execute(&pool)
        .await
        .unwrap();
    }
    let binding = Uuid::now_v7();
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,secretid,secretdeliverymode) VALUES($1,'Secret',$2,'Global',$3,'EnvironmentVariable')")
        .bind(binding).bind(&name).bind(ids[0]).execute(&pool).await.unwrap();
    let resource = Uuid::now_v7();
    let names = [name];
    assert_eq!(
        backup.resolve(ids[0], resource).await.unwrap().as_str(),
        "token-one"
    );
    assert_eq!(
        build.resolve(ids[1], resource).await.unwrap().as_str(),
        "token-two"
    );
    let resolved = stack.resolve(resource, &names, &[], None).await.unwrap();
    assert_eq!(resolved.entries[0].value.as_str(), "token-one");
    stack.verify(resource, &resolved.evidence).await.unwrap();
    assert_eq!(
        deployment
            .resolve(resource, &names, &[], None)
            .await
            .unwrap()
            .entries[0]
            .value
            .as_str(),
        "token-one"
    );
    assert_eq!(
        service
            .resolve(resource, &names, &[], None)
            .await
            .unwrap()
            .entries[0]
            .value
            .as_str(),
        "token-one"
    );
    {
        let observed = observations.lock().unwrap();
        assert_eq!(observed.len(), 5);
        assert!(
            observed.iter().all(|(peer, _)| peer == &observed[0].0),
            "five feature resolvers must reuse one TCP connection"
        );
        assert_eq!(observed[1].1, "token-two");
    }
    credentials
        .configure_vault(
            actor,
            true,
            first,
            ConfigureVault {
                row_version: 1,
                scope: fixture::scope(format!("http://{address}/changed"), "kv"),
                material: Some(fixture::material("new-token")),
                confirm_redirect: true,
            },
        )
        .await
        .unwrap();
    assert!(stack.verify(resource, &resolved.evidence).await.is_err());
    assert_eq!(
        backup.resolve(ids[0], resource).await.unwrap().as_str(),
        "new-token"
    );
    sqlx::query("DELETE FROM secretusegrants WHERE secretid=$1")
        .bind(ids[0])
        .execute(&pool)
        .await
        .unwrap();
    assert!(stack.resolve(resource, &names, &[], None).await.is_err());
    assert_eq!(observations.lock().unwrap().len(), 6);
    sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Global',$2)")
        .bind(ids[0])
        .bind(Uuid::nil())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE secretdefinitions SET externalpath='concurrent' WHERE id=ANY($1)")
        .bind(ids)
        .execute(&pool)
        .await
        .unwrap();
    let (a, b) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(
            backup.resolve(ids[0], resource),
            build.resolve(ids[1], resource)
        )
    })
    .await
    .expect("shared transport must not serialize different requests");
    assert_eq!(a.unwrap().as_str(), "new-token");
    assert_eq!(b.unwrap().as_str(), "token-two");
    for path in ["redirect", "oversize"] {
        sqlx::query("UPDATE secretdefinitions SET externalpath=$2 WHERE id=$1")
            .bind(ids[0])
            .bind(path)
            .execute(&pool)
            .await
            .unwrap();
        assert!(backup.resolve(ids[0], resource).await.is_err());
    }
    assert_eq!(
        observations.lock().unwrap().len(),
        10,
        "redirects must not add requests"
    );
    sqlx::query("UPDATE secretdefinitions SET credentialid=$2,externalpath='shared',externalkey=CASE WHEN id=$3 THEN 'OTHER' ELSE 'TOKEN' END WHERE id=ANY($1)")
        .bind(ids).bind(first).bind(ids[1]).execute(&pool).await.unwrap();
    let values = shared.resolve_many(&ids, "Stack", resource).await.unwrap();
    assert_eq!(values[&ids[0]].as_str(), "new-token");
    assert_eq!(values[&ids[1]].as_str(), "from-same-record");
    assert_eq!(observations.lock().unwrap().len(), 11);
    sqlx::query("UPDATE secretdefinitions SET externalversion=1 WHERE id=$1")
        .bind(ids[1])
        .execute(&pool)
        .await
        .unwrap();
    shared.resolve_many(&ids, "Stack", resource).await.unwrap();
    assert_eq!(observations.lock().unwrap().len(), 13);
    sqlx::query("DELETE FROM resourcebindings WHERE id=$1")
        .bind(binding)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM secretdefinitions WHERE id=ANY($1)")
        .bind(ids)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM credentials WHERE id=ANY($1)")
        .bind(providers)
        .execute(&pool)
        .await
        .unwrap();
    server.abort();
    let _ = server.await;
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn probe_requires_a_token_lookup_and_never_renders_the_response() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            axum::Router::new()
                .route("/{mode}/v1/sys/health", get(|| async { StatusCode::OK }))
                .route(
                    "/html/v1/auth/token/lookup-self",
                    get(|| async { "<html>private-marker</html>" }),
                )
                .route(
                    "/empty/v1/auth/token/lookup-self",
                    get(|| async { Json(json!({"data":{}})) }),
                )
                .route(
                    "/denied/v1/auth/token/lookup-self",
                    get(|| async { (StatusCode::FORBIDDEN, "private-marker") }),
                ),
        )
        .await
        .unwrap();
    });
    let pool = PgPoolOptions::new()
        .connect_lazy(&std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap())
        .unwrap();
    let protector = Arc::new(AesGcmSecretProtector::new(&[5; 32]).unwrap());
    let resolver = PostgresSecretValueResolver::new(pool, protector).unwrap();
    for mode in ["html", "empty", "denied", "missing"] {
        let result = resolver
            .test_connection(&TestSecretProviderInput::New(
                fixture::scope(format!("http://{address}/{mode}"), "kv"),
                fixture::material("private-marker"),
            ))
            .await
            .unwrap();
        assert!(!result.success);
        assert!(!result.message.contains("private-marker"));
        assert_eq!(
            result.message.contains("verification unavailable"),
            mode == "missing"
        );
    }
    server.abort();
    let _ = server.await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn one_connection_pool_allows_revocation_while_a_record_is_read() {
    use citadel_bindings::{
        ExternalReference, SecretTestResult, SecretValueError,
        secret_providers::{ProviderReader, ProviderReaders, Values},
    };
    use futures_util::future::BoxFuture;
    struct RevokingReader {
        pool: sqlx::PgPool,
        secret: Uuid,
        calls: AtomicUsize,
    }
    impl ProviderReader for RevokingReader {
        fn probe<'a>(
            &'a self,
            _: &'a citadel_credentials::Scope,
            _: &'a citadel_credentials::Material,
            _: bool,
        ) -> BoxFuture<'a, Result<SecretTestResult, SecretValueError>> {
            panic!("Resolution must never probe the connection")
        }
        fn read<'a>(
            &'a self,
            _: &'a citadel_credentials::Scope,
            _: &'a citadel_credentials::Material,
            keys: &'a [ExternalReference],
        ) -> BoxFuture<'a, Result<Values, SecretValueError>> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                assert_eq!(keys.len(), 1);
                assert_eq!(keys[0].key(), "TOKEN");
                if keys[0].path() == Some("stall") {
                    tokio::time::pause();
                    return std::future::pending().await;
                }
                sqlx::query("DELETE FROM secretusegrants WHERE secretid=$1")
                    .bind(self.secret)
                    .execute(&self.pool)
                    .await
                    .unwrap();
                Ok(vec![zeroize::Zeroizing::new("discard-me".into())])
            })
        }
    }
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect(&url)
        .await
        .unwrap();
    let protector = Arc::new(AesGcmSecretProtector::new(&[5; 32]).unwrap());
    let (_, _, credential) = fixture::vault(
        &pool,
        protector.clone(),
        "https://vault.example.test".into(),
        "kv",
        "synthetic",
    )
    .await;
    let secret = Uuid::now_v7();
    let target = Uuid::now_v7();
    sqlx::query("INSERT INTO secretdefinitions(id,name,providertype,credentialid,externalpath,externalkey) VALUES($1,$1::text,'VaultCompatibleKvV2',$2,'fixture','TOKEN')")
        .bind(secret).bind(credential).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Stack',$2)")
        .bind(secret)
        .bind(target)
        .execute(&pool)
        .await
        .unwrap();
    let reader = Arc::new(RevokingReader {
        pool: pool.clone(),
        secret,
        calls: AtomicUsize::new(0),
    });
    let resolver = PostgresSecretValueResolver::with_readers(
        pool.clone(),
        protector.clone(),
        ProviderReaders {
            vault: reader.clone(),
            ..citadel_adapters::connectors::secret_readers().unwrap()
        },
    );
    let store = PostgresBindingRepository::new(pool.clone());
    let local = store
        .create_internal_secret(
            "LOCAL",
            &protector.protect(b"local").unwrap(),
            citadel_bindings::SecretUseScope::Global,
        )
        .await
        .unwrap();
    assert_eq!(
        resolver
            .resolve(local.id, "Stack", target)
            .await
            .unwrap()
            .as_str(),
        "local"
    );
    assert!(
        resolver
            .resolve(secret, "Stack", Uuid::now_v7())
            .await
            .is_err()
    );
    assert_eq!(reader.calls.load(Ordering::SeqCst), 0);
    assert!(resolver.resolve(secret, "Stack", target).await.is_err());
    assert_eq!(reader.calls.load(Ordering::SeqCst), 1);
    sqlx::query("UPDATE secretdefinitions SET externalpath='stall' WHERE id=$1")
        .bind(secret)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Stack',$2)")
        .bind(secret)
        .bind(target)
        .execute(&pool)
        .await
        .unwrap();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        resolver.resolve(secret, "Stack", target),
    )
    .await
    .unwrap();
    tokio::time::resume();
    assert!(
        matches!(result, Err(SecretValueError::External(message)) if message.contains("timed out"))
    );
    pool.close().await;
}
