use super::*;

pub(super) async fn verify(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
) {
    let path = "/api/v1/stacks/preflight/swarm";
    let input = json!({"name":"preflight","platformId":platform,"stackSource":"WebEditor",
        "spec":{"$type":"WebEditor","composeFile":"services:\n  web:\n    image: nginx:alpine\n", "destroyBeforeDeploy":false}});
    assert_eq!(
        request(app, Method::POST, path, None, Some(input.clone()))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    sqlx::query("UPDATE platforms SET platformdescriptor=$2 WHERE id=$1")
        .bind(platform)
        .bind(json!({"$type":"DockerSwarm","controlAvailable":true,"localNodeState":"active"}))
        .execute(pool)
        .await
        .unwrap();
    let response = request(
        app,
        Method::POST,
        path,
        Some(admin.clone()),
        Some(input.clone()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_json(response).await["isCompatible"], true);
    let mut invalid = input.clone();
    invalid["spec"]["destroyBeforeDeploy"] = json!(true);
    let response =
        response_json(request(app, Method::POST, path, Some(admin.clone()), Some(invalid)).await)
            .await;
    assert_eq!(response["isCompatible"], false);
    assert!(
        response["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["code"] == "stack.destroy_before_deploy")
    );
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform)
        .execute(pool)
        .await
        .unwrap();
    let response =
        response_json(request(app, Method::POST, path, Some(admin.clone()), Some(input)).await)
            .await;
    assert_eq!(response["isCompatible"], false);
    assert!(
        response["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["code"] == "platform.offline")
    );
    sqlx::query("UPDATE platforms SET status='Online' WHERE id=$1")
        .bind(platform)
        .execute(pool)
        .await
        .unwrap();
}

#[derive(Default)]
pub(super) struct StateNotifications {
    pub(super) processing: Mutex<Vec<Uuid>>,
    pub(super) failed: Mutex<Vec<Uuid>>,
    settled: Mutex<Vec<Uuid>>,
}

impl StackChangeNotifier for StateNotifications {
    fn changed(&self, id: Uuid, event: &'static str) {
        if event == "processing" {
            self.processing.lock().unwrap().push(id);
        } else if event == "failed" {
            self.failed.lock().unwrap().push(id);
        } else if event == "stateChanged" {
            self.settled.lock().unwrap().push(id);
        }
    }
}

pub(super) async fn denied_batch_releases_claims(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    first: Uuid,
    runtime: &CompletingStackRuntime,
    notifications: &StateNotifications,
) {
    let second = response_json(request(app, Method::POST, "/api/v1/stacks", Some(admin.clone()), Some(json!({
        "name":format!("batch-denied-{first}"),"platformId":platform, "stackSource":"WebEditor",
        "spec":{"$type":"WebEditor","composeFile":"services: {web: {image: nginx:alpine}}","updateBehavior":"Disabled","destroyBeforeDeploy":false}
    }))).await).await;
    let second = Uuid::parse_str(second["id"].as_str().unwrap()).unwrap();
    let later = first.max(second);
    *runtime.denied_start.lock().unwrap() = Some(later);
    notifications.processing.lock().unwrap().clear();
    notifications.settled.lock().unwrap().clear();
    let count = runtime.state_commands.load(Ordering::Relaxed);
    let response = request(
        app,
        Method::POST,
        "/api/v1/stacks/start",
        Some(admin.clone()),
        Some(json!([first, second])),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(runtime.state_commands.load(Ordering::Relaxed), count);
    let mut expected = [first, second];
    expected.sort();
    assert_eq!(
        notifications.processing.lock().unwrap().as_slice(),
        expected
    );
    assert_eq!(notifications.settled.lock().unwrap().as_slice(), expected);
    let failures: Vec<(Uuid, Uuid, String, Value)> = sqlx::query_as(
        "SELECT resourceid, createdbyactorid, status, info::jsonb FROM activityevents
         WHERE resourceid=ANY($1) AND eventtype='StackOperationRejected'",
    )
    .bind(&expected[..])
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        failures,
        vec![(
            later,
            admin.actor_id.value(),
            "Failure".into(),
            json!({
                "$type":"StackOperationRejected", "Action":"Start", "Reason":"Platform protections denied this start."
            })
        )]
    );
    for id in [first, second] {
        let row = response_json(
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
        assert_eq!(row["controlState"], "Idle");
    }
    *runtime.denied_start.lock().unwrap() = None;
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(second)
        .execute(pool)
        .await
        .unwrap();
}
