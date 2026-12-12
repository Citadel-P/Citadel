use super::*;
use citadel_stacks::StackRepository;

pub(super) async fn verify(app: &Router, admin: &ActorPrincipal, id: Uuid) {
    let metadata = format!("/api/v1/stacks/{id}/_metadata");
    // Deferred extraction must preserve authorization before validation errors.
    let response = request(
        app,
        Method::PATCH,
        &metadata,
        None,
        Some(json!({"description": 42})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = request(
        app,
        Method::PATCH,
        &metadata,
        Some(admin.clone()),
        Some(json!({"description": 42})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    for (patch, expected) in [
        (json!({"description": "metadata"}), json!("metadata")),
        (json!({}), json!("metadata")),
        (json!({"description": null}), Value::Null),
    ] {
        let response = request(
            app,
            Method::PATCH,
            &metadata,
            Some(admin.clone()),
            Some(patch),
        )
        .await;
        let status = response.status();
        let body = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["description"], expected);
    }
    let response = request(
        app,
        Method::GET,
        &format!("/api/v1/stacks/{id}/duplicate-draft"),
        Some(admin.clone()),
        None,
    )
    .await;
    let status = response.status();
    let body = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut draft = body["draft"].clone();
    assert_eq!(draft["duplicateSource"]["resourceType"], "Stack");
    assert_eq!(draft["duplicateSource"]["resourceId"], id.to_string());
    assert_eq!(draft["spec"]["updateBehavior"], "Disabled");
    let mut forged = draft.clone();
    forged["spec"]["updateBehavior"] = json!("StackAutoDeploy");
    assert_eq!(
        request(
            app,
            Method::POST,
            "/api/v1/stacks",
            Some(admin.clone()),
            Some(forged)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(draft["driftPolicy"]["mode"], "DetectOnly");
    assert_eq!(draft["driftPolicy"]["autoStartStoppedContainers"], false);
    assert_eq!(draft["driftPolicy"]["autoResumePausedContainers"], false);
    assert_eq!(draft["driftPolicy"]["removeExtraContainers"], false);
    let mut forged = draft.clone();
    forged["spec"]["postDeploy"] = json!({"commands": ["touch /production"]});
    assert_eq!(
        request(
            app,
            Method::POST,
            "/api/v1/stacks",
            Some(admin.clone()),
            Some(forged)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let typed: citadel_server::api::resources::stacks::requests::CreateStackInput =
        serde_json::from_value(draft.clone()).unwrap();
    assert!(citadel_stacks::CreateStack::try_from(typed).is_ok());
    draft["duplicateSource"]["resourceType"] = json!("Deployment");
    let response = request(
        app,
        Method::POST,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(draft),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

pub(super) async fn host_commands(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    id: Uuid,
) {
    let writer = super::import_authorization::actor(pool, admin, true, Some(platform), false).await;
    let path = format!("/api/v1/stacks/{id}");
    let hook = json!({"spec":{"preDeploy":{"path":".","commands":["true"]}}});
    for (actor, status) in [(&writer, StatusCode::FORBIDDEN), (admin, StatusCode::OK)] {
        let response = request(
            app,
            Method::PATCH,
            &path,
            Some(actor.clone()),
            Some(hook.clone()),
        )
        .await;
        assert_eq!(response.status(), status);
    }
    let store = PostgresStackRepository::new(pool.clone());
    assert!(matches!(
        store
            .claim_apply(ActorId::new(SYSTEM_ACTOR_ID), true, id, None, None)
            .await,
        Err(StackError::Forbidden)
    ));
    let automation = super::import_authorization::actor(pool, admin, false, None, true).await;
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(automation.actor_id.value())
        .bind(ADMIN_ROLE_ID)
        .execute(pool)
        .await
        .unwrap();
    assert!(matches!(
        store
            .claim_apply(automation.actor_id, true, id, None, None)
            .await,
        Err(StackError::Forbidden)
    ));
    let response = request(
        app,
        Method::PATCH,
        &path,
        Some(writer),
        Some(json!({"spec":{"preDeploy":null}})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

pub(super) async fn private_files(app: &Router, admin: &ActorPrincipal, platform: Uuid) -> Uuid {
    let text = "SITE_NAME=private-sentinel\r\n";
    let created = request(
        app,
        Method::POST,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(json!({
            "name": format!("files-{}", Uuid::now_v7()),
            "platformId": platform,
            "stackSource": "WebEditor",
            "spec": {
                "$type": "WebEditor",
                "composeFile": "services:\n  web: { image: nginx, env_file: .env }",
                "updateBehavior": "Disabled",
                "files": [{"path": ".env", "kind": "Environment", "content": text, "project": true}]
            }
        })),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let created = response_json(created).await;
    assert!(!created.to_string().contains("private-sentinel"));
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let path = format!("/api/v1/stacks/{id}/files");
    let list = request(app, Method::GET, &path, Some(admin.clone()), None).await;
    assert_eq!(list.status(), StatusCode::OK);
    let files = response_json(list).await;
    assert_eq!(files[0]["path"], ".env");
    assert!(files[0].get("content").is_none());
    let revision = files[0]["revision"].as_str().unwrap();
    let path = format!("{path}?revision={revision}");
    assert_eq!(
        request(app, Method::GET, &path, None, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    for path in [format!("{path}&download=true"), path] {
        let revealed = request(app, Method::GET, &path, Some(admin.clone()), None).await;
        assert_eq!(revealed.status(), StatusCode::OK);
        assert!(
            revealed.headers()["cache-control"]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        assert_eq!(response_json(revealed).await[0]["content"], text);
    }
    id
}
