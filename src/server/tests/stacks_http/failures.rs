use super::*;

pub(super) fn ownership_conflict() -> StackError {
    StackError::ProjectOwnership {
        resource: "Network",
        detail: "Network \"private_default\" already exists. Check its owner.".into(),
    }
}

pub(super) async fn verify(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform_id: Uuid,
    runtime: &CompletingStackRuntime,
) {
    let compose =
        "services:\n  web:\n    image: nginx:alpine\n    environment:\n      API_KEY: ${API_KEY}\n";
    let created = response_json(request(app, Method::POST, "/api/v1/stacks", Some(admin.clone()), Some(json!({
        "name": format!("failed-stack-{}", Uuid::now_v7()), "platformId": platform_id,
        "stackSource": "WebEditor", "spec": {"$type": "WebEditor", "composeFile": compose, "updateBehavior": "Disabled"},
    }))).await).await;
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    runtime.apply_failure.store(2, Ordering::Relaxed);
    let response = request(
        app,
        Method::POST,
        "/api/v1/stacks/apply",
        Some(admin.clone()),
        Some(json!({"id": id})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let progress = response_json(response).await;
    runtime.apply_failure.store(0, Ordering::Relaxed);
    assert!(
        progress
            .to_string()
            .contains("port 8080 is already allocated"),
        "{progress}"
    );
    assert!(!progress.to_string().contains("fixture-secret-value"));
    let items = progress.as_array().unwrap();
    assert_eq!(
        items.last().unwrap()["message"],
        "Stack deployment failed (exit code 1)."
    );
    let pulled = items
        .iter()
        .find(|item| item["progressMessage"] == "demo-app Pulled")
        .unwrap();
    assert!(pulled["severity"].is_null());
    for item in items.iter().filter(|item| {
        item["progressMessage"]
            .as_str()
            .is_some_and(|text| text.contains("Error response from daemon"))
    }) {
        assert_eq!(item["severity"], "error");
    }

    let (event, info): (Uuid,Value) = sqlx::query_as("SELECT id,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackApplied' AND status='Failure' ORDER BY createdat DESC LIMIT 1")
        .bind(id).fetch_one(pool).await.unwrap();
    assert!(
        info["Result"]["Message"]
            .as_str()
            .unwrap()
            .contains("port 8080 is already allocated")
    );
    assert!(!info.to_string().contains("fixture-secret-value"));
    let summary = info["Result"]["Message"].as_str().unwrap();
    assert!(!summary.contains("Pulled"));
    assert!(!summary.contains("Container demo-app-agent"));
    assert_eq!(summary.matches("Error response from daemon").count(), 1);

    assert!(info["Stack"]["StackRelease"]["Spec"]["ComposeFile"].is_null());
    assert_eq!(info["Stack"]["StackRelease"]["FileSnapshot"], "Snapshot");
    let attempted = request(
        app,
        Method::POST,
        &format!("/api/v1/stacks/{id}/activities/files"),
        Some(admin.clone()),
        Some(json!({"activityId":event, "platformId":platform_id, "stackSource":"WebEditor"})),
    )
    .await;
    assert_eq!(attempted.status(), StatusCode::OK);
    let inputs = response_json(attempted).await;
    assert_eq!(inputs[0]["content"], compose);
    assert!(inputs[0]["original"].is_null());
    let detail = response_json(
        request(
            app,
            Method::GET,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(detail["status"], "Failed");
    assert!(
        detail
            .to_string()
            .contains("port 8080 is already allocated")
    );
    runtime.ownership_conflict.store(true, Ordering::Relaxed);
    verify_ownership_visibility(app, pool, admin, platform_id, id).await;
    runtime.ownership_conflict.store(false, Ordering::Relaxed);
    assert_eq!(
        request(
            app,
            Method::DELETE,
            "/api/v1/stacks",
            Some(admin.clone()),
            Some(json!([id]))
        )
        .await
        .status(),
        StatusCode::NO_CONTENT,
    );
}

async fn verify_ownership_visibility(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    stack: Uuid,
) {
    let actor = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(actor)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(gen_random_uuid(),$1,4,$2,2,$3)")
        .bind(actor).bind(stack).bind(citadel_primitives::SpecificPermission::Apply as i32)
        .execute(pool).await.unwrap();
    let operator = ActorPrincipal {
        subject_id: actor,
        actor_id: ActorId::new(actor),
        name: "Stack operator".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec![],
    };
    for (principal, visible) in [(admin, true), (&operator, false), (&operator, true)] {
        if visible && principal.actor_id == operator.actor_id {
            sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(gen_random_uuid(),$1,1,$2,0,0)")
                .bind(actor).bind(platform).execute(pool).await.unwrap();
        }
        let response = request(
            app,
            Method::POST,
            "/api/v1/stacks/apply",
            Some(principal.clone()),
            Some(json!({"id":stack})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let progress = response_json(response).await;
        let message = &progress.as_array().unwrap().last().unwrap()["message"];
        assert!(message.as_str().unwrap().contains("Network"), "{progress}");
        assert_eq!(progress.to_string().contains("private_default"), visible);
        let stored: String = sqlx::query_scalar("SELECT info::jsonb->'Result'->>'Message' FROM activityevents WHERE resourceid=$1 AND eventtype='StackApplied' ORDER BY createdat DESC LIMIT 1")
            .bind(stack).fetch_one(pool).await.unwrap();
        assert_eq!(stored, ownership_conflict().to_string());

        let response = request(
            app,
            Method::DELETE,
            "/api/v1/stacks",
            Some(principal.clone()),
            Some(json!([stack])),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = response_json(response).await.to_string();
        assert!(body.contains("Network"), "{body}");
        assert_eq!(body.contains("private_default"), visible);
    }
}
