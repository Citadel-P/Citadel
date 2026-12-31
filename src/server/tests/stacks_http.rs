#[path = "stacks_http/contracts.rs"]
mod contracts;
#[path = "stacks_http/host.rs"]
mod host;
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
        bindings::secret_resolver::PostgresSecretValueResolver,
        identity::authentication::store::{PostgresIdentityStore, StaticEntitlementService},
        stacks::PostgresStackRepository,
    },
    security::identity::crypto::{
        Argon2PasswordHasher, JwtSessionTokenCodec, OpaqueServiceAccountTokenCodec,
    },
};
use citadel_database::MigrationRunner;
use citadel_identity::{
    ADMIN_ROLE_ID, ActorPrincipal, AuthenticatedPrincipalType, IdentityService,
    NoopServiceAccountLastUsedTracker, SYSTEM_ACTOR_ID, SystemClock,
};
use citadel_primitives::ActorId;
use citadel_server::api::routes::{stacks as stacks_http, stacks::StacksHttpState};
use citadel_stacks::{
    ComposeProjectRuntimeService, NoopStackChangeNotifier, ResolvedStackBindings, StackApplySource,
    StackBindingResolverPort, StackChangeNotifier, StackDeletionClaim, StackError,
    StackImportClaim, StackImportKind, StackOperationClaim, StackOrchestrationMode,
    StackReleaseStatus, StackRuntime, StackRuntimeResult, StackRuntimeSnapshot, StackService,
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU8, Ordering},
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;
#[path = "fixtures/alert_sink.rs"]
mod alert_sink;
#[path = "stacks_http/capabilities.rs"]
mod capabilities;
#[path = "stacks_http/drift.rs"]
mod drift;
#[path = "stacks_http/failures.rs"]
mod failures;
#[path = "stacks_http/import_authorization.rs"]
mod import_authorization;
#[path = "stacks_http/offline_delete.rs"]
mod offline_delete;
#[path = "stacks_http/preflight.rs"]
mod preflight;
#[path = "support/workload_queries.rs"]
mod query_counts;
#[path = "stacks_http/releases.rs"]
mod releases;
#[path = "stacks_http/updates.rs"]
mod updates;

#[path = "stacks_http/applied_images.rs"]
mod applied_images;

#[derive(Debug, Clone)]
struct ApplyCall {
    platform_type: String,
    compose: String,
    environment: Vec<String>,
    service_names: Vec<String>,
}

#[derive(Default)]
struct CompletingStackRuntime {
    host_disk: AtomicU8,
    group_checks: std::sync::atomic::AtomicUsize,
    snapshot_barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
    unavailable_group: Mutex<Option<Uuid>>,
    blocked_project: Option<drift::BlockedProject>,
    apply_calls: Mutex<Vec<ApplyCall>>,
    import_claim: Mutex<Option<StackImportClaim>>,
    import_reads: std::sync::atomic::AtomicUsize,
    state_failure: AtomicU8,
    denied_start: Mutex<Option<Uuid>>,
    state_commands: AtomicU8,
    apply_failure: AtomicU8,
    ownership_conflict: std::sync::atomic::AtomicBool,
    hold_apply: AtomicU8,
    hold_delete: AtomicU8,
    release_delete: tokio::sync::Notify,
    runtime_state: AtomicU8,
    observation_calls: AtomicU8,
    reconcile_calls: AtomicU8,
    delete_calls: AtomicU8,
    reconcile_policies: Mutex<Vec<citadel_stacks::StackDriftPolicy>>,
    release_apply: tokio::sync::Notify,
}

impl StackRuntime for CompletingStackRuntime {
    fn verify_host_members<'a>(
        &'a self,
        _: Uuid,
        _: Uuid,
        _: &'a str,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async { Ok(()) })
    }
    fn host_members<'a>(
        &'a self,
        platform_id: Uuid,
        _: Uuid,
        project: &'a str,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackImportClaim, StackError>> {
        Box::pin(async move {
            Ok(StackImportClaim {
                git_source: None,
                service_ids: vec![],
                orphaned_owner_id: None,
                platform_id,
                platform_name: "test".into(),
                project_name: project.into(),
                import_kind: StackImportKind::ComposeProject,
                runtime_fingerprint: "replacement".into(),
                service_names: vec!["web".into()],
                container_ids: vec!["replacement".into()],
                container_names: vec!["web".into()],
                services: vec![ComposeProjectRuntimeService {
                    name: "web".into(),
                    image: None,
                    container_count: 1,
                    states: vec!["running".into()],
                }],
            })
        })
    }

    fn host_import_claim<'a>(
        &'a self,
        platform: Uuid,
        project: &'a str,
        _: &'a citadel_stacks::host::HostSelection,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<StackImportClaim>, StackError>> {
        Box::pin(async move {
            if self.runtime_state.load(Ordering::Relaxed) == 0 {
                return Ok(None);
            }
            self.import_claim(
                platform,
                project,
                Some(StackImportKind::ComposeProject),
                cancel,
            )
            .await
            .map(Some)
        })
    }

    fn host_files<'a>(
        &'a self,
        _: Uuid,
        request: citadel_stacks::host::HostRequest,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::host::HostSnapshot, StackError>> {
        Box::pin(async move { host::read(self.host_disk.load(Ordering::Relaxed), request) })
    }
    fn apply<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        source: &'a StackApplySource,
        environment: &'a [String],
        _cancellation: &'a CancellationToken,
        progress: Option<&'a citadel_stacks::StackProgress>,
    ) -> BoxFuture<'a, Result<StackRuntimeResult, StackError>> {
        Box::pin(async move {
            if self.ownership_conflict.load(Ordering::Relaxed) {
                return Err(failures::ownership_conflict());
            }
            if self.apply_failure.load(Ordering::Relaxed) == 2 {
                let mut error = citadel_stacks::StackProgressItem::system(
                    "Error response from daemon: port 8080 is already allocated; token=fixture-secret-value",
                );
                error.event_type = citadel_stacks::StackApplyEventType::StdErr;
                let mut pulled = citadel_stacks::StackProgressItem::system("demo-app Pulled");
                pulled.event_type = citadel_stacks::StackApplyEventType::StdErr;
                let mut prefixed = error.clone();
                prefixed.message = error
                    .message
                    .as_ref()
                    .map(|text| format!("Container demo-app-agent  {text}"));
                let result = StackRuntimeResult {
                    status: StackReleaseStatus::Failed,
                    messages: vec![
                        pulled,
                        prefixed,
                        error,
                        citadel_stacks::StackProgressItem {
                            stage: None,
                            service: None,
                            policy_rule: None,
                            event_type: citadel_stacks::StackApplyEventType::CommandCompleted,
                            message: None,
                            exit_code: Some(1),
                            stack_status: None,
                            severity: None,
                        },
                    ],
                };
                if let Some(progress) = progress {
                    for item in &result.messages {
                        progress.send(item.clone()).await;
                    }
                }
                return Ok(result);
            }
            if self.apply_failure.load(Ordering::Relaxed) != 0 {
                return Err(StackError::RuntimeRejected("private-runtime-error".into()));
            }
            if claim.spec.common().sops.is_some() {
                assert!(source.private_environment && source.protected_dotenv);
                assert!(source.files.iter().any(|f| f.relative_path == ".env"
                    && f.content.starts_with(b"DB_PASSWORD=synthetic-A")));
            }
            self.apply_calls.lock().unwrap().push(ApplyCall {
                platform_type: claim.platform_type.to_string(),
                compose: source
                    .compose_contents()?
                    .into_iter()
                    .chain(source.labels_override_path.iter().map(|path| {
                        String::from_utf8(
                            source
                                .files
                                .iter()
                                .find(|file| &file.relative_path == path)
                                .unwrap()
                                .content
                                .clone(),
                        )
                        .unwrap()
                    }))
                    .collect::<Vec<_>>()
                    .join("\n"),
                environment: environment.to_vec(),
                service_names: claim.service_names.clone(),
            });
            let result = healthy();
            if let Some(progress) = progress {
                for item in &result.messages {
                    progress.send(item.clone()).await;
                }
            }
            if self.hold_apply.swap(0, Ordering::Relaxed) != 0 {
                tokio::select! {
                    () = self.release_apply.notified() => {},
                    () = _cancellation.cancelled() => return Err(StackError::Cancelled),
                }
            }
            Ok(result)
        })
    }

    fn observe<'a>(
        &'a self,
        _claim: &'a StackOperationClaim,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<StackRuntimeResult>, StackError>> {
        self.observation_calls.fetch_add(1, Ordering::Relaxed);
        Box::pin(async { Ok(Some(healthy())) })
    }

    fn delete<'a>(
        &'a self,
        _claim: &'a StackDeletionClaim,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            self.delete_calls.fetch_add(1, Ordering::Relaxed);
            if self.hold_delete.swap(0, Ordering::Relaxed) != 0 {
                self.release_delete.notified().await;
            }
            if self.ownership_conflict.load(Ordering::Relaxed) {
                return Err(failures::ownership_conflict());
            }
            Ok(())
        })
    }

    fn prepare_state<'a>(
        &'a self,
        claim: &'a citadel_stacks::StackStateClaim,
        _action: citadel_stacks::StackAction,
        _operation: Uuid,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::PreparedStackState, StackError>> {
        Box::pin(async move {
            if *self.denied_start.lock().unwrap() == Some(claim.stack_id) {
                return Err(StackError::RuntimeRejected(
                    "Platform protections denied this start.".into(),
                ));
            }
            Ok(citadel_stacks::PreparedStackState {
                ids: vec!["container-1".into()],
                ..Default::default()
            })
        })
    }

    fn change_state<'a>(
        &'a self,
        _platform_id: Uuid,
        _prepared: &'a citadel_stacks::PreparedStackState,
        _action: citadel_stacks::StackAction,
        _deadline: tokio::time::Instant,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<String>, StackError>> {
        Box::pin(async move {
            self.state_commands.fetch_add(1, Ordering::Relaxed);
            match self.state_failure.load(Ordering::Relaxed) {
                1 => Err(StackError::RuntimeRejected(
                    "state command rejected".to_owned(),
                )),
                2 => Err(StackError::Runtime("transport lost".to_owned())),
                3 => Err(StackError::PartialState("1 of 2 commands completed".into())),
                _ => Ok(vec!["container-1".to_owned()]),
            }
        })
    }

    fn compose_snapshots<'a>(
        &'a self,
        platform: Uuid,
        projects: &'a std::collections::BTreeSet<String>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<Option<std::collections::BTreeMap<String, StackRuntimeSnapshot>>, StackError>,
    > {
        Box::pin(async move {
            self.group_checks.fetch_add(1, Ordering::Relaxed);
            if *self.unavailable_group.lock().unwrap() == Some(platform) {
                return Err(StackError::Runtime("fixture platform offline".into()));
            }
            if self.blocked_project.is_some() {
                return Ok(None); // Exercise the individual-read fallback.
            }
            let mut out = std::collections::BTreeMap::new();
            for p in projects {
                out.insert(
                    p.clone(),
                    self.runtime_snapshot(
                        platform,
                        p,
                        StackOrchestrationMode::DockerCompose,
                        cancel,
                    )
                    .await?,
                );
            }
            Ok(Some(out))
        })
    }
    fn applied_containers<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::AppliedStackContainers, StackError>> {
        Box::pin(async move {
            let snapshot = self
                .runtime_snapshot(
                    claim.platform_id,
                    &claim.project_name,
                    StackOrchestrationMode::DockerCompose,
                    cancellation,
                )
                .await?;
            let observed: Vec<_> = snapshot
                .containers
                .into_iter()
                .map(|c| c.docker_container_id)
                .collect();
            Ok(citadel_stacks::AppliedStackContainers {
                service_mounts: vec![],
                applied: observed.clone(),
                observed,
            })
        })
    }

    fn runtime_snapshot<'a>(
        &'a self,
        _platform_id: Uuid,
        project_name: &'a str,
        _orchestration: StackOrchestrationMode,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackRuntimeSnapshot, StackError>> {
        Box::pin(async move {
            if let Some(block) = &self.blocked_project
                && block.name == project_name
            {
                block.started.notify_one();
                block.release.notified().await;
            }
            let barrier = self.snapshot_barrier.lock().unwrap().clone();
            if let Some(barrier) = barrier {
                barrier.wait().await;
            }
            Ok(StackRuntimeSnapshot {
                containers: match self.runtime_state.load(Ordering::Relaxed) {
                    1 | 2 => vec![citadel_stacks::StackRuntimeContainer {
                        docker_container_id: if project_name == "host-new" {
                            "delegated-web"
                        } else {
                            "docker-web"
                        }
                        .into(),
                        service_name: "web".into(),
                        state: if self.runtime_state.load(Ordering::Relaxed) == 1 {
                            "Exited"
                        } else {
                            "Running"
                        }
                        .into(),
                        health: None,
                    }],
                    3 => [("web", "Running"), ("db", "Created")]
                        .into_iter()
                        .map(|(name, state)| citadel_stacks::StackRuntimeContainer {
                            docker_container_id: format!("docker-{name}"),
                            service_name: name.into(),
                            state: state.into(),
                            health: None,
                        })
                        .collect(),
                    _ => vec![],
                },
                services: Vec::new(),
            })
        })
    }

    fn reconcile<'a>(
        &'a self,
        _platform_id: Uuid,
        _stack_id: Uuid,
        _actor: Uuid,
        _operation: Uuid,
        _drifts: &'a [citadel_stacks::StackDrift],
        policy: &'a citadel_stacks::StackDriftPolicy,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<citadel_stacks::StackReconciliationAction>, StackError>> {
        Box::pin(async move {
            self.reconcile_calls.fetch_add(1, Ordering::Relaxed);
            self.reconcile_policies.lock().unwrap().push(policy.clone());
            Ok(Vec::new())
        })
    }

    fn import_claim<'a>(
        &'a self,
        _platform_id: Uuid,
        _project_name: &'a str,
        _import_kind: Option<StackImportKind>,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackImportClaim, StackError>> {
        Box::pin(async move {
            self.import_reads.fetch_add(1, Ordering::Relaxed);
            self.import_claim
                .lock()
                .unwrap()
                .clone()
                .ok_or(StackError::NotFound)
        })
    }
}

struct FixtureBindings;

impl StackBindingResolverPort for FixtureBindings {
    fn resolve<'a>(
        &'a self,
        _stack_id: Uuid,
        names: &'a [String],
        _: &'a [citadel_primitives::file_binding::FileBinding],
        _: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedStackBindings, StackError>> {
        Box::pin(async move {
            Ok(ResolvedStackBindings {
                evidence: Default::default(),
                entries: [
                    ("APP_MODE", "prod", false),
                    ("API_KEY", "fixture-secret-value", true),
                ]
                .into_iter()
                .filter(|(name, _, _)| names.iter().any(|referenced| referenced == name))
                .map(|(name, value, secret)| citadel_stacks::StackBinding {
                    name: name.into(),
                    value: value.to_owned().into(),
                    secret,
                    snapshot: citadel_stacks::ResourceBindingSnapshot {
                        name: name.into(),
                        kind: if secret { "Secret" } else { "Variable" }.into(),
                        scope: "Stack".into(),
                        value: if secret { "********" } else { value }.into(),
                        secret_id: None,
                        secret_delivery_mode: None,
                        target_path: None,
                    },
                })
                .collect(),
            })
        })
    }
}

fn healthy() -> StackRuntimeResult {
    let mut progress = citadel_stacks::StackProgressItem::system("Container web Started");
    progress.event_type = citadel_stacks::StackApplyEventType::StdErr;
    StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![progress],
    }
}

#[path = "stacks_http/task_ownership.rs"]
mod task_ownership;

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_endpoints_enforce_auth_and_persist_apply_release_and_delete() {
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
            JwtSessionTokenCodec::new(&[73_u8; 32], "fixture".into(), "fixture".into()).unwrap(),
        ),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        Duration::minutes(15),
        Duration::days(30),
    ));
    let runtime = Arc::new(CompletingStackRuntime::default());
    let notifications = Arc::new(preflight::StateNotifications::default());
    let materializer = Arc::new(import_authorization::Source::default());
    let scanner = Arc::new(updates::Scanner::new(pool.clone()));
    let protector = Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    );
    let stacks = Arc::new(
        StackService::new(
            Arc::new(citadel_server::tasks::stacks::TrackedStackTasks::new(
                citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
            )),
            Arc::new(PostgresStackRepository::new(pool.clone()).with_protector(protector.clone())),
            runtime.clone(),
            Arc::new(FixtureBindings),
            notifications.clone(),
            CancellationToken::new(),
        )
        .with_sops(Arc::new(
            PostgresSecretValueResolver::new(pool.clone(), protector.clone()).unwrap(),
        ))
        .with_operation_logs(citadel_activities::operation_logs::OperationLogs::new(
            Arc::new(citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore::new(pool.clone())), |_| {}
        ))
        .with_source_materializer(materializer.clone())
        .with_update_scanner(scanner.clone())
        .with_entitlements(Arc::new(drift::Entitlements(true))),
    );
    let state = StacksHttpState {
        copy_eligibility: None,
        backup_coverage: None,
        platforms: Arc::new(citadel_platforms::PlatformReadService::new(Arc::new(
            citadel_adapters::persistence::postgres::platforms::PostgresPlatformReader::new(
                pool.clone(),
            ),
        ))),
        identity,
        stacks: stacks.clone(),
    };
    // Generate OpenAPI outside the large scenario future's polling stack.
    let app = tokio::task::spawn_blocking(move || stacks_http::router(state))
        .await
        .unwrap();
    assert_eq!(
        request(&app, Method::GET, "/api/v1/stacks", None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let actor_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    let platform_id = Uuid::now_v7();
    let swarm_platform_id = Uuid::now_v7();
    let suffix = user_id.simple().to_string();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(actor_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdat,createdbyactorid,email,name) VALUES($1,$2,CURRENT_TIMESTAMP,$3,$4,$5)")
        .bind(user_id).bind(actor_id).bind(SYSTEM_ACTOR_ID).bind(format!("stack-{suffix}@example.test")).bind(format!("stack-{suffix}"))
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(actor_id)
        .bind(ADMIN_ROLE_ID)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',1,0,1,$3,0,'{"$type":"Docker"}'::json,'Online',0)"#)
        .bind(platform_id)
        .bind(format!("local-{suffix}"))
        .bind(format!("platform-{suffix}"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',1,0,1,$3,0,'{"$type":"DockerSwarm"}'::json,'Online',0)"#)
        .bind(swarm_platform_id).bind(format!("swarm-local-{suffix}")).bind(format!("swarm-platform-{suffix}")).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let admin = ActorPrincipal {
        subject_id: user_id,
        actor_id: ActorId::new(actor_id),
        name: format!("stack-{suffix}"),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec!["Admin".to_owned()],
    };

    preflight::verify(&app, &pool, &admin, swarm_platform_id).await;
    capabilities::verify(&app, &pool, &admin).await;
    import_authorization::verify(
        &app,
        &pool,
        &admin,
        &runtime,
        &materializer,
        platform_id,
        swarm_platform_id,
    )
    .await;

    let created_response = request(
        &app,
        Method::POST,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(json!({
            "name":format!("stack-{suffix}"),
            "platformId":platform_id,
            "description":"fixture",
            "stackSource":"WebEditor",
            "spec":{"$type":"WebEditor","composeFile":"services:\n  web:\n    image: nginx:alpine\n    environment:\n      APP_MODE: ${APP_MODE}\n      API_KEY: ${API_KEY}\n","updateBehavior":"Disabled","destroyBeforeDeploy":false},
            "driftPolicy":{"mode":"DetectOnly","alertOnDrift":true,"markDegraded":true,"autoStartStoppedContainers":false,"autoResumePausedContainers":false,"removeExtraContainers":false}
        })),
    ).await;
    let status = created_response.status();
    let created = response_json(created_response).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    tag_filters::verify(&app, &pool, citadel_tags::TaggableResourceType::Stack, id).await;
    for catalog in [false, true] {
        let url = if catalog {
            "/api/v1/stacks?catalog=true"
        } else {
            "/api/v1/stacks"
        };
        let body =
            response_json(request(&app, Method::GET, url, Some(admin.clone()), None).await).await;
        let row = body["stacks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == created["id"])
            .unwrap();
        let mut health = row["probeHealth"].as_object().unwrap().clone();
        assert_eq!(row["hasApplied"], false);
        let mut expected = created["probeHealth"].as_object().unwrap().clone();
        assert!(health.remove("evaluatedAt").unwrap().is_number());
        expected.remove("evaluatedAt");
        assert_eq!(health, expected);
        if catalog {
            assert!(row["latestActivityView"].is_null());
            assert!(
                !row.to_string().contains("APP_MODE"),
                "catalog must omit embedded activity configuration too"
            );
            assert!(
                row["spec"].is_null()
                    && row["source"].is_null()
                    && row["resourceBindings"].is_null()
            );
        } else {
            assert_eq!(row["spec"]["composeFile"], created["spec"]["composeFile"]);
        }
    }

    let cleared = response_json(
        request(
            &app,
            Method::PATCH,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            Some(json!({
                "description": null,
                "rowVersion": created["rowVersion"]
            })),
        )
        .await,
    )
    .await;
    assert_eq!(cleared["description"], Value::Null);
    contracts::verify(&app, &admin, id).await;
    contracts::host_commands(&app, &pool, &admin, platform_id, id).await;

    runtime.runtime_state.store(2, Ordering::Relaxed);
    runtime.hold_apply.store(1, Ordering::Relaxed);
    let apply = request(
        &app,
        Method::POST,
        "/api/v1/stacks/apply",
        Some(admin.clone()),
        Some(json!({"id":id})),
    )
    .await;
    assert_eq!(apply.status(), StatusCode::OK);
    let attempt = apply.headers()["x-citadel-operation-id"]
        .to_str()
        .unwrap()
        .to_owned();
    // The fake runtime cannot finish until its output reaches the HTTP body.
    use futures_util::StreamExt;
    let mut body = apply.into_body().into_data_stream();
    let mut bytes = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(chunk) = body.next().await {
            bytes.extend_from_slice(&chunk.unwrap());
            if String::from_utf8_lossy(&bytes).contains("Container web Started") {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("Container web Started"));
    assert!(!String::from_utf8_lossy(&bytes).contains("Stack deployment completed."));
    assert!(notifications.processing.lock().unwrap().contains(&id));
    runtime.release_apply.notify_one();
    while let Some(chunk) = body.next().await {
        bytes.extend_from_slice(&chunk.unwrap());
    }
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
            .any(|message| message == "Container web Started"),
        "{saved:?}"
    );
    assert!(
        saved.last().unwrap().starts_with("Stack applied"),
        "{saved:?}"
    );
    let progress: Value = serde_json::from_slice(&bytes).unwrap();
    let stages: Vec<_> = progress
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["stage"].as_str())
        .collect();
    assert_eq!(stages.first(), Some(&"prepare"));
    assert!(stages.contains(&"apply"));
    assert_eq!(stages.last(), Some(&"save"));
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT stage FROM operationlogs WHERE operationid=$1 AND kind='terminal'"
        )
        .bind(&attempt)
        .fetch_one(&pool)
        .await
        .unwrap(),
        "save"
    );
    assert_eq!(
        progress
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["progressMessage"] == "Container web Started")
            .count(),
        1
    );
    assert!(
        progress
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item.get("message").is_none())
    );
    assert!(
        progress
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["progressMessage"] == "Container web Started")
    );
    let items = progress.as_array().unwrap();
    let resolved = items.iter().position(|item| item["progressMessage"] == "Resolved 1 variable APP_MODE=prod and 1 secret API_KEY for Compose interpolation.").expect("resolution summary");
    let submitted = items
        .iter()
        .position(|item| item["progressMessage"] == "Submitting Stack deployment to Docker...")
        .unwrap();
    assert!(resolved < submitted);
    assert!(!progress.to_string().contains("fixture-secret-value"));
    assert_eq!(
        progress.as_array().unwrap().last().unwrap()["stackStatus"],
        "Healthy"
    );
    let applied_info: Value = sqlx::query_scalar("SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackApplied' ORDER BY createdat DESC LIMIT 1")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(
        applied_info["Result"]["ContainerIds"],
        json!(["docker-web"])
    );
    {
        let calls = runtime.apply_calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].platform_type, "Docker");
        assert_eq!(
            calls[0].environment,
            ["API_KEY=fixture-secret-value", "APP_MODE=prod"]
        );
        assert!(calls[0].compose.contains("com.citadel.stack-id"));
        assert!(calls[0].compose.contains("com.citadel.release-id"));
        assert!(!calls[0].compose.contains("deploy:\n  labels:"));
    }
    let detail = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(detail["status"], "Healthy");
    assert_eq!(detail["hasApplied"], true);
    let invalid_patch = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/stacks/{id}"),
        Some(admin.clone()),
        Some(json!({"platformId":42})),
    )
    .await;
    assert_eq!(invalid_patch.status(), StatusCode::BAD_REQUEST);
    let invalid_patch = response_json(invalid_patch).await;
    assert!(
        invalid_patch["errors"]["$.platformId"][0]
            .as_str()
            .unwrap()
            .contains("invalid type")
    );
    let invalid_spec = request(
        &app,
        Method::PATCH,
        &format!("/api/v1/stacks/{id}"),
        Some(admin.clone()),
        Some(json!({"spec":{"composeFile":42}})),
    )
    .await;
    assert_eq!(invalid_spec.status(), StatusCode::BAD_REQUEST);
    let invalid_spec = response_json(invalid_spec).await;
    assert!(
        invalid_spec["errors"]["$"][0]
            .as_str()
            .unwrap()
            .contains("Invalid Stack specification")
    );
    preflight::denied_batch_releases_claims(
        &app,
        &pool,
        &admin,
        platform_id,
        id,
        &runtime,
        &notifications,
    )
    .await;
    capabilities::verify_runtime(&app, &pool, &admin, id).await;
    capabilities::verify_releases(&app, &pool, &admin, id).await;
    drift::verify(&app, &pool, &stacks, &admin, id, &runtime).await;
    updates::verify(&app, &pool, &stacks, &admin, id, &scanner).await;
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks/stop",
            Some(admin.clone()),
            Some(json!([id])),
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let stopped = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(stopped["status"], "Stopped");
    assert_eq!(stopped["controlState"], "Idle");
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks/start",
            Some(admin.clone()),
            Some(json!([id])),
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    runtime.state_failure.store(1, Ordering::Relaxed);
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks/pause",
            Some(admin.clone()),
            Some(json!([id])),
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let rejected_state = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(rejected_state["status"], "Healthy");
    assert_eq!(rejected_state["controlState"], "Idle");

    runtime.state_failure.store(2, Ordering::Relaxed);
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks/pause",
            Some(admin.clone()),
            Some(json!([id])),
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let ambiguous_state = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(ambiguous_state["status"], "Pending");
    assert_eq!(ambiguous_state["controlState"], "Processing");
    runtime.state_failure.store(0, Ordering::Relaxed);
    sqlx::query("UPDATE stackreleases SET status='Healthy' WHERE stackid=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE stacks SET controlstate='Idle',controlstartedat=NULL,controltriggeredby=NULL WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let releases = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/stacks/{id}/releases"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert!(releases["releases"].is_array());
    assert!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM activityevents WHERE resourceid=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
            >= 2
    );

    let swarm_starter = include_str!("../../frontend/src/features/stacks/form/swarm-starter.yaml");
    let swarm_input = json!({
        "name":format!("swarm-stack-{suffix}"),
        "platformId":swarm_platform_id,
        "stackSource":"WebEditor",
        "spec":{"$type":"WebEditor","composeFile":swarm_starter,"updateBehavior":"Disabled","destroyBeforeDeploy":false}
    });
    let preflight = request(
        &app,
        Method::POST,
        "/api/v1/stacks/preflight/swarm",
        Some(admin.clone()),
        Some(swarm_input.clone()),
    )
    .await;
    assert_eq!(preflight.status(), StatusCode::OK);
    let assessment = response_json(preflight).await;
    assert_eq!(assessment["isCompatible"], true, "{assessment}");
    let swarm_created = response_json(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks",
            Some(admin.clone()),
            Some(swarm_input),
        )
        .await,
    )
    .await;
    let swarm_id = Uuid::parse_str(swarm_created["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        request(
            &app,
            Method::PATCH,
            &format!("/api/v1/stacks/{swarm_id}"),
            Some(admin.clone()),
            Some(json!({"spec":{"updateBehavior":"ServiceAutoDeploy"}}))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    let swarm_apply = response_json(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks/apply",
            Some(admin.clone()),
            Some(json!({"id":swarm_id})),
        )
        .await,
    )
    .await;
    assert_eq!(
        swarm_apply.as_array().unwrap().last().unwrap()["stackStatus"],
        "Healthy"
    );
    {
        let calls = runtime.apply_calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].platform_type, "DockerSwarm");
        assert!(calls[1].compose.contains("deploy:"));
        assert!(calls[1].compose.matches("com.citadel.stack-id").count() >= 2);
    }
    updates::verify_update_producers(&pool, swarm_id, true).await;
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks/stop",
            Some(admin.clone()),
            Some(json!([id, swarm_id])),
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let unclaimed_standalone = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(unclaimed_standalone["status"], "Healthy");
    assert_eq!(unclaimed_standalone["controlState"], "Idle");

    let defaulted_created = response_json(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks",
            Some(admin.clone()),
            Some(json!({
                "name":format!("defaulted-variable-{suffix}"),
                "platformId":swarm_platform_id,
                "stackSource":"WebEditor",
                "spec":{"$type":"WebEditor","composeFile":"services:\n  api:\n    image: nginx:${TAG:-alpine}\n","updateBehavior":"Disabled","destroyBeforeDeploy":false}
            })),
        )
        .await,
    )
    .await;
    let defaulted_id = Uuid::parse_str(defaulted_created["id"].as_str().unwrap()).unwrap();
    let defaulted_apply = response_json(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks/apply",
            Some(admin.clone()),
            Some(json!({"id":defaulted_id})),
        )
        .await,
    )
    .await;
    assert_eq!(
        defaulted_apply.as_array().unwrap().last().unwrap()["stackStatus"],
        "Healthy"
    );

    let invalid_created = response_json(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks",
            Some(admin.clone()),
            Some(json!({
                "name":format!("undefined-variable-{suffix}"),
                "platformId":swarm_platform_id,
                "stackSource":"WebEditor",
                "spec":{"$type":"WebEditor","composeFile":"services:\n  api:\n    image: nginx:alpine\n    environment:\n      REQUIRED: ${REQUIRED:?required}\n","updateBehavior":"Disabled","destroyBeforeDeploy":false}
            })),
        )
        .await,
    )
    .await;
    let invalid_id = Uuid::parse_str(invalid_created["id"].as_str().unwrap()).unwrap();
    let rejected = response_json(
        request(
            &app,
            Method::POST,
            "/api/v1/stacks/apply",
            Some(admin.clone()),
            Some(json!({"id":invalid_id})),
        )
        .await,
    )
    .await;
    assert!(
        notifications
            .processing
            .lock()
            .unwrap()
            .contains(&invalid_id)
    );
    assert!(notifications.failed.lock().unwrap().contains(&invalid_id));
    let final_item = rejected.as_array().unwrap().last().unwrap();
    assert_eq!(final_item["stackStatus"], "Failed");
    assert!(
        final_item["message"]
            .as_str()
            .unwrap()
            .contains("undefined Citadel variable")
    );
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 3);

    let import_namespace = format!("runtime-{suffix}");
    sqlx::query(
        r#"INSERT INTO swarmserviceprojections(
               platformid,dockerserviceid,configids,desiredtaskcount,dockerstacknamespace,
               forceupdate,image,isstale,labels,mode,name,networkids,observedat,ownership,
               ports,runningtaskcount,secretids,updatestate,versionindex)
           VALUES($1,$2,'[]',1,$3,0,'nginx:alpine',FALSE,'{}','Replicated',$4,'[]',CURRENT_TIMESTAMP,
                  'DockerStackExternal','[]',1,'[]','completed',4)"#,
    )
    .bind(swarm_platform_id)
    .bind(format!("import-service-{suffix}"))
    .bind(&import_namespace)
    .bind(format!("{import_namespace}_api"))
    .execute(&pool)
    .await
    .unwrap();
    *runtime.import_claim.lock().unwrap() = Some(StackImportClaim {
        git_source: None,
        service_ids: vec![format!("import-service-{suffix}")],
        orphaned_owner_id: None,
        platform_id: swarm_platform_id,
        platform_name: format!("swarm-platform-{suffix}"),
        project_name: import_namespace.clone(),
        import_kind: StackImportKind::SwarmStack,
        runtime_fingerprint: format!("sha256:runtime-{suffix}"),
        service_names: vec!["api".to_owned()],
        container_ids: Vec::new(),
        container_names: Vec::new(),
        services: vec![ComposeProjectRuntimeService {
            name: "api".to_owned(),
            image: Some("nginx:alpine".to_owned()),
            container_count: 1,
            states: vec!["completed".to_owned(), "running:1".to_owned()],
        }],
    });
    let import_path = format!(
        "/api/v1/platforms/{swarm_platform_id}/unmanaged-compose-projects/{import_namespace}"
    );
    let draft = response_json(
        request(
            &app,
            Method::GET,
            &format!("{import_path}?importKind=SwarmStack"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(draft["importKind"], "SwarmStack");
    assert_eq!(draft["source"]["services"][0]["name"], "api");
    let spec = json!({
        "$type":"WebEditor",
        "composeFile":"services:\n  api:\n    image: nginx:alpine\n",
        "updateBehavior":"Disabled",
        "destroyBeforeDeploy":false
    });
    let mut body = json!({
        "name":format!("imported-{suffix}"), "stackSource":"WebEditor", "spec":spec, "importKind":"SwarmStack"
    });
    let validation = response_json(
        request(
            &app,
            Method::POST,
            &format!("{import_path}/import-draft"),
            Some(admin.clone()),
            Some(body.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(validation["issues"], json!([]));
    body["spec"]["projectName"] = json!("wrong-project");
    for action in ["import-draft", "import"] {
        if action == "import" {
            body["previewFingerprint"] = validation["previewFingerprint"].clone();
            body["description"] = json!("Imported fixture");
        }
        let response = request(
            &app,
            Method::POST,
            &format!("{import_path}/{action}"),
            Some(admin.clone()),
            Some(body.clone()),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let error = response_json(response).await;
        assert_eq!(
            error["errors"]["$"][0],
            "The Stack project name must match the Docker project being imported."
        );
    }
    body["spec"] = spec;
    let service_id = format!("import-service-{suffix}");
    let substituted = format!("replacement-{suffix}");
    let replace_id = |old: String, new: String| {
        let pool = pool.clone();
        async move {
            sqlx::query("UPDATE swarmserviceprojections SET dockerserviceid=$3 WHERE platformid=$1 AND dockerserviceid=$2")
            .bind(swarm_platform_id).bind(old).bind(new).execute(&pool).await.unwrap()
        }
    };
    assert_eq!(
        replace_id(service_id.clone(), substituted.clone())
            .await
            .rows_affected(),
        1
    );
    let response = request(
        &app,
        Method::POST,
        &format!("{import_path}/import"),
        Some(admin.clone()),
        Some(body.clone()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    replace_id(substituted, service_id).await;
    let imported_response = request(
        &app,
        Method::POST,
        &format!("{import_path}/import"),
        Some(admin.clone()),
        Some(body),
    )
    .await;
    let imported_status = imported_response.status();
    let imported = response_json(imported_response).await;
    assert_eq!(imported_status, StatusCode::OK, "{imported}");
    assert_eq!(imported["hasApplied"], false);
    assert_eq!(imported["spec"]["projectName"], import_namespace);
    let imported_id = Uuid::parse_str(imported["id"].as_str().unwrap()).unwrap();
    let activity: Value = sqlx::query_scalar(
        "SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackImported'",
    )
    .bind(imported_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(activity["ServiceNames"], json!(["api"]));
    assert_eq!(activity["ProjectName"], import_namespace);
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 3);
    assert_eq!(
        sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT stackid FROM swarmserviceprojections WHERE platformid=$1 AND dockerserviceid=$2"
        )
        .bind(swarm_platform_id)
        .bind(format!("import-service-{suffix}"))
        .fetch_one(&pool)
        .await
        .unwrap(),
        Some(imported_id),
        "import atomically claims ownership without mutating Docker"
    );

    releases::verify(&app, &pool, &admin, platform_id, &runtime).await;
    task_ownership::verify(&pool, admin.actor_id, platform_id).await;
    failures::verify(&app, &pool, &admin, platform_id, &runtime).await;
    Box::pin(host::verify(
        &app,
        &pool,
        &admin,
        platform_id,
        &runtime,
        &stacks,
    ))
    .await;
    let files_id = contracts::private_files(&app, &admin, platform_id).await;
    Box::pin(contracts::sops_upload(
        &app,
        &pool,
        &admin,
        platform_id,
        protector,
        &runtime,
        &materializer,
    ))
    .await;
    offline_delete::verify(
        &app,
        &pool,
        &admin,
        platform_id,
        swarm_platform_id,
        &runtime,
    )
    .await;

    assert_eq!(
        request(
            &app,
            Method::DELETE,
            "/api/v1/stacks",
            Some(admin),
            Some(json!([
                id,
                swarm_id,
                defaulted_id,
                invalid_id,
                imported_id,
                files_id
            ]))
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM stacks WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );

    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(actor_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(swarm_platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user_id)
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
        // This fixture injects the authenticated extensions normally set by the bearer middleware.
        let caller = if principal.is_administrator() && principal.credential_id.is_none() {
            citadel_stacks::StackCaller::InteractiveAdministrator(principal.actor_id)
        } else {
            principal.actor_id.into()
        };
        request.extensions_mut().insert(caller);
        request.extensions_mut().insert(principal);
    }
    app.clone().oneshot(request).await.unwrap()
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}
