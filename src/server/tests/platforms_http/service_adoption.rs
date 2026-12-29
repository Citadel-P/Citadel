use super::*;
use citadel_adapters::{
    connectors::routing::swarm_services::SwarmServiceRuntimeRouter,
    persistence::postgres::swarm_services::{
        PostgresSwarmServiceAdoption, PostgresSwarmServiceRepository,
    },
};
use citadel_server::api::routes::{
    swarm_services as swarm_services_http, swarm_services::SwarmServicesHttpState,
};
use citadel_swarm_services::SwarmServiceService;
use tokio_util::sync::CancellationToken;

async fn setup() -> (Fixture, Arc<Mutex<super::swarm_inventory::DockerState>>) {
    let (mut f, runtime) = super::swarm_inventory::fixture_swarm().await;
    let router = SwarmServiceRuntimeRouter::new(f.pool.clone(), f.docker.clone(), None);
    let services = SwarmServiceService::new(
        Arc::new(
            citadel_server::tasks::swarm_services::TrackedSwarmServiceTasks::new(
                citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
            ),
        ),
        Arc::new(PostgresSwarmServiceRepository::new(f.pool.clone())),
        Arc::new(router.clone()),
        Arc::new(citadel_swarm_services::EmptySwarmServiceBindingResolver),
        CancellationToken::new(),
    )
    .with_adoption(Arc::new(PostgresSwarmServiceAdoption::new(
        f.pool.clone(),
        router,
        &[29; 32],
    )));
    f.app = f
        .app
        .merge(swarm_services_http::router(SwarmServicesHttpState {
            copy_eligibility: None,
            backup_coverage: None,
            identity: f.lookup_state.platforms.identity.clone(),
            services: Arc::new(services),
        }));
    (f, runtime)
}
fn url(f: &Fixture, suffix: &str) -> String {
    format!(
        "/api/v1/platforms/{}/swarm/services/service-1/{suffix}",
        f.platform_id
    )
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn service_adoption_rejects_a_different_manager_identity() {
    let (f, runtime) = setup().await;
    sqlx::query("UPDATE platforms SET platformdescriptor=jsonb_set(platformdescriptor::jsonb,'{daemonId}','\"different-daemon\"') WHERE id=$1")
        .bind(f.platform_id).execute(&f.pool).await.unwrap();
    status(
        send(
            &f,
            &url(&f, "adoption-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::CONFLICT,
    )
    .await;
    assert!(runtime.lock().await.mutations.is_empty());
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn service_adoption_requires_access_to_the_selected_registry() {
    use citadel_primitives::{ResourceType, SpecificPermission};
    let (f, runtime) = setup().await;
    let actor = super::lookup::subject(&f).await;
    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO roles(id,name,roletype) VALUES($1,$2,'Custom')")
        .bind(role)
        .bind(format!("service-adopter-{role}"))
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(actor.actor_id.value())
        .bind(role)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO permissions(id,roleid,resourcetype,permissionlevel,specificpermissions) VALUES($1,$2,$3,2,0)")
        .bind(Uuid::now_v7()).bind(role).bind(ResourceType::SwarmService as i32).execute(&f.pool).await.unwrap();
    super::lookup::grant(
        &f,
        actor.actor_id.value(),
        ResourceType::Platform,
        f.platform_id,
        SpecificPermission::Inspect as i32,
    )
    .await;
    let draft = status(
        send(&f, &url(&f, "adoption-draft"), Some(actor.clone())).await,
        StatusCode::OK,
    )
    .await;
    let mut body = input(&draft);
    body["tagIds"] = Value::Null;
    status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            actor.clone(),
            body.clone(),
        )
        .await,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert!(runtime.lock().await.mutations.is_empty());
    super::lookup::grant(
        &f,
        actor.actor_id.value(),
        ResourceType::Registry,
        Uuid::parse_str("00000000-0000-0000-0000-000000000100").unwrap(),
        0,
    )
    .await;
    status(
        send_json(&f, Method::POST, &url(&f, "adopt"), actor, body).await,
        StatusCode::OK,
    )
    .await;
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}
async fn status(response: axum::response::Response, expected: StatusCode) -> Value {
    let actual = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(actual, expected, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}
fn input(draft: &Value) -> Value {
    let mut spec = draft["draft"]["spec"].clone();
    spec["image"]["registryId"] = json!("00000000-0000-0000-0000-000000000100");
    spec["environment"] = json!(["MODE=production"]);
    json!({"name":draft["draft"]["name"],"description":draft["draft"]["description"],"spec":spec,"previewFingerprint":draft["previewFingerprint"]})
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn service_adoption_monitors_a_verified_tag_without_claiming_an_apply() {
    use citadel_primitives::{AutoUpdateState, auto_update::ApplyVersion};
    use citadel_swarm_services::{
        ServiceOperationKind, ServiceOperationRequest, SwarmServiceError, SwarmServiceRepository,
    };

    let (f, runtime) = setup().await;
    let digest = format!("sha256:{}", "a".repeat(64));
    {
        let mut docker = runtime.lock().await;
        let container = &mut docker.services.get_mut("service-1").unwrap()["Spec"]["TaskTemplate"]
            ["ContainerSpec"];
        container["Image"] = json!(format!("redis:latest@{digest}"));
        container["Env"] = json!(["MODE=production"]);
    }
    let draft = status(
        send(
            &f,
            &url(&f, "adoption-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let mut body = input(&draft);
    body["spec"]["image"]["imageTag"] = json!("redis:latest");
    body["spec"]["updateBehavior"] = json!("Notify");
    let adopted = status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            body,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let id = Uuid::parse_str(adopted["id"].as_str().unwrap()).unwrap();
    assert_eq!(adopted["isAdopted"], true);
    assert_eq!(adopted["hasPendingDesiredChanges"], false);
    assert_eq!(adopted["synchronizationState"], "InSync");
    assert_eq!(adopted["spec"]["updateBehavior"], "Notify");
    assert_eq!(adopted["appliedImageDigest"], digest);
    assert!(sqlx::query_scalar::<_, bool>(
        "SELECT lastappliedspec IS NULL AND appliedimagedigest IS NULL FROM swarmservices WHERE id=$1"
    ).bind(id).fetch_one(&f.pool).await.unwrap());

    let store = PostgresSwarmServiceRepository::new(f.pool.clone());
    let actor = f.administrator.actor_id;
    let service = store.get_authorized(actor, true, id).await.unwrap();
    let after = Some(Uuid::from_u128(id.as_u128() - 1));
    assert!(
        store
            .update_check_candidates(after, 1)
            .await
            .unwrap()
            .contains(&id)
    );
    let automatic = ServiceOperationRequest {
        id,
        kind: ServiceOperationKind::Apply,
        replicas: None,
        expected_version: Some(ApplyVersion {
            row_version: service.row_version,
            observation: None,
        }),
    };
    assert!(matches!(
        store.claim_operation(actor, true, automatic).await,
        Err(SwarmServiceError::Conflict(_))
    ));

    // Inventory can invalidate a previously verified tag while a check runs.
    let claim = store
        .begin_update_check(actor, true, &service)
        .await
        .unwrap();
    sqlx::query("UPDATE swarmserviceprojections SET isstale=true WHERE swarmserviceid=$1")
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    let state = AutoUpdateState::checked(&digest, "new", chrono::Utc::now());
    assert!(matches!(
        store.complete_update_check(&claim, Some(&state)).await,
        Err(SwarmServiceError::Conflict(_))
    ));
    let stale = store.get_authorized(actor, true, id).await.unwrap();
    assert!(stale.applied_image_digest.is_none());
    assert_eq!(
        stale.control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    assert_eq!(
        stale.auto_update_state.status,
        citadel_primitives::AutoUpdateStatus::Unknown
    );
    assert!(
        !store
            .update_check_candidates(after, 1)
            .await
            .unwrap()
            .contains(&id)
    );
    sqlx::query("UPDATE swarmserviceprojections SET isstale=false,ownership='Unmanaged',swarmserviceid=NULL WHERE swarmserviceid=$1")
        .bind(id).execute(&f.pool).await.unwrap();
    let unlinked = store.get_authorized(actor, true, id).await.unwrap();
    assert!(unlinked.applied_image_digest.is_none());
    assert_eq!(
        unlinked.synchronization_state,
        citadel_swarm_services::SwarmServiceSynchronizationState::OwnershipConflict
    );
    assert!(runtime.lock().await.mutations.is_empty());
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn service_adoption_reverted_edits_resume_monitoring_and_apply_invalidates_old_results() {
    use citadel_swarm_services::{
        RuntimeServiceResult, ServiceOperationKind, ServiceOperationRequest,
        SwarmServiceRepository, UpdateSwarmService,
    };

    let (f, runtime) = setup().await;
    let digest = format!("sha256:{}", "a".repeat(64));
    {
        let mut docker = runtime.lock().await;
        let container = &mut docker.services.get_mut("service-1").unwrap()["Spec"]["TaskTemplate"]
            ["ContainerSpec"];
        container["Image"] = json!(format!("redis:latest@{digest}"));
        container["Env"] = json!(["MODE=production"]);
    }
    let draft = status(
        send(
            &f,
            &url(&f, "adoption-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let mut body = input(&draft);
    body["spec"]["image"]["imageTag"] = json!("redis:other");
    body["spec"]["environment"] = json!(["MODE=development"]);
    body["spec"]["updateBehavior"] = json!("Notify");
    let adopted = status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            body.clone(),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(adopted["hasPendingDesiredChanges"], true);
    assert!(adopted["appliedImageDigest"].is_null());

    let store = PostgresSwarmServiceRepository::new(f.pool.clone());
    let actor = f.administrator.actor_id;
    let id = Uuid::parse_str(adopted["id"].as_str().unwrap()).unwrap();
    assert!(
        !store
            .update_check_candidates(Some(Uuid::from_u128(id.as_u128() - 1)), 1)
            .await
            .unwrap()
            .contains(&id),
        "a different tag must not schedule an image check"
    );
    body["spec"]["image"]["imageTag"] = json!("redis:latest");
    body["spec"]["environment"] = json!(["MODE=production"]);
    let reverted = store
        .update(
            actor,
            true,
            id,
            &UpdateSwarmService {
                row_version: adopted["rowVersion"].as_i64().unwrap(),
                spec: serde_json::from_value(body["spec"].take()).unwrap(),
            },
        )
        .await
        .unwrap();
    assert!(!reverted.has_pending_desired_changes);
    assert_eq!(
        reverted.applied_image_digest.as_deref(),
        Some(digest.as_str())
    );

    let new_digest = format!("sha256:{}", "b".repeat(64));
    sqlx::query(
        "UPDATE swarmservices SET autoupdatestate_status='UpdateAvailable',
        autoupdatestate_currentdigest=$3,autoupdatestate_remotedigest=$2 WHERE id=$1",
    )
    .bind(id)
    .bind(&new_digest)
    .bind(digest)
    .execute(&f.pool)
    .await
    .unwrap();
    let claim = store
        .claim_operation(
            actor,
            true,
            ServiceOperationRequest {
                id,
                kind: ServiceOperationKind::Apply,
                replicas: None,
                expected_version: None,
            },
        )
        .await
        .unwrap();
    store.mark_attempted(&claim).await.unwrap();
    store
        .complete_operation(
            actor,
            &claim,
            &RuntimeServiceResult {
                policy_violations: vec![],
                admission_notices: vec![],
                docker_service_id: "service-1".into(),
                version_index: 2,
                accepted: true,
                rollout_complete: true,
                rollout_error: None,
                runtime_hash: "applied".into(),
                applied_digest: Some(new_digest),
                warnings: vec![],
            },
        )
        .await
        .unwrap();
    let applied = store.get_authorized(actor, true, id).await.unwrap();
    assert!(!applied.is_adopted);
    assert_eq!(
        applied.auto_update_state.status,
        citadel_primitives::AutoUpdateStatus::Unknown
    );
    assert!(sqlx::query_scalar::<_, bool>(
        "SELECT adopteddesiredspechash IS NULL AND autoupdatestate_currentdigest IS NULL AND autoupdatestate_remotedigest IS NULL FROM swarmservices WHERE id=$1"
    ).bind(id).fetch_one(&f.pool).await.unwrap());
    assert!(runtime.lock().await.mutations.is_empty());
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

// ManagedSwarmServiceEndpointTests: AdoptEndpoints_ShouldClaimUnmanagedServiceWithoutMutatingDocker,
// DuplicateDraft_ShouldCreateServiceWithoutImageProvenance_AndRecordDuplicateActivity.
#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn service_adoption_and_duplication_are_atomic_and_do_not_mutate_docker() {
    let (f, runtime) = setup().await;
    runtime.lock().await.services.get_mut("service-1").unwrap()["Spec"]["Mode"]["Replicated"]["Replicas"] =
        json!(0);
    let draft = status(
        send(
            &f,
            &url(&f, "adoption-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        draft["draft"]["spec"]["environment"],
        json!(["TOKEN=********"])
    );
    assert!(!draft.to_string().contains("do-not-return"));
    assert_eq!(draft["source"]["dockerServiceId"], "service-1");
    let mut body = input(&draft);
    body["spec"]["replicas"] = json!(1);
    body["tagIds"] = json!([f.tag_id]);
    for (field, entries) in [
        (
            "configFiles",
            json!([{"path":"app.conf","target":"/etc/app.conf","content":"test"}]),
        ),
        (
            "environmentImport",
            json!([{"name":"SITE","value":"demo","secret":false}]),
        ),
    ] {
        let mut invalid = body.clone();
        invalid["spec"][field] = entries;
        assert_eq!(
            send_json(
                &f,
                Method::POST,
                &url(&f, "adopt"),
                f.administrator.clone(),
                invalid
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST,
            "{field}"
        );
    }
    let adopted = status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            body,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let id = adopted["id"].as_str().unwrap();
    assert_eq!(
        adopted["health"], "Stopped",
        "observed zero-replica Service must not appear healthy"
    );
    assert_eq!(adopted["synchronizationState"], "DesiredChangesPending");
    assert_eq!(adopted["hasPendingDesiredChanges"], true);
    assert_eq!(adopted["dockerServiceId"], "service-1");
    assert_eq!(adopted["dockerName"], "redis");
    assert!(adopted["appliedImageDigest"].is_null());
    assert!(runtime.lock().await.mutations.is_empty());
    let inspected = status(
        send(
            &f,
            &format!("/api/v1/swarmServices/{id}/inspect"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(inspected["id"], "service-1");
    assert!(inspected.get("definition").is_none());
    assert!(!inspected.to_string().contains("do-not-return"));
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,resourceid,scope,value) VALUES($1,'Variable','MODE',$2,'SwarmService','production')")
        .bind(Uuid::now_v7()).bind(Uuid::parse_str(id).unwrap()).execute(&f.pool).await.unwrap();
    let duplicate = status(
        send(
            &f,
            &format!("/api/v1/swarmServices/{id}/duplicate-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let duplicate = &duplicate["draft"];
    assert_eq!(duplicate["name"], "redis-copy");
    assert_eq!(duplicate["tagIds"], json!([f.tag_id]));
    assert!(duplicate["spec"]["webhook"].is_null());
    let created=status(send_json(&f,Method::POST,"/api/v1/swarmServices",f.administrator.clone(),json!({
        "name":duplicate["name"],"platformId":f.platform_id,"description":duplicate["description"],"spec":duplicate["spec"],"tagIds":duplicate["tagIds"],
        "duplicateSource":{"resourceId":id,"resourceType":"SwarmService","resourceName":"untrusted-name"}
    })).await,StatusCode::OK).await;
    assert!(created["dockerServiceId"].is_null());
    let copied: String = sqlx::query_scalar("SELECT value FROM resourcebindings WHERE scope='SwarmService' AND resourceid=$1 AND name='MODE'")
        .bind(Uuid::parse_str(created["id"].as_str().unwrap()).unwrap()).fetch_one(&f.pool).await.unwrap();
    assert_eq!(copied, "production");
    assert_eq!(created["health"], "Created");
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT eventtype FROM activityevents WHERE resourceid=$1 OR resourceid=$2",
    )
    .bind(Uuid::parse_str(id).unwrap())
    .bind(Uuid::parse_str(created["id"].as_str().unwrap()).unwrap())
    .fetch_all(&f.pool)
    .await
    .unwrap();
    assert!(events.iter().any(|e| e == "SwarmServiceAdopted"));
    assert!(events.iter().any(|e| e == "SwarmServiceDuplicated"));
    status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            input(&draft),
        )
        .await,
        StatusCode::CONFLICT,
    )
    .await;
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn service_adoption_rejects_unauthorized_stale_tampered_and_conflicting_sources() {
    let (f, runtime) = setup().await;
    status(
        send(&f, &url(&f, "adoption-draft"), None).await,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let denied = super::lookup::subject(&f).await;
    status(
        send(&f, &url(&f, "adoption-draft"), Some(denied)).await,
        StatusCode::FORBIDDEN,
    )
    .await;
    let draft = status(
        send(
            &f,
            &url(&f, "adoption-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let mut body = input(&draft);
    body["spec"]["image"]["imageTag"] = json!("nginx");
    status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            body,
        )
        .await,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut body = input(&draft);
    body["spec"]["environment"] = draft["draft"]["spec"]["environment"].clone();
    status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            body,
        )
        .await,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut body = input(&draft);
    body["previewFingerprint"] = json!("0".repeat(64));
    status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            body,
        )
        .await,
        StatusCode::CONFLICT,
    )
    .await;
    // A valid but older inspection must not overwrite more recent inventory.
    sqlx::query("UPDATE swarmserviceprojections SET versionindex=2 WHERE platformid=$1 AND dockerserviceid='service-1'")
        .bind(f.platform_id).execute(&f.pool).await.unwrap();
    status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            input(&draft),
        )
        .await,
        StatusCode::CONFLICT,
    )
    .await;
    runtime.lock().await.services.get_mut("service-1").unwrap()["Version"]["Index"] = json!(2);
    status(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            f.administrator.clone(),
            input(&draft),
        )
        .await,
        StatusCode::CONFLICT,
    )
    .await;
    runtime.lock().await.services.get_mut("service-1").unwrap()["Spec"]["Labels"] =
        json!({"com.docker.stack.namespace":"stack"});
    status(
        send(
            &f,
            &url(&f, "adoption-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::CONFLICT,
    )
    .await;
    assert!(runtime.lock().await.mutations.is_empty());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM swarmservices WHERE platformid=$1")
        .bind(f.platform_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    // AdoptEndpoints_ShouldReclaimOrphanedServiceAndRemoveStaleOwnershipLabels.
    let labels = json!({"com.citadel.managed":"true","com.citadel.service-id":Uuid::now_v7(),"team":"platform"});
    runtime.lock().await.services.get_mut("service-1").unwrap()["Spec"]["Labels"] = labels.clone();
    sqlx::query("UPDATE swarmserviceprojections SET ownership='CitadelService',labels=$2 WHERE platformid=$1")
        .bind(f.platform_id).bind(&labels).execute(&f.pool).await.unwrap();
    let orphan = status(
        send(
            &f,
            &url(&f, "adoption-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        orphan["draft"]["spec"]["labels"],
        json!({"team":"platform"})
    );
    let adopt_url = url(&f, "adopt");
    let (first, second) = tokio::join!(
        send_json(
            &f,
            Method::POST,
            &adopt_url,
            f.administrator.clone(),
            input(&orphan)
        ),
        send_json(
            &f,
            Method::POST,
            &adopt_url,
            f.administrator.clone(),
            input(&orphan)
        )
    );
    assert!(matches!(
        (first.status(), second.status()),
        (StatusCode::OK, StatusCode::CONFLICT) | (StatusCode::CONFLICT, StatusCode::OK)
    ));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM swarmservices WHERE platformid=$1")
        .bind(f.platform_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    assert!(runtime.lock().await.mutations.is_empty());
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn policy_denied_operations_release_an_adopted_swarm_service() {
    let (f, runtime) = setup().await;
    runtime.lock().await.services.get_mut("service-1").unwrap()["Spec"]["TaskTemplate"]["ContainerSpec"]
        ["User"] = json!("0");
    let admin = f.administrator.clone();
    let draft = json_body(send(&f, &url(&f, "adoption-draft"), Some(admin.clone())).await).await;
    let adopted = json_body(
        send_json(
            &f,
            Method::POST,
            &url(&f, "adopt"),
            admin.clone(),
            input(&draft),
        )
        .await,
    )
    .await;
    let path = format!("/api/v1/swarmServices/{}", adopted["id"].as_str().unwrap());
    // Scale and force-update require the live ownership labels written by Apply.
    runtime.lock().await.services.get_mut("service-1").unwrap()["Spec"]["Labels"] =
        json!({"com.citadel.managed": "true", "com.citadel.service-id": adopted["id"]});
    sqlx::query("UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{protections}',workloadpolicy->'protections' || '\"NonRoot\"'::jsonb) WHERE id=$1")
        .bind(f.platform_id).execute(&f.pool).await.unwrap();
    for (action, body) in [
        ("apply", Value::Null),
        ("scale", json!({"replicas":2})),
        ("force-update", Value::Null),
    ] {
        let progress = json_body(
            send_json(
                &f,
                Method::POST,
                &format!("{path}/{action}"),
                admin.clone(),
                body,
            )
            .await,
        )
        .await;
        assert!(
            progress.as_array().unwrap().last().unwrap()["message"]
                .as_str()
                .unwrap()
                .contains("The UID must be greater than zero."),
            "{action}: {progress}"
        );
        let saved = json_body(send(&f, &path, Some(admin.clone())).await).await;
        assert_eq!(saved["controlState"], "Idle");
        assert_eq!(saved["currentOperation"]["state"], "Rejected");
        let failures: Vec<(Uuid, String, Value)> = sqlx::query_as(
            "SELECT createdbyactorid, status, info::jsonb FROM activityevents
             WHERE resourceid=$1 AND eventtype='SwarmServiceOperationFailed'
             AND info::jsonb->>'OperationId'=$2",
        )
        .bind(Uuid::parse_str(adopted["id"].as_str().unwrap()).unwrap())
        .bind(saved["currentOperation"]["id"].as_str().unwrap())
        .fetch_all(&f.pool)
        .await
        .unwrap();
        assert_eq!(failures.len(), 1);
        let (actor_id, status, info) = &failures[0];
        assert_eq!(*actor_id, admin.actor_id.value());
        assert_eq!(status, "Failure");
        assert_eq!(info["Kind"], saved["currentOperation"]["kind"]);
        assert!(
            info["Reason"]
                .as_str()
                .unwrap()
                .contains("The UID must be greater than zero.")
        );
        assert!(runtime.lock().await.mutations.is_empty());
    }
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn local_swarm_dispatch_applies_resolved_service_override() {
    use citadel_swarm_services::{
        ServiceOperationKind, ServiceOperationRequest, SwarmServiceRepository, SwarmServiceRuntime,
    };

    let (f, daemon) = setup().await;
    let store = PostgresSwarmServiceRepository::new(f.pool.clone());
    let router = SwarmServiceRuntimeRouter::new(f.pool.clone(), f.docker.clone(), None);
    let cancel = CancellationToken::new();
    let draft = status(
        send(
            &f,
            &url(&f, "adoption-draft"),
            Some(f.administrator.clone()),
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let mut body = input(&draft);
    body["spec"]["resources"] = json!({"limitMemoryBytes": 128 << 20});
    let policy = citadel_platforms::security::WorkloadPolicy {
        protections: Default::default(),
        restrict_limits: true,
        max_memory_bytes: Some(64 << 20),
        ..Default::default()
    };
    sqlx::query("UPDATE platforms SET workloadpolicy=$2 WHERE id=$1")
        .bind(f.platform_id)
        .bind(sqlx::types::Json(policy))
        .execute(&f.pool)
        .await
        .unwrap();
    for existing in [false, true] {
        let (endpoint, request) = if existing {
            (url(&f, "adopt"), body.clone())
        } else {
            (
                "/api/v1/swarmServices".to_owned(),
                json!({"name":"grant-check","platformId":f.platform_id,"spec":body["spec"]}),
            )
        };
        let resource = status(
            send_json(
                &f,
                Method::POST,
                &endpoint,
                f.administrator.clone(),
                request,
            )
            .await,
            StatusCode::OK,
        )
        .await;
        let id = Uuid::parse_str(resource["id"].as_str().unwrap()).unwrap();
        let claim = store
            .claim_operation(
                f.administrator.actor_id,
                true,
                ServiceOperationRequest {
                    id,
                    kind: ServiceOperationKind::Apply,
                    replicas: None,
                    expected_version: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(claim.docker_service_id.is_some(), existing);
        store.mark_attempted(&claim).await.unwrap();

        sqlx::query("INSERT INTO workloadsecurityoverrides(id,platformid,swarmserviceid,settings) VALUES($1,$2,$1,jsonb_build_object('memory',jsonb_build_object('state','On','maximum',134217728)))")
            .bind(id).bind(f.platform_id).execute(&f.pool).await.unwrap();
        let before = daemon.lock().await.mutations.len();
        router.apply(&claim, &cancel).await.unwrap();
        assert_eq!(daemon.lock().await.mutations.len(), before + 1);
    }
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn scoped_registry_adoption_compares_the_effective_service_repository() {
    let (f, runtime) = setup().await;
    runtime.lock().await.nodes.get_mut("node-1").unwrap()["Description"]["Engine"] =
        json!({"EngineVersion":"29.0.0"});
    sqlx::query("UPDATE registries SET configuration=configuration::jsonb || jsonb_build_object('nameSpace','acme') WHERE id=$1")
        .bind(Uuid::from_u128(0x100)).execute(&f.pool).await.unwrap();
    for (original, image, expected) in [
        (
            "docker.io/library/redis:7",
            "redis:7",
            StatusCode::BAD_REQUEST,
        ),
        (
            "docker.io/acme/redis:7",
            "other/redis:8",
            StatusCode::BAD_REQUEST,
        ),
        (
            "docker.io/acme/redis:7",
            "ghcr.io/acme/redis:8",
            StatusCode::BAD_REQUEST,
        ),
        ("docker.io/acme/redis:7", "redis:8", StatusCode::OK),
    ] {
        runtime.lock().await.services.get_mut("service-1").unwrap()["Spec"]["TaskTemplate"]["ContainerSpec"]
            ["Image"] = json!(original);
        let draft = status(
            send(
                &f,
                &url(&f, "adoption-draft"),
                Some(f.administrator.clone()),
            )
            .await,
            StatusCode::OK,
        )
        .await;
        let mut body = input(&draft);
        body["spec"]["image"]["imageTag"] = json!(image);
        let resource = status(
            send_json(
                &f,
                Method::POST,
                &url(&f, "adopt"),
                f.administrator.clone(),
                body,
            )
            .await,
            expected,
        )
        .await;
        assert!(runtime.lock().await.mutations.is_empty());
        if expected == StatusCode::OK {
            use citadel_swarm_services::{
                ServiceOperationKind, ServiceOperationRequest, SwarmServiceRepository,
                SwarmServiceRuntime,
            };
            let store = PostgresSwarmServiceRepository::new(f.pool.clone());
            let request = ServiceOperationRequest {
                id: Uuid::parse_str(resource["id"].as_str().unwrap()).unwrap(),
                kind: ServiceOperationKind::Apply,
                replicas: None,
                expected_version: None,
            };
            let claim = store
                .claim_operation(f.administrator.actor_id, true, request)
                .await
                .unwrap();
            store.mark_attempted(&claim).await.unwrap();
            SwarmServiceRuntimeRouter::new(f.pool.clone(), f.docker.clone(), None)
                .apply(&claim, &CancellationToken::new())
                .await
                .unwrap();
            let state = runtime.lock().await;
            assert_eq!(state.mutations.len(), 1);
            assert_eq!(
                state.mutations[0].1["TaskTemplate"]["ContainerSpec"]["Image"],
                "docker.io/acme/redis:8"
            );
        }
    }
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}
