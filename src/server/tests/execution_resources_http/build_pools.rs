use super::*;
use citadel_adapters::connectors::edge::{EdgeRegistry, EdgeTarget};
use citadel_contracts::citadel::{
    edge::v1::{EdgeCommandKind, core_envelope},
    images::v1::CheckBuildHostResponse,
};
use prost::Message;

// Ports BuildAgentPoolCommandTests: ready, missing BuildKit, unreachable,
// unavailable Docker, Edge dispatch and unsupported-provider rejection.
pub(super) async fn verify(
    app: &Router,
    hub: &RealtimeHub,
    db: &sqlx::PgPool,
    edge: &EdgeRegistry,
    builds: &Arc<BuildService>,
    principal: &ActorPrincipal,
    id: Uuid,
) {
    verify_capabilities(app, db, principal, id).await;
    verify_edits(app, db, builds, principal, id).await;
    verify_health_persistence(db, builds, id).await;
    verify_direct_setup(app, db, principal, id).await;
    let uri = format!("/api/v1/buildAgentPools/{id}/test");
    assert_eq!(
        request(app, Method::POST, &uri, None, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let mut denied = principal.clone();
    denied.roles.clear();
    denied.actor_id = ActorId::new(Uuid::now_v7());
    assert_eq!(
        request(app, Method::POST, &uri, Some(denied), None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let target = EdgeTarget::build_pool(id);
    for (available, buildkit, abort_caller) in [
        (true, "v0.20.2", false),
        (true, "", true),
        (false, "", false),
    ] {
        let (session, mut outbound) = edge.register(target.clone(), Uuid::now_v7()).unwrap();
        let mut changes = hub.subscribe();
        let client = {
            let app = app.clone();
            let uri = uri.clone();
            let actor = principal.clone();
            tokio::spawn(async move { request(&app, Method::POST, &uri, Some(actor), None).await })
        };
        let envelope = tokio::time::timeout(std::time::Duration::from_secs(5), outbound.recv())
            .await
            .unwrap()
            .unwrap();
        let command_id = Uuid::parse_str(&envelope.command_id).unwrap();
        let Some(core_envelope::Body::Command(command)) = envelope.body else {
            panic!("expected command");
        };
        assert_eq!(command.kind, EdgeCommandKind::ImageCheckBuildHost as i32);
        assert_eq!(command.resource_id, id.to_string());
        assert_eq!(
            builds.store().get_pool(id).await.unwrap().control_state,
            citadel_primitives::ResourceControlState::Processing
        );
        assert_eq!(
            request(app, Method::POST, &uri, Some(principal.clone()), None)
                .await
                .status(),
            StatusCode::CONFLICT
        );
        if abort_caller {
            client.abort();
        }
        session.output(
            command_id,
            CheckBuildHostResponse {
                available,
                docker_version: "28.0.0".into(),
                api_version: "1.49".into(),
                operating_system: "linux".into(),
                architecture: "amd64".into(),
                build_kit_version: buildkit.into(),
                build_capacity: 2,
                data_capacity: 2,
                heavy_capacity: 2,
                docker_daemon_id: "pool-fixture-daemon".into(),
                admission_authority_id: Uuid::now_v7().to_string(),
                admission_generation: 1,
                ..Default::default()
            }
            .encode_to_vec(),
        );
        session.complete(command_id, true);
        if !abort_caller {
            assert_eq!(client.await.unwrap().status(), StatusCode::OK);
            assert_eq!(
                drain_resource_changes(&mut changes, "BuildAgentPool"),
                2,
                "only claim and completion should refresh the pool"
            );
        } else {
            // Idle is committed just before the completion notification. Wait for
            // both events so the next subscriber cannot count this completion.
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                for _ in 0..2 {
                    while changes.recv().await.unwrap().resource_type() != "BuildAgentPool" {}
                }
            })
            .await
            .expect("an aborted caller still gets a claim and completion");
            assert_eq!(drain_resource_changes(&mut changes, "BuildAgentPool"), 0);
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if builds.store().get_pool(id).await.unwrap().control_state
                    == citadel_primitives::ResourceControlState::Idle
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let stored = builds.store().get_pool(id).await.unwrap();
        assert_eq!(
            stored.last_validation_status,
            if available {
                citadel_builds::BuildAgentPoolValidationStatus::Ready
            } else {
                citadel_builds::BuildAgentPoolValidationStatus::Invalid
            }
        );
        assert!(stored.last_validated_at.is_some());
        assert!(stored.control_triggered_by.is_none());
        if available {
            assert_eq!(
                stored.last_validation_message.as_deref(),
                Some(if buildkit.is_empty() {
                    "Docker 28.0.0 - API 1.49 - linux/amd64 - Build slots 0/2 occupied - Data slots 0/2 occupied - Shared heavy-work limit 2 - Effective build capacity 2 (pool policy 3)"
                } else {
                    "Docker 28.0.0 - API 1.49 - linux/amd64 - BuildKit v0.20.2 - Build slots 0/2 occupied - Data slots 0/2 occupied - Shared heavy-work limit 2 - Effective build capacity 2 (pool policy 3)"
                })
            );
        }
    }
    edge.disconnect(&target);
    let unavailable =
        response_json(request(app, Method::POST, &uri, Some(principal.clone()), None).await).await;
    assert_eq!(unavailable["lastValidationStatus"], "Invalid");
    let activities: i64 = sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='BuildAgentPoolTested'").bind(id).fetch_one(db).await.unwrap();
    assert_eq!(activities, 5);
    // A late result cannot finish a replacement claim after crash recovery.
    let stale = builds
        .store()
        .claim_pool_test(id, principal.actor_id)
        .await
        .unwrap();
    sqlx::query("UPDATE buildagentpools SET controlstartedat=0 WHERE id=$1")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    let current = builds
        .store()
        .claim_pool_test(id, principal.actor_id)
        .await
        .unwrap();
    let result = citadel_builds::BuildPoolCheck {
        agent_version: None,
        ready: false,
        message: "Recovered test".into(),
    };
    assert!(
        builds
            .store()
            .finish_pool_test(&stale, &result)
            .await
            .is_err()
    );
    builds
        .store()
        .finish_pool_test(&current, &result)
        .await
        .unwrap();
    let unsupported = json!({"$type":"AwsEc2","region":"stored-region"});
    for (method, path, body) in [
        (
            Method::POST,
            "/api/v1/buildAgentPools".to_owned(),
            json!({"name":"unsupported-new","enabled":true,"providerSpec":unsupported}),
        ),
        (
            Method::PATCH,
            format!("/api/v1/buildAgentPools/{id}"),
            json!({"providerSpec":unsupported}),
        ),
    ] {
        assert_eq!(
            request(app, method, &path, Some(principal.clone()), Some(body))
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    sqlx::query("UPDATE buildagentpools SET provider='AwsEc2',providerspec='{\"$type\":\"AwsEc2\"}' WHERE id=$1").bind(id).execute(db).await.unwrap();
    assert_eq!(
        request(app, Method::POST, &uri, Some(principal.clone()), None)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    for patch in [
        json!({"description":"retained unsupported configuration"}),
        json!({"enabled":false}),
    ] {
        assert_eq!(
            request(
                app,
                Method::PATCH,
                &format!("/api/v1/buildAgentPools/{id}"),
                Some(principal.clone()),
                Some(patch)
            )
            .await
            .status(),
            StatusCode::OK
        );
    }
    let stored = builds.store().get_pool(id).await.unwrap();
    assert_eq!(stored.provider_spec, json!({"$type":"AwsEc2"}));
    assert!(!stored.enabled);
    assert_eq!(
        request(
            app,
            Method::PATCH,
            &format!("/api/v1/buildAgentPools/{id}"),
            Some(principal.clone()),
            Some(json!({"enabled":true}))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    sqlx::query("UPDATE buildagentpools SET enabled=true,provider='SelfManagedVm',providerspec='{\"$type\":\"SelfManagedVm\",\"connectionMode\":\"EdgeAgent\"}' WHERE id=$1").bind(id).execute(db).await.unwrap();
    verify_shutdown_ownership(db, id, principal.actor_id).await;
}

async fn verify_health_persistence(db: &sqlx::PgPool, builds: &Arc<BuildService>, id: Uuid) {
    let healthy = citadel_builds::BuildPoolCheck {
        agent_version: Some("0.1.2".into()),
        ready: true,
        message: "health-ready".into(),
    };
    let initial = builds.store().get_pool(id).await.unwrap();
    assert!(
        builds
            .store()
            .record_pool_health(&initial, &healthy)
            .await
            .unwrap()
    );
    assert_eq!(
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT agentversion FROM buildagentpools WHERE id=$1"
        )
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
        .as_deref(),
        Some("0.1.2")
    );
    let fresh = builds.store().get_pool(id).await.unwrap();
    assert!(
        !builds
            .store()
            .record_pool_health(&fresh, &healthy)
            .await
            .unwrap(),
        "Stable checks should not rewrite every 30 seconds"
    );
    assert!(
        !builds
            .store()
            .record_pool_health(&initial, &healthy)
            .await
            .unwrap(),
        "Stale checks must not overwrite a new row version"
    );
    let activities: i64 =
        sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap();
    sqlx::query(
        "UPDATE buildagentpools SET lastvalidatedat=now()-INTERVAL '6 minutes' WHERE id=$1",
    )
    .bind(id)
    .execute(db)
    .await
    .unwrap();
    assert!(
        builds
            .store()
            .record_pool_health(&fresh, &healthy)
            .await
            .unwrap()
    );
    let fresh = builds.store().get_pool(id).await.unwrap();
    sqlx::query("UPDATE buildagentpools SET controlstate='Processing',controlstartedat=EXTRACT(EPOCH FROM now())::bigint WHERE id=$1").bind(id).execute(db).await.unwrap();
    assert!(
        !builds
            .store()
            .record_pool_health(&fresh, &healthy)
            .await
            .unwrap()
    );
    assert!(
        !builds
            .store()
            .health_pools(Uuid::nil(), 64)
            .await
            .unwrap()
            .iter()
            .any(|pool| pool.id == id)
    );
    sqlx::query("UPDATE buildagentpools SET controlstartedat=EXTRACT(EPOCH FROM now())::bigint-181 WHERE id=$1").bind(id).execute(db).await.unwrap();
    let interrupted = builds
        .store()
        .health_pools(Uuid::nil(), 64)
        .await
        .unwrap()
        .into_iter()
        .find(|pool| pool.id == id)
        .unwrap();
    assert!(
        builds
            .store()
            .record_pool_health(&interrupted, &healthy)
            .await
            .unwrap()
    );
    assert_eq!(
        builds.store().get_pool(id).await.unwrap().control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(
        after, activities,
        "Background health checks do not create manual Test activities"
    );
}

async fn verify_capabilities(
    app: &Router,
    db: &sqlx::PgPool,
    principal: &ActorPrincipal,
    id: Uuid,
) {
    let mut reader = principal.clone();
    reader.actor_id = ActorId::new(Uuid::now_v7());
    reader.roles.clear();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(reader.actor_id.value())
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,1,$3,$4,0)")
        .bind(Uuid::now_v7()).bind(reader.actor_id.value()).bind(id).bind(citadel_primitives::ResourceType::BuildAgentPool as i32).execute(db).await.unwrap();
    let response = request(
        app,
        Method::GET,
        "/api/v1/buildAgentPools",
        Some(reader.clone()),
        None,
    )
    .await;
    let status = response.status();
    let value = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["pools"].as_array().unwrap().len(), 1);
    assert_eq!(value["pools"][0]["id"], id.to_string());
    assert_eq!(
        value["pools"][0]["capabilities"],
        json!({"canRead":true,"canWrite":false,"canExecute":false})
    );
    assert_eq!(value["capabilities"]["canWrite"], false);
    let detail = response_json(
        request(
            app,
            Method::GET,
            &format!("/api/v1/buildAgentPools/{id}"),
            Some(reader.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(detail["capabilities"], value["pools"][0]["capabilities"]);
    // Write may configure/enroll a pool, but only Execute may revoke its Agent.
    sqlx::query("UPDATE resourceaccesses SET permissionlevel=2 WHERE actorid=$1")
        .bind(reader.actor_id.value())
        .execute(db)
        .await
        .unwrap();
    assert_eq!(
        request(
            app,
            Method::POST,
            &format!("/api/v1/buildAgentPools/{id}/edge/revoke"),
            Some(reader),
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
}

// BuildEndpointTests.BuildAgentPoolEndpoints_ShouldPersistLifecycleAndEdgeEnrollment:
// partial configuration, separate rename and metadata contracts, and atomic activity.
async fn verify_edits(
    app: &Router,
    db: &sqlx::PgPool,
    builds: &Arc<BuildService>,
    principal: &ActorPrincipal,
    id: Uuid,
) {
    let uri = format!("/api/v1/buildAgentPools/{id}");
    let old = builds.store().get_pool(id).await.unwrap();
    let mut denied = principal.clone();
    denied.roles.clear();
    denied.actor_id = ActorId::new(Uuid::now_v7());
    for (method, path, body) in [
        (
            Method::PATCH,
            uri.clone(),
            json!({"description":"updated pool","maxActiveBuilders":3}),
        ),
        (
            Method::POST,
            "/api/v1/buildAgentPools/rename".into(),
            json!({"id":id,"name":format!("renamed-{id}")}),
        ),
        (
            Method::PATCH,
            format!("{uri}/_metadata"),
            json!({"description":"metadata pool"}),
        ),
    ] {
        assert_eq!(
            request(app, method.clone(), &path, None, Some(body.clone()))
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(
                app,
                method.clone(),
                &path,
                Some(denied.clone()),
                Some(body.clone())
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        let response = request(app, method, &path, Some(principal.clone()), Some(body)).await;
        let status = response.status();
        let value = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{value}");
    }
    let current = builds.store().get_pool(id).await.unwrap();
    assert_eq!(current.name, format!("renamed-{id}"));
    assert_eq!(current.description.as_deref(), Some("metadata pool"));
    assert_eq!(current.max_active_builders, 3);
    assert_eq!(current.provider_spec, old.provider_spec);
    assert_eq!(current.queue_timeout_seconds, old.queue_timeout_seconds);
    assert_eq!(current.last_validation_status, old.last_validation_status);
    let snapshot: Value = sqlx::query_scalar("SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='BuildAgentPoolUpdated' ORDER BY createdat DESC LIMIT 1")
        .bind(id).fetch_one(db).await.unwrap();
    assert_eq!(snapshot["NewPool"]["Description"], "metadata pool");
    assert_eq!(snapshot["NewPool"]["MaxActiveBuilders"], 3);
    // A stale editor must not overwrite a newer save.
    let input = old
        .apply_patch(json!({"description":"lost update"}), false)
        .unwrap();
    assert!(matches!(
        builds
            .store()
            .update_pool(&old, &input, principal.actor_id)
            .await,
        Err(citadel_builds::BuildError::Conflict(_))
    ));
    // Reject unsupported/read-only fields, malformed values, and busy mutation.
    for patch in [
        json!({"maxActiveBuilders":0}),
        json!({"providerSpec":{"$type":"GenericEdge"}}),
        json!({"name":"bypass rename"}),
        json!({"description":"x".repeat(601)}),
    ] {
        assert_eq!(
            request(
                app,
                Method::PATCH,
                &uri,
                Some(principal.clone()),
                Some(patch)
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let claim = builds
        .store()
        .claim_pool_test(id, principal.actor_id)
        .await
        .unwrap();
    assert_eq!(
        request(
            app,
            Method::PATCH,
            &uri,
            Some(principal.clone()),
            Some(json!({"enabled":false}))
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    builds
        .store()
        .finish_pool_test(
            &claim,
            &citadel_builds::BuildPoolCheck {
                agent_version: None,
                ready: true,
                message: "Ready".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        request(
            app,
            Method::PATCH,
            &format!("{uri}/_metadata"),
            Some(principal.clone()),
            Some(json!({"description":null}))
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert!(
        builds
            .store()
            .get_pool(id)
            .await
            .unwrap()
            .description
            .is_none()
    );
}

// The process owns claimed pool tests through shutdown and closes admission.
async fn verify_shutdown_ownership(db: &sqlx::PgPool, id: Uuid, actor: ActorId) {
    let cancellation = CancellationToken::new();
    let tasks = citadel_runtime::DynamicTasks::new(cancellation.clone());
    let checker = Arc::new(WaitingChecker {
        started: tokio::sync::Notify::new(),
    });
    let service = Arc::new(
        BuildService::new(
            Arc::new(citadel_server::tasks::builds::TrackedBuildTasks::new(
                tasks.clone(),
            )),
            cancellation.clone(),
            Arc::new(PostgresBuildRepository::new(db.clone())),
            Arc::new(FakeBuildExecutor { pool: db.clone() }),
            Duration::minutes(5),
        )
        .with_pool_checker(checker.clone()),
    );
    let caller = {
        let service = service.clone();
        tokio::spawn(async move { service.test_pool(id, actor).await })
    };
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        checker.started.notified(),
    )
    .await
    .unwrap();
    assert_eq!(tasks.active(), 1);
    assert_eq!(
        service.store().get_pool(id).await.unwrap().control_state,
        citadel_primitives::ResourceControlState::Processing
    );
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    assert_eq!(
        tasks.active(),
        1,
        "dropping the HTTP caller must not abort the claim owner"
    );
    cancellation.cancel();
    tasks
        .drain(std::time::Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(tasks.active(), 0);
    let stored = service.store().get_pool(id).await.unwrap();
    assert_eq!(
        stored.control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    assert_eq!(
        stored.last_validation_status,
        citadel_builds::BuildAgentPoolValidationStatus::Invalid
    );
    assert!(
        stored
            .last_validation_message
            .as_deref()
            .unwrap()
            .contains("shutting down")
    );
    assert!(stored.control_triggered_by.is_none());
    let version = stored.row_version;
    assert!(matches!(
        service.test_pool(id, actor).await,
        Err(citadel_builds::BuildError::Conflict(_))
    ));
    assert_eq!(
        service.store().get_pool(id).await.unwrap().row_version,
        version,
        "rejected admission must not claim a pool"
    );
}
struct WaitingChecker {
    started: tokio::sync::Notify,
}
impl citadel_builds::BuildPoolChecker for WaitingChecker {
    fn check<'a>(
        &'a self,
        _: &'a citadel_builds::BuildAgentPool,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_builds::BuildPoolCheck, citadel_builds::BuildError>> {
        Box::pin(async move {
            self.started.notify_one();
            std::future::pending().await
        })
    }
}

pub(super) async fn verify_unsupported_admission(
    app: &Router,
    db: &sqlx::PgPool,
    builds: &Arc<BuildService>,
    principal: &ActorPrincipal,
    project_id: Uuid,
) {
    let response = request(
        app,
        Method::POST,
        "/api/v1/buildAgentPools",
        Some(principal.clone()),
        Some(
            json!({"name":format!("unsupported-admission-{project_id}"), "enabled":true,
            "providerSpec":{"$type":"SelfManagedVm", "connectionMode":"EdgeAgent"}}),
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let pool_id = Uuid::parse_str(response_json(response).await["id"].as_str().unwrap()).unwrap();
    let original_project = builds.store().get(project_id).await.unwrap();
    sqlx::query("UPDATE buildagentpools SET provider='AwsEc2',providerspec='{\"$type\":\"AwsEc2\"}' WHERE id=$1").bind(pool_id).execute(db).await.unwrap();
    sqlx::query("UPDATE buildprojects SET builderkind='BuildAgentPool',buildagentpoolid=$2,platformid=NULL WHERE id=$1").bind(project_id).bind(pool_id).execute(db).await.unwrap();
    let project = builds.store().get(project_id).await.unwrap();
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM buildruns WHERE buildprojectid=$1")
        .bind(project_id)
        .fetch_one(db)
        .await
        .unwrap();
    let response = request(
        app,
        Method::POST,
        &format!("/api/v1/buildProjects/{project_id}/runs"),
        Some(principal.clone()),
        Some(json!({"trigger":"Manual"})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("self-managed"));
    assert!(
        builds
            .queue_webhook(&project, "main", None)
            .await
            .unwrap_err()
            .to_string()
            .contains("self-managed")
    );
    assert!(
        builds
            .ensure_execution_entitlements(&project, "Schedule")
            .await
            .unwrap_err()
            .to_string()
            .contains("self-managed")
    );
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM buildruns WHERE buildprojectid=$1")
        .bind(project_id)
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(
        before, after,
        "Unsupported providers must not create executable queued work"
    );
    assert_eq!(
        builds
            .store()
            .get_pool(pool_id)
            .await
            .unwrap()
            .provider_spec,
        json!({"$type":"AwsEc2"})
    );
    sqlx::query(
        "UPDATE buildprojects SET builderkind=$2,buildagentpoolid=$3,platformid=$4 WHERE id=$1",
    )
    .bind(project_id)
    .bind(original_project.builder_kind)
    .bind(original_project.build_agent_pool_id)
    .bind(original_project.platform_id)
    .execute(db)
    .await
    .unwrap();
    assert_eq!(
        request(
            app,
            Method::DELETE,
            &format!("/api/v1/buildAgentPools/{pool_id}"),
            Some(principal.clone()),
            None
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
}

async fn verify_direct_setup(
    app: &Router,
    db: &sqlx::PgPool,
    principal: &ActorPrincipal,
    id: Uuid,
) {
    let uri = format!("/api/v1/buildAgentPools/{id}/agent/setup");
    assert_eq!(
        request(app, Method::GET, &uri, None, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let mut denied = principal.clone();
    denied.roles.clear();
    denied.actor_id = ActorId::new(Uuid::now_v7());
    assert_eq!(
        request(app, Method::GET, &uri, Some(denied), None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    // Edge Pools use enrollment, never a Direct installation command.
    assert_eq!(
        request(app, Method::GET, &uri, Some(principal.clone()), None)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let original: Value =
        sqlx::query_scalar("SELECT providerspec FROM buildagentpools WHERE id=$1")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap();
    sqlx::query("UPDATE buildagentpools SET providerspec=$2 WHERE id=$1").bind(id).bind(json!({"$type":"SelfManagedVm","connectionMode":"InboundAgent","endpoint":"http://localhost:9001"})).execute(db).await.unwrap();
    let response = request(app, Method::GET, &uri, Some(principal.clone()), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let setup = response_json(response).await;
    assert_eq!(setup["agentId"], id.to_string());
    assert_eq!(setup["environment"]["CITADEL_AGENT_ID"], id.to_string());
    assert!(
        setup["dockerRunCommand"]
            .as_str()
            .unwrap()
            .contains(&id.to_string())
    );
    sqlx::query("UPDATE buildagentpools SET providerspec=$2 WHERE id=$1")
        .bind(id)
        .bind(original)
        .execute(db)
        .await
        .unwrap();
}
