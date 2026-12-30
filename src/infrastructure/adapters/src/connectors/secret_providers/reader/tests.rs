use super::super::{
    doppler::{MAX_URL, chunks},
    generated::{doppler::*, infisical::*},
    http::{bearer, payload},
    infisical::check_expiry,
    wire::Object,
};
use super::*;
use citadel_bindings::{ExternalReference, secret_providers::ProviderReader};
use citadel_credentials::{Material, Method, Scope};
use futures_util::stream;
use reqwest::Url;
use reqwest::header::AUTHORIZATION;
use tokio::time::Instant;

use axum::{
    Json, Router,
    extract::{Path, Query},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use uuid::Uuid;

fn doppler(key: &str) -> ExternalReference {
    ExternalReference::Doppler {
        credential_id: Uuid::now_v7(),
        key: key.into(),
    }
}

fn infisical(folder: &str, key: &str) -> ExternalReference {
    ExternalReference::Infisical {
        credential_id: Uuid::now_v7(),
        folder: folder.into(),
        key: key.into(),
    }
}

#[test]
fn generated_contracts_reject_ambiguous_and_incomplete_responses() {
    for raw in [
        r#"{"secrets":{"A":{"computed":""},"A":{"computed":"x"}}}"#,
        r#"{"secrets":{"A":["not-an-object"]}}"#,
        r#"{"secrets":{"A":{"computed":null}}}"#,
        r#"{"secrets":{"A":{"computed":false}}}"#,
        r#"{"secrets":{"A":{"raw":"private"}}}"#,
        r#"{"secrets":{"A":{"computed":"x","computed":"y"}}}"#,
    ] {
        assert!(serde_json::from_str::<DopplerListResponse>(raw).is_err());
    }
    assert!(serde_json::from_str::<InfisicalRead>(r#"{"secret":{"secretValue":"x"}}"#).is_err());
    assert!(
        serde_json::from_str::<InfisicalRead>(
            r#"{"secret":["prod","A","/","private",false,"shared","payments"]}"#
        )
        .is_err()
    );
    assert!(serde_json::from_str::<InfisicalToken>(r#"{"accessToken":"x"}"#).is_err());
    assert!(
        serde_json::from_str::<InfisicalToken>(
            r#"{"accessToken":"x","tokenType":"Bearer","expiresIn":-1,"accessTokenMaxTTL":0}"#
        )
        .is_err()
    );
    assert!(
        serde_json::from_str::<Object<InfisicalToken>>(r#"["private",0,60,"Bearer"]"#).is_err()
    );
    assert!(check_expiry(Some(Instant::now())).is_err());
    assert!(bearer("test").unwrap().is_sensitive());
}

#[test]
fn filtered_chunks_always_include_scope_and_bound_encoded_length() {
    assert!(chunks("p", "c", &[]).unwrap().is_empty());
    let keys = (0..129)
        .map(|i| doppler(&format!("KEY{i}")))
        .collect::<Vec<_>>();
    assert_eq!(chunks("p", "c", &keys).unwrap().len(), 3);
    let long = (0..64)
        .map(|i| doppler(&format!("{}{}", "X".repeat(220), i)))
        .collect::<Vec<_>>();
    let pages = chunks("p", "c", &long).unwrap();
    assert!(pages.len() > 1);
    for (url, range) in pages {
        assert!(url.as_str().len() <= MAX_URL);
        assert!(
            url.as_str()
                .starts_with("https://api.doppler.com/v3/configs/config/secrets?")
        );
        assert!(!range.is_empty());
        assert!(
            url.as_str()
                .ends_with("%2CDOPPLER_PROJECT%2CDOPPLER_CONFIG")
        );
    }
}

fn settings() -> (Scope, Material) {
    (
        Scope {
            method: Method::Doppler,
            destination: "https://api.doppler.com".into(),
            project: Some("payments".into()),
            config: Some("prod".into()),
            mount_path: None,
            environment: None,
        },
        Material {
            username: None,
            secret: "dp.st.prod.fixture".into(),
        },
    )
}

#[tokio::test]
async fn each_reader_rejects_mismatched_methods_before_transport() {
    let readers = secret_readers().unwrap();
    assert!(readers.file_decryptor(Method::SopsAge).is_some());
    let (mut scope, material) = settings();
    for method in [Method::VaultKvV2, Method::Infisical, Method::Doppler] {
        assert!(readers.file_decryptor(method).is_none());
        let reader = readers.get(method).unwrap();
        scope.method = method;
        assert!(
            reader
                .read(&scope, &material, &[])
                .await
                .unwrap()
                .is_empty()
        );
        let other = if method == Method::Doppler {
            infisical("/", "KEY")
        } else {
            doppler("KEY")
        };
        assert!(reader.read(&scope, &material, &[other]).await.is_err());
        scope.method = Method::SopsAge;
        assert!(reader.probe(&scope, &material, true).await.is_err());
        assert!(reader.read(&scope, &material, &[]).await.is_err());
    }
    for method in [Method::SopsAge, Method::Token, Method::DockerHub] {
        assert!(readers.get(method).is_none());
    }
}

#[tokio::test]
async fn batched_reads_require_every_position_exactly_once() {
    for indices in [vec![0], vec![0, 0, 1], vec![1, 2]] {
        let chunks = stream::iter(
            indices
                .into_iter()
                .map(|i| async move { Ok((i, vec![zeroize::Zeroizing::new(String::new())])) }),
        );
        assert!(collect(chunks, 2).await.is_err());
    }
}

async fn serve(app: Router) -> (DopplerProvider, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let reader = DopplerProvider {
        client: http::client().unwrap(),
        fixture: Some(Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap()),
    };
    (
        reader,
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() }),
    )
}

#[tokio::test]
async fn doppler_access_accepts_managed_environment_without_returning_it() {
    let app = Router::new().route(
        "/v3/configs/config/secrets",
        get(|| async {
            Json(json!({"secrets": {
                "DOPPLER_PROJECT": {"computed": "payments"},
                "DOPPLER_CONFIG": {"computed": "prod_blue"},
                "DOPPLER_ENVIRONMENT": {"computed": "prod"},
                "DATABASE_PASSWORD": {"computed": "fixture-value"}
            }}))
        }),
    );
    let (reader, server) = serve(app).await;
    let (mut scope, material) = settings();
    scope.config = Some("prod_blue".into());
    let values = reader
        .read(&scope, &material, &[doppler("DATABASE_PASSWORD")])
        .await;
    server.abort();
    let _ = server.await;
    let values = values.unwrap();
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].as_str(), "fixture-value");
}

#[tokio::test]
async fn filtered_doppler_access_checks_scope_on_every_read() {
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let secrets = move |headers: HeaderMap, Query(query): Query<HashMap<String, String>>| async move {
        assert_eq!(headers[AUTHORIZATION], "Bearer dp.st.prod.fixture");
        assert_eq!(query.len(), 5);
        assert_eq!(query["project"], "payments");
        assert_eq!(query["config"], "prod");
        assert_eq!(
            query["secrets"],
            "PRIMARY_DB_URL,EMPTY,DOPPLER_PROJECT,DOPPLER_CONFIG"
        );
        assert_eq!(query["include_dynamic_secrets"], "false");
        assert_eq!(query["include_managed_secrets"], "true");
        let mut entries = json!({
            "DOPPLER_CONFIG": {"computed": "prod"},
            "DOPPLER_PROJECT": {"computed": "payments"},
            "PRIMARY_DB_URL": {"computed": " $LITERAL\n", "raw": "private"},
            "EMPTY": {"computed": ""}
        });
        match calls.fetch_add(1, Ordering::SeqCst) {
            0 => {}
            1 => {
                entries["DOPPLER_CONFIG"]["computed"] = json!("private");
                entries["DOPPLER_ENVIRONMENT"] = json!({"computed": "prod"});
            }
            2 => {
                entries.as_object_mut().unwrap().remove("DOPPLER_PROJECT");
            }
            3 => {
                entries.as_object_mut().unwrap().remove("EMPTY");
            }
            _ => entries["UNRELATED"] = json!({"computed":"private"}),
        }
        Json(json!({"secrets": entries}))
    };
    let app = Router::new()
        .route(
            "/v3/me",
            get(|| async { Json(json!({"token_preview":"private"})) }),
        )
        .route("/v3/configs/config/secrets", get(secrets));
    let (reader, server) = serve(app).await;
    let (scope, material) = settings();
    let probe = reader.probe(&scope, &material, true).await.unwrap();
    assert!(!probe.success && !probe.message.contains("private"));
    let keys = [doppler("PRIMARY_DB_URL"), doppler("EMPTY")];
    reader.read(&scope, &material, &[]).await.unwrap();
    let values = reader.read(&scope, &material, &keys).await.unwrap();
    assert_eq!(values[0].as_str(), " $LITERAL\n");
    assert!(values[1].is_empty());
    for expected in [
        "does not match the saved project or config",
        "omitted the project or config",
        "Requested key is missing or access was denied",
        "returned unrequested secrets",
    ] {
        let error = reader.read(&scope, &material, &keys).await.unwrap_err();
        assert!(error.to_string().contains(expected));
        assert!(!error.to_string().contains("private"));
    }
    assert_eq!(count.load(Ordering::SeqCst), 5);
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn infisical_uses_one_login_per_batch_and_exact_folder_reads() {
    let logins = Arc::new(AtomicUsize::new(0));
    let reads = Arc::new(AtomicUsize::new(0));
    let auth = logins.clone();
    let fetched = reads.clone();
    let login = move |Json(body): Json<Value>| async move {
        assert_eq!(body, json!({"clientId":"client","clientSecret":"fixture"}));
        auth.fetch_add(1, Ordering::SeqCst);
        Json(json!({
            "accessToken": "short-lived",
            "tokenType": "Bearer",
            "expiresIn": 60,
            "accessTokenMaxTTL": 0
        }))
    };
    let secret = move |headers: HeaderMap,
                       Path(key): Path<String>,
                       Query(q): Query<HashMap<String, String>>| async move {
        assert_eq!(headers[AUTHORIZATION], "Bearer short-lived");
        assert_eq!(q.len(), 7);
        for (field, expected) in [
            ("projectId", "payments"),
            ("environment", "prod"),
            ("type", "shared"),
            ("includeImports", "false"),
            ("expandSecretReferences", "true"),
            ("viewSecretValue", "true"),
        ] {
            assert_eq!(q[field], expected)
        }
        assert_eq!(
            q["secretPath"],
            if key == "PRIMARY_DB_URL" { "/api" } else { "/" }
        );
        fetched.fetch_add(1, Ordering::SeqCst);
        Json(json!({"secret": {
            "workspace": if key=="WRONG" {"other"} else {"payments"},
            "environment": "prod",
            "secretPath": q["secretPath"],
            "secretKey": key,
            "type": "shared",
            "secretValueHidden": key=="HIDDEN",
            "secretValue": " $literal\nΩ "
        }}))
    };
    let app = Router::new()
        .route("/proxy/api/v1/auth/universal-auth/login", post(login))
        .route("/proxy/api/v4/secrets/{key}", get(secret));
    let (reader, server) = serve(app).await;
    let (mut scope, mut material) = settings();
    scope.method = Method::Infisical;
    scope.destination = format!("{}proxy", reader.fixture.as_ref().unwrap());
    let reader = InfisicalProvider {
        client: reader.client,
    };
    scope.environment = scope.config.take();
    material.username = Some("client".into());
    material.secret = "fixture".into();
    for _ in 0..2 {
        let values = reader
            .read(
                &scope,
                &material,
                &[infisical("/", "ROOT"), infisical("/api", "PRIMARY_DB_URL")],
            )
            .await
            .unwrap();
        assert_eq!(values[0].as_str(), " $literal\nΩ ");
    }
    assert_eq!(logins.load(Ordering::SeqCst), 2);
    assert_eq!(reads.load(Ordering::SeqCst), 4);
    let probe = reader.probe(&scope, &material, true).await.unwrap();
    assert!(probe.success && probe.message.contains("Test access"));
    assert_eq!(logins.load(Ordering::SeqCst), 3);
    assert_eq!(reads.load(Ordering::SeqCst), 4);
    for key in ["HIDDEN", "WRONG"] {
        assert!(
            reader
                .read(
                    &scope,
                    &material,
                    &[infisical("/", "ROOT"), infisical("/", key)]
                )
                .await
                .is_err()
        );
    }
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn unsafe_responses_are_bounded_and_redacted() {
    let app = Router::new()
        .route(
            "/v3/me",
            get(|| async { String::from("x").repeat(http::MAX_BYTES + 1) }),
        )
        .route(
            "/{status}",
            get(|Path(status): Path<u16>| async move {
                (
                    StatusCode::from_u16(status).unwrap(),
                    [("location", "/v3/me")],
                    "token-private",
                )
            }),
        );
    let (reader, server) = serve(app).await;
    let (scope, material) = settings();
    assert!(
        reader
            .probe(&scope, &material, true)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("1 MiB")
    );
    for code in [200, 302, 401, 403, 404, 429, 500] {
        let response = reader
            .client
            .get(format!("{}{code}", reader.fixture.as_ref().unwrap()))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), code);
        let message = payload::<DopplerIdentity>(response)
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(!message.contains("private") && !message.contains("127.0.0.1"));
    }
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn first_failed_read_cancels_the_batch_and_leaves_queued_reads_unstarted() {
    let gate = tokio::sync::Semaphore::new(0);
    let started = AtomicUsize::new(0);
    let requests = stream::iter((0..10).map(|_| async {
        started.fetch_add(1, Ordering::SeqCst);
        let _permit = gate.acquire().await.unwrap();
        Err(invalid())
    }));
    let mut batch = Box::pin(collect(requests, 10));
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.load(Ordering::SeqCst), 4);
    gate.add_permits(1);
    assert!(matches!(
        futures_util::poll!(&mut batch),
        std::task::Poll::Ready(Err(_))
    ));
    assert_eq!(started.load(Ordering::SeqCst), 4);
    assert_eq!(gate.available_permits(), 1);
}
