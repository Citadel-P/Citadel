use super::*;
#[path = "../support/sops.rs"]
mod fixture;

pub(super) async fn verify(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    base: &Value,
) {
    let root = std::env::var_os("CITADEL_TEST_SOPS_FIXTURE").map(std::path::PathBuf::from);
    let ciphertext = match &root {
        Some(dir) => std::fs::read_to_string(dir.join("A.env")).unwrap(),
        None => "TOKEN=ENC[AES256_GCM,fixture]\nsops_age__list_0__map_recipient=age1fixture\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_version=3.13.3\nsops_mac=ENC[AES256_GCM,fixture]\n".to_owned()
    };
    let send = async |method, path: &str, body| {
        let response = request(app, method, path, Some(admin.clone()), body).await;
        let status = response.status();
        let data = response_json(response).await;
        assert!(!data.to_string().contains("synthetic-A"));
        assert!(!data.to_string().contains("ENC["));
        assert_eq!(status, StatusCode::OK, "{data}");
        data
    };
    let mut spec = base.clone();
    spec["sops"] = json!({"path":"app.env","content":ciphertext});
    spec["configFiles"] = json!([{"path":"app.conf","target":"/etc/app.conf","content":"v1"}]);
    let collection = "/api/v1/swarmServices";
    let created = send(
        Method::POST,
        collection,
        Some(json!({
            "name":format!("sops-{platform}"),"platformId":platform,"spec":spec
        })),
    )
    .await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    let config_revision = created["spec"]["configFiles"][0]["revision"]
        .as_str()
        .unwrap();
    let path = format!("{collection}/{id}");
    let review = format!("{path}/sops");
    let apply = format!("{path}/apply");
    let revision = created["spec"]["sops"]["revision"].as_str().unwrap();
    let preview = format!("{review}/{revision}");
    let get = async |actor: &ActorPrincipal| {
        request(app, Method::GET, &preview, Some(actor.clone()), None).await
    };
    let response = get(admin).await;
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(
        response_json(response).await,
        json!({"revision":revision,"content":ciphertext})
    );
    let mut machine = admin.clone();
    machine.principal_type = AuthenticatedPrincipalType::ServiceAccount;
    assert_eq!(get(&machine).await.status(), StatusCode::FORBIDDEN);
    // A replacement spec without the private field preserves the original upload.
    let patch = async |current: &Value, spec: &Value| {
        send(
            Method::PATCH,
            &path,
            Some(json!({
                "rowVersion":current["rowVersion"],"spec":spec
            })),
        )
        .await
    };
    let mut current = patch(&created, base).await;
    assert_eq!(current["needsSopsCredential"], true);
    assert_eq!(current["spec"]["sops"]["revision"], revision);
    let blocked = send(Method::POST, &apply, None).await;
    assert!(
        blocked[0]["errorMessage"]
            .as_str()
            .unwrap()
            .contains("age credential")
    );
    let mut spec = base.clone();
    if let Some(root) = root {
        let (credentials, credential) =
            fixture::age_credential(pool, admin, platform, test_protector(), &root).await;
        let verified = send(
            Method::POST,
            &review,
            Some(json!({
                "rowVersion":current["rowVersion"],"credentialId":credential.id
            })),
        )
        .await;
        assert_eq!(verified["names"], json!(["DB_PASSWORD"]));
        spec["sops"] = current["spec"]["sops"].clone();
        spec["sops"]["credentialId"] = json!(credential.id);
        spec["sops"]["materialRevision"] = verified["materialRevision"].clone();
        // A successful test does not bind the credential. Save rechecks the
        // proposed environment, which can differ from the one just tested.
        let mut conflicting = spec.clone();
        conflicting["environment"] = json!(["DB_PASSWORD=duplicate"]);
        let rejected = request(
            app,
            Method::PATCH,
            &path,
            Some(admin.clone()),
            Some(json!({"rowVersion":current["rowVersion"],"spec":conflicting})),
        )
        .await;
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
        let error = response_json(rejected).await.to_string();
        assert!(error.contains("Remove the duplicate"));
        assert!(!error.contains("synthetic-A"));
        let unchanged = send(Method::GET, &path, None).await;
        assert_eq!(unchanged["needsSopsCredential"], true);
        assert_eq!(unchanged["rowVersion"], current["rowVersion"]);
        let bound = patch(&current, &spec).await;
        assert!(bound.get("needsSopsCredential").is_none());
        assert!(
            credentials
                .delete(admin.actor_id, &[credential.id])
                .await
                .is_err()
        );
        let progress = send(Method::POST, &apply, None).await;
        assert!(
            progress.to_string().contains("Decrypted 1 SOPS file"),
            "{progress}"
        );
        assert_eq!(
            progress.as_array().unwrap().last().unwrap()["isCompleted"],
            true
        );
        // This fake runtime never publishes a live projection.
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT health FROM swarmservices WHERE id=$1")
                .bind(id)
                .fetch_one(pool)
                .await
                .unwrap(),
            "Healthy"
        );
        current = send(Method::GET, &path, None).await;
        spec["sops"]["credentialId"] = Value::Null;
        spec["sops"]["materialRevision"] = Value::Null;
        current = patch(&current, &spec).await;
        assert_eq!(current["needsSopsCredential"], true);
        credentials
            .delete(admin.actor_id, &[credential.id])
            .await
            .unwrap();
    }
    spec["sops"] = Value::Null;
    let removed = patch(&current, &spec).await;
    assert!(removed["spec"]["sops"].is_null());
    // Neither binding changes nor file removal resubmit unrelated configuration files.
    let detail = send(Method::GET, &path, None).await;
    let config = &detail["spec"]["configFiles"][0];
    assert_eq!(config["revision"], config_revision);
    assert_eq!(config["content"], "v1");
    assert_eq!(get(admin).await.status(), StatusCode::CONFLICT);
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
    assert_eq!(
        request(
            app,
            Method::DELETE,
            collection,
            Some(admin.clone()),
            Some(json!([id]))
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
}
