#[path = "fixtures/swarm_service.rs"]
mod swarm_service;
use swarm_service::spec;

#[path = "fixtures/workload_image_peer.rs"]
mod image_peer;

use std::collections::BTreeMap;

use citadel_adapters::persistence::postgres::swarm_services::PostgresSwarmServiceRepository;
use citadel_database::MigrationRunner;
use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_primitives::ActorId;
use citadel_swarm_services::{
    CreateSwarmService, RuntimeServiceResult, ServiceOperationFailure, ServiceOperationKind,
    SwarmServiceFilter, SwarmServiceRepository, UpdateBehavior, UpdateSwarmService,
};
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

async fn operation_activity(
    pool: &sqlx::PgPool,
    claim: &citadel_swarm_services::ServiceOperationClaim,
) -> serde_json::Value {
    sqlx::query_scalar(
        "SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND info::jsonb->>'OperationId'=$2",
    )
    .bind(claim.id)
    .bind(claim.operation_id.to_string())
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn swarm_sops_requires_binding_write_and_excludes_uploads_from_lists_copies_and_activity() {
    use citadel_swarm_services::{ServiceOperationRequest, SwarmServiceError, SwarmServiceSops};

    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let store = PostgresSwarmServiceRepository::new(pool.clone());
    let system = ActorId::new(SYSTEM_ACTOR_ID);
    let editor = ActorId::new(Uuid::now_v7());
    let suffix = Uuid::now_v7().simple().to_string();
    let (platform, registry) = swarm_service::platform_and_registry(&pool, &suffix).await;
    let service = store
        .create(
            system,
            true,
            &CreateSwarmService {
                name: format!("sops-{suffix}"),
                platform_id: platform,
                description: None,
                spec: spec(registry, 1),
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let id = service.id;
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(editor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(gen_random_uuid(),$1,1,$2,0,0),(gen_random_uuid(),$1,2,$3,20,0),(gen_random_uuid(),$1,1,$4,3,0)")
        .bind(editor.value()).bind(platform).bind(id).bind(registry).execute(&pool).await.unwrap();
    let mut update = UpdateSwarmService {
        spec: service.spec.clone(),
        row_version: service.row_version,
    };
    update.spec.sops = Some(SwarmServiceSops {
        path: "demo.enc.env".into(),
        revision: "v1".into(),
        credential_id: None,
        material_revision: None,
        content: None,
        sealed: "sealed-fixture".into(),
    });
    for administrator in [false, true] {
        assert!(matches!(
            store.update(editor, administrator, id, &update).await,
            Err(SwarmServiceError::Forbidden)
        ));
    }
    sqlx::query(
        "UPDATE resourceaccesses SET specificpermissions=$3 WHERE actorid=$1 AND resourceid=$2",
    )
    .bind(editor.value())
    .bind(id)
    .bind(citadel_primitives::SpecificPermission::ResourceBindings as i32)
    .execute(&pool)
    .await
    .unwrap();
    let saved = store.update(editor, false, id, &update).await.unwrap();
    assert_eq!(saved.spec.sops, update.spec.sops);
    assert!(matches!(
        store.update(editor, false, id, &update).await,
        Err(SwarmServiceError::Conflict(_))
    ));
    for limit in [None, Some(1)] {
        let filter = SwarmServiceFilter {
            platform_id: Some(platform),
            limit,
            ..Default::default()
        };
        let items = store.list_authorized(editor, false, &filter).await.unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].spec.needs_sops_credential());
        assert!(items[0].spec.sops.as_ref().unwrap().sealed.is_empty());
    }
    let apply = ServiceOperationRequest {
        id,
        kind: ServiceOperationKind::Apply,
        replicas: None,
        expected_version: None,
    };
    assert!(
        matches!(store.claim_operation(system, true, apply).await, Err(SwarmServiceError::Validation(message)) if message.contains("Bindings"))
    );
    let copy = store.duplicate_draft(system, true, id).await.unwrap();
    assert!(copy.spec.sops.is_none());
    assert!(!copy.warnings.is_empty());
    store
        .update(
            editor,
            false,
            id,
            &UpdateSwarmService {
                spec: service.spec.clone(),
                row_version: saved.row_version,
            },
        )
        .await
        .unwrap();
    let events: Vec<String> =
        sqlx::query_scalar("SELECT info::text FROM activityevents WHERE resourceid=$1")
            .bind(id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(events.iter().any(|e| e.contains("BindingRevision")));
    assert!(
        events
            .iter()
            .all(|e| !e.contains("demo.enc.env") && !e.contains("sealed-fixture"))
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn managed_swarm_service_crud_projection_and_operation_state_are_persisted() {
    let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
        .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let store = PostgresSwarmServiceRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let suffix = Uuid::now_v7().simple().to_string();
    let (platform_id, registry_id) = swarm_service::platform_and_registry(&pool, &suffix).await;

    let tag_id = Uuid::now_v7();
    let tag_name = Uuid::now_v7().to_string();
    sqlx::query("INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,lower($2),'#112233',$3)")
        .bind(tag_id).bind(&tag_name).bind(SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    let created = store
        .create(
            actor,
            true,
            &CreateSwarmService {
                name: format!("redis-{suffix}"),
                platform_id,
                description: Some("fixture".to_owned()),
                spec: spec(registry_id, 1),
                tag_ids: vec![tag_id],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    for (names, expected) in [
        (vec![tag_name.to_uppercase(), tag_name.clone()], 1),
        (vec![tag_name.clone(), format!("unknown-{suffix}")], 0),
        (vec![tag_id.to_string()], 0),
    ] {
        let rows = store
            .list_authorized(
                actor,
                true,
                &SwarmServiceFilter {
                    platform_id: Some(platform_id),
                    tags: names,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(rows.len(), expected);
        assert!(rows.iter().all(|row| row.id == created.id));
    }
    assert_eq!(
        created.health,
        citadel_swarm_services::SwarmServiceHealth::Created
    );
    assert!(created.has_pending_desired_changes);
    assert_eq!(created.tasks.as_ref().unwrap().len(), 0);

    let stale = store
        .update(
            actor,
            true,
            created.id,
            &UpdateSwarmService {
                spec: spec(registry_id, 2),
                row_version: created.row_version + 1,
            },
        )
        .await;
    assert!(stale.is_err());

    let updated = store
        .update(
            actor,
            true,
            created.id,
            &UpdateSwarmService {
                spec: spec(registry_id, 2),
                row_version: created.row_version,
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.spec.replicas, Some(2));

    let request = citadel_swarm_services::ServiceOperationRequest {
        id: created.id,
        kind: ServiceOperationKind::Apply,
        replicas: None,
        expected_version: None,
    };
    let claim = store
        .claim_operation(actor, true, request.clone())
        .await
        .unwrap();
    assert!(matches!(
        store.claim_operation(actor, true, request).await,
        Err(citadel_swarm_services::SwarmServiceError::Conflict(_))
    ));
    assert!(matches!(
        store.delete(actor, true, &[created.id]).await,
        Err(citadel_swarm_services::SwarmServiceError::Conflict(_))
    ));
    assert!(
        store
            .active_operation_claims(None, 25)
            .await
            .unwrap()
            .is_empty()
    );
    store.mark_attempted(&claim).await.unwrap();
    assert!(
        store
            .active_operation_claims(None, 25)
            .await
            .unwrap()
            .is_empty()
    );
    let mut listener = sqlx::postgres::PgListener::connect(&database_url)
        .await
        .unwrap();
    listener
        .listen(citadel_runtime::RuntimeSignal::SwarmServiceOperations.channel())
        .await
        .unwrap();
    // Recovery can confirm manager acceptance without seeing the original admission response.
    sqlx::query("UPDATE swarmservices SET warnings=$3 WHERE id=$1 AND operationid=$2")
        .bind(created.id)
        .bind(claim.operation_id)
        .bind(serde_json::json!(["Recorded before dispatch"]))
        .execute(&pool)
        .await
        .unwrap();
    let accepted = RuntimeServiceResult {
        policy_violations: Vec::new(),
        admission_notices: Vec::new(),
        docker_service_id: format!("docker-{suffix}"),
        version_index: 4,
        accepted: true,
        rollout_complete: false,
        rollout_error: None,
        runtime_hash: claim.desired_hash.clone(),
        applied_digest: Some("sha256:fixture".to_owned()),
        warnings: vec!["Admission finding at acceptance".into()],
    };
    store.mark_accepted(&claim, &accepted).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv())
        .await
        .unwrap()
        .unwrap();
    let active = store.active_operation_claims(None, 1).await.unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].1.operation_id, claim.operation_id);
    assert!(
        store
            .active_operation_claims(Some(created.id), 1)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .stale_operation_claims(i64::MAX, 10)
            .await
            .unwrap()
            .len(),
        1
    );

    let completed = RuntimeServiceResult {
        rollout_complete: true,
        warnings: vec![],
        ..accepted
    };
    store
        .complete_operation(actor, &claim, &completed)
        .await
        .unwrap();
    let retained: serde_json::Value =
        sqlx::query_scalar("SELECT warnings FROM swarmservices WHERE id=$1")
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        retained,
        serde_json::json!([
            "Recorded before dispatch",
            "Admission finding at acceptance"
        ])
    );
    assert!(
        store
            .active_operation_claims(None, 25)
            .await
            .unwrap()
            .is_empty()
    );
    let current = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT health FROM swarmservices WHERE id=$1")
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "Healthy"
    );
    assert_eq!(
        current.health,
        citadel_swarm_services::SwarmServiceHealth::Unknown
    );
    assert!(!current.has_pending_desired_changes);
    assert_eq!(
        current.current_operation.as_ref().unwrap().state,
        citadel_swarm_services::SwarmServiceOperationState::Completed
    );
    assert_eq!(
        store
            .list_authorized(
                actor,
                true,
                &SwarmServiceFilter {
                    platform_id: Some(platform_id),
                    limit: Some(2),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .len(),
        1
    );

    // A file-only edit must survive a narrow operation. Only full Apply
    // receives the content and acknowledges its revision.
    let mut desired = current.spec.clone();
    desired.config_files = Some(vec![citadel_primitives::config_file::ConfigFile {
        bindings: None,
        path: "app.conf".into(),
        target: "/etc/app.conf".into(),
        revision: None,
        content: Some("new revision".into()),
    }]);
    let binding = Uuid::now_v7();
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,value) VALUES($1,'Variable','FILE_HOST','Global','example')")
        .bind(binding).execute(&pool).await.unwrap();
    let inherited_revision = {
        use citadel_bindings::{BindingRepository, ResourceBindingScope};
        citadel_adapters::persistence::postgres::bindings::PostgresBindingRepository::new(
            pool.clone(),
        )
        .get_bindings(ResourceBindingScope::Global, None)
        .await
        .unwrap()
        .entries
        .into_iter()
        .find(|r| r.name == "FILE_HOST")
        .unwrap()
        .revision
    };
    let mut shadow = desired.clone();
    let file = &mut shadow.config_files.as_mut().unwrap()[0];
    file.content = Some("host=${FILE_HOST}".into());
    file.bindings = Some(vec![citadel_primitives::file_binding::FileBinding {
        name: "FILE_HOST".into(),
        binding_id: binding,
        scope: "Global".into(),
        kind: "Variable".into(),
        secret_ref: None,
        destinations: vec![],
    }]);
    shadow.environment.push("FILE_HOST".into());
    shadow.environment_import = vec![citadel_primitives::environment::EnvironmentImport {
        name: "FILE_HOST".into(),
        value: "override".into(),
        secret: false,
        inherited_revision: Some(inherited_revision),
    }];
    let create = CreateSwarmService {
        name: format!("shadow-{suffix}"),
        platform_id,
        description: None,
        spec: shadow.clone(),
        tag_ids: vec![],
        duplicate_source: None,
    };
    assert!(matches!(
        store.create(actor, true, &create).await,
        Err(citadel_swarm_services::SwarmServiceError::Conflict(_))
    ));
    assert!(matches!(
        store
            .update(
                actor,
                true,
                created.id,
                &UpdateSwarmService {
                    spec: shadow,
                    row_version: current.row_version
                }
            )
            .await,
        Err(citadel_swarm_services::SwarmServiceError::Conflict(_))
    ));
    let edited = store
        .update(
            actor,
            true,
            created.id,
            &UpdateSwarmService {
                spec: desired,
                row_version: current.row_version,
            },
        )
        .await
        .unwrap();
    assert!(edited.has_pending_desired_changes);
    for kind in [
        ServiceOperationKind::Scale,
        ServiceOperationKind::ForceUpdate,
        ServiceOperationKind::Apply,
    ] {
        let claim = store
            .claim_operation(
                actor,
                true,
                citadel_swarm_services::ServiceOperationRequest {
                    id: created.id,
                    kind,
                    replicas: (kind == ServiceOperationKind::Scale).then_some(3),
                    expected_version: None,
                },
            )
            .await
            .unwrap();
        let full = kind == ServiceOperationKind::Apply;
        assert_eq!(
            claim.spec.config_files.as_ref().unwrap()[0]
                .content
                .as_deref(),
            full.then_some("new revision")
        );
        if full {
            use citadel_adapters::persistence::postgres::swarm_services::bindings::PostgresSwarmServiceBindingResolver;
            use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
            use citadel_swarm_services::SwarmServiceBindingResolverPort;
            let resolver = PostgresSwarmServiceBindingResolver::new(
                pool.clone(),
                std::sync::Arc::new(AesGcmSecretProtector::new(&[17; 32]).unwrap()),
            )
            .unwrap();
            resolver
                .resolve(
                    created.id,
                    &["FILE_HOST".to_owned()],
                    &[],
                    Some(claim.row_version),
                )
                .await
                .unwrap();
        }
        store.mark_attempted(&claim).await.unwrap();
        store
            .complete_operation(actor, &claim, &completed)
            .await
            .unwrap();
        let observed = store.get_authorized(actor, true, created.id).await.unwrap();
        let activity = operation_activity(&pool, &claim).await;
        if full {
            let mut baseline = current.spec.clone();
            baseline.replicas = Some(3);
            assert_eq!(
                activity["PreviousSpec"],
                baseline.to_storage_value().unwrap()
            );
            assert_eq!(activity["Spec"], observed.spec.to_storage_value().unwrap());
            assert!(!activity.to_string().contains("new revision"));
        } else {
            assert!(activity.get("PreviousSpec").is_none());
            assert!(activity.get("Spec").is_none());
        }
        if kind == ServiceOperationKind::Scale {
            let mut version = observed.row_version;
            for replicas in [3, 1] {
                let mut spec = current.spec.clone();
                spec.replicas = Some(replicas);
                spec.config_files = Some(vec![]);
                let saved = store
                    .update(
                        actor,
                        true,
                        created.id,
                        &UpdateSwarmService {
                            spec,
                            row_version: version,
                        },
                    )
                    .await
                    .unwrap();
                assert_eq!(saved.has_pending_desired_changes, replicas != 3);
                version = saved.row_version;
            }
            let mut next = observed.spec.clone();
            next.config_files.as_mut().unwrap()[0].revision = None;
            store
                .update(
                    actor,
                    true,
                    created.id,
                    &UpdateSwarmService {
                        spec: next,
                        row_version: version,
                    },
                )
                .await
                .unwrap();
            let count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM workloadconfigfiles WHERE swarmserviceid=$1",
            )
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(count, 1);
        }
        assert_eq!(observed.has_pending_desired_changes, !full);
        assert_eq!(
            observed.spec.config_files.as_ref().unwrap()[0]
                .content
                .as_deref(),
            Some("new revision")
        );
    }

    sqlx::query("UPDATE resourcebindings SET value='changed' WHERE id=$1")
        .bind(binding)
        .execute(&pool)
        .await
        .unwrap();
    let claim = store
        .claim_operation(
            actor,
            true,
            citadel_swarm_services::ServiceOperationRequest {
                id: created.id,
                kind: ServiceOperationKind::ForceUpdate,
                replicas: None,
                expected_version: None,
            },
        )
        .await
        .unwrap();
    store.mark_attempted(&claim).await.unwrap();
    store
        .complete_operation(actor, &claim, &completed)
        .await
        .unwrap();
    let pending = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(pending.binding_status.as_deref(), Some("Changed"));
    assert!(pending.has_pending_desired_changes);
    sqlx::query("UPDATE resourcebindings SET value='example' WHERE id=$1")
        .bind(binding)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !store
            .get_authorized(actor, true, created.id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );

    // Invalid persisted values fail at the repository boundary, before an API view exists.
    sqlx::query("UPDATE swarmservices SET operationstate='InvalidState' WHERE id=$1")
        .bind(created.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store.get_authorized(actor, true, created.id).await,
        Err(citadel_swarm_services::SwarmServiceError::Storage(message))
            if message.contains("SwarmServiceOperationState") && message.contains("InvalidState")
    ));
    sqlx::query("UPDATE swarmservices SET operationstate='Completed' WHERE id=$1")
        .bind(created.id)
        .execute(&pool)
        .await
        .unwrap();

    let claims = store.delete(actor, true, &[created.id]).await.unwrap();
    store.mark_delete_attempted(&claims[0]).await.unwrap();
    let stale_deletions = store.stale_deletion_claims(i64::MAX, 10).await.unwrap();
    assert!(
        stale_deletions.is_empty(),
        "dispatched deletes are reconciled from inventory, not replayed"
    );
    store.complete_delete(actor, &claims).await.unwrap();
    assert!(store.get_authorized(actor, true, created.id).await.is_err());
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registries WHERE id=$1")
        .bind(registry_id)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn authoritative_swarm_observation_completes_or_fails_operations_once() {
    use citadel_adapters::persistence::postgres::platforms::inventory::store::PostgresInventoryProjectionStore;
    use citadel_platforms::{
        InventoryProjectionStore, RuntimeInventorySnapshot, RuntimePlatformInfo, RuntimeSwarmInfo,
        RuntimeSwarmInventory, RuntimeSwarmService,
    };
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let store = PostgresSwarmServiceRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let platform = Uuid::now_v7();
    let registry = Uuid::now_v7();
    let cluster = format!("cluster-{platform}");
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount,clusterid) VALUES($1,'unix:///fixture','Local',1,0,1024,$2,0,$3,'Online',0,$4)")
        .bind(platform).bind(format!("platform-{platform}")).bind(serde_json::json!({"$type":"DockerSwarm","clusterId":cluster,"controlAvailable":true})).bind(&cluster).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status) VALUES($1,json_build_object('$type','Custom'),$2,$3,'docker.io','Enabled')")
        .bind(registry).bind(SYSTEM_ACTOR_ID).bind(format!("registry-{registry}")).execute(&pool).await.unwrap();
    let mut desired = spec(registry, 1);
    desired.environment.push("APP_NAME".into());
    let created = store
        .create(
            actor,
            true,
            &CreateSwarmService {
                name: format!("service-{}", Uuid::now_v7()),
                platform_id: platform,
                description: None,
                spec: desired,
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let claim = store
        .claim_operation(
            actor,
            true,
            citadel_swarm_services::ServiceOperationRequest {
                id: created.id,
                kind: ServiceOperationKind::Apply,
                replicas: None,
                expected_version: None,
            },
        )
        .await
        .unwrap();
    use citadel_adapters::persistence::postgres::swarm_services::bindings::PostgresSwarmServiceBindingResolver;
    use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
    use citadel_swarm_services::SwarmServiceBindingResolverPort;
    let binding = Uuid::now_v7();
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,resourceid,value) VALUES($1,'Variable','APP_NAME','SwarmService',$2,'one')")
        .bind(binding).bind(created.id).execute(&pool).await.unwrap();
    let resolver = PostgresSwarmServiceBindingResolver::new(
        pool.clone(),
        std::sync::Arc::new(AesGcmSecretProtector::new(&[17; 32]).unwrap()),
    )
    .unwrap();
    resolver
        .resolve(
            created.id,
            &claim.spec.environment,
            &[],
            Some(claim.row_version),
        )
        .await
        .unwrap();
    store.mark_attempted(&claim).await.unwrap();
    sqlx::query("UPDATE swarmservices SET warnings=$2,targetruntimehash='target',preparedat=now()-interval '3 minutes',attemptedat=now()-interval '3 minutes' WHERE id=$1").bind(created.id)
        .bind(serde_json::json!(["Set a memory ceiling.", citadel_platforms::security::NO_NEW_PRIVILEGES_NOTICE]))
        .execute(&pool).await.unwrap();
    let service = RuntimeSwarmService {
        id: "runtime-service".into(),
        version_index: 4,
        desired_task_count: 1,
        running_task_count: 1,
        update_state: "Updating".into(),
        runtime_hash: "target".into(),
        labels: BTreeMap::from([
            ("com.citadel.managed".into(), "true".into()),
            ("com.citadel.service-id".into(), created.id.to_string()),
            (
                "com.citadel.operation-id".into(),
                claim.operation_id.to_string(),
            ),
        ]),
        ..Default::default()
    }
    .normalize_ownership();
    let mut snapshot = RuntimeInventorySnapshot {
        platform_id: platform,
        observed_at: chrono::Utc::now(),
        info: RuntimePlatformInfo {
            daemon_id: format!("daemon-{platform}"),
            swarm: Some(RuntimeSwarmInfo {
                cluster_id: Some(cluster),
                node_id: "manager".into(),
                local_node_state: "active".into(),
                control_available: true,
                ..Default::default()
            }),
            ..Default::default()
        },
        containers: vec![],
        images: vec![],
        networks: vec![],
        volumes: vec![],
        swarm: Some(RuntimeSwarmInventory {
            services: vec![service],
            ..Default::default()
        }),
    };
    let inventory = PostgresInventoryProjectionStore::new(pool.clone());
    async fn operation(pool: &sqlx::PgPool, id: Uuid) -> (String, String) {
        sqlx::query_as("SELECT operationstate,controlstate FROM swarmservices WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    }
    inventory.persist(&snapshot).await.unwrap();
    assert_eq!(
        operation(&pool, created.id).await,
        ("Accepted".into(), "Processing".into())
    );
    // Simulate an interrupted first Apply following an adopted image check.
    sqlx::query("UPDATE swarmservices SET adopteddesiredspechash=desiredspechash,
        autoupdatestate_status='UpdateAvailable',autoupdatestate_currentdigest='old',autoupdatestate_remotedigest='new' WHERE id=$1")
        .bind(created.id).execute(&pool).await.unwrap();
    snapshot.swarm.as_mut().unwrap().services[0].update_state = "Completed".into();
    snapshot.observed_at = chrono::Utc::now();
    inventory.persist(&snapshot).await.unwrap();
    assert_eq!(
        operation(&pool, created.id).await,
        ("Completed".into(), "Idle".into())
    );
    let applied = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(applied.binding_status, None);
    assert_eq!(
        applied.auto_update_state.status,
        citadel_primitives::AutoUpdateStatus::Unknown
    );
    assert!(sqlx::query_scalar::<_, bool>(
        "SELECT adopteddesiredspechash IS NULL AND autoupdatestate_currentdigest IS NULL AND autoupdatestate_remotedigest IS NULL FROM swarmservices WHERE id=$1"
    ).bind(created.id).fetch_one(&pool).await.unwrap());
    assert!(sqlx::query_scalar::<_, bool>(
        "SELECT applyingbindings IS NULL AND lastappliedbindings ? 'app_name' FROM swarmservices WHERE id=$1"
    ).bind(created.id).fetch_one(&pool).await.unwrap());
    sqlx::query("UPDATE resourcebindings SET value='two' WHERE id=$1")
        .bind(binding)
        .execute(&pool)
        .await
        .unwrap();
    let pending = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(pending.binding_status.as_deref(), Some("Changed"));
    assert!(pending.has_pending_desired_changes);
    // The original caller can return after inventory has already confirmed the rollout.
    store
        .complete_operation(
            actor,
            &claim,
            &RuntimeServiceResult {
                policy_violations: vec![],
                admission_notices: vec![],
                docker_service_id: "runtime-service".into(),
                version_index: 4,
                accepted: true,
                rollout_complete: true,
                rollout_error: None,
                runtime_hash: "target".into(),
                applied_digest: None,
                warnings: vec![],
            },
        )
        .await
        .unwrap();
    let duplicate = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(duplicate.row_version, applied.row_version);
    assert_eq!(duplicate.binding_status, pending.binding_status);
    let count: i64=sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='SwarmServiceApplied'").bind(created.id).fetch_one(&pool).await.unwrap();
    assert_eq!(count, 1);
    let success = operation_activity(&pool, &claim).await;
    assert_eq!(success["Spec"], created.spec.to_storage_value().unwrap());
    assert!(success["PreviousSpec"].is_null());
    assert_eq!(
        success["Warnings"],
        serde_json::json!(["Set a memory ceiling."])
    );
    assert_eq!(
        success["Notices"],
        serde_json::json!([citadel_platforms::security::NO_NEW_PRIVILEGES_NOTICE])
    );
    inventory.persist(&snapshot).await.unwrap();
    let count: i64=sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='SwarmServiceApplied'").bind(created.id).fetch_one(&pool).await.unwrap();
    assert_eq!(
        count, 1,
        "repeated snapshots cannot duplicate success activity"
    );
    let next = store
        .claim_operation(
            actor,
            true,
            citadel_swarm_services::ServiceOperationRequest {
                id: created.id,
                kind: ServiceOperationKind::Apply,
                replicas: None,
                expected_version: None,
            },
        )
        .await
        .unwrap();
    sqlx::query("UPDATE platforms SET connectortype='EdgeAgent',workloadpolicy=jsonb_set(workloadpolicy,'{mode}',to_jsonb('Evaluate'::text)) WHERE id=$1")
        .bind(platform).execute(&pool).await.unwrap();
    store.mark_attempted(&next).await.unwrap();
    let failure = failed_edge_update(&pool, &next, EdgeUpdate::LostReply).await;
    assert!(
        matches!(
            failure,
            citadel_swarm_services::SwarmServiceError::Runtime(_)
        ),
        "{failure}"
    );
    store
        .fail_operation(
            actor,
            &next,
            &failure.to_string(),
            ServiceOperationFailure::OutcomeUnknown,
        )
        .await
        .unwrap();
    sqlx::query("UPDATE swarmservices SET preparedat=now()-interval '4 minutes',attemptedat=now()-interval '4 minutes',completedat=now()-interval '1 minute' WHERE id=$1").bind(created.id).execute(&pool).await.unwrap();
    snapshot.observed_at = chrono::Utc::now();
    inventory.persist(&snapshot).await.unwrap();
    assert_eq!(
        operation(&pool, created.id).await,
        ("NotAccepted".into(), "Idle".into()),
        "unchanged runtime proves ambiguous update was not accepted"
    );
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='SwarmServiceOperationFailed'").bind(created.id).fetch_one(&pool).await.unwrap();
    assert_eq!(count, 1);
    let failure = operation_activity(&pool, &next).await;
    assert_eq!(failure["Spec"], next.spec.to_storage_value().unwrap());
    let reason = failure["Reason"].as_str().unwrap();
    assert!(!reason.contains("Set a memory ceiling."), "{reason}");
    assert_eq!(
        failure["Warnings"],
        serde_json::json!(["Set a memory ceiling."])
    );
    assert_eq!(failure["Notices"], serde_json::json!([]));

    let denied = store
        .claim_operation(
            actor,
            true,
            citadel_swarm_services::ServiceOperationRequest {
                id: created.id,
                kind: ServiceOperationKind::Apply,
                replicas: None,
                expected_version: None,
            },
        )
        .await
        .unwrap();
    store.mark_attempted(&denied).await.unwrap();
    let error = failed_edge_update(&pool, &denied, EdgeUpdate::AuthorizationDenied).await;
    assert!(
        matches!(
            error,
            citadel_swarm_services::SwarmServiceError::RuntimeRejected(_)
        ),
        "{error}"
    );
    assert!(
        error
            .to_string()
            .contains("Host bind mounts require an administrator")
    );
    store
        .fail_operation(
            actor,
            &denied,
            &error.to_string(),
            ServiceOperationFailure::Rejected,
        )
        .await
        .unwrap();
    let rejection = operation_activity(&pool, &denied).await;
    assert_eq!(rejection["Spec"], denied.spec.to_storage_value().unwrap());
    let findings: Vec<String> =
        sqlx::query_scalar("SELECT findings FROM workloadassessments WHERE swarmserviceid=$1")
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(findings, ["Set a memory ceiling."]);
    for outcome in [
        EdgeUpdate::LostInspection,
        EdgeUpdate::DispatchDenied,
        EdgeUpdate::AssessmentWriteFailed,
    ] {
        if matches!(
            outcome,
            EdgeUpdate::DispatchDenied | EdgeUpdate::AssessmentWriteFailed
        ) {
            sqlx::query("UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{mode}',to_jsonb('Enforced'::text)),policyrevision=policyrevision+1 WHERE id=$1")
                .bind(platform).execute(&pool).await.unwrap();
        }
        let checked_again = store
            .claim_operation(
                actor,
                true,
                citadel_swarm_services::ServiceOperationRequest {
                    id: created.id,
                    kind: ServiceOperationKind::Apply,
                    replicas: None,
                    expected_version: None,
                },
            )
            .await
            .unwrap();
        store.mark_attempted(&checked_again).await.unwrap();
        if matches!(outcome, EdgeUpdate::AssessmentWriteFailed) {
            // Fail only the post-dispatch diagnostic write for this disposable service.
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE workloadassessments ADD CONSTRAINT fixture_deny_assessment CHECK (swarmserviceid <> '{}' OR NOT ('Could not verify network isolation.' = ANY(findings))) NOT VALID", created.id
            ))).execute(&pool).await.unwrap();
        }
        let error = failed_edge_update(&pool, &checked_again, outcome).await;
        match outcome {
            EdgeUpdate::LostInspection => assert!(matches!(
                error,
                citadel_swarm_services::SwarmServiceError::Runtime(_)
            )),
            EdgeUpdate::DispatchDenied | EdgeUpdate::AssessmentWriteFailed => assert!(matches!(
                error,
                citadel_swarm_services::SwarmServiceError::RuntimeRejected(ref message) if message.contains("Could not verify network isolation")
            )),
            _ => unreachable!(),
        }
        let findings: Vec<String> =
            sqlx::query_scalar("SELECT findings FROM workloadassessments WHERE swarmserviceid=$1")
                .bind(created.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        if matches!(outcome, EdgeUpdate::AssessmentWriteFailed) {
            assert!(
                findings.is_empty(),
                "the last successful check was pre-dispatch"
            );
            sqlx::query("ALTER TABLE workloadassessments DROP CONSTRAINT fixture_deny_assessment")
                .execute(&pool)
                .await
                .unwrap();
        } else {
            assert_eq!(findings, ["Could not verify network isolation."]);
        }
        store
            .fail_operation(
                actor,
                &checked_again,
                "Test fixture did not observe a rollout",
                ServiceOperationFailure::Rejected,
            )
            .await
            .unwrap();
    }
    use citadel_adapters::persistence::postgres::{
        notifications::PostgresNotifications,
        tags::{PostgresTagRepository, links::USAGE_CHANGED_CHANNEL},
    };
    use citadel_runtime::notifications::{NotificationSource, RuntimeNotification};
    use citadel_tags::{NewTag, TagRepository, TaggableResourceType};
    let tags = PostgresTagRepository::new(pool.clone());
    let tag = tags
        .create_tag(
            actor,
            &NewTag {
                name: format!("usage-{platform}"),
                color: "#445566".into(),
            },
        )
        .await
        .unwrap();
    tags.replace_resource_tags(
        actor,
        TaggableResourceType::SwarmService,
        created.id,
        &[tag.id],
    )
    .await
    .unwrap();
    let count_usage = || async {
        tags.list_tags(actor, true)
            .await
            .unwrap()
            .into_iter()
            .find(|t| t.id == tag.id)
            .unwrap()
            .usage_count
    };
    assert_eq!(count_usage().await, 1);
    let mut listener = PostgresNotifications::connect(&pool, USAGE_CHANGED_CHANNEL)
        .await
        .unwrap();
    snapshot.observed_at = chrono::Utc::now();
    inventory.persist(&snapshot).await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), listener.recv())
            .await
            .is_err()
    );
    let deletion = store.delete(actor, true, &[created.id]).await.unwrap();
    store.mark_delete_attempted(&deletion[0]).await.unwrap();
    sqlx::query("UPDATE swarmservices SET preparedat=now()-interval '3 minutes' WHERE id=$1")
        .bind(created.id)
        .execute(&pool)
        .await
        .unwrap();
    snapshot.swarm.as_mut().unwrap().services.clear();
    snapshot.observed_at = chrono::Utc::now();
    inventory.persist(&snapshot).await.unwrap();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM swarmservices WHERE id=$1)")
        .bind(created.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        !exists,
        "authoritative absence completes dispatched delete without replaying it"
    );
    assert!(matches!(
        tokio::time::timeout(std::time::Duration::from_secs(3), listener.recv())
            .await
            .unwrap()
            .unwrap(),
        RuntimeNotification::TagUsageChanged
    ));
    assert_eq!(count_usage().await, 0);
    store.complete_delete(actor, &deletion).await.unwrap();
    snapshot.observed_at = chrono::Utc::now();
    inventory.persist(&snapshot).await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), listener.recv())
            .await
            .is_err()
    );
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='SwarmServiceDeleted'").bind(created.id).fetch_one(&pool).await.unwrap();
    assert_eq!(count, 1);
    check_failed_first_rollout(&pool, &mut snapshot, registry, true).await;
    check_failed_first_rollout(&pool, &mut snapshot, registry, false).await;
    pool.close().await;
}

async fn check_failed_first_rollout(
    pool: &sqlx::PgPool,
    snapshot: &mut citadel_platforms::RuntimeInventorySnapshot,
    registry: Uuid,
    via_inventory: bool,
) {
    use citadel_adapters::persistence::postgres::platforms::inventory::store::PostgresInventoryProjectionStore;
    use citadel_platforms::{InventoryProjectionStore, RuntimeSwarmService};
    use citadel_swarm_services::{PortPublishMode, ServiceOperationRequest, SwarmServicePort};

    let store = PostgresSwarmServiceRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let mut desired = spec(registry, 1);
    desired.ports.push(SwarmServicePort {
        target_port: 80,
        published_port: Some(8085),
        protocol: "tcp".into(),
        publish_mode: PortPublishMode::Ingress,
    });
    let created = store
        .create(
            actor,
            true,
            &CreateSwarmService {
                name: format!("retry-{}", Uuid::now_v7()),
                platform_id: snapshot.platform_id,
                description: None,
                spec: desired.clone(),
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let request = ServiceOperationRequest {
        id: created.id,
        kind: ServiceOperationKind::Apply,
        replicas: None,
        expected_version: None,
    };
    let claim = store
        .claim_operation(actor, true, request.clone())
        .await
        .unwrap();
    store.mark_attempted(&claim).await.unwrap();
    sqlx::query("UPDATE swarmservices SET targetruntimehash='target',preparedat=now()-interval '5 seconds' WHERE id=$1")
        .bind(created.id).execute(pool).await.unwrap();
    let docker_id = format!("paused-{}", created.id);
    let error = "port '8085' is already in use";
    let result = RuntimeServiceResult {
        docker_service_id: docker_id.clone(),
        version_index: 7,
        accepted: true,
        rollout_complete: false,
        rollout_error: Some(error.into()),
        runtime_hash: "target".into(),
        applied_digest: None,
        warnings: vec![],
        policy_violations: vec![],
        admission_notices: vec![],
    };
    if via_inventory {
        let service = RuntimeSwarmService {
            id: docker_id.clone(),
            version_index: 7,
            desired_task_count: 1,
            update_state: "Paused".into(),
            update_message: Some(error.into()),
            runtime_hash: "target".into(),
            labels: BTreeMap::from([
                ("com.citadel.managed".into(), "true".into()),
                ("com.citadel.service-id".into(), created.id.to_string()),
                (
                    "com.citadel.operation-id".into(),
                    claim.operation_id.to_string(),
                ),
            ]),
            ..Default::default()
        }
        .normalize_ownership();
        snapshot.swarm.as_mut().unwrap().services = vec![service];
        snapshot.observed_at = chrono::Utc::now();
        PostgresInventoryProjectionStore::new(pool.clone())
            .persist(snapshot)
            .await
            .unwrap();
    } else {
        store
            .fail_operation(
                actor,
                &claim,
                error,
                ServiceOperationFailure::Rollout(&result),
            )
            .await
            .unwrap();
    }
    let failed = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(
        failed.current_operation.as_ref().unwrap().state,
        citadel_swarm_services::SwarmServiceOperationState::Rejected
    );
    desired.ports[0].published_port = Some(8087);
    store
        .update(
            actor,
            true,
            created.id,
            &UpdateSwarmService {
                row_version: failed.row_version,
                spec: desired,
            },
        )
        .await
        .unwrap();
    let retry = store.claim_operation(actor, true, request).await.unwrap();
    assert_eq!(retry.docker_service_id.as_deref(), Some(docker_id.as_str()));
    assert_eq!(retry.docker_version_index, Some(7));
    assert_eq!(retry.spec.ports[0].published_port, Some(8087));
    store.mark_attempted(&retry).await.unwrap();
    if via_inventory {
        snapshot.observed_at = chrono::Utc::now();
        PostgresInventoryProjectionStore::new(pool.clone())
            .persist(snapshot)
            .await
            .unwrap();
    }
    assert!(
        store
            .fail_operation(
                actor,
                &claim,
                error,
                ServiceOperationFailure::Rollout(&result)
            )
            .await
            .is_err()
    );
    let recovered = RuntimeServiceResult {
        version_index: 8,
        rollout_complete: true,
        rollout_error: None,
        runtime_hash: "corrected".into(),
        ..result
    };
    store
        .complete_operation(actor, &retry, &recovered)
        .await
        .unwrap();
    let state: (String, String, String, i64) = sqlx::query_as(
        "SELECT operationstate,controlstate,dockerserviceid,dockerversionindex FROM swarmservices WHERE id=$1",
    ).bind(created.id).fetch_one(pool).await.unwrap();
    assert_eq!(state, ("Completed".into(), "Idle".into(), docker_id, 8));
}

#[derive(Clone, Copy)]
enum EdgeUpdate {
    LostReply,
    AuthorizationDenied,
    LostInspection,
    DispatchDenied,
    AssessmentWriteFailed,
}

// A manager only receives permission to mutate after Core has persisted the exact admission reply.
async fn failed_edge_update(
    pool: &sqlx::PgPool,
    claim: &citadel_swarm_services::ServiceOperationClaim,
    outcome: EdgeUpdate,
) -> citadel_swarm_services::SwarmServiceError {
    use citadel_adapters::connectors::{
        edge::{EdgeRegistry, EdgeTarget},
        routing::swarm_services::SwarmServiceRuntimeRouter,
    };
    use citadel_contracts::citadel::{
        edge::v1::{EdgeCommandKind, core_envelope},
        swarm::v1::{
            PreparedSwarmAdmission, SwarmServiceMutationResponse, UpdateManagedSwarmServiceRequest,
        },
    };
    use citadel_swarm_services::SwarmServiceRuntime;
    use prost::Message;
    use std::time::Duration;
    let edge = EdgeRegistry::default();
    let (session, mut commands) = edge
        .register(EdgeTarget::platform(claim.platform_id), Uuid::now_v7())
        .unwrap();
    let docker =
        citadel_docker::client::DockerClient::new("/unused", Duration::from_secs(2)).unwrap();
    let router = SwarmServiceRuntimeRouter::new(pool.clone(), docker, None).with_edge(edge);
    let cancel = tokio_util::sync::CancellationToken::new();
    let peer = async {
        let prepared = PreparedSwarmAdmission {
            target_hash: "new-target".into(),
            findings: if matches!(
                outcome,
                EdgeUpdate::DispatchDenied | EdgeUpdate::AssessmentWriteFailed
            ) {
                vec![]
            } else {
                vec!["Set a memory ceiling.".into()]
            },
            ..Default::default()
        };
        for commit in [false, true] {
            let envelope = tokio::time::timeout(Duration::from_secs(5), commands.recv())
                .await
                .unwrap()
                .unwrap();
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            let Some(core_envelope::Body::Command(command)) = envelope.body else {
                panic!("expected command")
            };
            assert_eq!(
                command.kind,
                EdgeCommandKind::SwarmServicePrepareOrUpdate as i32
            );
            let request =
                UpdateManagedSwarmServiceRequest::decode(command.payload.as_slice()).unwrap();
            assert_eq!(request.operation_id, claim.operation_id.to_string());
            assert_eq!(request.prepared.as_ref(), commit.then_some(&prepared));
            if matches!(outcome, EdgeUpdate::AuthorizationDenied) {
                session.output(
                    id,
                    SwarmServiceMutationResponse {
                        authorization_denial: Some("Host bind mounts require an administrator to execute this Swarm service.".into()),
                        ..Default::default()
                    }.encode_to_vec(),
                );
                session.complete(id, true);
                break;
            }
            if commit {
                let saved: (String, Option<serde_json::Value>) = sqlx::query_as(
                    "SELECT targetruntimehash,warnings FROM swarmservices WHERE id=$1 AND operationid=$2",
                )
                .bind(claim.id)
                .bind(claim.operation_id)
                .fetch_one(pool)
                .await
                .unwrap();
                assert_eq!(
                    saved,
                    (
                        "new-target".into(),
                        (!prepared.findings.is_empty())
                            .then(|| serde_json::json!(prepared.findings))
                    )
                );
                if matches!(
                    outcome,
                    EdgeUpdate::DispatchDenied | EdgeUpdate::AssessmentWriteFailed
                ) {
                    session.output(
                        id,
                        SwarmServiceMutationResponse {
                            policy_denial: Some("Could not verify network isolation.".into()),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    );
                    session.complete(id, true);
                    break;
                }
                if matches!(outcome, EdgeUpdate::LostInspection) {
                    let mut latest = prepared.clone();
                    latest.findings = vec!["Could not verify network isolation.".into()];
                    session.output(
                        id,
                        SwarmServiceMutationResponse {
                            service_id: "service".into(),
                            prepared: Some(latest),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    );
                    session.complete(id, true);
                    let envelope = commands.recv().await.unwrap();
                    assert!(matches!(
                        envelope.body,
                        Some(core_envelope::Body::Command(command))
                            if command.kind == EdgeCommandKind::SwarmServiceInspect as i32
                    ));
                    let warnings: serde_json::Value = sqlx::query_scalar(
                        "SELECT warnings FROM swarmservices WHERE id=$1 AND operationid=$2",
                    )
                    .bind(claim.id)
                    .bind(claim.operation_id)
                    .fetch_one(pool)
                    .await
                    .unwrap();
                    assert_eq!(
                        warnings,
                        serde_json::json!([
                            "Set a memory ceiling.",
                            "Could not verify network isolation."
                        ])
                    );
                }
                session.close();
            } else {
                session.output(
                    id,
                    SwarmServiceMutationResponse {
                        prepared: Some(prepared.clone()),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
                session.complete(id, true);
            }
        }
    };
    let (result, ()) = tokio::join!(router.apply(claim, &cancel), peer);
    assert!(commands.try_recv().is_err());
    result.unwrap_err()
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn image_scanner_includes_swarm_stacks_and_deduplicates_resources() {
    use citadel_adapters::connectors::registries::digest_cache::ImageDigestCache;
    use citadel_adapters::connectors::routing::images::scanner::ImageScanRuntime;
    use citadel_adapters::connectors::routing::images::scanner::ImageScanTask;
    use citadel_adapters::connectors::routing::images::scanner::ImageScanner;
    use citadel_deployments::DeploymentRepository;
    use citadel_stacks::StackRepository;
    use std::sync::{Arc, Mutex};
    use tokio_util::sync::CancellationToken;
    #[derive(Default)]
    struct Inspector(Mutex<Vec<String>>);
    impl ImageScanRuntime for Inspector {
        fn inspect<'a>(
            &'a self,
            task: &'a ImageScanTask,
            _: &'a CancellationToken,
        ) -> futures_util::future::BoxFuture<
            'a,
            Result<citadel_primitives::auto_update::ImageDigestObservation, String>,
        > {
            self.0.lock().unwrap().push(task.reference.clone());
            Box::pin(async {
                Ok(citadel_primitives::auto_update::ImageDigestObservation {
                    digest: image_peer::remote_digest(),
                    revision: "1:0".into(),
                    checked_at: chrono::Utc::now(),
                })
            })
        }
    }
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let platform = Uuid::now_v7();
    let registry = Uuid::now_v7();
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'unix:///'||$2,'Local',1,0,1024,$2,0,'{\"$type\":\"Docker\"}','Online',0)").bind(platform).bind(format!("scanner-{platform}")).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status) VALUES($1,json_build_object('$type','Custom'),$2,$3,'docker.io','Enabled')").bind(registry).bind(SYSTEM_ACTOR_ID).bind(format!("registry-{registry}")).execute(&pool).await.unwrap();
    let input = citadel_deployments::CreateDeployment {
        name: format!("deployment-{platform}"),
        platform_id: platform,
        description: None,
        spec: serde_json::from_value(serde_json::json!({"image":{"$type":"External","registryId":registry,"imageTag":"nginx:latest"},"updateBehavior":"Notify"})).unwrap(),
        tag_ids: Vec::new(),
        duplicate_source: None,
    };
    let deployment =
        citadel_adapters::persistence::postgres::deployments::PostgresDeploymentRepository::new(
            pool.clone(),
        )
        .create(actor, true, &input)
        .await
        .unwrap();
    let input = citadel_stacks::CreateStack {
        name: format!("stack-{platform}"), platform_id: platform,
        stack_source: citadel_stacks::StackSource::WebEditor,
        spec: serde_json::from_value(serde_json::json!({"$type":"WebEditor","composeFile":"services:\n  web:\n    image: nginx:latest\n","registryId":registry,"updateBehavior":"Notify"})).unwrap(),
        description: None, drift_policy: None, tag_ids: vec![], duplicate_source: None,
    };
    let stack_store =
        citadel_adapters::persistence::postgres::stacks::PostgresStackRepository::new(pool.clone());
    let stack = stack_store.create(actor, true, &input).await.unwrap();
    // A created Stack has no deployed configuration to scan. Exercise the
    // real completion path so the applied baseline and its activity agree.
    assert!(
        !stack_store
            .update_check_candidates(Uuid::nil(), true, 100, None)
            .await
            .unwrap()
            .iter()
            .any(|candidate| candidate.id == stack.id)
    );
    let claim = stack_store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let result = citadel_stacks::StackRuntimeResult {
        status: citadel_stacks::StackReleaseStatus::Healthy,
        messages: vec![],
    };
    stack_store
        .complete_apply(actor, &claim, &result, &[], None, None)
        .await
        .unwrap();
    let inspector = Arc::new(Inspector::default());
    let cache = Arc::new(ImageDigestCache::default());
    let scanner = ImageScanner::new(pool.clone(), inspector.clone(), cache.clone());
    assert_eq!(
        scanner.run_cycle(&CancellationToken::new()).await.unwrap(),
        1
    );
    assert_eq!(
        *inspector.0.lock().unwrap(),
        vec!["docker.io/library/nginx:latest"]
    );
    assert_eq!(
        cache
            .get(platform, registry, "docker.io/library/nginx")
            .unwrap()
            .digest,
        image_peer::remote_digest()
    );
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"DockerSwarm\",\"clusterId\":\"scanner\",\"controlAvailable\":true}' WHERE id=$1").bind(platform).execute(&pool).await.unwrap();
    inspector.0.lock().unwrap().clear();
    assert_eq!(
        scanner.run_cycle(&CancellationToken::new()).await.unwrap(),
        1,
        "Swarm Stack image checks remain scheduled; standalone Deployment checks are excluded"
    );
    assert_eq!(
        *inspector.0.lock().unwrap(),
        vec!["docker.io/library/nginx:latest"]
    );
    inspector.0.lock().unwrap().clear();
    assert!(
        stack_store
            .update_check_candidates(Uuid::nil(), true, 100, None)
            .await
            .unwrap()
            .iter()
            .any(|candidate| candidate.id == stack.id)
    );
    assert!(
        !stack_store
            .update_check_candidates(Uuid::nil(), false, 100, None)
            .await
            .unwrap()
            .iter()
            .any(|candidate| candidate.id == stack.id)
    );
    let mut definition = spec(registry, 1);
    definition.update_behavior = UpdateBehavior::Notify;
    let service = PostgresSwarmServiceRepository::new(pool.clone())
        .create(
            actor,
            true,
            &CreateSwarmService {
                name: format!("managed-{platform}"),
                platform_id: platform,
                description: None,
                spec: definition,
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        scanner.run_cycle(&CancellationToken::new()).await.unwrap(),
        2
    );
    assert_eq!(
        *inspector.0.lock().unwrap(),
        vec![
            "docker.io/library/nginx:latest",
            "docker.io/library/redis:7-alpine"
        ]
    );
    sqlx::query("UPDATE swarmservices SET dockerserviceid='service-1',appliedimagedigest=$2,health='Healthy',lastapplieddesiredspechash=desiredspechash WHERE id=$1").bind(service.id).bind(image_peer::deployed_digest()).execute(&pool).await.unwrap();
    let edge = citadel_adapters::connectors::edge::EdgeRegistry::default();
    let (done, peer) = image_peer::start(&pool, &edge, platform, vec![], "redis").await;
    let router = Arc::new(
        citadel_adapters::connectors::routing::swarm_services::SwarmServiceRuntimeRouter::new(
            pool.clone(),
            citadel_docker::client::DockerClient::new(
                "/no-docker-for-cached-check",
                std::time::Duration::from_millis(100),
            )
            .unwrap(),
            None,
        )
        .with_edge(edge)
        .with_image_cache(cache.clone()),
    );
    let checker = citadel_swarm_services::SwarmServiceService::new(
        Arc::new(TestServiceTasks),
        Arc::new(PostgresSwarmServiceRepository::new(pool.clone())),
        router.clone(),
        Arc::new(citadel_swarm_services::EmptySwarmServiceBindingResolver),
        CancellationToken::new(),
    )
    .with_image_digests(router);
    checker
        .run_scheduled_update_checks(&CancellationToken::new())
        .await
        .unwrap();
    let (status, details): (String, serde_json::Value) =
        sqlx::query_as("SELECT autoupdatestate_status, autoupdatestate_imagedetails FROM swarmservices WHERE id=$1")
            .bind(service.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        status, "UpdateAvailable",
        "Community Notify compares the cached tag against the applied platform image"
    );
    assert_eq!(details[0]["architecture"], "amd64");
    assert_eq!(details[0]["currentVersion"], "2.0");
    assert_eq!(details[0]["availableVersion"], "1.9");
    done.send(()).unwrap();
    assert_eq!(
        peer.await.unwrap(),
        (4, 0, 0),
        "one node list, one task list and two immutable manifest reads"
    );
    sqlx::query("DELETE FROM swarmservices WHERE id=$1")
        .bind(service.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(stack.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM deployments WHERE id=$1")
        .bind(deployment.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE resourceid=ANY($1)")
        .bind(vec![service.id, stack.id, deployment.id])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registries WHERE id=$1")
        .bind(registry)
        .execute(&pool)
        .await
        .unwrap();
}

struct TestServiceTasks;
impl citadel_swarm_services::SwarmServiceTaskSpawner for TestServiceTasks {
    fn spawn(
        &self,
        _: &'static str,
        task: futures_util::future::BoxFuture<
            'static,
            Result<(), citadel_swarm_services::SwarmServiceError>,
        >,
    ) -> bool {
        tokio::spawn(async move {
            task.await.unwrap();
        });
        true
    }
}

mod workload_health_fixture;
#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn service_health_joins_exact_node_and_excludes_superseded_tasks() {
    use citadel_primitives::health::WorkloadHealthStatus as Health;
    let pool = workload_health_fixture::pool().await;
    let platform = workload_health_fixture::platform(&pool, true).await;
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let registry = Uuid::now_v7();
    sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status) VALUES($1,json_build_object('$type','Custom'),$2,$1::text,'docker.io','Enabled')").bind(registry).bind(SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    let store = PostgresSwarmServiceRepository::new(pool.clone());
    let service = store
        .create(
            actor,
            true,
            &CreateSwarmService {
                name: format!("health-{}", Uuid::now_v7()),
                platform_id: platform,
                description: None,
                spec: spec(registry, 1),
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    sqlx::query("UPDATE swarmservices SET dockerserviceid='service', synchronizationstate='InSync', health='Healthy' WHERE id=$1").bind(service.id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmserviceprojections(platformid,dockerserviceid,configids,desiredtaskcount,image,labels,mode,name,networkids,observedat,ports,runningtaskcount,secretids,swarmserviceid,updatestate,versionindex) VALUES($1,'service','[]',1,'nginx','{}','replicated','web','[]',now(),'[]',1,'[]',$2,'',1)").bind(platform).bind(service.id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmnoderuntimeprojectionstates(platformid,dockernodeid,isstale) VALUES($1,'node-a',FALSE),($1,'node-b',FALSE)").bind(platform).execute(&pool).await.unwrap();
    sqlx::query(r#"UPDATE swarmserviceprojections SET ownership='CitadelService', ports='["8080:80/tcp","443/tcp"]' WHERE platformid=$1 AND swarmserviceid=$2"#)
        .bind(platform).bind(service.id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmtaskprojections(platformid,dockertaskid,desiredstate,dockercontainerid,dockernodeid,dockerserviceid,image,name,nodehostname,observedat,ports,servicename,slot,state,versionindex,dockercreatedat) VALUES($1,'old','shutdown','old-container','node-a','service','nginx','old','a',now(),'[]','web',1,'failed',1,now()-interval '1 hour'),($1,'current','running','same-id','node-a','service','nginx','current','a',now(),'[]','web',1,'running',2,now())").bind(platform).execute(&pool).await.unwrap();
    workload_health_fixture::container(
        &pool,
        workload_health_fixture::Container {
            platform,
            docker_id: "old-container",
            node: Some("node-a"),
            owner: None,
            stack: None,
            service: None,
            result: "Unhealthy",
        },
    )
    .await;
    workload_health_fixture::container(
        &pool,
        workload_health_fixture::Container {
            platform,
            docker_id: "same-id",
            node: Some("node-b"),
            owner: None,
            stack: None,
            service: None,
            result: "Healthy",
        },
    )
    .await;
    assert_eq!(
        store
            .get_authorized(actor, true, service.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Unknown,
        "same Docker ID on a different node is not evidence"
    );
    workload_health_fixture::container(
        &pool,
        workload_health_fixture::Container {
            platform,
            docker_id: "same-id",
            node: Some("node-a"),
            owner: None,
            stack: None,
            service: None,
            result: "Healthy",
        },
    )
    .await;
    workload_health_fixture::check_swarm_member_scope(&pool, platform, || async {
        store
            .get_authorized(actor, true, service.id)
            .await
            .unwrap()
            .resource
            .probe_health
    })
    .await;
    let read = store.get_authorized(actor, true, service.id).await.unwrap();
    assert_eq!(read.published_ports.bindings.len(), 1);
    assert_eq!(read.published_ports.bindings[0].host_port, 8080);
    assert_eq!(read.probe_health.status, Health::Healthy);
    assert_eq!(read.probe_health.observed, 1);
    sqlx::query("UPDATE swarmnoderuntimeprojectionstates SET isstale=TRUE WHERE platformid=$1 AND dockernodeid='node-a'").bind(platform).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, service.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Unknown
    );
    // The connected manager is persisted in the daemon scope (NULL node), but
    // only its pinned node identity may resolve that observation.
    sqlx::query("DELETE FROM containers WHERE platformid=$1 AND dockernodeid='node-a'")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let manager_container = workload_health_fixture::container(
        &pool,
        workload_health_fixture::Container {
            platform,
            docker_id: "same-id",
            node: None,
            owner: None,
            stack: None,
            service: None,
            result: "Healthy",
        },
    )
    .await;
    assert_eq!(
        store
            .get_authorized(actor, true, service.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Unknown
    );
    sqlx::query("UPDATE platforms SET platformdescriptor=(platformdescriptor::jsonb || '{\"nodeID\":\"node-a\"}'::jsonb)::json WHERE id=$1")
        .bind(platform).execute(&pool).await.unwrap();
    let read = store.get_authorized(actor, true, service.id).await.unwrap();
    assert_eq!(read.probe_health.status, Health::Healthy);
    assert_eq!(
        read.probe_health.members[0].container_id,
        Some(manager_container)
    );
    assert_eq!(
        read.probe_health.members[0].node_id.as_deref(),
        Some("node-a")
    );
    sqlx::query("UPDATE containers SET projectionstalesince=1 WHERE id=$1")
        .bind(manager_container)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, service.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Unknown
    );
    sqlx::query("UPDATE containers SET projectionstalesince=NULL WHERE id=$1")
        .bind(manager_container)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, service.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Unknown
    );
    assert!(
        store
            .get_authorized(ActorId::new(Uuid::nil()), false, service.id)
            .await
            .is_err()
    );
}
