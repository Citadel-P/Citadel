use super::*;
use citadel_credentials::{CreateCredential, CredentialService, Material, Scope};

// Preview requires neither an installed SOPS binary nor a connected credential.
pub(super) async fn preview(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    reader: &ActorPrincipal,
    platform: Uuid,
) {
    let ciphertext = "TOKEN=ENC[AES256_GCM,fixture]\nsops_age__list_0__map_recipient=age1fixture\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_version=3.13.3\nsops_mac=ENC[AES256_GCM,fixture]\n";
    let created = response_json(
        request(
            app,
            Method::POST,
            "/api/v1/deployments",
            Some(admin.clone()),
            Some(json!({
                "name":format!("preview-{platform}"),"platformId":platform,
                "spec":{"image":{"$type":"Local","imageId":"sha256:test"},
                    "sops":{"path":"app.env","content":ciphertext}}
            })),
        )
        .await,
    )
    .await;
    assert!(!created.to_string().contains("ENC["));
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let revision = created["spec"]["sops"]["revision"].as_str().unwrap();
    let path = format!("/api/v1/deployments/{id}");
    let preview = format!("{path}/sops/{revision}");
    let get = async |actor: &ActorPrincipal| {
        request(app, Method::GET, &preview, Some(actor.clone()), None).await
    };
    let response = get(admin).await;
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(
        response_json(response).await,
        json!({"revision":revision,"content":ciphertext})
    );
    let config = request(
        app,
        Method::GET,
        &format!("{path}/_cfg"),
        Some(admin.clone()),
        None,
    )
    .await;
    assert!(!response_json(config).await.to_string().contains("ENC["));
    authorization::set_read_access(pool, reader, &[id], false).await;
    assert_eq!(get(reader).await.status(), StatusCode::FORBIDDEN);
    let mut machine = admin.clone();
    machine.principal_type = AuthenticatedPrincipalType::ServiceAccount;
    assert_eq!(get(&machine).await.status(), StatusCode::FORBIDDEN);
    let replaced = request(
        app,
        Method::PATCH,
        &path,
        Some(admin.clone()),
        Some(json!({"rowVersion":created["rowVersion"],"spec":{"sops":{
            "path":"app.env","content":ciphertext.replace("TOKEN=", "OTHER=")
        }}})),
    )
    .await;
    assert_eq!(replaced.status(), StatusCode::OK);
    assert_eq!(get(admin).await.status(), StatusCode::CONFLICT);
}

// test-sops.sh provisions a temporary identity, pinned SOPS binary and encrypted test file.
pub(super) async fn verify(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    protector: Arc<dyn citadel_credentials::CredentialProtector>,
) {
    let Some(root) = std::env::var_os("CITADEL_TEST_SOPS_FIXTURE").map(std::path::PathBuf::from)
    else {
        return;
    };
    assert_eq!(
        std::path::PathBuf::from(std::env::var_os("CITADEL_DATA_ROOT").unwrap()),
        root.join("data")
    );
    let credentials = CredentialService::new(
        Arc::new(
            citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository::new(
                pool.clone(),
            ),
        ),
        protector,
    );
    let credential = credentials
        .create(
            admin.actor_id,
            true,
            CreateCredential {
                name: format!("age-{platform}"),
                description: None,
                tag_ids: vec![],
                scope: Scope {
                    project: None,
                    environment: None,
                    config: None,
                    mount_path: None,
                    method: citadel_credentials::Method::SopsAge,
                    destination: String::new(),
                },
                material: Material {
                    username: None,
                    secret: std::fs::read_to_string(root.join("sample.key")).unwrap(),
                },
            },
        )
        .await
        .unwrap();
    let send = async |method, path: &str, body| {
        let response = request(app, method, path, Some(admin.clone()), Some(body)).await;
        let status = response.status();
        let data = response_json(response).await;
        assert!(!data.to_string().contains("synthetic-A"));
        assert!(!data.to_string().contains("ENC["));
        assert_eq!(status, StatusCode::OK, "{data}");
        data
    };
    let created = send(
        Method::POST,
        "/api/v1/deployments",
        json!({
            "name":format!("sops-test-{platform}"),"platformId":platform,
            "spec":{"image":{"$type":"Local","imageId":"sha256:test"},"sops":{
                "path":"app.env","content":std::fs::read_to_string(root.join("A.env")).unwrap()
            }}
        }),
    )
    .await;
    assert_eq!(created["needsSopsCredential"], true);
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    let path = format!("/api/v1/deployments/{id}");
    let review = json!({"rowVersion":created["rowVersion"],"credentialId":credential.id});
    let verified = send(Method::POST, &format!("{path}/sops"), review.clone()).await;
    assert_eq!(verified["names"], json!(["DB_PASSWORD"]));
    let mut file = created["spec"]["sops"].clone();
    file["credentialId"] = json!(credential.id);
    file["materialRevision"] = verified["materialRevision"].clone();
    // A client cannot reuse an approval from another file revision.
    let mut stale = file.clone();
    stale["revision"] = json!(Uuid::now_v7());
    assert_eq!(
        request(
            app,
            Method::PATCH,
            &path,
            Some(admin.clone()),
            Some(json!({"rowVersion":created["rowVersion"],"spec":{"sops":stale}}))
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let bound = send(
        Method::PATCH,
        &path,
        json!({"rowVersion":created["rowVersion"],"spec":{"sops":file}}),
    )
    .await;
    assert_eq!(
        bound["spec"]["sops"]["credentialId"],
        credential.id.to_string()
    );
    assert!(
        credentials
            .delete(admin.actor_id, &[credential.id])
            .await
            .is_err()
    );
    assert_eq!(
        request(
            app,
            Method::POST,
            &format!("{path}/sops"),
            Some(admin.clone()),
            Some(review)
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let progress = send(Method::POST, "/api/v1/deployments/apply", json!({"id":id})).await;
    assert!(
        progress.to_string().contains("Decrypted 1 SOPS file"),
        "{progress}"
    );
    assert_eq!(
        progress.as_array().unwrap().last().unwrap()["progressMessage"],
        "Deployment is now running."
    );
    let current =
        response_json(request(app, Method::GET, &path, Some(admin.clone()), None).await).await;
    file["credentialId"] = Value::Null;
    file["materialRevision"] = Value::Null;
    let pending = send(
        Method::PATCH,
        &path,
        json!({"rowVersion":current["rowVersion"],"spec":{"sops":file}}),
    )
    .await;
    assert_eq!(pending["needsSopsCredential"], true);
    // A replacement cannot inherit the prior association even when the
    // request echoes the previous credential and its verified revision.
    let mut replacement = bound["spec"]["sops"].clone();
    replacement["content"] = json!(std::fs::read_to_string(root.join("B.env")).unwrap());
    let replaced = send(
        Method::PATCH,
        &path,
        json!({"rowVersion":pending["rowVersion"],"spec":{"sops":replacement}}),
    )
    .await;
    assert_eq!(replaced["needsSopsCredential"], true);
    let next = &replaced["spec"]["sops"];
    assert_ne!(next["revision"], file["revision"]);
    assert!(next["credentialId"].is_null());
    assert!(next["materialRevision"].is_null());
    credentials
        .delete(admin.actor_id, &[credential.id])
        .await
        .unwrap();
    let removed = send(
        Method::PATCH,
        &path,
        json!({"rowVersion":replaced["rowVersion"],"spec":{"sops":null}}),
    )
    .await;
    assert!(removed["spec"].get("sops").is_none());
    let events: Vec<String> =
        sqlx::query_scalar("SELECT info::text FROM activityevents WHERE resourceid=$1")
            .bind(id)
            .fetch_all(pool)
            .await
            .unwrap();
    assert!(!events.is_empty());
    assert!(
        events
            .iter()
            .all(|e| !e.contains("Sealed") && !e.contains("synthetic-A") && !e.contains("ENC["))
    );
}
