use super::*;
use citadel_adapters::persistence::postgres::identity::users::repository::PostgresUserRepository;
use citadel_identity::{ResourceAccessInput, UserRepository};
use citadel_primitives::PermissionLevel;

pub(super) async fn verify(
    app: &Router,
    db: &PgPool,
    admin: &ActorPrincipal,
    store: &PostgresScriptRepository,
    action: &Value,
    hub: &citadel_server::realtime::RealtimeHub,
) {
    let id = Uuid::parse_str(action["id"].as_str().unwrap()).unwrap();
    let path = format!("/api/v1/scripts/{id}/test");
    let code = "console.log('draft-only', args.message);";
    let writer = actor(db, false).await;
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,2,$3,$4,0)")
        .bind(Uuid::now_v7()).bind(writer.actor_id.value()).bind(id)
        .bind(citadel_primitives::ResourceType::Script as i32)
        .execute(db).await.unwrap();
    assert_eq!(
        request(
            app,
            Method::POST,
            &path,
            Some(writer.clone()),
            Some(json!({"code":code}))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN,
        "Write permission alone must not allow running a draft"
    );
    assert!(store.list_runs(id, 10).await.unwrap().is_empty());
    let mut changes = hub.subscribe();
    for invalid in [" ".to_owned(), "x".repeat(256 * 1024 + 1)] {
        let result = body(
            request(
                app,
                Method::POST,
                &path,
                Some(admin.clone()),
                Some(json!({"code":invalid})),
            )
            .await,
        )
        .await;
        assert_eq!(result[0]["error"]["code"], 400);
        assert!(
            matches!(
                changes.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            ),
            "a rejected draft must not refresh scripts"
        );
        assert!(store.list_runs(id, 10).await.unwrap().is_empty());
    }
    let tested = body(
        request(
            app,
            Method::POST,
            &path,
            Some(admin.clone()),
            Some(json!({
                "code":code,"argsJson":"{\"message\":\"edited\"}","timeoutSeconds":1
            })),
        )
        .await,
    )
    .await;
    assert_eq!(
        tested.as_array().unwrap().last().unwrap()["status"],
        "Succeeded"
    );
    assert!(tested.to_string().contains("draft-only edited"));
    assert!(!tested.to_string().contains("disabled test"));
    let latest = store.list_runs(id, 1).await.unwrap().remove(0);
    let run = store.get_run(id, latest.id).await.unwrap();
    assert_eq!(run.code_snapshot.as_deref(), Some(code));
    assert_eq!(run.code_hash, citadel_scripts::code_hash(code));
    assert_eq!(
        serde_json::from_str::<Value>(&run.args_json).unwrap(),
        json!({"message":"edited"})
    );
    assert_eq!(run.timeout_seconds, 10);
    assert_eq!(run.trigger, "Test");
    let saved = store.get(id).await.unwrap();
    assert_eq!(saved.code, action["code"].as_str().unwrap());
    assert_eq!(
        saved.default_args_json,
        action["defaultArgsJson"].as_str().unwrap()
    );
    assert_eq!(saved.run_as_actor_id, run.run_as_actor_id);
    assert!(!saved.enabled);

    // A resource-specific Execute grant allows tests; omission still uses saved code.
    // Use the mutation path so the previously cached Write grant is invalidated.
    let users = PostgresUserRepository::new(db.clone());
    let mut access = ResourceAccessInput {
        resource_type: citadel_primitives::ResourceType::Script,
        resource_id: id,
        permission_level: PermissionLevel::Write,
        specific_permissions: vec![],
    };
    users
        .remove_resource_access(
            writer.subject_id,
            &access,
            admin.actor_id,
            chrono::Utc::now(),
        )
        .await
        .unwrap();
    access.permission_level = PermissionLevel::Execute;
    users
        .add_resource_access(
            writer.subject_id,
            &access,
            admin.actor_id,
            chrono::Utc::now(),
            true,
        )
        .await
        .unwrap();
    let before = store.list_runs(id, 100).await.unwrap().len();
    assert_eq!(
        request(
            app,
            Method::POST,
            &path,
            Some(writer.clone()),
            Some(json!({"code": code}))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN,
        "Execute must not delegate editing code under another User's identity"
    );
    assert_eq!(store.list_runs(id, 100).await.unwrap().len(), before);
    let response = request(app, Method::POST, &path, Some(writer), None).await;
    let status = response.status();
    let tested = body(response).await;
    assert_eq!(status, StatusCode::OK, "{tested}");
    assert_eq!(
        tested.as_array().unwrap().last().unwrap()["status"],
        "Succeeded"
    );
    assert!(tested.to_string().contains("disabled test"));
}
