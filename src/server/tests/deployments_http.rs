#[path = "support/operation_logs.rs"]
mod operation_logs;
#[path = "support/tag_filters.rs"]
mod tag_filters;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use chrono::Duration;
use citadel_adapters::{
    persistence::postgres::{
        deployments::PostgresDeploymentRepository,
        identity::authentication::store::{PostgresIdentityStore, StaticEntitlementService},
    },
    security::identity::crypto::{
        Argon2PasswordHasher, JwtSessionTokenCodec, OpaqueServiceAccountTokenCodec,
    },
};
use citadel_database::MigrationRunner;
use citadel_deployments::{
    DeploymentError, DeploymentImageInfo, DeploymentRuntime, DeploymentService,
    PreparedDeploymentImage, RuntimeContainerState, RuntimeDeploymentCommand,
    RuntimeDeploymentResult,
};
use citadel_identity::{
    ADMIN_ROLE_ID, ActorPrincipal, AuthenticatedPrincipalType, IdentityService,
    NoopServiceAccountLastUsedTracker, SYSTEM_ACTOR_ID, SystemClock,
};
use citadel_primitives::ActorId;
use citadel_primitives::auto_update::ImageDigestObservation;
use citadel_server::api::routes::deployments::{self, DeploymentsHttpState};
use futures_util::{FutureExt, future::BoxFuture};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

#[path = "fixtures/alert_sink.rs"]
mod alert_sink;
#[path = "deployments_http/authorization.rs"]
mod authorization;
#[path = "deployments_http/sops.rs"]
mod sops;
#[path = "deployments_http/updates.rs"]
mod updates;

struct RecordingRuntime {
    deleted: Arc<Mutex<Vec<String>>>,
    fail: Arc<AtomicBool>,
    applied: Arc<AtomicBool>,
    digests: Arc<updates::Digests>,
}

impl DeploymentRuntime for RecordingRuntime {
    fn admit_container<'a>(
        &'a self,
        _platform: Uuid,
        _actor: Uuid,
        _command: &'a mut citadel_deployments::RuntimeDeploymentCommand,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Vec<citadel_deployments::DeploymentAdmissionMessage>, DeploymentError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn adopted_image_digest<'a>(
        &'a self,
        deployment: &'a citadel_deployments::Deployment,
        _: &'a ImageDigestObservation,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, DeploymentError>> {
        Box::pin(async move {
            assert_eq!(
                deployment.docker_container_id.as_deref(),
                Some("docker-adopted")
            );
            assert_eq!(deployment.docker_image_id.as_deref(), Some("image-adopted"));
            Ok(format!("sha256:{}", "a".repeat(64)))
        })
    }
    fn compare_image_content<'a>(
        &'a self,
        _: &'a citadel_deployments::Deployment,
        _: &'a str,
        _: &'a ImageDigestObservation,
        _: tokio::time::Instant,
        _: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<citadel_primitives::auto_update::ImageContentComparison, DeploymentError>,
    > {
        Box::pin(async {
            if self.digests.content_unavailable.load(Ordering::Relaxed) {
                Err(DeploymentError::Runtime("metadata unavailable".into()))
            } else {
                Ok(citadel_primitives::auto_update::ImageContentComparison {
                    changed: !self.digests.same_content.load(Ordering::Relaxed),
                    image_details: vec![citadel_primitives::auto_update::ImageUpdateTarget {
                        os: "linux".into(),
                        architecture: "amd64".into(),
                        variant: None,
                        current_version: Some("1.2.3".into()),
                        available_version: Some("2.0.0".into()),
                        rebuilt: false,
                        release: None,
                    }],
                })
            }
        })
    }

    fn remote_image_digest<'a>(
        &'a self,
        _: Uuid,
        _: Uuid,
        _: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ImageDigestObservation, DeploymentError>> {
        Box::pin(async move {
            self.digests
                .read(cancel)
                .await
                .map(|digest| ImageDigestObservation {
                    digest,
                    revision: self.digests.revision().into(),
                    checked_at: self.digests.checked_at(),
                })
        })
    }
    fn delete_container<'a>(
        &'a self,
        _platform_id: Uuid,
        docker_container_id: &'a str,
        _replacement_name: Option<&'a str>,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        async move {
            if self.fail.load(Ordering::Acquire) {
                return Err(DeploymentError::Runtime(
                    "Docker rejected deletion".to_owned(),
                ));
            }
            self.deleted
                .lock()
                .unwrap()
                .push(docker_container_id.to_owned());
            Ok(())
        }
        .boxed()
    }

    fn prepare_image<'a>(
        &'a self,
        _platform_id: Uuid,
        image: &'a DeploymentImageInfo,
        _registry_association: Option<(Uuid, i64)>,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<PreparedDeploymentImage, DeploymentError>> {
        async move {
            Ok(PreparedDeploymentImage {
                docker_image_id: "sha256:applied".to_owned(),
                digest: matches!(image, DeploymentImageInfo::External { .. })
                    .then(|| format!("sha256:{}", "b".repeat(64))),
                resolved_build: None,
            })
        }
        .boxed()
    }

    fn apply_container<'a>(
        &'a self,
        _platform_id: Uuid,
        command: &'a RuntimeDeploymentCommand,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeDeploymentResult, DeploymentError>> {
        if command.name.starts_with("sops-test-") {
            assert!(command.spec.sops.is_none());
            assert_eq!(command.environment_variables, ["DB_PASSWORD=synthetic-A"]);
        }
        self.applied.store(true, Ordering::Release);
        let image = command.image_id.clone();
        async move {
            if self.fail.load(Ordering::Acquire) {
                return Err(DeploymentError::Runtime(
                    "Docker rejected Deployment Apply".to_owned(),
                ));
            }
            Ok(RuntimeDeploymentResult {
                docker_container_id: "docker-applied".to_owned(),
                docker_image_id: image,
                state: RuntimeContainerState::Running,
                start_error: None,
            })
        }
        .boxed()
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn deployment_endpoints_enforce_auth_and_persist_the_crud_lifecycle() {
    let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
        .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let identity = Arc::new(IdentityService::new(
        Arc::new(PostgresIdentityStore::new(pool.clone())),
        Arc::new(citadel_identity::CredentialWork::new(Arc::new(
            Argon2PasswordHasher::default(),
        ))),
        Arc::new(
            JwtSessionTokenCodec::new(&[53_u8; 32], "fixture".into(), "fixture".into()).unwrap(),
        ),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        Duration::minutes(15),
        Duration::days(30),
    ));
    let deleted = Arc::new(Mutex::new(Vec::new()));
    let fail_runtime = Arc::new(AtomicBool::new(false));
    let applied = Arc::new(AtomicBool::new(false));
    let digests = Arc::new(updates::Digests::default());
    let entitlements = Arc::new(updates::Entitlements::new());
    let alerts = Arc::new(alert_sink::RecordedAlerts::default());
    let protector = Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    );
    let service = Arc::new(
        DeploymentService::new(
            Arc::new(
                citadel_server::tasks::deployments::TrackedDeploymentTasks::new(
                    citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
                ),
            ),
            Arc::new(PostgresDeploymentRepository::new(pool.clone())),
            Arc::new(RecordingRuntime {
                deleted: Arc::clone(&deleted),
                fail: Arc::clone(&fail_runtime),
                applied: Arc::clone(&applied),
                digests: digests.clone(),
            }),
            entitlements.clone(),
            Arc::new(citadel_adapters::persistence::postgres::deployments::bindings::PostgresDeploymentBindingResolver::new(pool.clone(), protector.clone()).unwrap()),
            CancellationToken::new(),
        )
        .with_operation_logs(citadel_activities::operation_logs::OperationLogs::new(
            Arc::new(citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore::new(pool.clone())), |_| {}
        ))
        .with_alerts(alerts.clone()),
    );
    let app = deployments::router(DeploymentsHttpState {
        copy_eligibility: None,
        backup_coverage: None,
        identity: identity.clone(),
        deployments: service.clone(),
    });

    assert_eq!(
        request(&app, Method::GET, "/api/v1/deployments", None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let actor_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    let platform_id = Uuid::now_v7();
    let suffix = user_id.simple().to_string();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(actor_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdat,createdbyactorid,email,name) VALUES($1,$2,CURRENT_TIMESTAMP,$3,$4,$5)")
        .bind(user_id).bind(actor_id).bind(SYSTEM_ACTOR_ID)
        .bind(format!("workload-{suffix}@example.test")).bind(format!("workload-{suffix}"))
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(actor_id)
        .bind(ADMIN_ROLE_ID)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
           VALUES($1,'local','Local',1,0,1,$2,0,'{"$type":"Docker"}'::json,'Online',0)"#,
    )
    .bind(platform_id).bind(format!("workload-platform-{suffix}"))
    .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let admin = ActorPrincipal {
        subject_id: user_id,
        actor_id: ActorId::new(actor_id),
        name: format!("workload-{suffix}"),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec!["Admin".to_owned()],
    };

    let created_input = json!({
        "name": format!("web-{suffix}"),
        "platformId": platform_id,
        "description": "initial",
        "spec": {
            "image": {"$type":"Local", "imageId":"sha256:test"},
            "updateBehavior":"Disabled"
        }
    });
    let created_response = request(
        &app,
        Method::POST,
        "/api/v1/deployments",
        Some(admin.clone()),
        Some(created_input.clone()),
    )
    .await;
    let created_status = created_response.status();
    let created = response_json(created_response).await;
    assert_eq!(created_status, StatusCode::OK, "{created}");
    let deployment_id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    tag_filters::verify(
        &app,
        &pool,
        citadel_tags::TaggableResourceType::Deployment,
        deployment_id,
    )
    .await;
    assert_eq!(created["status"], "Created");
    assert!(created["spec"].get("lifeCycleSpec").is_none());
    assert!(created.get("containerId").is_none());

    let apply_response = request(
        &app,
        Method::POST,
        "/api/v1/deployments/apply",
        Some(admin.clone()),
        Some(json!({"id":deployment_id,"recreate":false})),
    )
    .await;
    let attempt = apply_response.headers()["x-citadel-operation-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let apply_status = apply_response.status();
    let progress = response_json(apply_response).await;
    assert_eq!(apply_status, StatusCode::OK, "{progress}");
    assert!(applied.load(Ordering::Acquire));
    operation_logs::wait_for_terminal(&pool, &attempt).await;
    let saved: Vec<String> = sqlx::query_scalar(
        "SELECT message FROM operationlogs WHERE operationid=$1 ORDER BY sequence",
    )
    .bind(&attempt)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        saved
            .iter()
            .any(|message| message == "Saving deployment result...")
    );
    assert_eq!(saved.last().unwrap(), "Deployment is now running.");
    assert_eq!(
        progress.as_array().unwrap().last().unwrap()["progressMessage"],
        "Deployment is now running."
    );
    assert_eq!(
        sqlx::query_as::<_, (String, String)>(
            "SELECT status,controlstate FROM deployments WHERE id=$1"
        )
        .bind(deployment_id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        ("Healthy".to_owned(), "Idle".to_owned())
    );
    // Keep the CRUD deletion assertion below scoped to its explicit fixtures.
    sqlx::query("UPDATE containers SET deploymentid=NULL WHERE dockercontainerid='docker-applied'")
        .execute(&pool)
        .await
        .unwrap();

    fail_runtime.store(true, Ordering::Release);
    let failed_response = request(
        &app,
        Method::POST,
        "/api/v1/deployments",
        Some(admin.clone()),
        Some(json!({
            "name": format!("failed-{suffix}"),
            "platformId": platform_id,
            "spec": {
                "image": {"$type":"Local", "imageId":"sha256:test"},
                "updateBehavior":"Disabled"
            }
        })),
    )
    .await;
    assert_eq!(failed_response.status(), StatusCode::OK);
    let failed_id =
        Uuid::parse_str(response_json(failed_response).await["id"].as_str().unwrap()).unwrap();
    let failed_apply = request(
        &app,
        Method::POST,
        "/api/v1/deployments/apply",
        Some(admin.clone()),
        Some(json!({"id":failed_id})),
    )
    .await;
    assert_eq!(failed_apply.status(), StatusCode::OK);
    let failed_progress = response_json(failed_apply).await;
    assert!(
        failed_progress.as_array().unwrap().last().unwrap()["errorMessage"]
            .as_str()
            .is_some_and(|message| message.contains("Docker rejected"))
    );
    assert_eq!(
        sqlx::query_as::<_, (String, String)>(
            "SELECT status,controlstate FROM deployments WHERE id=$1"
        )
        .bind(failed_id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        ("Failed".to_owned(), "Idle".to_owned())
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT status FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentApplied' ORDER BY createdat DESC,id DESC LIMIT 1"
        )
        .bind(failed_id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        "Failure"
    );
    fail_runtime.store(false, Ordering::Release);

    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/deployments",
            Some(admin.clone()),
            Some(created_input),
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );

    let defaulted_response = request(
        &app, Method::POST, "/api/v1/deployments", Some(admin.clone()),
        Some(json!({
            "name":format!("defaulted-{suffix}"),"platformId":platform_id,
            "spec":{
                "image":{"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx"},
                "ports":["8086:8080/tcp"],"networks":["bridge"]
            }
        })),
    ).await;
    let status = defaulted_response.status();
    let defaulted = response_json(defaulted_response).await;
    assert_eq!(status, StatusCode::OK, "{defaulted}");
    assert_eq!(defaulted["spec"]["updateBehavior"], "Disabled");
    assert_eq!(defaulted["status"], "Created");
    let defaulted_id = Uuid::parse_str(defaulted["id"].as_str().unwrap()).unwrap();
    let stored: Value = sqlx::query_scalar("SELECT spec FROM deployments WHERE id=$1")
        .bind(defaulted_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored["UpdateBehavior"], "Disabled");
    assert_eq!(stored["Networks"], json!(["bridge"]));
    let read_back = request(
        &app,
        Method::GET,
        &format!("/api/v1/deployments/{defaulted_id}"),
        Some(admin.clone()),
        None,
    )
    .await;
    assert_eq!(read_back.status(), StatusCode::OK);
    let read_back = response_json(read_back).await;
    assert_eq!(read_back["spec"]["updateBehavior"], "Disabled");
    assert_eq!(read_back["spec"]["image"]["imageTag"], "nginx");

    let external_response = request(
        &app,
        Method::POST,
        "/api/v1/deployments",
        Some(admin.clone()),
        Some(json!({
            "name": format!("external-{suffix}"),
            "platformId": platform_id,
            "spec": {
                "image": {
                    "$type":"External",
                    "registryId":"00000000-0000-0000-0000-000000000100",
                    "imageTag":"nginx"
                },
                "updateBehavior":"Notify",
                "ports":[],
                "networks":["frontend"]
            }
        })),
    )
    .await;
    assert_eq!(external_response.status(), StatusCode::OK);
    let external = response_json(external_response).await;
    assert!(external.get("description").is_none());
    assert!(external["spec"]["image"].get("resolvedDigest").is_none());
    updates::verify(
        &app,
        &service,
        &pool,
        &admin,
        defaulted_id,
        &digests,
        &entitlements,
    )
    .await;

    for invalid in [
        json!({
            "name": format!("internal-{suffix}"), "platformId": platform_id,
            "spec": {
                "image": {"$type":"Internal", "registryId":"00000000-0000-0000-0000-000000000100", "imageTag":"nginx"},
                "updateBehavior":"AutoDeploy"
            }
        }),
        json!({
            "name": format!("pinned-{suffix}"), "platformId": platform_id,
            "spec": {
                "image": {"$type":"External", "registryId":"00000000-0000-0000-0000-000000000100", "imageTag":"nginx@sha256:abc"},
                "updateBehavior":"AutoDeploy"
            }
        }),
    ] {
        assert_eq!(
            request(
                &app,
                Method::POST,
                "/api/v1/deployments",
                Some(admin.clone()),
                Some(invalid),
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
    }

    let full_patch = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/deployments/{deployment_id}"),
        Some(admin.clone()),
        Some(json!({
            "id": deployment_id,
            "name": "ignored-config-patch-name",
            "description": "ignored-config-patch-description",
            "platformId": platform_id,
            "spec": {
                "updateBehavior":"Disabled",
                "image": {
                    "$type":"Local",
                    "registryId":"00000000-0000-0000-0000-000000000100",
                    "imageTag":"nginx",
                    "imageId":"019b6552-be84-7649-a6b0-c3a73a2df59c"
                },
                "ports":["2220-27017/tcp"],
                "networks":["frontend"],
                "resourceSpec":{"nanoCpus":0.25,"memoryLimit":256},
                "lifeCycleSpec":{"stopSignal":"SIGKILL","stopTimeout":15},
                "labels":{"key1":"val1"},
                "command":["--housekeeping_interval=5s"]
            }
        })),
    )
    .await;
    assert_eq!(full_patch.status(), StatusCode::OK);
    let full_patch = response_json(full_patch).await;
    assert_eq!(full_patch["spec"]["lifeCycleSpec"]["restartPolicy"], "No");
    assert_eq!(full_patch["spec"]["labels"]["key1"], "val1");
    assert_eq!(full_patch["name"], created["name"]);
    assert_eq!(full_patch["description"], created["description"]);
    assert_eq!(full_patch["spec"]["resourceSpec"]["nanoCpus"], 0.25);
    assert_eq!(full_patch["spec"]["resourceSpec"]["memoryLimit"], 256.0);

    let partial_patch = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/deployments/{deployment_id}"),
        Some(admin.clone()),
        Some(json!({"spec":{"updateBehavior":"disabled"}})),
    )
    .await;
    assert_eq!(partial_patch.status(), StatusCode::OK);
    let partial_patch = response_json(partial_patch).await;
    assert_eq!(partial_patch["spec"]["ports"][0], "2220-27017/tcp");
    assert_eq!(partial_patch["spec"]["updateBehavior"], "Disabled");

    for (input, field, explanation) in [
        (json!({"platformId":42}), "$.platformId", "invalid type"),
        (
            json!({"unknownField":true}),
            "$.unknownField",
            "unknown field `unknownField`",
        ),
    ] {
        let response = request(
            &app,
            Method::PATCH,
            &format!("/api/v1/deployments/{deployment_id}"),
            Some(admin.clone()),
            Some(input),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = response_json(response).await;
        assert!(
            body["errors"][field][0]
                .as_str()
                .is_some_and(|message| message.contains(explanation)),
            "{body}"
        );
        assert!(body["traceId"].is_string());
    }

    for spec in [json!({"configFiles":[]}), json!({"environmentImport":[]})] {
        for (version, expected) in [
            (Value::Null, StatusCode::BAD_REQUEST),
            (json!(0), StatusCode::CONFLICT),
        ] {
            let response = request(
                &app,
                Method::PATCH,
                &format!("/api/v1/deployments/{deployment_id}"),
                Some(admin.clone()),
                Some(json!({"rowVersion":version,"spec":spec})),
            )
            .await;
            assert_eq!(response.status(), expected);
        }
    }

    for invalid_patch in [
        json!({"platformId":Uuid::now_v7()}),
        json!({"unknownField":"not-supported"}),
        json!([]),
        json!({"spec":{"image":{"$type":"Internal","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx"}}}),
        json!({"spec":{"image":{"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx@sha256:abc"},"updateBehavior":"Notify"}}),
    ] {
        let response = request(
            &app,
            Method::PATCH,
            &format!("/api/v1/deployments/{deployment_id}"),
            Some(admin.clone()),
            Some(invalid_patch),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = response_json(response).await;
        assert!(!body["errors"].as_object().unwrap().is_empty(), "{body}");
    }
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>("SELECT platformid FROM deployments WHERE id=$1")
            .bind(deployment_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        platform_id
    );

    let draft_response = request(
        &app,
        Method::GET,
        &format!("/api/v1/deployments/{deployment_id}/duplicate-draft"),
        Some(admin.clone()),
        None,
    )
    .await;
    assert_eq!(draft_response.status(), StatusCode::OK);
    let draft = response_json(draft_response).await;
    assert!(draft["draft"]["name"].as_str().unwrap().ends_with("-copy"));
    assert_eq!(
        draft["draft"]["duplicateSource"]["resourceId"],
        deployment_id.to_string()
    );
    assert!(
        draft["draft"]["spec"]["image"]
            .get("resolvedDigest")
            .is_none()
    );
    assert_eq!(draft["draft"]["spec"]["updateBehavior"], "Disabled");
    let mut forged = draft["draft"].clone();
    forged["spec"]["updateBehavior"] = json!("AutoDeploy");
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/deployments",
            Some(admin.clone()),
            Some(forged)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/deployments",
            Some(admin.clone()),
            Some(draft["draft"].clone()),
        )
        .await
        .status(),
        StatusCode::OK
    );

    let invalid_source_name = format!("invalid-source-{suffix}");
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/deployments",
            Some(admin.clone()),
            Some(json!({
                "name":invalid_source_name.clone(), "platformId":platform_id,
                "spec":{"image":{"$type":"Local","imageId":"sha256:test"},"updateBehavior":"Disabled"},
                "duplicateSource":{"resourceType":"Stack","resourceId":deployment_id,"resourceName":"forged"}
            })),
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let missing_source_name = format!("missing-source-{suffix}");
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/deployments",
            Some(admin.clone()),
            Some(json!({
                "name":missing_source_name.clone(), "platformId":platform_id,
                "spec":{"image":{"$type":"Local","imageId":"sha256:test"},"updateBehavior":"Disabled"},
                "duplicateSource":{"resourceType":"Deployment","resourceId":Uuid::now_v7(),"resourceName":"missing"}
            })),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deployments WHERE name=ANY($1::text[])")
            .bind(vec![invalid_source_name, missing_source_name])
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );

    let reader_actor_id = Uuid::now_v7();
    let reader_user_id = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(reader_actor_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdat,createdbyactorid,email,name) VALUES($1,$2,CURRENT_TIMESTAMP,$3,$4,$5)")
        .bind(reader_user_id)
        .bind(reader_actor_id)
        .bind(SYSTEM_ACTOR_ID)
        .bind(format!("reader-{suffix}@example.test"))
        .bind(format!("reader-{suffix}"))
        .execute(&pool)
        .await
        .unwrap();
    let reader = ActorPrincipal {
        subject_id: reader_user_id,
        actor_id: ActorId::new(reader_actor_id),
        name: format!("reader-{suffix}"),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: Vec::new(),
    };
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/deployments",
            Some(reader.clone()),
            Some(json!({
                "name":format!("forbidden-{suffix}"), "platformId":platform_id,
                "spec":{"image":{"$type":"Local","imageId":"sha256:test"},"updateBehavior":"Disabled"}
            })),
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    for path in [
        format!("/api/v1/deployments/{deployment_id}"),
        format!("/api/v1/deployments/{deployment_id}/_cfg"),
        format!("/api/v1/deployments/{deployment_id}/duplicate-draft"),
    ] {
        assert_eq!(
            request(&app, Method::GET, &path, Some(reader.clone()), None)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }

    let team_creator_actor_id = Uuid::now_v7();
    let team_creator_user_id = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(team_creator_actor_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdat,createdbyactorid,email,name) VALUES($1,$2,CURRENT_TIMESTAMP,$3,$4,$5)")
        .bind(team_creator_user_id)
        .bind(team_creator_actor_id)
        .bind(SYSTEM_ACTOR_ID)
        .bind(format!("team-creator-{suffix}@example.test"))
        .bind(format!("team-creator-{suffix}"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorteammemberships(memberactorid,teamid) VALUES($1,'20000000-0000-0000-0000-000000000001')")
        .bind(team_creator_actor_id)
        .execute(&pool)
        .await
        .unwrap();
    let team_creator = ActorPrincipal {
        subject_id: team_creator_user_id,
        actor_id: ActorId::new(team_creator_actor_id),
        name: format!("team-creator-{suffix}"),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: Vec::new(),
    };
    let team_created_response = request(
        &app,
        Method::POST,
        "/api/v1/deployments",
        Some(team_creator),
        Some(json!({
            "name":format!("team-created-{suffix}"), "platformId":platform_id,
            "spec":{
                "image":{"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx"},
                "updateBehavior":"Notify"
            }
        })),
    )
    .await;
    assert_eq!(team_created_response.status(), StatusCode::OK);
    let team_created_id = Uuid::parse_str(
        response_json(team_created_response).await["id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/deployments/{team_created_id}"),
            Some(reader.clone()),
            None,
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    authorization::set_read_access(&pool, &reader, &[deployment_id], false).await;
    assert_eq!(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/deployments/{deployment_id}"),
            Some(reader.clone()),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/deployments/apply",
            Some(reader.clone()),
            Some(json!({"id":deployment_id})),
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    authorization::verify(
        &app,
        &pool,
        &identity,
        &admin,
        &reader,
        deployment_id,
        &applied,
    )
    .await;
    sqlx::query("UPDATE resourceaccesses SET permissionlevel=2 WHERE actorid=$1 AND resourceid=$2")
        .bind(reader_actor_id)
        .bind(deployment_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        request(
            &app,
            Method::PATCH,
            &format!("/api/v1/deployments/{deployment_id}"),
            Some(reader.clone()),
            Some(json!({"spec":{"ports":["9000:90"]}})),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>("SELECT spec FROM deployments WHERE id=$1")
            .bind(deployment_id)
            .fetch_one(&pool)
            .await
            .unwrap()["Ports"][0],
        "2220-27017/tcp"
    );

    assert_eq!(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/deployments/{deployment_id}/_cfg"),
            Some(admin.clone()),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    let renamed = request(
        &app,
        Method::POST,
        "/api/v1/deployments/rename",
        Some(admin.clone()),
        Some(json!({"id":deployment_id,"name":format!("renamed-{suffix}")})),
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let patched = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/deployments/{deployment_id}/_metadata"),
        Some(admin.clone()),
        Some(json!({"description":null,"tags":[]})),
    )
    .await;
    assert_eq!(patched.status(), StatusCode::OK);
    assert_eq!(response_json(patched).await["description"], Value::Null);

    for (docker_id, updated) in [("docker-container", 1_i64), ("older-container", 0_i64)] {
        sqlx::query(
            r#"INSERT INTO containers(id,created,deploymentid,dockercontainerid,dockerimageid,issystem,name,platformid,ports,state,updated)
               VALUES($1,1,$2,$3,'sha256:test',FALSE,'web',$4,'[]'::json,'running',$5)"#,
        )
        .bind(Uuid::now_v7())
        .bind(deployment_id)
        .bind(docker_id)
        .bind(platform_id)
        .bind(updated)
        .execute(&pool)
        .await
        .unwrap();
    }
    let deleted_response = request(
        &app,
        Method::DELETE,
        "/api/v1/deployments",
        Some(admin.clone()),
        Some(json!([deployment_id])),
    )
    .await;
    assert_eq!(deleted_response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        &*deleted.lock().unwrap(),
        // The authorization regression also successfully applied this Deployment.
        &["docker-applied", "docker-container", "older-container"]
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deployments WHERE id=$1")
            .bind(deployment_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM containers WHERE deploymentid=$1")
            .bind(deployment_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );

    let failed_create = request(
        &app,
        Method::POST,
        "/api/v1/deployments",
        Some(admin.clone()),
        Some(json!({
            "name": format!("failed-delete-{suffix}"), "platformId": platform_id,
            "description": null,
            "spec": {"image":{"$type":"Local","imageId":"sha256:test"},"updateBehavior":"Disabled"}
        })),
    )
    .await;
    let failed_id =
        Uuid::parse_str(response_json(failed_create).await["id"].as_str().unwrap()).unwrap();
    sqlx::query(
        r#"INSERT INTO containers(id,created,deploymentid,dockercontainerid,dockerimageid,issystem,name,platformid,ports,state,updated)
           VALUES($1,1,$2,'docker-failure','sha256:test',FALSE,'failed',$3,'[]'::json,'running',1)"#,
    )
    .bind(Uuid::now_v7())
    .bind(failed_id)
    .bind(platform_id)
    .execute(&pool)
    .await
    .unwrap();
    fail_runtime.store(true, Ordering::Release);
    let failed_delete = request(
        &app,
        Method::DELETE,
        "/api/v1/deployments",
        Some(admin.clone()),
        Some(json!([failed_id])),
    )
    .await;
    assert_eq!(failed_delete.status(), StatusCode::CONFLICT);
    let state: (String, String) =
        sqlx::query_as("SELECT status,controlstate FROM deployments WHERE id=$1")
            .bind(failed_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(state, ("Created".to_owned(), "Idle".to_owned()));
    sqlx::query("DELETE FROM deployments WHERE id=$1")
        .bind(failed_id)
        .execute(&pool)
        .await
        .unwrap();

    updates::verify_automatic_apply(
        &service,
        &pool,
        &admin,
        defaulted_id,
        &fail_runtime,
        &applied,
        &digests,
    )
    .await;
    let edited = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/deployments/{defaulted_id}"),
        Some(admin.clone()),
        Some(json!({"spec":{"ports":["8087:8080/tcp"]}})),
    )
    .await;
    assert_eq!(edited.status(), StatusCode::OK);
    let edited = response_json(edited).await;
    let digest = format!("sha256:{}", "b".repeat(64));
    assert_eq!(edited["spec"]["image"]["resolvedDigest"], digest);
    assert_eq!(edited["hasPendingDesiredChanges"], true);
    let activity: Value = sqlx::query_scalar(
        "SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentUpdated' ORDER BY createdat DESC, id DESC LIMIT 1",
    )
    .bind(defaulted_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut expected = activity["OldDeployment"]["Spec"].clone();
    assert_eq!(expected["Image"]["ResolvedDigest"], digest);
    assert_eq!(expected["Ports"], json!(["8086:8080/tcp"]));
    expected["Ports"] = json!(["8087:8080/tcp"]);
    assert_eq!(activity["NewDeployment"]["Spec"], expected);
    service
        .check_updates(
            admin.actor_id,
            true,
            defaulted_id,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    {
        let observations = alerts.0.lock().unwrap();
        for kind in ["DeploymentAutoUpdated", "DeploymentAutoDeployFailed"] {
            let alert = observations
                .iter()
                .find(|a| a.resource_id == defaulted_id && a.alert_type == kind)
                .expect(kind);
            assert_eq!(alert.resource_type, "Deployment");
            assert!(
                !alert
                    .info
                    .to_string()
                    .contains("upstream-secret-must-not-leak")
            );
        }
    }
    fail_runtime.store(false, Ordering::Release);
    sops::preview(&app, &pool, &admin, &reader, platform_id).await;
    sops::verify(&app, &pool, &admin, platform_id, protector).await;
    sqlx::query("DELETE FROM deployments WHERE platformid=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(reader_user_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(team_creator_user_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(team_creator_actor_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(team_creator_actor_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(reader_actor_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(reader_actor_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(actor_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor_id)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

async fn request(
    app: &Router,
    method: Method,
    uri: &str,
    principal: Option<ActorPrincipal>,
    body: Option<Value>,
) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(uri);
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let mut request = request
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap();
    if let Some(principal) = principal {
        request.extensions_mut().insert(principal);
    }
    app.clone().oneshot(request).await.unwrap()
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}
