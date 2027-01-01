use citadel_primitives::AuthorizedResource;
use serde_json::json;
use std::time::Duration;

use citadel_adapters::connectors::routing::stacks::StackRuntimeRouter;
use citadel_adapters::persistence::postgres::stacks::PostgresStackRepository;
use citadel_database::MigrationRunner;
use citadel_docker::client::DockerClient;
use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_primitives::ActorId;
use citadel_stacks::{
    CreateStack, ImportComposeProject, StackDriftPolicy, StackFilter, StackImportClaim,
    StackImportKind, StackReleaseSource, StackReleaseStatus, StackRepository, StackRuntime,
    StackRuntimeResult, StackSource, StackSpec, StackSpecCommon, StackUpdateBehavior, UpdateStack,
};
use sqlx::postgres::PgPoolOptions;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// The production repository encrypts Compose activity files even for
// Web Editor stacks without private attachments.
fn protected_store(pool: &sqlx::PgPool) -> PostgresStackRepository {
    PostgresStackRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    ))
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_crud_releases_rollback_import_and_delete_are_transactional() {
    let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
        .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let store = protected_store(&pool);
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let suffix = Uuid::now_v7().simple().to_string();
    let platform_id = Uuid::now_v7();
    // Existing standalone platforms must remain valid for Stack CRUD.
    sqlx::query(
        r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
           VALUES($1,'unix:///var/run/docker.sock','Local',1,0,1048576,$2,0,'{"$type":"DockerStandalone"}'::json,'Online',0)"#,
    )
    .bind(platform_id)
    .bind(format!("stack-platform-{suffix}"))
    .execute(&pool)
    .await
    .unwrap();

    let tag_id = Uuid::now_v7();
    let tag_name = Uuid::now_v7().to_string();
    sqlx::query("INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,lower($2),'#112233',$3)")
        .bind(tag_id).bind(&tag_name).bind(SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    let created = store
        .create(
            actor,
            true,
            &CreateStack {
                name: format!("stack-{suffix}"),
                platform_id,
                description: Some("created".to_owned()),
                stack_source: StackSource::WebEditor,
                spec: spec("nginx:alpine", None),
                drift_policy: Some(StackDriftPolicy::default()),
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
                &StackFilter {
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
    assert_eq!(created.status, StackReleaseStatus::Created);
    assert_eq!(created.platform_id, Some(platform_id));
    assert_eq!(
        store
            .list_authorized(
                actor,
                true,
                &StackFilter {
                    platform_id: Some(platform_id),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .len(),
        1
    );

    let cleared = store
        .update_metadata(actor, true, created.id, None)
        .await
        .unwrap();
    assert_eq!(cleared.description, None, "explicit null clears metadata");

    let reader = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .get_authorized(ActorId::new(reader), false, created.id)
            .await
            .is_err()
    );
    sqlx::query(
        "INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,1,$3,2,0)",
    )
    .bind(Uuid::now_v7())
    .bind(reader)
    .bind(created.id)
    .execute(&pool)
    .await
    .unwrap();
    let readable = store
        .get_authorized(ActorId::new(reader), false, created.id)
        .await
        .unwrap();
    use citadel_primitives::PermissionPolicy;
    assert!(
        readable
            .effective_permission
            .allows(citadel_stacks::permissions::ReadStack::REQUIREMENT)
    );
    assert!(
        !readable
            .effective_permission
            .allows(citadel_stacks::permissions::WriteStack::REQUIREMENT)
    );

    let bounded = store
        .list_authorized(
            ActorId::new(reader),
            false,
            &StackFilter {
                limit: Some(1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(bounded.len(), 1);
    assert_eq!(bounded[0].id, created.id);
    verify_team_access(&pool, &store, created.id).await;

    let first_claim = store
        .claim_apply(actor, true, created.id, None, None)
        .await
        .unwrap();
    assert!(matches!(
        store.claim_apply(actor, true, created.id, None, None).await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    assert!(matches!(
        store.claim_delete(actor, true, &[created.id]).await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    store
        .complete_apply(
            actor,
            &first_claim,
            &StackRuntimeResult {
                status: StackReleaseStatus::Healthy,
                messages: Vec::new(),
            },
            &[],
            Some(&StackReleaseSource {
                source_type: StackSource::WebEditor,
                git_repository_id: None,
                git_repository_name: None,
                branch: None,
                requested_commit_sha: None,
                resolved_commit_sha: String::new(),
                compose_paths: vec!["compose.yml".to_owned()],
                env_file_paths: Vec::new(),
                git_repository_url: None,
                working_directory: None,
                watch_paths: None,
                compose_env_files_from_repo: None,
                compose_digest: Some("sha256:fixture".to_owned()),
            }),
            None,
        )
        .await
        .unwrap();
    let rolled_back = store.get_authorized(actor, true, created.id).await.unwrap();
    assert!(
        rolled_back
            .spec
            .as_ref()
            .and_then(StackSpec::compose_file)
            .is_some_and(|compose| compose.contains("nginx:alpine"))
    );
    let current = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(
        store
            .drift_monitor_candidates(None, 25)
            .await
            .unwrap()
            .iter()
            .filter(|candidate| candidate.id == created.id)
            .count(),
        1,
        "an idle healthy Stack with drift detection enabled must be monitored"
    );
    assert_eq!(
        current
            .source
            .as_ref()
            .and_then(|source| source.compose_digest.as_deref()),
        Some("sha256:fixture")
    );
    let updated = store
        .update(
            actor.into(),
            true,
            created.id,
            current.row_version,
            &UpdateStack {
                name: None,
                platform_id: None,
                description: None,
                stack_source: None,
                spec: None,
                drift_policy: None,
                row_version: Some(current.row_version),
            },
            &spec("nginx:1.27-alpine", None),
        )
        .await
        .unwrap();
    assert!(!current.has_pending_desired_changes);
    assert_eq!(updated.status, StackReleaseStatus::Healthy);
    assert!(updated.has_pending_desired_changes);
    assert!(!updated.files_pending);
    assert!(
        store
            .get_authorized(actor, true, created.id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );
    let deployed = store.releases(actor, true, created.id).await.unwrap();
    assert_eq!(deployed.len(), 1);
    assert_eq!(deployed[0].id, first_claim.release_id);
    assert!(
        deployed[0]
            .spec
            .compose_file()
            .unwrap()
            .contains("nginx:alpine")
    );
    assert!(
        store
            .claim_apply(actor, true, created.id, Some(deployed[0].id), None)
            .await
            .is_err()
    );
    let snapshot: Uuid = sqlx::query_scalar(
        "SELECT id FROM stackreleases WHERE stackid=$1 AND id<>$2 AND version='1'",
    )
    .bind(created.id)
    .bind(first_claim.release_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        store
            .claim_apply(actor, true, created.id, Some(snapshot), None)
            .await
            .is_err()
    );
    let second_claim = store
        .claim_apply(actor, true, created.id, None, None)
        .await
        .unwrap();
    store
        .complete_apply(
            actor,
            &second_claim,
            &StackRuntimeResult {
                status: StackReleaseStatus::Healthy,
                messages: Vec::new(),
            },
            &[],
            None,
            None,
        )
        .await
        .unwrap();
    assert!(
        !store
            .get_authorized(actor, true, created.id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );
    let releases = store.releases(actor, true, created.id).await.unwrap();
    assert_eq!(releases.len(), 2);
    assert_eq!(releases[0].id, second_claim.release_id);
    assert_eq!(releases[1].id, snapshot);
    assert!(
        releases[1]
            .spec
            .compose_file()
            .unwrap()
            .contains("nginx:alpine")
    );

    let renamed = format!("renamed-{suffix}");
    store
        .rename(actor, true, created.id, &renamed)
        .await
        .unwrap();
    assert!(
        !store
            .get_authorized(actor, true, created.id)
            .await
            .unwrap()
            .has_pending_desired_changes,
        "pinning the existing project on rename does not change the workload"
    );
    let deleting = store
        .claim_delete(actor, true, &[created.id])
        .await
        .unwrap();
    assert_eq!(deleting[0].project_name, first_claim.project_name);
    let recovered = store.stale_delete_claims(i64::MAX, 100).await.unwrap();
    assert!(recovered.iter().any(|(_, claim)| claim == &deleting[0]));
    store.release_delete(&[created.id]).await.unwrap();
    assert_eq!(
        releases[1].spec.common().project_name.as_ref(),
        Some(&first_claim.project_name)
    );
    // Releases recorded before project identity was pinned still use the deployed reservation.
    let mut historical = releases[1].spec.clone();
    historical.common_mut().project_name = None;
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(releases[1].id)
        .bind(historical.to_storage_value().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let rollback = store
        .claim_apply(actor, true, created.id, Some(releases[1].id), None)
        .await
        .unwrap();
    assert_eq!(rollback.project_name, first_claim.project_name);
    let attempt = format!("stack-{}-{}", created.id, rollback.row_version);
    store
        .fail_apply(actor, &rollback, "outcome unknown", true)
        .await
        .unwrap();
    let (_, recovered) = store
        .stale_apply_claims(i64::MAX, 100)
        .await
        .unwrap()
        .into_iter()
        .find(|(_, claim)| claim.stack_id == created.id)
        .unwrap();
    assert_eq!(recovered.operation, "Rollback");
    assert_eq!(recovered.row_version, rollback.row_version + 1);
    let pending: (String, i64, Uuid) = sqlx::query_as(
        "SELECT status,claimversion,releaseid FROM operationreceipts WHERE id=$1 AND finishedat IS NULL")
        .bind(&attempt).fetch_one(&pool).await.unwrap();
    assert_eq!(
        pending,
        (
            "Unconfirmed".into(),
            recovered.row_version,
            rollback.release_id
        )
    );
    let rollback = recovered;
    store
        .complete_apply(
            actor,
            &rollback,
            &StackRuntimeResult {
                status: StackReleaseStatus::Healthy,
                messages: Vec::new(),
            },
            &[],
            None,
            Some(&citadel_stacks::AppliedStackContainers {
                service_mounts: vec![],
                observed: vec!["rollback-container".into()],
                applied: vec!["rollback-container".into()],
            }),
        )
        .await
        .unwrap();

    let rollback_info: serde_json::Value = sqlx::query_scalar(
        "SELECT e.info::jsonb FROM activityevents e JOIN operationreceipts o ON o.activityid=e.id
         WHERE e.resourceid=$1 AND e.eventtype='StackRollback' AND o.id=$2 AND o.status='Succeeded' AND o.finishedat IS NOT NULL",
    )
    .bind(created.id)
    .bind(&attempt)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        rollback_info["Result"]["ContainerIds"],
        json!(["rollback-container"])
    );

    let state_claims = store
        .claim_state(
            actor,
            true,
            &[created.id],
            citadel_stacks::StackAction::Stop,
        )
        .await
        .unwrap();
    assert_eq!(state_claims[0].previous_status, StackReleaseStatus::Healthy);
    assert!(matches!(
        store
            .claim_state(
                actor,
                true,
                &[created.id],
                citadel_stacks::StackAction::Stop
            )
            .await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM stackreleases WHERE id=$1")
            .bind(state_claims[0].release_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "Pending"
    );
    store.release_state(&state_claims, None).await.unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, created.id)
            .await
            .unwrap()
            .status,
        StackReleaseStatus::Healthy
    );

    let state_claims = store
        .claim_state(
            actor,
            true,
            &[created.id],
            citadel_stacks::StackAction::Stop,
        )
        .await
        .unwrap();
    sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stackid,state,updated) VALUES($1,0,'container-one','image','web',$2,'[]',$3,'Running',0)")
        .bind(Uuid::now_v7()).bind(platform_id).bind(created.id).execute(&pool).await.unwrap();
    // A stop event can arrive before the Agent sends the RPC response.
    citadel_adapters::persistence::postgres::platforms::status::container_event(
        &pool,
        platform_id,
        None,
        "container-one",
        Some("exited"),
        None,
        chrono::Utc::now().timestamp(),
    )
    .await
    .unwrap();
    let pending = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(pending.status, StackReleaseStatus::Pending);
    assert_eq!(
        pending.control_state,
        citadel_primitives::ResourceControlState::Processing
    );
    store
        .complete_state(
            actor,
            &state_claims[0],
            StackReleaseStatus::Stopped,
            &["container-one".to_owned()],
            citadel_stacks::StackStateOutcome::Completed,
        )
        .await
        .unwrap();
    let stopped = store.get_authorized(actor, true, created.id).await.unwrap();
    assert_eq!(stopped.status, StackReleaseStatus::Stopped);
    assert_eq!(
        stopped.control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    assert!(
        store
            .drift_monitor_candidates(None, 25)
            .await
            .unwrap()
            .iter()
            .all(|candidate| candidate.id != created.id),
        "an intentionally stopped Stack must not be treated as drift"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM activityevents WHERE resourceid=$1 AND eventtype='StackStopped'"
        )
        .bind(created.id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );

    let edited = store
        .update(
            actor.into(),
            true,
            created.id,
            stopped.row_version,
            &UpdateStack {
                name: None,
                platform_id: None,
                description: None,
                stack_source: None,
                spec: None,
                drift_policy: None,
                row_version: Some(stopped.row_version),
            },
            &spec("nginx:stopped-edit", Some(&first_claim.project_name)),
        )
        .await
        .unwrap();
    assert_eq!(edited.status, StackReleaseStatus::Stopped);
    assert!(edited.has_pending_desired_changes);
    assert!(
        store
            .drift_monitor_candidates(None, 25)
            .await
            .unwrap()
            .iter()
            .all(|candidate| candidate.id != created.id)
    );

    let failed_import_name = format!("failed-import-{suffix}");
    let failed = store
        .import(
            actor,
            true,
            &ImportComposeProject {
                name: failed_import_name.clone(),
                platform_id,
                project_name: format!("missing-project-{suffix}"),
                description: None,
                spec: spec("redis:alpine", Some("missing-project")),
                tag_ids: Vec::new(),
                import_kind: StackImportKind::ComposeProject,
                preview_fingerprint: "sha256:fixture".to_owned(),
                detected_secret_values: Default::default(),
            },
            &StackImportClaim {
                git_source: None,
                service_ids: Vec::new(),
                orphaned_owner_id: None,
                platform_id,
                platform_name: format!("stack-platform-{suffix}"),
                project_name: format!("missing-project-{suffix}"),
                import_kind: StackImportKind::ComposeProject,
                runtime_fingerprint: "sha256:fixture".to_owned(),
                service_names: vec!["redis".to_owned()],
                container_ids: vec!["missing-container".to_owned()],
                container_names: Vec::new(),
                services: Vec::new(),
            },
        )
        .await;
    assert!(failed.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM stacks WHERE name=$1")
            .bind(failed_import_name)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0,
        "failed ownership linking must roll back the Stack and initial release"
    );

    let swarm_platform_id = Uuid::now_v7();
    let namespace = format!("import-{suffix}");
    sqlx::query(
        r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
           VALUES($1,$2,'Local',1,0,1048576,$3,0,'{"$type":"DockerSwarm"}'::json,'Online',0)"#,
    )
    .bind(swarm_platform_id)
    .bind(format!("swarm-{suffix}"))
    .bind(format!("swarm-platform-{suffix}"))
    .execute(&pool)
    .await
    .unwrap();
    for service in ["api", "worker"] {
        sqlx::query(
            r#"INSERT INTO swarmserviceprojections(
                   platformid,dockerserviceid,configids,desiredtaskcount,dockerstacknamespace,
                   forceupdate,image,isstale,labels,mode,name,networkids,observedat,ownership,
                   ports,runningtaskcount,secretids,updatestate,versionindex)
               VALUES($1,$2,'[]',1,$3,0,'nginx:alpine',FALSE,'{}','Replicated',$4,'[]',CURRENT_TIMESTAMP,
                      'DockerStackExternal','[]',1,'[]','completed',1)"#,
        )
        .bind(swarm_platform_id)
        .bind(format!("docker-{service}-{suffix}"))
        .bind(&namespace)
        .bind(format!("{namespace}_{service}"))
        .execute(&pool)
        .await
        .unwrap();
    }
    let compose_container_id = format!("compose-container-{suffix}");
    sqlx::query(
        r#"INSERT INTO containers(
               id,created,dockercontainerid,dockerimageid,hascitadelownershiplabels,
               isswarmtask,issystem,name,platformid,ports,stack,state,updated)
           VALUES($1,1,$2,'nginx:alpine',FALSE,FALSE,FALSE,$3,$4,'[]',$5,'running',1)"#,
    )
    .bind(Uuid::now_v7())
    .bind(&compose_container_id)
    .bind(format!("/{namespace}-compose-1"))
    .bind(swarm_platform_id)
    .bind(&namespace)
    .execute(&pool)
    .await
    .unwrap();
    let old_owner = Uuid::now_v7();
    let docker = ImportDocker::new(json!([{
        "Id": compose_container_id, "Names": [format!("/{namespace}-compose-1")],
        "Image":"nginx:alpine", "ImageID":"sha256:image", "State":"running",
        "Labels": {"com.docker.compose.project":namespace, "com.docker.compose.service":"web",
            "com.citadel.managed":"true", "com.citadel.stack-id":old_owner}
    }]))
    .await;
    let runtime = StackRuntimeRouter::new(pool.clone(), docker.client.clone(), None);
    let compose_claim = runtime
        .import_claim(
            swarm_platform_id,
            &namespace,
            Some(StackImportKind::ComposeProject),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(compose_claim.import_kind, StackImportKind::ComposeProject);
    assert_eq!(
        compose_claim.container_ids.as_slice(),
        std::slice::from_ref(&compose_container_id)
    );
    assert_eq!(compose_claim.service_names, ["web"]);
    assert_eq!(compose_claim.orphaned_owner_id, Some(old_owner));
    for labels in [
        json!({"com.citadel.managed":"true", "com.citadel.stack-id": created.id}),
        json!({"com.citadel.managed":"true", "com.citadel.stack-id": "invalid"}),
        json!({"com.citadel.managed":"true", "com.citadel.deployment-id": old_owner}),
    ] {
        let mut document = docker.document.write().await;
        document[0]["Labels"] = labels;
        document[0]["Labels"]["com.docker.compose.project"] = json!(namespace);
        document[0]["Labels"]["com.docker.compose.service"] = json!("web");
        drop(document);
        assert!(
            runtime
                .import_claim(
                    swarm_platform_id,
                    &namespace,
                    Some(StackImportKind::ComposeProject),
                    &CancellationToken::new()
                )
                .await
                .is_err()
        );
    }
    let compose_input = ImportComposeProject {
        name: format!("compose-import-{suffix}"),
        platform_id: swarm_platform_id,
        project_name: namespace.clone(),
        description: None,
        spec: spec("nginx:alpine", Some(&namespace)),
        tag_ids: Vec::new(),
        import_kind: StackImportKind::ComposeProject,
        preview_fingerprint: "fixture".into(),
        detected_secret_values: Default::default(),
    };
    // Commit must recheck a claim's owner and the container's current eligibility.
    let mut active_owner_claim = compose_claim.clone();
    active_owner_claim.orphaned_owner_id = Some(created.id);
    assert!(
        store
            .import(actor, true, &compose_input, &active_owner_claim)
            .await
            .is_err()
    );
    for (state, system) in [("Processing", false), ("Idle", true)] {
        sqlx::query("UPDATE containers SET controlstate=$2,issystem=$3 WHERE dockercontainerid=$1")
            .bind(&compose_container_id)
            .bind(state)
            .bind(system)
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            store
                .import(actor, true, &compose_input, &compose_claim)
                .await
                .is_err()
        );
    }
    sqlx::query(
        "UPDATE containers SET controlstate='Idle',issystem=false WHERE dockercontainerid=$1",
    )
    .bind(&compose_container_id)
    .execute(&pool)
    .await
    .unwrap();
    let compose_imported = store
        .import(actor, true, &compose_input, &compose_claim)
        .await
        .unwrap();
    assert_eq!(compose_imported.status, StackReleaseStatus::Healthy);
    assert!(!compose_imported.has_applied);
    assert!(!compose_imported.has_pending_desired_changes);
    assert_eq!(
        compose_imported.import_reference.as_ref().unwrap().services,
        ["web"]
    );
    assert!(matches!(store.claim_apply_versioned(
        ActorId::new(SYSTEM_ACTOR_ID), true, compose_imported.id, None, None,
        citadel_stacks::StackApplyOptions { expected_version: Some(compose_imported.row_version), ..Default::default() }
    ).await, Err(citadel_stacks::StackError::Conflict(message)) if message.contains("imported Stack")));
    assert!(
        store
            .import(actor, true, &compose_input, &compose_claim)
            .await
            .is_err()
    );
    let evidence: (Option<Uuid>, Vec<String>) = sqlx::query_as(
        "SELECT importedownerid,importedcontainers FROM stackswarmnamespacereservations WHERE stackid=$1")
        .bind(compose_imported.id).fetch_one(&pool).await.unwrap();
    assert_eq!(
        evidence,
        (Some(old_owner), vec![compose_container_id.clone()])
    );
    let competitor = store
        .create(
            actor,
            true,
            &CreateStack {
                name: format!("competitor-{suffix}"),
                platform_id: swarm_platform_id,
                description: None,
                spec: compose_input.spec.clone(),
                stack_source: StackSource::WebEditor,
                drift_policy: None,
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .claim_apply(actor, true, competitor.id, None, None)
            .await,
        Err(citadel_stacks::StackError::ProjectInUse)
    ));
    let owner_claim = store
        .claim_apply(actor, true, compose_imported.id, None, None)
        .await
        .unwrap();
    store
        .fail_apply(actor, &owner_claim, "fixture failure", false)
        .await
        .unwrap();
    assert!(matches!(
        store
            .claim_apply(actor, true, competitor.id, None, None)
            .await,
        Err(citadel_stacks::StackError::ProjectInUse)
    ));
    let after_failure = store
        .get_authorized(actor, true, compose_imported.id)
        .await
        .unwrap();
    assert!(after_failure.import_reference.is_some());
    assert!(!after_failure.has_applied);
    let compose_delete = store
        .claim_delete(actor, true, &[compose_imported.id, competitor.id])
        .await
        .unwrap();
    store.complete_delete(actor, &compose_delete).await.unwrap();
    // Native stacks accept one orphaned owner, but reject mixed and existing owners.
    for owner in [created.id, old_owner] {
        let labels = json!({"com.citadel.managed":"true", "com.citadel.stack-id":owner});
        sqlx::query("UPDATE swarmserviceprojections SET labels=$2 WHERE platformid=$1")
            .bind(swarm_platform_id)
            .bind(labels)
            .execute(&pool)
            .await
            .unwrap();
        let claim = runtime
            .import_claim(
                swarm_platform_id,
                &namespace,
                Some(StackImportKind::SwarmStack),
                &CancellationToken::new(),
            )
            .await;
        if owner == created.id {
            assert!(claim.is_err());
        } else {
            assert_eq!(claim.unwrap().orphaned_owner_id, Some(old_owner));
        }
    }
    sqlx::query("UPDATE swarmserviceprojections SET labels='{}' WHERE platformid=$1 AND name=$2")
        .bind(swarm_platform_id)
        .bind(format!("{namespace}_worker"))
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        runtime
            .import_claim(
                swarm_platform_id,
                &namespace,
                Some(StackImportKind::SwarmStack),
                &CancellationToken::new()
            )
            .await
            .is_err()
    );
    sqlx::query("UPDATE swarmserviceprojections SET labels=$2 WHERE platformid=$1")
        .bind(swarm_platform_id)
        .bind(json!({"com.citadel.managed":"true","com.citadel.stack-id":old_owner}))
        .execute(&pool)
        .await
        .unwrap();
    let swarm_claim = runtime
        .import_claim(
            swarm_platform_id,
            &namespace,
            Some(StackImportKind::SwarmStack),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(swarm_claim.import_kind, StackImportKind::SwarmStack);
    assert_eq!(swarm_claim.services.len(), 2);
    let imported = store
        .import(
            actor,
            true,
            &ImportComposeProject {
                name: format!("imported-{suffix}"),
                platform_id: swarm_platform_id,
                project_name: namespace.clone(),
                description: Some("Imported fixture".to_owned()),
                spec: spec("nginx:alpine", Some(&namespace)),
                tag_ids: Vec::new(),
                import_kind: StackImportKind::SwarmStack,
                preview_fingerprint: "sha256:fixture".to_owned(),
                detected_secret_values: Default::default(),
            },
            &swarm_claim,
        )
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM swarmserviceprojections WHERE platformid=$1 AND dockerstacknamespace=$2 AND stackid=$3"
        )
        .bind(swarm_platform_id)
        .bind(&namespace)
        .bind(imported.id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        2
    );
    assert_eq!(
        store
            .find_import_owner(swarm_platform_id, &namespace)
            .await
            .unwrap(),
        Some(imported.id)
    );
    assert_ne!(imported.status, StackReleaseStatus::Created);
    assert!(imported.import_reference.as_ref().unwrap().swarm);
    assert!(!imported.has_applied);
    let imported_claim = store
        .claim_delete(actor, true, &[imported.id])
        .await
        .unwrap();
    store.complete_delete(actor, &imported_claim).await.unwrap();

    let git_repository_id = Uuid::now_v7();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/repository.git','Idle')")
        .bind(git_repository_id)
        .bind(actor.value())
        .bind(format!("stack-git-{suffix}"))
        .execute(&pool)
        .await
        .unwrap();
    let mut git_input = CreateStack {
        name: format!("git-stack-{suffix}"),
        platform_id,
        description: None,
        stack_source: StackSource::Git,
        spec: StackSpec::Git {
            git_repo_id: git_repository_id,
            branch: "main".to_owned(),
            commit_sha: None,
            update_behavior: StackUpdateBehavior::Notify,
            webhook: None,
            compose_paths: vec!["compose.yml".to_owned()],
            working_directory: None,
            compose_env_files_from_repo: Vec::new(),
            watch_paths: Vec::new(),
            additional_env_file_from_repo: Vec::new(),
            common: StackSpecCommon::default(),
        },
        drift_policy: Some(StackDriftPolicy::default()),
        tag_ids: Vec::new(),
        duplicate_source: None,
    };
    let git_stack = store.create(actor, true, &git_input).await.unwrap();
    git_input.name.push_str("-detach");
    let detached = store.create(actor, true, &git_input).await.unwrap();
    store
        .detach(
            actor,
            true,
            detached.id,
            detached.row_version,
            detached.name.clone(),
        )
        .await
        .unwrap();
    let git_claim = store
        .claim_apply(actor, true, git_stack.id, None, None)
        .await
        .unwrap();
    let resolved_commit = "a".repeat(40);
    let first_source = StackReleaseSource {
        source_type: StackSource::Git,
        git_repository_id: Some(git_repository_id),
        git_repository_name: Some("repository".to_owned()),
        branch: Some("main".to_owned()),
        requested_commit_sha: None,
        resolved_commit_sha: resolved_commit.clone(),
        compose_paths: vec!["compose.yml".to_owned()],
        env_file_paths: Vec::new(),
        git_repository_url: Some("https://example.test/repository.git".to_owned()),
        working_directory: Some(".".to_owned()),
        watch_paths: Some(Vec::new()),
        compose_env_files_from_repo: Some(Vec::new()),
        compose_digest: Some("sha256:git-fixture".to_owned()),
    };
    store
        .complete_apply(
            actor,
            &git_claim,
            &StackRuntimeResult {
                status: StackReleaseStatus::Healthy,
                messages: Vec::new(),
            },
            &[],
            Some(&first_source),
            None,
        )
        .await
        .unwrap();
    let applied_git_stack = store
        .get_authorized(actor, true, git_stack.id)
        .await
        .unwrap();
    let citadel_stacks::StackUpdateState::Git {
        recreate_stack_on_new_commit_state,
        ..
    } = applied_git_stack.resource.stack_update_state
    else {
        panic!("Git Stack must retain Git update state");
    };
    assert_eq!(
        recreate_stack_on_new_commit_state.current_commit_sha,
        resolved_commit
    );
    assert!(
        recreate_stack_on_new_commit_state
            .remote_commit_sha
            .is_none()
    );
    verify_git_stack_override(&pool, &store, actor, &git_stack, &first_source).await;
    let failed = store
        .claim_apply(actor, true, git_stack.id, None, None)
        .await
        .unwrap();
    let mut attempted_source = first_source.clone();
    attempted_source.resolved_commit_sha = "c".repeat(40);
    store
        .complete_apply(
            actor,
            &failed,
            &StackRuntimeResult {
                status: StackReleaseStatus::Failed,
                messages: vec![],
            },
            &[],
            Some(&attempted_source),
            None,
        )
        .await
        .unwrap();
    let after_failure = store
        .get_authorized(actor, true, git_stack.id)
        .await
        .unwrap();
    let citadel_stacks::StackUpdateState::Git {
        recreate_stack_on_new_commit_state,
        ..
    } = after_failure.resource.stack_update_state
    else {
        panic!("expected Git update state")
    };
    assert_eq!(
        recreate_stack_on_new_commit_state.current_commit_sha, resolved_commit,
        "a failed Apply cannot acknowledge the attempted commit"
    );
    let git_delete = store
        .claim_delete(actor, true, &[git_stack.id])
        .await
        .unwrap();
    store.complete_delete(actor, &git_delete).await.unwrap();
    sqlx::query("DELETE FROM gitrepositories WHERE id=$1")
        .bind(git_repository_id)
        .execute(&pool)
        .await
        .unwrap();

    let claims = store
        .claim_delete(actor, true, &[created.id])
        .await
        .unwrap();
    store.complete_delete(actor, &claims).await.unwrap();
    assert!(store.get_authorized(actor, true, created.id).await.is_err());
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(reader)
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
}

async fn verify_git_stack_override(
    pool: &sqlx::PgPool,
    stacks: &PostgresStackRepository,
    actor: ActorId,
    stack: &citadel_stacks::Stack,
    first_source: &StackReleaseSource,
) {
    use citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity;
    use citadel_platforms::security::{Protection, scan::ScanStore};
    let platform = stack.platform_id.unwrap();
    let security = PostgresPlatformSecurity(pool.clone());
    sqlx::query(
        "INSERT INTO workloadsecurityoverrides(id,stackid,platformid,settings) VALUES($1,$1,$2,$3)",
    )
    .bind(stack.id)
    .bind(platform)
    .bind(json!({"protections":{"NonRoot":"On"}}))
    .execute(pool)
    .await
    .unwrap();
    let current = stacks.get_authorized(actor, true, stack.id).await.unwrap();
    let mut definition = current.spec.clone().unwrap();
    let StackSpec::Git { compose_paths, .. } = &mut definition else {
        panic!("expected Git Stack")
    };
    compose_paths.push("worker.yml".into());
    stacks
        .update(
            actor.into(),
            true,
            stack.id,
            current.row_version,
            &UpdateStack {
                name: None,
                platform_id: None,
                description: None,
                stack_source: None,
                spec: None,
                drift_policy: None,
                row_version: Some(current.row_version),
            },
            &definition,
        )
        .await
        .unwrap();
    let add_member = |name| {
        sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stackid,state,updated,composeservicename) VALUES(gen_random_uuid(),0,$1,'img',$1,$2,'[]',$3,'Running',0,$1)")
        .bind(name).bind(platform).bind(stack.id).execute(pool)
    };
    add_member("web").await.unwrap();
    for rollback in [false, true] {
        let release = if rollback {
            Some(stacks.releases(actor, true, stack.id).await.unwrap()[1].id)
        } else {
            None
        };
        let claim = stacks
            .claim_apply(actor, true, stack.id, release, None)
            .await
            .unwrap();
        let mut source = first_source.clone();
        if rollback {
            sqlx::query("DELETE FROM containers WHERE stackid=$1 AND composeservicename='worker'")
                .bind(stack.id)
                .execute(pool)
                .await
                .unwrap();
        } else {
            source.resolved_commit_sha = "b".repeat(40);
            source.compose_paths.push("worker.yml".into());
            add_member("worker").await.unwrap();
        }
        stacks
            .complete_apply(
                actor,
                &claim,
                &StackRuntimeResult {
                    status: StackReleaseStatus::Healthy,
                    messages: vec![],
                },
                &[],
                Some(&source),
                None,
            )
            .await
            .unwrap();
        sqlx::query("UPDATE workloadsecuritychecks SET dueat=now() WHERE id=$1")
            .bind(stack.id)
            .execute(pool)
            .await
            .unwrap();
        let check = security.claim(platform, stack.id).await.unwrap().unwrap();
        assert!(check.policy.protections.contains(&Protection::NonRoot));
        let members: Vec<_> = check
            .targets
            .iter()
            .map(|t| t.service.as_deref().unwrap())
            .collect();
        assert_eq!(
            members,
            if rollback {
                vec!["web"]
            } else {
                vec!["web", "worker"]
            }
        );
        security.finish(&check, "Complete").await.unwrap();
    }
}

fn spec(image: &str, project_name: Option<&str>) -> StackSpec {
    StackSpec::WebEditor {
        compose_file: format!("services:\n  web:\n    image: {image}\n"),
        update_behavior: StackUpdateBehavior::Disabled,
        common: StackSpecCommon {
            project_name: project_name.map(str::to_owned),
            destroy_before_deploy: false,
            ..Default::default()
        },
    }
}

struct ImportDocker {
    reads: std::sync::Arc<std::sync::Mutex<Vec<(String, usize)>>>,
    client: DockerClient,
    document: std::sync::Arc<tokio::sync::RwLock<serde_json::Value>>,
    task: tokio::task::JoinHandle<()>,
    path: std::path::PathBuf,
}
impl ImportDocker {
    async fn new(document: serde_json::Value) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let path = std::env::temp_dir().join(format!("stack-import-{}.sock", Uuid::now_v7()));
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let document = std::sync::Arc::new(tokio::sync::RwLock::new(document));
        let response = document.clone();
        let reads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = reads.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let mut buffer = [0; 2048];
                while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                    let n = stream.read(&mut buffer).await.unwrap();
                    assert!(n > 0 && bytes.len() < 8192);
                    bytes.extend_from_slice(&buffer[..n]);
                }
                let request = String::from_utf8(bytes).unwrap();
                assert!(request.starts_with("GET "), "Import must not mutate Docker");
                let body = if request.starts_with("GET /version ") {
                    json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})
                } else {
                    assert!(request.starts_with("GET /v1.49/containers/json?"));
                    let path = request.split_whitespace().nth(1).unwrap();
                    let query =
                        url::form_urlencoded::parse(path.split_once('?').unwrap().1.as_bytes())
                            .collect::<std::collections::HashMap<_, _>>();
                    let filters: serde_json::Value =
                        serde_json::from_str(query.get("filters").map_or("{}", |v| v.as_ref()))
                            .unwrap();
                    let label = filters["label"][0].as_str().unwrap_or_default();
                    let all = response.read().await;
                    let rows: Vec<_> = all
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|row| {
                            if let Some((key, value)) = label.split_once('=') {
                                row["Labels"][key] == value
                            } else {
                                label.is_empty() || !row["Labels"][label].is_null()
                            }
                        })
                        .take(
                            query
                                .get("limit")
                                .and_then(|n| n.parse::<usize>().ok())
                                .unwrap_or(usize::MAX),
                        )
                        .collect();
                    let body = json!(rows);
                    recorded
                        .lock()
                        .unwrap()
                        .push((path.to_owned(), body.to_string().len()));
                    body
                }
                .to_string();
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        Self {
            client: DockerClient::new(&path, Duration::from_secs(2)).unwrap(),
            document,
            reads,
            task,
            path,
        }
    }
}
impl Drop for ImportDocker {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn compose_group_reads_one_bounded_list_and_single_project_stays_filtered() {
    let (pool, _, _, stack) = concurrency_fixture().await;
    let platform = stack.platform_id.unwrap();
    let cancel = CancellationToken::new();
    for count in [5, 50] {
        let rows = (0..count).map(|n|json!({
            "Id":format!("id{n}"), "Names":[format!("/web{n}")], "State":"running",
            "Labels":{"com.docker.compose.project":format!("project{n}"),"com.docker.compose.service":"web"}
        })).collect::<Vec<_>>();
        let docker = ImportDocker::new(json!(rows)).await;
        let runtime = StackRuntimeRouter::new(pool.clone(), docker.client.clone(), None);
        let projects = (0..count)
            .map(|n| format!("project{n}"))
            .collect::<std::collections::BTreeSet<_>>();
        let start = std::time::Instant::now();
        let mut expected = std::collections::BTreeMap::new();
        for project in &projects {
            let snapshot = runtime
                .runtime_snapshot(
                    platform,
                    project,
                    citadel_stacks::StackOrchestrationMode::DockerCompose,
                    &cancel,
                )
                .await
                .unwrap();
            assert_eq!(snapshot.containers.len(), 1);
            expected.insert(project, snapshot.containers[0].docker_container_id.clone());
        }
        let filtered_elapsed = start.elapsed();
        let filtered = std::mem::take(&mut *docker.reads.lock().unwrap());
        assert_eq!(filtered.len(), count);
        let start = std::time::Instant::now();
        let group = runtime
            .compose_snapshots(platform, &projects, &cancel)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(group.len(), count);
        for (project, id) in expected {
            assert_eq!(group[project].containers[0].docker_container_id, id);
        }
        let group_elapsed = start.elapsed();
        let grouped = std::mem::take(&mut *docker.reads.lock().unwrap());
        assert_eq!(grouped.len(), 1);
        assert!(grouped[0].0.contains("limit=4097"));
        eprintln!(
            "compose_projects={count} filtered_duration={filtered_elapsed:?} group_duration={group_elapsed:?} filtered_bytes={} grouped_bytes={}",
            filtered.iter().map(|row| row.1).sum::<usize>(),
            grouped[0].1
        );
        // More Compose-labelled containers than the group's completeness limit.
        let mut crowded = vec![rows[0].clone(); 4097];
        crowded.push(rows[1].clone());
        *docker.document.write().await = json!(crowded);
        assert!(
            runtime
                .compose_snapshots(platform, &projects, &cancel)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(docker.reads.lock().unwrap().len(), 1);
        let one = runtime
            .runtime_snapshot(
                platform,
                "project1",
                citadel_stacks::StackOrchestrationMode::DockerCompose,
                &cancel,
            )
            .await
            .unwrap();
        assert_eq!(one.containers.len(), 1);
        let reads = docker.reads.lock().unwrap();
        assert_eq!(reads.len(), 2);
        assert_eq!(
            reads[1].1, filtered[1].1,
            "a singleton reads just its own container on a crowded host"
        );
    }
}

async fn concurrency_fixture() -> (
    sqlx::PgPool,
    PostgresStackRepository,
    ActorId,
    AuthorizedResource<citadel_stacks::Stack>,
) {
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let store = protected_store(&pool);
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',1,0,1024,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform).bind(format!("stack-concurrency-{platform}")).execute(&pool).await.unwrap();
    let stack = store
        .create(
            actor,
            true,
            &CreateStack {
                name: format!("stack-{}", Uuid::now_v7()),
                platform_id: platform,
                description: None,
                stack_source: StackSource::WebEditor,
                spec: spec("nginx:alpine", None),
                drift_policy: None,
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    (pool, store, actor, stack)
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_edits_preserve_only_the_last_fully_applied_release() {
    use citadel_stacks::{StackAction, StackApplyOptions, StackStateOutcome};

    for mode in [
        "stopped",
        "restarted",
        "scoped",
        "failed retry",
        "failed edit",
    ] {
        let (pool, store, actor, stack) = concurrency_fixture().await;
        let id = stack.id;
        let initial = stack.spec.as_ref().unwrap().compose_file();
        let apply = async |rollback, services| {
            let options = StackApplyOptions {
                service_names: services,
                ..Default::default()
            };
            let claim = store
                .claim_apply_versioned(actor, true, id, rollback, None, options)
                .await
                .unwrap();
            let success = StackRuntimeResult {
                status: StackReleaseStatus::Healthy,
                messages: vec![],
            };
            store
                .complete_apply(actor, &claim, &success, &[], None, None)
                .await
                .unwrap();
            let receipt: (Uuid,String,String) = sqlx::query_as(
              "SELECT releaseid,status,kind FROM operationreceipts WHERE activityid IS NOT NULL AND id=$1")
              .bind(format!("stack-{id}-{}",claim.row_version)).fetch_one(&pool).await.unwrap();
            assert_eq!(
                receipt,
                (
                    claim.release_id,
                    "Succeeded".into(),
                    if rollback.is_some() {
                        "Rollback"
                    } else {
                        "Stack"
                    }
                    .into()
                )
            );
            claim.spec
        };
        let state = async |action, status| {
            let claims = store.claim_state(actor, true, &[id], action).await.unwrap();
            store
                .complete_state(actor, &claims[0], status, &[], StackStateOutcome::Completed)
                .await
                .unwrap();
        };
        let edit = async |image: &str| {
            let current = store.get_authorized(actor, true, id).await.unwrap();
            let patch = UpdateStack {
                name: None,
                description: None,
                platform_id: None,
                stack_source: None,
                spec: None,
                drift_policy: None,
                row_version: Some(current.row_version),
            };
            store
                .update(
                    actor.into(),
                    true,
                    id,
                    current.row_version,
                    &patch,
                    &spec(image, None),
                )
                .await
                .unwrap();
        };

        apply(None, vec![]).await;
        match mode {
            "stopped" | "restarted" => {
                state(StackAction::Stop, StackReleaseStatus::Stopped).await;
                edit("nginx:draft").await;
                if mode == "restarted" {
                    state(StackAction::Start, StackReleaseStatus::Healthy).await;
                }
            }
            "scoped" => {
                apply(None, vec!["web".into()]).await;
            }
            "failed retry" | "failed edit" => {
                if mode == "failed edit" {
                    edit("nginx:broken").await;
                }
                let failed = store
                    .claim_apply(actor, true, id, None, None)
                    .await
                    .unwrap();
                store
                    .fail_apply(actor, &failed, "Apply failed", false)
                    .await
                    .unwrap();
            }
            _ => unreachable!(),
        }
        edit("nginx:next").await;
        let history = store.releases(actor, true, id).await.unwrap();
        assert_eq!(
            history.len(),
            usize::from(matches!(mode, "stopped" | "restarted" | "failed edit")),
            "{mode}"
        );
        if let Some(release) = history.first() {
            assert_eq!(release.spec.compose_file(), initial, "{mode}");
        }
        apply(None, vec![]).await;
        let history = store.releases(actor, true, id).await.unwrap();
        assert_eq!(history.len(), 2, "{mode}");
        assert_eq!(history[1].version, "1", "{mode}");
        assert_eq!(history[1].spec.compose_file(), initial, "{mode}");
        let restored = apply(Some(history[1].id), vec![]).await;
        assert_eq!(restored.compose_file(), initial, "{mode}");
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn edited_stack_after_failed_first_apply_stays_pending_until_full_success() {
    let (_pool, store, actor, stack) = concurrency_fixture().await;
    let first = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    store
        .fail_apply(actor, &first, "Docker rejected the Stack", false)
        .await
        .unwrap();
    let failed = store.get_authorized(actor, true, stack.id).await.unwrap();
    assert_eq!(failed.status, StackReleaseStatus::Failed);
    assert!(failed.has_pending_desired_changes);

    let edited = store
        .update(
            actor.into(),
            true,
            stack.id,
            failed.row_version,
            &UpdateStack {
                name: None,
                description: None,
                platform_id: None,
                stack_source: None,
                spec: None,
                drift_policy: None,
                row_version: Some(failed.row_version),
            },
            &spec("nginx:next", None),
        )
        .await
        .unwrap();
    assert!(edited.has_pending_desired_changes);
    assert!(!edited.files_pending);

    for services in [vec!["web".to_owned()], vec![]] {
        let full = services.is_empty();
        let retry = store
            .claim_apply_versioned(
                actor,
                true,
                stack.id,
                None,
                None,
                citadel_stacks::StackApplyOptions {
                    service_names: services,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(retry.spec.compose_file().unwrap().contains("nginx:next"));
        store
            .complete_apply(
                actor,
                &retry,
                &StackRuntimeResult {
                    status: StackReleaseStatus::Healthy,
                    messages: vec![],
                },
                &[],
                None,
                None,
            )
            .await
            .unwrap();
        let saved = store.get_authorized(actor, true, stack.id).await.unwrap();
        assert_eq!(saved.has_pending_desired_changes, !full);
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn scoped_apply_compares_build_selection_and_preserves_pending_stack_edits() {
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let success = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![],
    };
    let mut full = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let binding = serde_json::from_value(json!({
        "serviceName":"web", "buildProjectId":Uuid::now_v7(),
        "appliedImageReference":"app:v1", "appliedAt":"2026-01-01T00:00:00Z"
    }))
    .unwrap();
    full.spec.common_mut().build_image_bindings.push(binding);
    store
        .complete_apply(actor, &full, &success, &[], None, None)
        .await
        .unwrap();

    let mut scoped = store
        .claim_apply_versioned(
            actor,
            true,
            stack.id,
            None,
            None,
            citadel_stacks::StackApplyOptions {
                service_names: vec!["web".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    scoped.spec.common_mut().build_image_bindings[0].applied_at = Some(chrono::Utc::now());
    store
        .complete_apply(actor, &scoped, &success, &[], None, None)
        .await
        .unwrap();
    assert!(
        !store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );

    // Keep an unrelated Compose edit pending through another service-only Apply.
    let mut changed = spec("nginx:next", None);
    changed.common_mut().build_image_bindings = scoped.spec.common().build_image_bindings.clone();
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(scoped.release_id)
        .bind(changed.to_storage_value().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let partial = store
        .claim_apply_versioned(
            actor,
            true,
            stack.id,
            None,
            None,
            citadel_stacks::StackApplyOptions {
                service_names: vec!["web".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .complete_apply(actor, &partial, &success, &[], None, None)
        .await
        .unwrap();
    assert!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );

    let mut selected = full.spec.clone();
    selected.common_mut().build_image_bindings[0].build_project_id = Uuid::now_v7();
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(partial.release_id)
        .bind(selected.to_storage_value().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .has_pending_desired_changes
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn failed_project_change_keeps_the_deployed_reservation() {
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let original = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    store
        .complete_apply(
            actor,
            &original,
            &StackRuntimeResult {
                status: StackReleaseStatus::Healthy,
                messages: vec![],
            },
            &[],
            None,
            None,
        )
        .await
        .unwrap();
    let current = store.get_authorized(actor, true, stack.id).await.unwrap();
    let result = store
        .update(
            actor.into(),
            true,
            stack.id,
            current.row_version,
            &UpdateStack {
                name: None,
                description: None,
                platform_id: None,
                stack_source: None,
                spec: None,
                drift_policy: None,
                row_version: Some(current.row_version),
            },
            &spec("nginx:alpine", Some("replacement")),
        )
        .await;
    assert!(matches!(
        result,
        Err(citadel_stacks::StackError::ProjectIdentityChanged)
    ));
    // A definition saved before the guard must also be rejected at claim time.
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(current.current_stack_release_id)
        .bind(
            spec("nginx:alpine", Some("replacement"))
                .to_storage_value()
                .unwrap(),
        )
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store.claim_apply(actor, true, stack.id, None, None).await,
        Err(citadel_stacks::StackError::ProjectIdentityChanged)
    ));
    assert!(matches!(
        store
            .claim_apply_versioned(
                actor,
                true,
                stack.id,
                None,
                None,
                citadel_stacks::StackApplyOptions {
                    service_names: vec!["web".into()],
                    ..Default::default()
                }
            )
            .await,
        Err(citadel_stacks::StackError::ProjectIdentityChanged)
    ));
    // Use a previous release so the rollback reaches the project identity
    // guard instead of failing the current-version check first.
    let historical = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdbyactorid)
                 SELECT $1,stackid,platformid,'Healthy','0',spec,createdbyactorid
                 FROM stackreleases WHERE id=$2",
    )
    .bind(historical)
    .bind(current.current_stack_release_id)
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        store
            .claim_apply(actor, true, stack.id, Some(historical), None)
            .await,
        Err(citadel_stacks::StackError::ProjectIdentityChanged)
    ));
    let remaining: Vec<String> = sqlx::query_scalar(
        "SELECT namespace FROM stackswarmnamespacereservations WHERE stackid=$1",
    )
    .bind(stack.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, [original.project_name]);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_completion_records_findings_and_notices_separately() {
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let claim = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    store
        .record_apply_finding(
            stack.id,
            claim.release_id,
            claim.row_version,
            "web — Set a memory ceiling.",
        )
        .await
        .unwrap();
    let result = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![
            citadel_stacks::StackProgressItem::system(
                citadel_platforms::security::NO_NEW_PRIVILEGES_NOTICE,
            ),
            citadel_stacks::StackProgressItem::system("Pulling images."),
        ],
    };
    store
        .complete_apply(actor, &claim, &result, &[], None, None)
        .await
        .unwrap();
    let (status, info): (String, serde_json::Value) = sqlx::query_as(
        "SELECT status,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackApplied'",
    )
    .bind(stack.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "Warning");
    assert_eq!(info["Result"]["Message"], "Stack deployment completed.");
    assert_eq!(
        info["Result"]["Warnings"],
        json!(["web — Set a memory ceiling."])
    );
    assert_eq!(
        info["Result"]["Notices"],
        json!([citadel_platforms::security::NO_NEW_PRIVILEGES_NOTICE])
    );

    let failed = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let advisory = "Set no-new-privileges on this service.";
    store
        .record_apply_finding(stack.id, failed.release_id, failed.row_version, advisory)
        .await
        .unwrap();
    store
        .reject_apply(actor, &failed, "Compose removal failed.")
        .await
        .unwrap();
    let warnings: serde_json::Value = sqlx::query_scalar(
        "SELECT info::jsonb #> '{Result,Warnings}' FROM activityevents WHERE resourceid=$1 AND eventtype='StackApplied' AND status='Failure'",
    )
    .bind(stack.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(warnings, json!([advisory]));
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_completion_allows_inventory_and_is_idempotent() {
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let claim = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let result = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![],
    };
    let observed = citadel_stacks::AppliedStackContainers {
        service_mounts: vec![],
        observed: vec!["verified".into()],
        applied: vec!["verified".into()],
    };
    let mut inventory = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR NO KEY UPDATE")
        .bind(claim.platform_id)
        .fetch_one(&mut *inventory)
        .await
        .unwrap();
    // An uncommitted observation takes a foreign-key KEY SHARE lock on Stack.
    sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stackid,state,updated) VALUES($1,0,$2,'image','web',$3,'[]',$4,'Running',0)")
        .bind(Uuid::now_v7()).bind(format!("container-{}", stack.id)).bind(claim.platform_id).bind(stack.id).execute(&mut *inventory).await.unwrap();
    tokio::time::timeout(
        Duration::from_secs(5),
        store.complete_apply(actor, &claim, &result, &[], None, Some(&observed)),
    )
    .await
    .unwrap()
    .unwrap();
    inventory.commit().await.unwrap();
    store
        .complete_apply(actor, &claim, &result, &[], None, None)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='StackApplied'",
    )
    .bind(stack.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    let current = store.get_authorized(actor, true, stack.id).await.unwrap();
    assert_eq!(current.status, StackReleaseStatus::Healthy);
    assert_eq!(
        current.control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    let next = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    assert!(matches!(
        store
            .complete_apply(actor, &claim, &result, &[], None, None)
            .await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    store
        .complete_apply(actor, &next, &result, &[], None, None)
        .await
        .unwrap();
    let retained = || {
        sqlx::query_scalar::<_, Vec<String>>("SELECT lastappliedcontainers FROM stacks WHERE id=$1")
            .bind(stack.id)
            .fetch_one(&pool)
    };
    assert_eq!(
        retained().await.unwrap(),
        ["verified"],
        "unavailable inventory retains verified owners"
    );
    let last = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let empty = citadel_stacks::AppliedStackContainers {
        service_mounts: vec![],
        observed: vec![],
        applied: vec![],
    };
    store
        .complete_apply(actor, &last, &result, &[], None, Some(&empty))
        .await
        .unwrap();
    assert!(
        retained().await.unwrap().is_empty(),
        "authoritative empty inventory clears prior owners"
    );
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn expired_swarm_apply_unlocks_policy_and_fences_late_completion() {
    use citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity;
    use citadel_platforms::security::{PlatformSecurityRepository, PolicyError, PolicyMode};
    let (pool, store, actor, stack) = concurrency_fixture().await;
    sqlx::query("UPDATE platforms SET platformdescriptor=$2 WHERE id=$1")
        .bind(stack.platform_id)
        .bind(json!({"$type":"DockerSwarm","controlAvailable":true}))
        .execute(&pool)
        .await
        .unwrap();
    let claim = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    assert_eq!(
        claim.platform_type,
        citadel_platforms::PlatformKind::DockerSwarm
    );
    assert!(matches!(
        store.claim_apply(actor, true, stack.id, None, None).await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    assert!(matches!(
        store.claim_delete(actor, true, &[stack.id]).await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    store
        .record_apply_finding(
            stack.id,
            claim.release_id,
            claim.row_version,
            "Evaluate warning",
        )
        .await
        .unwrap();
    let security = PostgresPlatformSecurity(pool.clone());
    let saved = security.read_policy(claim.platform_id).await.unwrap();
    let mut policy = saved.policy;
    policy.mode = if policy.mode == PolicyMode::Evaluate {
        PolicyMode::Enforced
    } else {
        PolicyMode::Evaluate
    };
    let change = || {
        security.replace_policy(
            claim.platform_id,
            saved.revision,
            actor.value(),
            policy.clone(),
        )
    };
    assert!(matches!(change().await, Err(PolicyError::ApplyingWorkload)));
    let (_, stale) = store
        .stale_apply_claims(i64::MAX, 64)
        .await
        .unwrap()
        .into_iter()
        .find(|(_, c)| c.stack_id == stack.id)
        .unwrap();
    store
        .expire_apply(actor, &stale, "Completion unconfirmed")
        .await
        .unwrap();
    assert_eq!(change().await.unwrap().revision, saved.revision + 1);
    let current = store.get_authorized(actor, true, stack.id).await.unwrap();
    assert_eq!(current.status, StackReleaseStatus::Unknown);
    assert_eq!(
        current.control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    let evidence: String = sqlx::query_scalar(
        "SELECT info FROM activityevents WHERE resourceid=$1 AND status='Failure'",
    )
    .bind(stack.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let evidence: serde_json::Value = serde_json::from_str(&evidence).unwrap();
    assert!(
        evidence["Result"]["Message"]
            .as_str()
            .unwrap()
            .contains("Completion unconfirmed")
    );
    assert_eq!(evidence["Result"]["Warnings"], json!(["Evaluate warning"]));
    assert_eq!(evidence["Result"]["Notices"], json!([]));
    let result = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![],
    };
    assert!(matches!(
        store
            .complete_apply(actor, &claim, &result, &[], None, None)
            .await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn interrupted_state_and_drift_repair_settle_their_own_evaluate_activity() {
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let claim = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let result = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![],
    };
    store
        .complete_apply(actor, &claim, &result, &[], None, None)
        .await
        .unwrap();
    let state = store
        .claim_state(actor, true, &[stack.id], citadel_stacks::StackAction::Stop)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let operation = state.operation_id.unwrap();
    let repair = Uuid::now_v7();
    for op in [operation, repair] {
        sqlx::query("INSERT INTO activityevents(id,createdbyactorid,eventtype,info,platformid,resourceid,resourcename,resourcetype,status) VALUES($1,$2,'StackPolicyEvaluated',$3,$4,$5,'stack','Stack','Success')")
          .bind(Uuid::now_v7()).bind(actor.value()).bind(json!({"operation_id":op,"findings":["Set a memory ceiling."],"outcome":null}).to_string()).bind(claim.platform_id).bind(stack.id).execute(&pool).await.unwrap();
    }
    let (_, recovered) = store
        .stale_state_claims(i64::MAX, 64)
        .await
        .unwrap()
        .into_iter()
        .find(|(_, c)| c.stack_id == stack.id)
        .unwrap();
    assert_eq!(recovered.operation_id, Some(operation));
    assert_eq!(recovered.action, Some(citadel_stacks::StackAction::Stop));
    store
        .complete_state(
            actor,
            &recovered,
            StackReleaseStatus::Stopped,
            &[],
            citadel_stacks::StackStateOutcome::Unconfirmed("Recovery observed Stopped"),
        )
        .await
        .unwrap();
    store
        .settle_repair(stack.id, repair, "Repair completed")
        .await
        .unwrap();
    for (op, outcome) in [
        (operation, "Recovery observed Stopped"),
        (repair, "Repair completed"),
    ] {
        let info: serde_json::Value = sqlx::query_scalar("SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND info::jsonb->>'operation_id'=$2").bind(stack.id).bind(op.to_string()).fetch_one(&pool).await.unwrap();
        assert_eq!(info["outcome"], outcome);
        assert_eq!(info["findings"], json!(["Set a memory ceiling."]));
    }

    store
        .claim_state(
            actor,
            true,
            &[stack.id],
            citadel_stacks::StackAction::Restart,
        )
        .await
        .unwrap();
    let (_, recovered) = store
        .stale_state_claims(i64::MAX, 64)
        .await
        .unwrap()
        .into_iter()
        .find(|(_, c)| c.stack_id == stack.id)
        .unwrap();
    assert_eq!(recovered.action, Some(citadel_stacks::StackAction::Restart));
    let reason = "Recovery observed Degraded. Command completion was not confirmed.";
    store
        .complete_state(
            actor,
            &recovered,
            StackReleaseStatus::Degraded,
            &[],
            citadel_stacks::StackStateOutcome::Unconfirmed(reason),
        )
        .await
        .unwrap();
    let warning: serde_json::Value = sqlx::query_scalar("SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackOperationUnconfirmed' AND status='Warning' AND info::jsonb->>'Action'='Restart'")
        .bind(stack.id).fetch_one(&pool).await.unwrap();
    assert_eq!(warning["Action"], "Restart");
    assert_eq!(warning["Reason"], reason);
    let action: Option<String> = sqlx::query_scalar("SELECT stateaction FROM stacks WHERE id=$1")
        .bind(stack.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(action, None, "settled state operations clear their action");
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_deletion_waits_for_inventory_without_locking_its_parent() {
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let claims = store.claim_delete(actor, true, &[stack.id]).await.unwrap();
    let container = Uuid::now_v7();
    sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stackid,state,updated) VALUES($1,0,$2,'image','web',$3,'[]',$4,'Running',0)")
        .bind(container).bind(format!("delete-{}", stack.id)).bind(claims[0].platform_id).bind(stack.id).execute(&pool).await.unwrap();
    let mut inventory = pool.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *inventory)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR NO KEY UPDATE")
        .bind(claims[0].platform_id)
        .fetch_one(&mut *inventory)
        .await
        .unwrap();
    // Deletion must wait before owning Stack: its FK cleanup needs the
    // existing container row that inventory is already updating.
    sqlx::query("UPDATE containers SET state='Exited' WHERE id=$1")
        .bind(container)
        .execute(&mut *inventory)
        .await
        .unwrap();
    let completion = store.complete_delete(actor, &claims);
    tokio::pin!(completion);
    tokio::select! {
        result = &mut completion => panic!("deletion bypassed inventory: {result:?}"),
        () = async {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))").bind(pid).fetch_one(&pool).await.unwrap();
                    if waiting { break; }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }).await.unwrap();
        } => {}
    }
    sqlx::query("SELECT id FROM stacks WHERE id=$1 FOR NO KEY UPDATE NOWAIT")
        .bind(stack.id)
        .fetch_one(&mut *inventory)
        .await
        .unwrap();
    inventory.commit().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), completion)
        .await
        .unwrap()
        .unwrap();
    let linked: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM containers WHERE stackid=$1)")
            .bind(stack.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!linked);
    assert!(matches!(
        store.get_authorized(actor, true, stack.id).await,
        Err(citadel_stacks::StackError::NotFound)
    ));
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn container_completion_locks_stack_before_release() {
    use citadel_adapters::persistence::postgres::platforms::containers::repository::PostgresContainerRepository;
    use citadel_platforms::containers::ContainerRepository;
    let (pool, _, _, stack) = concurrency_fixture().await;
    let store = PostgresContainerRepository::new(pool.clone());
    for abandon in [false, true] {
        let operation = Uuid::now_v7();
        sqlx::query(
            "UPDATE stacks SET containeroperationid=$2,controlstate='Processing' WHERE id=$1",
        )
        .bind(stack.id)
        .bind(operation)
        .execute(&pool)
        .await
        .unwrap();
        let mut request = pool.begin().await.unwrap();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *request)
            .await
            .unwrap();
        sqlx::query("SELECT id FROM stacks WHERE id=$1 FOR NO KEY UPDATE")
            .bind(stack.id)
            .fetch_one(&mut *request)
            .await
            .unwrap();
        let completion = if abandon {
            store.abandon(operation)
        } else {
            store.finish(operation)
        };
        tokio::pin!(completion);
        tokio::select! {
            result = &mut completion => panic!("completion bypassed Stack: {result:?}"),
            () = async {
                tokio::time::timeout(Duration::from_secs(5), async {
                    loop {
                        let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))")
                            .bind(pid).fetch_one(&pool).await.unwrap();
                        if waiting { break; }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }).await.unwrap();
            } => {}
        }
        // Completion must not own the child while waiting for its parent.
        sqlx::query("SELECT id FROM stackreleases WHERE stackid=$1 FOR NO KEY UPDATE NOWAIT")
            .bind(stack.id)
            .fetch_all(&mut *request)
            .await
            .unwrap();
        request.commit().await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), completion)
            .await
            .unwrap()
            .unwrap();
        let state: String = sqlx::query_scalar("SELECT controlstate FROM stacks WHERE id=$1")
            .bind(stack.id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(state, "Idle");
    }
    pool.close().await;
}

mod workload_health_fixture;
#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_health_uses_applied_definition_not_pending_edits_and_detects_missing_services() {
    use citadel_primitives::health::WorkloadHealthStatus as Health;
    let pool = workload_health_fixture::pool().await;
    let platform = workload_health_fixture::platform(&pool, false).await;
    let store = PostgresStackRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let stack = store
        .create(
            actor,
            true,
            &CreateStack {
                name: format!("health-{}", Uuid::now_v7()),
                platform_id: platform,
                description: None,
                stack_source: StackSource::WebEditor,
                spec: spec("nginx:alpine", None),
                drift_policy: None,
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let first = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let success = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![],
    };
    store
        .complete_apply(actor, &first, &success, &[], None, None)
        .await
        .unwrap();
    let container = workload_health_fixture::container(
        &pool,
        workload_health_fixture::Container {
            platform,
            docker_id: "web",
            node: None,
            owner: None,
            stack: Some(stack.id),
            service: Some("web"),
            result: "Healthy",
        },
    )
    .await;
    assert_eq!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Healthy
    );
    // Retain the applied snapshot exactly as an edit does, then change the draft topology.
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid) SELECT $2,stackid,platformid,status,version,spec,createdat,createdbyactorid FROM stackreleases WHERE id=$1")
        .bind(stack.current_stack_release_id).bind(Uuid::now_v7()).execute(&pool).await.unwrap();
    let mut pending = spec("nginx:alpine", None);
    if let StackSpec::WebEditor { compose_file, .. } = &mut pending {
        *compose_file = "services:\n  web: {image: nginx}\n  pending: {image: nginx}\n".into();
    }
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(stack.current_stack_release_id)
        .bind(pending.to_storage_value().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(r#"UPDATE containers SET ports='{"80/tcp":[{"hostPort":"8080"}],"443/tcp":[]}' WHERE id=$1"#)
        .bind(container).execute(&pool).await.unwrap();
    let read = store.get_authorized(actor, true, stack.id).await.unwrap();
    assert_eq!(read.probe_health.expected, Some(1));
    assert_eq!(read.published_ports.bindings.len(), 1);
    assert_eq!(read.published_ports.bindings[0].host_port, 8080);
    assert_eq!(
        read.published_ports.bindings[0].service.as_deref(),
        Some("web")
    );
    assert_eq!(read.probe_health.status, Health::Healthy);
    let second = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .expected,
        None
    );
    store
        .complete_apply(actor, &second, &success, &[], None, None)
        .await
        .unwrap();
    // Reconciliation marks the current release Degraded while a required service is missing.
    // An older Healthy snapshot must not become the health baseline again.
    sqlx::query("UPDATE stackreleases SET status='Degraded' WHERE id=$1")
        .bind(second.release_id)
        .execute(&pool)
        .await
        .unwrap();
    let read = store.get_authorized(actor, true, stack.id).await.unwrap();
    assert_eq!(read.probe_health.expected, Some(2));
    assert_eq!(read.probe_health.missing, Some(1));
    assert_eq!(read.probe_health.status, Health::Partial);
    // Editing a degraded release also cannot overwrite the retained definition.
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(second.release_id)
        .bind(spec("nginx:alpine", None).to_storage_value().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .expected,
        Some(2)
    );
    use citadel_primitives::health::HealthAttention;
    sqlx::query("UPDATE containers SET state='Exited',health=health || '{\"exitCode\":1,\"startedAt\":\"2020-01-01T00:00:00Z\"}'::jsonb WHERE id=$1")
        .bind(container).execute(&pool).await.unwrap();
    sqlx::query("UPDATE stackreleases SET status='Stopped' WHERE id=$1")
        .bind(second.release_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .attention
            .contains(&HealthAttention::UnexpectedExit)
    );
    let stops = store
        .claim_state(actor, true, &[stack.id], citadel_stacks::StackAction::Stop)
        .await
        .unwrap();
    store
        .complete_state(
            actor,
            &stops[0],
            StackReleaseStatus::Stopped,
            &["web".into()],
            citadel_stacks::StackStateOutcome::Completed,
        )
        .await
        .unwrap();
    let stopped = store.get_authorized(actor, true, stack.id).await.unwrap();
    assert!(
        !stopped
            .probe_health
            .attention
            .contains(&HealthAttention::UnexpectedExit)
    );
    assert_eq!(stopped.probe_health.expected, Some(2));
    assert_eq!(
        stopped.probe_health.missing,
        Some(1),
        "stopping the surviving container cannot hide a missing sibling"
    );
    sqlx::query("DELETE FROM containers WHERE id=$1")
        .bind(container)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .missing,
        Some(2)
    );
    let failed = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    store
        .fail_apply(actor, &failed, "fixture failure", false)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .expected,
        None
    );
    let recovered = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    store
        .complete_apply(actor, &recovered, &success, &[], None, None)
        .await
        .unwrap();
    let partial = store
        .claim_apply_versioned(
            actor,
            true,
            stack.id,
            None,
            None,
            citadel_stacks::StackApplyOptions {
                host_revision: None,
                git_inputs: None,
                image_observation: None,
                source_commit: None,
                caller: None,
                expected_version: None,
                service_names: vec!["web".into()],
            },
        )
        .await
        .unwrap();
    store
        .complete_apply(actor, &partial, &success, &[], None, None)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .expected,
        None,
        "service-scoped completion cannot establish the full applied definition"
    );
    assert!(
        store
            .get_authorized(ActorId::new(Uuid::nil()), false, stack.id)
            .await
            .is_err()
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_health_resolves_only_the_pinned_manager_daemon_scope() {
    use citadel_primitives::health::WorkloadHealthStatus as Health;
    let pool = workload_health_fixture::pool().await;
    let platform = workload_health_fixture::platform(&pool, true).await;
    let store = PostgresStackRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let stack = store
        .create(
            actor,
            true,
            &CreateStack {
                name: format!("manager-health-{}", Uuid::now_v7()),
                platform_id: platform,
                description: None,
                stack_source: StackSource::WebEditor,
                spec: spec("nginx:alpine", None),
                drift_policy: None,
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    sqlx::query("UPDATE stackreleases SET status='Healthy' WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
        .bind(stack.id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmserviceprojections(platformid,dockerserviceid,configids,desiredtaskcount,image,labels,mode,name,networkids,observedat,ports,runningtaskcount,secretids,stackid,updatestate,versionindex) VALUES($1,'service','[]',1,'nginx','{\"com.citadel.stack-service-count\":\"1\",\"com.citadel.release-id\":\"release\"}','replicated','web','[]',now(),'[]',1,'[]',$2,'',1)")
        .bind(platform).bind(stack.id).execute(&pool).await.unwrap();
    sqlx::query(r#"UPDATE swarmserviceprojections SET ownership='CitadelStack', ports='["8080:80/tcp","443/tcp"]' WHERE platformid=$1 AND stackid=$2"#)
        .bind(platform).bind(stack.id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmtaskprojections(platformid,dockertaskid,desiredstate,dockercontainerid,dockernodeid,dockerserviceid,image,name,nodehostname,observedat,ports,servicename,slot,state,versionindex,dockercreatedat) VALUES($1,'current','running','same-id','manager','service','nginx','','manager',now(),'[]','web',1,'running',2,now())")
        .bind(platform).execute(&pool).await.unwrap();
    let container = workload_health_fixture::container(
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
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Unknown
    );
    sqlx::query("UPDATE platforms SET platformdescriptor=(platformdescriptor::jsonb || '{\"nodeID\":\"manager\"}'::jsonb)::json WHERE id=$1")
        .bind(platform).execute(&pool).await.unwrap();
    workload_health_fixture::check_swarm_member_scope(&pool, platform, || async {
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .resource
            .probe_health
    })
    .await;
    let read = store.get_authorized(actor, true, stack.id).await.unwrap();
    assert_eq!(read.published_ports.bindings.len(), 1);
    assert_eq!(read.published_ports.bindings[0].host_port, 8080);
    assert_eq!(
        read.published_ports.bindings[0].service.as_deref(),
        Some("web")
    );
    assert_eq!(read.probe_health.status, Health::Healthy);
    assert_eq!(read.probe_health.members[0].container_id, Some(container));
    assert_eq!(read.probe_health.members[0].name, "same-id");
    assert_eq!(
        read.probe_health.members[0].node_id.as_deref(),
        Some("manager")
    );
    sqlx::query("UPDATE platforms SET platformdescriptor=(platformdescriptor::jsonb || '{\"nodeID\":\"other-manager\"}'::jsonb)::json WHERE id=$1")
        .bind(platform).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Unknown
    );
}

async fn verify_team_access(pool: &sqlx::PgPool, store: &PostgresStackRepository, stack: Uuid) {
    let member = ActorId::new(Uuid::now_v7());
    let team = Uuid::now_v7();
    let team_actor = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,type) VALUES($1,'User'),($2,'Team')")
        .bind(member.value())
        .bind(team_actor)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO teams(id,actorid,name) VALUES($1,$2,$3)")
        .bind(team)
        .bind(team_actor)
        .bind(format!("stack-reader-{team}"))
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorteammemberships(teamid,memberactorid) VALUES($1,$2)")
        .bind(team)
        .bind(member.value())
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,1,$3,$4,$5)")
        .bind(Uuid::now_v7()).bind(team_actor).bind(stack)
        .bind(citadel_primitives::ResourceType::Stack as i32)
        .bind(citadel_primitives::SpecificPermission::Releases as i32)
        .execute(pool).await.unwrap();

    for (member_enabled, team_enabled) in [(true, true), (false, true), (true, false)] {
        sqlx::query(
            "UPDATE actors SET isenabled=CASE WHEN id=$1 THEN $3 ELSE $4 END WHERE id IN ($1,$2)",
        )
        .bind(member.value())
        .bind(team_actor)
        .bind(member_enabled)
        .bind(team_enabled)
        .execute(pool)
        .await
        .unwrap();
        let detail = store.get_authorized(member, false, stack).await;
        let releases = store.releases(member, false, stack).await;
        if member_enabled && team_enabled {
            assert_eq!(detail.unwrap().id, stack);
            releases.unwrap();
        } else {
            assert!(matches!(detail, Err(citadel_stacks::StackError::NotFound)));
            assert!(matches!(
                releases,
                Err(citadel_stacks::StackError::Forbidden)
            ));
        }
    }
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn grouped_drift_discards_successful_reply_from_replaced_edge_session() {
    use citadel_adapters::connectors::edge::{EdgeRegistry, EdgeTarget};
    use citadel_contracts::citadel::containers::v1::ListContainersResponse;
    use prost::Message;

    let (pool, _, _, stack) = concurrency_fixture().await;
    let platform = stack.platform_id.unwrap();
    sqlx::query("UPDATE platforms SET connectortype='EdgeAgent' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let registry = EdgeRegistry::default();
    let agent = Uuid::now_v7();
    let target = EdgeTarget::platform(platform);
    let (session, mut requests) = registry.register(target.clone(), agent).unwrap();
    let docker = DockerClient::new("/unused-fixture.sock", Duration::from_secs(1)).unwrap();
    let runtime = StackRuntimeRouter::new(pool.clone(), docker, None).with_edge(registry.clone());
    let projects = ["a".into(), "b".into()].into();
    let cancel = CancellationToken::new();
    for replace in [false, true] {
        let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                runtime.compose_snapshots(platform, &projects, &cancel),
                async {
                    let request = requests.recv().await.unwrap();
                    let id = Uuid::parse_str(&request.command_id).unwrap();
                    let mut guard = pool.begin().await.unwrap();
                    sqlx::query("LOCK TABLE platforms IN ACCESS EXCLUSIVE MODE")
                        .execute(&mut *guard).await.unwrap();
                    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                        .fetch_one(&mut *guard).await.unwrap();
                    session.output(id, ListContainersResponse::default().encode_to_vec());
                    session.complete(id, true);
                    // Hold Core's post-read route lookup so even a fully consumed,
                    // successful RPC cannot authorize reuse after a session handover.
                    if replace {
                        loop {
                            let blocked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))")
                                .bind(pid).fetch_one(&pool).await.unwrap();
                            if blocked { break; }
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        registry.register(target.clone(),agent).unwrap();
                    }
                    guard.commit().await.unwrap();
                }
            )
        })
        .await
        .unwrap();
        assert_eq!(result.unwrap().is_none(), replace);
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_checks_each_container_before_edge_restart() {
    use citadel_adapters::connectors::edge::{EdgeRegistry, EdgeTarget};
    use citadel_contracts::citadel::{
        containers::v1::{
            CheckAdmissionRequest, CheckAdmissionResponse, ContainerAdmissionDecision, ContainerIds,
        },
        edge::v1::{EdgeCommandKind, core_envelope},
    };
    use citadel_stacks::{StackAction, StackError, StackStateClaim};
    use prost::Message;
    let (pool, _store, actor, stack) = concurrency_fixture().await;
    let platform = stack.platform_id.unwrap();
    sqlx::query("UPDATE platforms SET connectortype='EdgeAgent' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let project = citadel_stacks::normalize_project_name(&stack.name, stack.id);
    for id in ["first-service", "sibling"] {
        sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stackid,stack,state,updated) VALUES($1,0,$2,'image',$2,$3,'[]',$4,$5,'Running',0)")
            .bind(Uuid::now_v7()).bind(id).bind(platform).bind(stack.id).bind(&project)
            .execute(&pool).await.unwrap();
    }
    let edge = EdgeRegistry::default();
    let (session, mut commands) = edge
        .register(EdgeTarget::platform(platform), Uuid::now_v7())
        .unwrap();
    let docker = DockerClient::new("/unused", Duration::from_secs(2)).unwrap();
    let runtime = StackRuntimeRouter::new(pool.clone(), docker, None).with_edge(edge);
    let cancel = CancellationToken::new();
    let operation = Uuid::now_v7();
    let claim = StackStateClaim {
        operation_id: Some(operation),
        stack_id: stack.id,
        release_id: stack.current_stack_release_id,
        platform_id: platform,
        name: stack.name.clone(),
        project_name: project,
        platform_type: citadel_platforms::PlatformKind::Docker,
        previous_status: StackReleaseStatus::Healthy,
        actor_id: actor.value(),
        action: Some(StackAction::Restart),
    };
    let command = async {
        let prepared = runtime
            .prepare_state(&claim, StackAction::Restart, operation, &cancel)
            .await
            .unwrap();
        runtime
            .change_state(
                platform,
                &prepared,
                StackAction::Restart,
                tokio::time::Instant::now() + Duration::from_secs(5),
                &cancel,
            )
            .await
            .unwrap();
    };
    let peer = async {
        let envelope = commands.recv().await.unwrap();
        let core_envelope::Body::Command(command) = envelope.body.unwrap() else {
            panic!("expected admission")
        };
        assert_eq!(
            command.kind,
            EdgeCommandKind::ContainerCheckAdmission as i32
        );
        let request = CheckAdmissionRequest::decode(command.payload.as_slice()).unwrap();
        assert_eq!(request.targets.len(), 2);
        let id = Uuid::parse_str(&envelope.command_id).unwrap();
        session.output(
            id,
            CheckAdmissionResponse {
                decisions: request
                    .targets
                    .into_iter()
                    .map(|target| ContainerAdmissionDecision {
                        id: target.id,
                        ..Default::default()
                    })
                    .collect(),
            }
            .encode_to_vec(),
        );
        session.complete(id, true);
        let envelope = commands.recv().await.unwrap();
        let core_envelope::Body::Command(command) = envelope.body.unwrap() else {
            panic!("expected restart")
        };
        assert_eq!(command.kind, EdgeCommandKind::ContainerRestart as i32);
        let request = ContainerIds::decode(command.payload.as_slice()).unwrap();
        assert_eq!(request.ids, ["first-service", "sibling"]);
        session.complete(Uuid::parse_str(&envelope.command_id).unwrap(), true);
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(command, peer)
    })
    .await
    .unwrap();
    let prepared = citadel_stacks::PreparedStackState {
        ids: vec!["first-service".into(), "sibling".into()],
        ..Default::default()
    };
    for code in ["failed_precondition", "aborted", "unavailable"] {
        let reply = async {
            let frame = commands.recv().await.unwrap();
            session.fail(Uuid::parse_str(&frame.command_id).unwrap(), code);
        };
        let (result, ()) = tokio::join!(
            runtime.change_state(
                platform,
                &prepared,
                StackAction::Restart,
                tokio::time::Instant::now() + Duration::from_secs(5),
                &cancel
            ),
            reply
        );
        assert!(matches!(
            (code, result),
            ("failed_precondition", Err(StackError::PartialState(_)))
                | ("aborted", Err(StackError::RuntimeRejected(_)))
                | ("unavailable", Err(StackError::Runtime(_)))
        ));
    }
    for mode in ["Disabled", "Evaluate"] {
        sqlx::query("UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{mode}',to_jsonb($2::text)) WHERE id=$1")
            .bind(platform).bind(mode).execute(&pool).await.unwrap();
        let reply = async {
            let envelope = commands.recv().await.unwrap();
            let core_envelope::Body::Command(command) = envelope.body.unwrap() else {
                panic!("expected admission")
            };
            let request = CheckAdmissionRequest::decode(command.payload.as_slice()).unwrap();
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            session.output(
                id,
                CheckAdmissionResponse {
                    decisions: request
                        .targets
                        .into_iter()
                        .map(|target| ContainerAdmissionDecision {
                            id: target.id,
                            denial: Some("Attaching this volume requires Volume Download.".into()),
                            authorization_denied: true,
                            ..Default::default()
                        })
                        .collect(),
                }
                .encode_to_vec(),
            );
            session.complete(id, true);
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                runtime.prepare_state(&claim, StackAction::Restart, operation, &cancel),
                reply
            )
        })
        .await
        .unwrap();
        assert!(
            matches!(result, Err(citadel_stacks::StackError::RuntimeRejected(message)) if message.contains("Volume Download"))
        );
        let assessments: i64 =
            sqlx::query_scalar("SELECT count(*) FROM workloadassessments WHERE stackid=$1")
                .bind(stack.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(assessments, 0);
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn local_stack_lifecycle_uses_its_budget_and_reports_partial_execution() {
    use axum::{
        Router,
        routing::{get, post},
    };
    use citadel_docker::client::DockerEndpoint;
    use citadel_stacks::{PreparedStackState, StackAction, StackError};
    use std::sync::{Arc, Mutex};
    let (pool, _store, _actor, stack) = concurrency_fixture().await;
    let platform = stack.platform_id.unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = calls.clone();
    let app = Router::new()
        .route(
            "/version",
            get(|| async { axum::Json(json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})) }),
        )
        .route(
            "/v1.49/containers/{id}/{action}",
            post(
                move |axum::extract::Path((id, action)): axum::extract::Path<(String, String)>| {
                    let recorded = recorded.clone();
                    async move {
                        if id == "missing" {
                            return axum::http::StatusCode::NOT_FOUND;
                        }
                        recorded.lock().unwrap().push((id, action));
                        tokio::time::sleep(Duration::from_millis(350)).await;
                        axum::http::StatusCode::NO_CONTENT
                    }
                },
            ),
        );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let daemon = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    let docker = DockerClient::with_endpoint(
        DockerEndpoint::Tcp(format!("http://{address}").parse().unwrap()),
        Duration::from_millis(200),
        "/host",
    )
    .unwrap();
    let runtime = StackRuntimeRouter::new(pool.clone(), docker, None);
    let cancel = CancellationToken::new();
    let mut prepared = PreparedStackState {
        ids: vec!["compliant".into()],
        ..Default::default()
    };
    runtime
        .change_state(
            platform,
            &prepared,
            StackAction::Stop,
            tokio::time::Instant::now() + Duration::from_secs(3),
            &cancel,
        )
        .await
        .unwrap();
    prepared.ids.push("missing".into());
    let error = runtime
        .change_state(
            platform,
            &prepared,
            StackAction::Restart,
            tokio::time::Instant::now() + Duration::from_secs(3),
            &cancel,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, StackError::PartialState(message) if message.contains("1 of 2")));
    assert_eq!(
        *calls.lock().unwrap(),
        [
            ("compliant".into(), "stop".into()),
            ("compliant".into(), "restart".into())
        ]
    );
    daemon.abort();
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn moving_a_stack_resets_overrides_once_even_when_moved_back() {
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let original = stack.platform_id.unwrap();
    let destination = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) SELECT $1,$2,connectortype,cpucount,imagecount,memtotal,$2,networkcount,platformdescriptor,status,volumecount FROM platforms WHERE id=$3")
        .bind(destination).bind(destination.to_string()).bind(original).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO workloadsecurityoverrides(id,stackid,platformid,settings) VALUES($1,$1,$2,$3)",
    )
    .bind(stack.id)
    .bind(original)
    .bind(json!({"protections":{"NonRoot":"On"}}))
    .execute(&pool)
    .await
    .unwrap();
    let editor = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(editor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(gen_random_uuid(),$1,4,$2,2,$5),(gen_random_uuid(),$1,1,$3,0,0),(gen_random_uuid(),$1,1,$4,0,0)")
        .bind(editor.value()).bind(stack.id).bind(original).bind(destination)
        .bind(citadel_primitives::SpecificPermission::Apply as i32).execute(&pool).await.unwrap();
    let delegate = citadel_stacks::StackCaller::SecurityDelegate(editor);
    let definition = spec("nginx:alpine", None);
    let move_to = async |platform, caller, version| {
        store
            .update(
                caller,
                false,
                stack.id,
                version,
                &UpdateStack {
                    name: None,
                    description: None,
                    platform_id: Some(platform),
                    stack_source: None,
                    spec: None,
                    drift_policy: None,
                    row_version: Some(version),
                },
                &definition,
            )
            .await
    };
    let release = Uuid::now_v7();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid)
        SELECT $1,$2,$3,'Healthy','v0',spec,now(),$4 FROM stackreleases WHERE stackid=$2")
        .bind(release).bind(stack.id).bind(destination).bind(actor.value()).execute(&pool).await.unwrap();
    let rollback = || {
        store.claim_apply_versioned(
            editor,
            false,
            stack.id,
            Some(release),
            None,
            citadel_stacks::StackApplyOptions {
                caller: Some(delegate),
                ..Default::default()
            },
        )
    };
    assert!(matches!(
        move_to(destination, delegate, stack.row_version).await,
        Err(citadel_stacks::StackError::Forbidden)
    ));
    assert!(matches!(
        rollback().await,
        Err(citadel_stacks::StackError::Forbidden)
    ));
    sqlx::query("UPDATE resourceaccesses SET permissionlevel=2,specificpermissions=$3 WHERE actorid=$1 AND resourceid=$2")
        .bind(editor.value()).bind(original).bind(citadel_primitives::SpecificPermission::ManagePlatformSecurity as i32)
        .execute(&pool).await.unwrap();
    // A grant without licensed delegation still cannot clear the override.
    assert!(matches!(
        move_to(destination, editor.into(), stack.row_version).await,
        Err(citadel_stacks::StackError::Forbidden)
    ));
    let applying = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO deployments(id,name,platformid,spec,status,controlstate,createdbyactorid)
        VALUES($1,$2,$3,'{}','Applying','Processing',$4)",
    )
    .bind(applying)
    .bind(applying.to_string())
    .bind(original)
    .bind(actor.value())
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        move_to(destination, delegate, stack.row_version).await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    assert!(matches!(
        rollback().await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    let current = store.get_authorized(actor, true, stack.id).await.unwrap();
    assert_eq!(
        (current.platform_id, current.row_version),
        (Some(original), stack.row_version)
    );
    let before: (i64,serde_json::Value,i64) = sqlx::query_as("SELECT policyrevision,settings,
        (SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='StackSecurityOverridesChanged')
        FROM platforms JOIN workloadsecurityoverrides o ON o.platformid=platforms.id WHERE o.stackid=$1")
        .bind(stack.id).fetch_one(&pool).await.unwrap();
    assert_eq!(before, (0, json!({"protections":{"NonRoot":"On"}}), 0));
    sqlx::query("UPDATE deployments SET controlstate='Idle',status='Healthy' WHERE id=$1")
        .bind(applying)
        .execute(&pool)
        .await
        .unwrap();
    // Only the first move resets settings. The return move needs Stack access alone.
    for (platform, caller) in [(destination, delegate), (original, editor.into())] {
        let current = store.get_authorized(actor, true, stack.id).await.unwrap();
        move_to(platform, caller, current.row_version)
            .await
            .unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM workloadsecurityoverrides WHERE id=$1")
                .bind(stack.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 0);
    }
    let reasons:Vec<String>=sqlx::query_scalar("SELECT info::jsonb->>'reason' FROM activityevents WHERE resourceid=$1 AND eventtype='StackSecurityOverridesChanged'").bind(stack.id).fetch_all(&pool).await.unwrap();
    assert_eq!(reasons, [format!("Moved to Platform {destination}.")]);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn bulk_state_locks_platforms_in_id_order_before_stacks() {
    let (pool, store, actor, first) = concurrency_fixture().await;
    let (_, _, _, second) = concurrency_fixture().await;
    let mut ids = [first.id, second.id];
    ids.sort_unstable();
    let mut platforms = [first.platform_id.unwrap(), second.platform_id.unwrap()];
    platforms.sort_unstable();
    let [low, high] = platforms;
    // The first Stack by ID belongs to the last Platform by ID.
    sqlx::query("UPDATE stackreleases SET platformid=CASE WHEN stackid=$1 THEN $2 ELSE $3 END WHERE stackid=ANY($4)")
        .bind(ids[0]).bind(high).bind(low).bind(ids.as_slice()).execute(&pool).await.unwrap();

    let mut moving = pool.begin().await.unwrap();
    let pid: i32 =
        sqlx::query_scalar("SELECT pg_backend_pid() FROM platforms WHERE id=$1 FOR NO KEY UPDATE")
            .bind(low)
            .fetch_one(&mut *moving)
            .await
            .unwrap();
    let finish_move = async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))")
                .bind(pid).fetch_one(&pool).await.unwrap() {
                tokio::task::yield_now().await;
            }
        }).await.expect("bulk Start should wait on the first Platform");
        sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR NO KEY UPDATE NOWAIT")
            .bind(high)
            .execute(&mut *moving)
            .await
            .expect("the move must be able to lock the second Platform");
        sqlx::query("SELECT id FROM stacks WHERE id=ANY($1) FOR NO KEY UPDATE NOWAIT")
            .bind(ids.as_slice())
            .execute(&mut *moving)
            .await
            .expect("bulk Start must not hold any Stack yet");
        moving.commit().await.unwrap();
    };
    let start = store.claim_state(actor, true, &ids, citadel_stacks::StackAction::Start);
    let ((), claims) = tokio::join!(finish_move, start);
    let claims = claims.unwrap();
    assert_eq!(claims.len(), 2);
    assert_eq!(claims[0].platform_id, high);
    assert_eq!(claims[1].platform_id, low);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn platform_security_writers_allow_an_edit_to_finish_its_foreign_key_check() {
    use citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity;
    use citadel_platforms::security::{
        PlatformSecurityRepository, Protection, RuleOverride, WorkloadOverrides, WorkloadTarget,
    };
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let platform = stack.platform_id.unwrap();
    let destination = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) SELECT $1,$2,connectortype,cpucount,imagecount,memtotal,$2,networkcount,platformdescriptor,status,volumecount FROM platforms WHERE id=$3")
        .bind(destination).bind(destination.to_string()).bind(platform).execute(&pool).await.unwrap();
    let deployment = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,$2,$3,'{}','Healthy',$4)")
        .bind(deployment).bind(deployment.to_string()).bind(platform).bind(actor.value()).execute(&pool).await.unwrap();

    let finish_edit = async |mut edit: sqlx::Transaction<'_, sqlx::Postgres>| {
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *edit)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))")
                .bind(pid).fetch_one(&pool).await.unwrap() {
                tokio::task::yield_now().await;
            }
        }).await.expect("writer should be waiting for the workload row");
        sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR KEY SHARE NOWAIT")
            .bind(platform)
            .execute(&mut *edit)
            .await
            .expect("activity and configuration foreign keys must remain available");
        edit.commit().await.unwrap();
    };

    let mut edit = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM deployments WHERE id=$1 FOR NO KEY UPDATE")
        .bind(deployment)
        .execute(&mut *edit)
        .await
        .unwrap();
    let security = PostgresPlatformSecurity(pool.clone());
    let write = security.replace_overrides(
        WorkloadTarget {
            platform,
            kind: citadel_primitives::ResourceType::Deployment,
            id: deployment,
        },
        actor.value(),
        0,
        WorkloadOverrides {
            protections: [(Protection::NonRoot, RuleOverride::On)].into(),
            ..Default::default()
        },
        String::new(),
        true,
    );
    let ((), result) = tokio::join!(finish_edit(edit), write);
    assert!(result.unwrap());

    let mut edit = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM stacks WHERE id=$1 FOR NO KEY UPDATE")
        .bind(stack.id)
        .execute(&mut *edit)
        .await
        .unwrap();
    let patch = UpdateStack {
        platform_id: Some(destination),
        name: None,
        description: None,
        stack_source: None,
        spec: None,
        drift_policy: None,
        row_version: Some(stack.row_version),
    };
    let write = store.update(
        actor.into(),
        true,
        stack.id,
        stack.row_version,
        &patch,
        stack.spec.as_ref().unwrap(),
    );
    let ((), result) = tokio::join!(finish_edit(edit), write);
    assert_eq!(result.unwrap().platform_id, Some(destination));
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_file_revisions_are_private_and_owner_scoped() {
    use citadel_stacks::files::{FileKind, FileRequest, StackFile};
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'unix:///run/files.sock','Local',1,0,1048576,$2,0,'{"$type":"Docker"}'::json,'Online',0)"#)
 .bind(id).bind(format!("files-{id}")).execute(&pool).await.unwrap();
    let store = protected_store(&pool);
    let mut input = CreateStack {
        name: format!("web-{id}"),
        platform_id: id,
        description: None,
        stack_source: StackSource::WebEditor,
        spec: spec("nginx", None),
        drift_policy: None,
        tag_ids: vec![],
        duplicate_source: None,
    };
    let healthy = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![],
    };
    let swarm = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'unix:///run/swarm-files.sock','Local',1,0,1048576,$2,0,'{"$type":"DockerSwarm","controlAvailable":true}'::json,'Online',0)"#)
        .bind(swarm).bind(format!("files-{swarm}")).execute(&pool).await.unwrap();
    for (platform, outcome, scoped) in [
        (id, "success", true),
        (id, "failed", true),
        (id, "rejected", true),
        (id, "expired", true),
        (id, "failed", false),
        (id, "rejected", false),
        (id, "expired", false),
        (swarm, "failed", false),
        (swarm, "rejected", false),
        (swarm, "expired", false),
    ] {
        let mut mixed_input = input.clone();
        mixed_input.platform_id = platform;
        mixed_input.name = format!("mixed-{outcome}-{scoped}-{platform}");
        let mut mixed = store.create(actor, true, &mixed_input).await.unwrap();
        let claim = store
            .claim_apply(actor, true, mixed.id, None, None)
            .await
            .unwrap();
        store
            .complete_apply(actor, &claim, &healthy, &[], None, None)
            .await
            .unwrap();
        for step in 0..4 {
            mixed = store.get_authorized(actor, true, mixed.id).await.unwrap();
            let mut next = mixed.spec.clone().unwrap();
            let mut files = vec![];
            if let StackSpec::WebEditor { compose_file, .. } = &mut next {
                *compose_file =
                    "services:\n  worker:\n    image: nginx\n  web:\n    image: nginx\n".into();
                if step < 3 {
                    compose_file.push_str("    env_file: app.env\n");
                    files.push(StackFile {
                        kind: FileKind::Environment,
                        path: "app.env".into(),
                        project: false,
                        revision: None,
                        bindings: None,
                        content: Some(format!("MODE={step}")),
                    });
                }
            }
            next.common_mut().files = Some(files);
            let patch = UpdateStack {
                name: None,
                platform_id: None,
                description: None,
                stack_source: None,
                spec: None,
                drift_policy: None,
                row_version: Some(mixed.row_version),
            };
            let saved = store
                .update(
                    actor.into(),
                    true,
                    mixed.id,
                    mixed.row_version,
                    &patch,
                    &next,
                )
                .await
                .unwrap();
            assert_eq!(
                saved.files_pending,
                step < 3 || outcome != "rejected",
                "{outcome}, step {step}"
            );
            if saved.files_pending {
                assert!(saved.has_pending_desired_changes);
            }
            if step == 2 {
                // Displaced drafts are still collected. Creation, Apply and
                // each of the three saves own separate encrypted activity records.
                let counts: (i64, i64) = sqlx::query_as(
                    "SELECT count(*) FILTER (WHERE a.id IS NULL), count(a.id)
                     FROM stackfilerevisions r LEFT JOIN activityevents a
                     ON a.resourceid=r.stackid AND a.id=r.id WHERE r.stackid=$1",
                )
                .bind(mixed.id)
                .fetch_one(&pool)
                .await
                .unwrap();
                assert_eq!(counts, (1, 5));
                let options = citadel_stacks::StackApplyOptions {
                    service_names: if scoped {
                        vec!["web".into(), "worker".into()]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                };
                let claim = store
                    .claim_apply_versioned(actor, true, mixed.id, None, None, options)
                    .await
                    .unwrap();
                match outcome {
                    "failed" => {
                        store
                            .fail_apply(actor, &claim, "worker failed after web", false)
                            .await
                    }
                    "rejected" => store.reject_apply(actor, &claim, "preflight failed").await,
                    "expired" => store.expire_apply(actor, &claim, "lost contact").await,
                    _ => {
                        store
                            .complete_apply(actor, &claim, &healthy, &[], None, None)
                            .await
                    }
                }
                .unwrap();
            }
        }
        let claim = store
            .claim_apply(actor, true, mixed.id, None, None)
            .await
            .unwrap();
        store
            .complete_apply(actor, &claim, &healthy, &[], None, None)
            .await
            .unwrap();
        assert!(
            !store
                .get_authorized(actor, true, mixed.id)
                .await
                .unwrap()
                .files_pending
        );
    }
    let binding_id = Uuid::now_v7();
    let name = format!("FILE_{}", id.simple());
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,value) VALUES($1,'Variable',$2,'Global','sample')")
        .bind(binding_id).bind(&name).execute(&pool).await.unwrap();
    let template = format!("# test\r\nTOKEN=sentinel\r\nKEY=${{{name}}}\r\n");
    let text = template.as_str();
    let link = citadel_primitives::file_binding::FileBinding {
        binding_id,
        name,
        scope: "Global".into(),
        kind: "Variable".into(),
        secret_ref: None,
        destinations: vec![],
    };
    input.spec.common_mut().files = Some(vec![StackFile {
        bindings: Some(vec![link.clone()]),
        path: ".env".into(),
        kind: FileKind::Environment,
        project: true,
        revision: None,
        content: Some(text.into()),
    }]);
    let created = store.create(actor, true, &input).await.unwrap();
    assert!(created.files_pending);
    let meta = store
        .files(actor, true, created.id, FileRequest::Metadata)
        .await
        .unwrap();
    assert!(meta[0].content.is_none());
    assert!(meta[0].bindings.is_none());
    store
        .files(
            actor,
            true,
            created.id,
            FileRequest::Download(meta[0].revision.unwrap()),
        )
        .await
        .unwrap();
    let audit: Vec<(String, Vec<String>)> =
        sqlx::query_as("SELECT action,paths FROM stackfileaudit WHERE stackid=$1 ORDER BY action")
            .bind(created.id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        audit,
        vec![
            ("Download".into(), vec![".env".into()]),
            ("Save".into(), vec![".env".into()])
        ]
    );
    assert!(
        !created
            .spec
            .as_ref()
            .unwrap()
            .to_storage_value()
            .unwrap()
            .to_string()
            .contains(".env")
    );
    let encrypted: String =
        sqlx::query_scalar("SELECT encryptedcontent FROM stackfilerevisions WHERE stackid=$1")
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!encrypted.contains("sentinel"));
    assert_eq!(
        store
            .files(
                actor,
                true,
                created.id,
                FileRequest::Reveal(meta[0].revision.unwrap())
            )
            .await
            .unwrap()[0]
            .content
            .as_deref(),
        Some(text)
    );
    // Workload Write alone permits editing ordinary configuration but
    // must not expose, remove or replace private environment files.
    let writer = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(writer.value())
        .execute(&pool)
        .await
        .unwrap();
    for (resource, kind) in [
        (created.id, citadel_primitives::ResourceType::Stack),
        (id, citadel_primitives::ResourceType::Platform),
    ] {
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,2,$3,$4,0)")
            .bind(Uuid::now_v7()).bind(writer.value()).bind(resource).bind(kind as i32)
            .execute(&pool).await.unwrap();
    }
    assert!(
        store
            .files(writer, false, created.id, FileRequest::Metadata)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .files(
                writer,
                false,
                created.id,
                FileRequest::Reveal(meta[0].revision.unwrap())
            )
            .await
            .is_err()
    );
    let mut next = created.spec.clone().unwrap();
    next.common_mut().files = Some(vec![StackFile {
        bindings: None,
        path: "Caddyfile".into(),
        kind: FileKind::Config,
        project: false,
        revision: None,
        content: Some(":80".into()),
    }]);
    let patch = UpdateStack {
        name: None,
        platform_id: None,
        description: None,
        stack_source: None,
        spec: None,
        drift_policy: None,
        row_version: Some(created.row_version),
    };
    // Exactly 4 MiB of new data would overflow the limit once the
    // retained private revision is included. Reject it before writing.
    let mut oversized = next.clone();
    oversized.common_mut().files = Some(
        (0..16)
            .map(|i| StackFile {
                bindings: None,
                path: format!("config-{i}"),
                kind: FileKind::Config,
                project: false,
                revision: None,
                content: Some("x".repeat(256 * 1024)),
            })
            .collect(),
    );
    assert!(matches!(
        store.update(writer.into(), false, created.id, created.row_version, &patch, &oversized).await,
        Err(citadel_stacks::StackError::Validation(message)) if message.contains("4 MiB")
    ));
    store
        .update(
            writer.into(),
            false,
            created.id,
            created.row_version,
            &patch,
            &next,
        )
        .await
        .unwrap();
    let visible = store
        .files(writer, false, created.id, FileRequest::Metadata)
        .await
        .unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].path, "Caddyfile");
    let all = store
        .files(actor, true, created.id, FileRequest::Metadata)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.contains(&meta[0]));
    let revealed = store
        .files(
            actor,
            true,
            created.id,
            FileRequest::Reveal(meta[0].revision.unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(
        revealed[0].bindings.as_deref(),
        Some(std::slice::from_ref(&link))
    );
    sqlx::query(
        "UPDATE resourceaccesses SET specificpermissions=$3 WHERE actorid=$1 AND resourceid=$2",
    )
    .bind(writer.value())
    .bind(created.id)
    .bind(citadel_primitives::SpecificPermission::ResourceBindings as i32)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store
            .files(writer, false, created.id, FileRequest::Metadata)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(
        store
            .files(
                writer,
                false,
                created.id,
                FileRequest::Reveal(meta[0].revision.unwrap())
            )
            .await
            .is_err()
    );
    let healthy = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![],
    };
    for full in [false, true] {
        let options = citadel_stacks::StackApplyOptions {
            service_names: if full { vec![] } else { vec!["web".to_owned()] },
            ..Default::default()
        };
        let claim = store
            .claim_apply_versioned(actor, true, created.id, None, None, options)
            .await
            .unwrap();
        let private = claim
            .spec
            .common()
            .files
            .as_ref()
            .unwrap()
            .iter()
            .find(|f| f.kind == FileKind::Environment)
            .unwrap();
        assert_eq!(private.content.as_deref(), Some(text));
        assert_eq!(
            private.bindings.as_deref(),
            Some(std::slice::from_ref(&link))
        );
        store
            .complete_apply(actor, &claim, &healthy, &[], None, None)
            .await
            .unwrap();
        assert_eq!(
            store
                .get_authorized(actor, true, created.id)
                .await
                .unwrap()
                .files_pending,
            !full
        );
    }
    // A source-only edit must produce a new file revision. Rolling back must
    // recover the reviewed link even if the native text has not changed.
    let current = store.get_authorized(actor, true, created.id).await.unwrap();
    let mut native = current.spec.clone().unwrap();
    let mut edited = all.clone();
    edited
        .iter_mut()
        .find(|f| f.kind == FileKind::Environment)
        .unwrap()
        .bindings = Some(vec![]);
    native.common_mut().files = Some(edited);
    store
        .update(
            actor.into(),
            true,
            created.id,
            current.row_version,
            &UpdateStack {
                row_version: Some(current.row_version),
                ..patch
            },
            &native,
        )
        .await
        .unwrap();
    let claim = store
        .claim_apply(actor, true, created.id, None, None)
        .await
        .unwrap();
    let unlinked = claim
        .spec
        .common()
        .files
        .as_ref()
        .unwrap()
        .iter()
        .find(|f| f.kind == FileKind::Environment)
        .unwrap();
    assert!(unlinked.bindings.is_none());
    assert_eq!(unlinked.content.as_deref(), Some(text));
    assert_ne!(unlinked.revision, meta[0].revision);
    store
        .complete_apply(actor, &claim, &healthy, &[], None, None)
        .await
        .unwrap();
    let previous = store
        .releases(actor, true, created.id)
        .await
        .unwrap()
        .into_iter()
        .find(|r| {
            r.spec.common().file_set_id == current.spec.as_ref().unwrap().common().file_set_id
        })
        .unwrap();
    let rollback = store
        .claim_apply(actor, true, created.id, Some(previous.id), None)
        .await
        .unwrap();
    let restored = rollback
        .spec
        .common()
        .files
        .as_ref()
        .unwrap()
        .iter()
        .find(|f| f.kind == FileKind::Environment)
        .unwrap();
    assert_eq!(restored.revision, meta[0].revision);
    assert_eq!(
        restored.bindings.as_deref(),
        Some(std::slice::from_ref(&link))
    );
    store
        .complete_apply(actor, &rollback, &healthy, &[], None, None)
        .await
        .unwrap();
    check_private_file_rotation(&pool, created.id).await;
    input.spec.common_mut().files = Some(meta);
    input.name = format!("copy-{id}");
    assert!(store.create(actor, true, &input).await.is_err());
}

async fn check_private_file_rotation(pool: &sqlx::PgPool, stack: Uuid) {
    use citadel_adapters::persistence::postgres::{
        discovery::lookup::PostgresLookupStore, stacks::bindings::PostgresStackBindingResolver,
    };
    use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
    use citadel_discovery::{
        LookupCaller, LookupQuery, LookupReader, LookupResourceType, LookupResult,
    };
    use citadel_stacks::StackBindingResolverPort;
    let id = Uuid::now_v7();
    let protector = std::sync::Arc::new(AesGcmSecretProtector::new(&[17; 32]).unwrap());
    let resolver = PostgresStackBindingResolver::new(pool.clone(), protector.clone()).unwrap();
    sqlx::query("INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,'stack-private-test','InternalEncrypted')").bind(id).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Stack',$2)")
        .bind(id)
        .bind(stack)
        .execute(pool)
        .await
        .unwrap();
    let password = format!("PASSWORD_{}", stack.simple());
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,resourceid,scope,secretdeliverymode,secretid) VALUES($1,'Secret',$4,$2,'Stack','EnvironmentVariable',$3)").bind(Uuid::now_v7()).bind(stack).bind(id).bind(&password).execute(pool).await.unwrap();
    let store = PostgresLookupStore::new(pool.clone());
    let caller = LookupCaller {
        actor_id: ActorId::new(SYSTEM_ACTOR_ID),
        user_id: Uuid::nil(),
        administrator: true,
        service_accounts_enabled: false,
    };
    let req = LookupQuery {
        source: Some(LookupResourceType::Stack),
        source_id: Some(stack),
        target: LookupResourceType::ResourceBinding,
        platform_id: None,
    };
    let host_name = format!("DB_HOST_{}", stack.simple());
    let local = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO resourcebindings(id,kind,name,resourceid,scope,value,createdat) VALUES
         ($1,'Variable',$4,$3,'Stack','local',now() - interval '1 day'),
         ($2,'Variable',lower($4),NULL,'Global','global',now())",
    )
    .bind(local)
    .bind(Uuid::now_v7())
    .bind(stack)
    .bind(&host_name)
    .execute(pool)
    .await
    .unwrap();
    let duplicate = sqlx::query(
        "INSERT INTO resourcebindings(id,kind,name,resourceid,scope,value)
         VALUES($1,'Variable',$2,$3,'Stack','duplicate')",
    )
    .bind(Uuid::now_v7())
    .bind(host_name.to_ascii_lowercase())
    .bind(stack)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(duplicate.as_database_error().unwrap().is_unique_violation());
    let LookupResult::Rows(rows) = store.lookup(&caller, &req).await.unwrap() else {
        panic!()
    };
    let mut hosts = rows
        .iter()
        .filter(|r| r.name.eq_ignore_ascii_case(&host_name));
    let host = hosts.next().unwrap();
    assert!(hosts.next().is_none());
    assert_eq!(host.id, local);
    let result = resolver
        .resolve(
            stack,
            &[],
            std::slice::from_ref(host.binding.as_ref().unwrap()),
            None,
        )
        .await
        .unwrap();
    assert_eq!(result.entries[0].value.as_str(), "local");
    let link = rows
        .into_iter()
        .find(|r| r.name == password)
        .unwrap()
        .binding
        .unwrap();
    assert!(link.secret_ref.is_some() && link.secret_ref != Some(id));
    for value in ["first", "second"] {
        sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2) ON CONFLICT(secretid) DO UPDATE SET encryptedvalue=excluded.encryptedvalue").bind(id).bind(protector.protect(value.as_bytes()).unwrap()).execute(pool).await.unwrap();
        let result = resolver
            .resolve(
                stack,
                &[password.to_ascii_lowercase()],
                std::slice::from_ref(&link),
                None,
            )
            .await
            .unwrap();
        assert_eq!(result.entries.len(), 1);
        assert!(result.entries[0].value.as_str() == value);
        assert_eq!(result.entries[0].snapshot.value, "********");
    }
    let mut other = link.clone();
    other.secret_ref = Some(Uuid::now_v7());
    assert!(resolver.resolve(stack, &[], &[other], None).await.is_err());
    sqlx::query("DELETE FROM secretusegrants WHERE secretid=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    assert!(resolver.resolve(stack, &[], &[link], None).await.is_err());
    // A denied winner must not expose a link or reveal a shadowed global as eligible.
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,value) VALUES($1,'Variable',$2,'Global','fallback')")
        .bind(Uuid::now_v7()).bind(password.to_ascii_lowercase()).execute(pool).await.unwrap();
    let LookupResult::Rows(rows) = store.lookup(&caller, &req).await.unwrap() else {
        panic!()
    };
    let denied = rows
        .iter()
        .find(|r| r.name.eq_ignore_ascii_case(&password))
        .unwrap();
    assert_eq!(denied.name, password);
    assert!(denied.binding.is_none());
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn stack_applied_file_sources_survive_service_only_apply_and_detect_replacement() {
    use citadel_adapters::persistence::postgres::stacks::bindings::PostgresStackBindingResolver;
    use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
    use citadel_stacks::StackBindingResolverPort;
    let (pool, store, actor, stack) = concurrency_fixture().await;
    let resolver = PostgresStackBindingResolver::new(
        pool.clone(),
        std::sync::Arc::new(AesGcmSecretProtector::new(&[17; 32]).unwrap()),
    )
    .unwrap();
    let link = citadel_primitives::file_binding::FileBinding {
        name: format!("HOST_{}", stack.id.simple()),
        binding_id: Uuid::now_v7(),
        scope: "Global".into(),
        kind: "Variable".into(),
        secret_ref: None,
        destinations: vec![],
    };
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,value) VALUES($1,'Variable',$2,'Global','first')")
        .bind(link.binding_id).bind(&link.name).execute(&pool).await.unwrap();
    let apply = async |service_names: Vec<String>| {
        let claim = store
            .claim_apply_versioned(
                actor,
                true,
                stack.id,
                None,
                None,
                citadel_stacks::StackApplyOptions {
                    service_names,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        resolver
            .resolve(
                stack.id,
                &[],
                std::slice::from_ref(&link),
                Some(claim.row_version),
            )
            .await
            .unwrap();
        store
            .complete_apply(
                actor,
                &claim,
                &StackRuntimeResult {
                    status: StackReleaseStatus::Healthy,
                    messages: vec![],
                },
                &[],
                None,
                None,
            )
            .await
            .unwrap();
        store.get_authorized(actor, true, stack.id).await.unwrap()
    };
    assert!(!apply(vec![]).await.has_pending_desired_changes);
    sqlx::query("UPDATE resourcebindings SET value='second' WHERE id=$1")
        .bind(link.binding_id)
        .execute(&pool)
        .await
        .unwrap();
    let partial = apply(vec!["web".into()]).await;
    assert_eq!(partial.binding_status.as_deref(), Some("Changed"));
    assert!(partial.has_pending_desired_changes);
    assert!(!apply(vec![]).await.has_pending_desired_changes);
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,resourceid,value) VALUES($1,'Variable',$2,'Stack',$3,'second')")
        .bind(Uuid::now_v7()).bind(&link.name).bind(stack.id).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .binding_status
            .as_deref(),
        Some("Missing")
    );
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_apply_rollback_membership_and_offline_detach() {
    use citadel_stacks::{
        StackApplyOptions,
        files::FileKind,
        host::{HostEdit, HostFile, HostSelection, HostSnapshot},
    };
    let (pool, store, actor, other) = concurrency_fixture().await;
    let platform = other.platform_id.unwrap();
    let project = format!("demo-{platform}");
    let host = HostSelection {
        directory: "/srv/demo".into(),
        compose_paths: vec!["compose.yaml".into()],
        target: format!("{platform}:1:2"),
        ..Default::default()
    };
    let capture = |revision: &str| HostSnapshot {
        selection: HostSelection {
            profiles: if matches!(revision, "link" | "A") {
                vec![]
            } else {
                vec!["preview".into()]
            },
            ..host.clone()
        },
        target: host.target.clone(),
        project: project.clone(),
        revision: revision.into(),
        services: vec!["web".into()],
        files: vec![HostFile {
            path: "compose.yaml".into(),
            role: "compose".into(),
            required: true,
            writable: false,
            revision: revision.into(),
            content: Some(format!(
                "services:\n  web:\n    image: test:{revision}\n    environment: [PASSWORD=hidden-value]\n"
            )),
        }],
        ..Default::default()
    };
    let mut spec = StackSpec::Host {
        host: host.clone(),
        revision: String::new(),
        snapshot: None,
        services: vec![],
        applied: false,
        source_problem: None,
        needs_container_review: false,
        changed_files: vec![],
        update_behavior: StackUpdateBehavior::Disabled,
        common: StackSpecCommon {
            project_name: Some(project.clone()),
            ..Default::default()
        },
    };
    spec.pin_host(capture("link")).unwrap();
    let mut input = CreateStack {
        name: project.clone(),
        platform_id: platform,
        description: None,
        stack_source: StackSource::Host,
        spec,
        drift_policy: None,
        tag_ids: vec![],
        duplicate_source: None,
    };
    let stack = store.create(actor, true, &input).await.unwrap();
    let id = stack.id;
    let scheduled = async || {
        let current = store.get_authorized(actor, true, id).await.unwrap();
        store
            .claim_apply_versioned(
                actor,
                true,
                id,
                None,
                None,
                StackApplyOptions {
                    expected_version: Some(current.row_version),
                    ..Default::default()
                },
            )
            .await
    };
    assert_eq!(
        store.host_reference(id, false).await.unwrap().unwrap(),
        capture("link")
    );
    assert!(store.host_reference(id, true).await.unwrap().is_none());
    assert!(store.releases(actor, true, id).await.unwrap().is_empty());
    assert!(scheduled().await.is_err());
    let claims = store
        .claim_delete(actor, true, &[other.id, id])
        .await
        .unwrap();
    assert_eq!(claims.len(), 2);
    assert!(
        claims
            .iter()
            .any(|c| c.stack_id == id && c.project_name == project)
    );
    assert!(
        store
            .stale_delete_claims(i64::MAX, 100)
            .await
            .unwrap()
            .iter()
            .any(|(_, c)| c.stack_id == id && c.project_name == project)
    );
    let busy = store.get_authorized(actor, true, id).await.unwrap();
    assert!(
        store
            .detach(actor, true, id, busy.row_version, project.clone())
            .await
            .is_err()
    );
    store.release_delete(&[other.id, id]).await.unwrap();
    let web = store.get_authorized(actor, true, other.id).await.unwrap();
    assert!(
        store
            .detach(actor, true, web.id, web.row_version, "wrong".into())
            .await
            .is_err()
    );
    store
        .detach(actor, true, web.id, web.row_version, web.name.clone())
        .await
        .unwrap();
    let alias = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) SELECT $1,$2,connectortype,cpucount,imagecount,memtotal,$2,networkcount,platformdescriptor,status,volumecount FROM platforms WHERE id=$3")
        .bind(alias).bind(alias.to_string()).bind(platform).execute(&pool).await.unwrap();
    sqlx::query("UPDATE platforms SET platformdescriptor=(platformdescriptor::jsonb||jsonb_build_object('daemonId',$2::text))::json WHERE id=$1")
        .bind(alias).bind(platform.to_string()).execute(&pool).await.unwrap();
    assert_eq!(
        store.find_import_owner(alias, &project).await.unwrap(),
        Some(id)
    );
    input.name = alias.to_string();
    input.platform_id = alias;
    assert!(store.create(actor, true, &input).await.is_err());
    let mut web = input.clone();
    web.stack_source = StackSource::WebEditor;
    web.spec = crate::spec("nginx:stable", Some(&project));
    let duplicate = store.create(actor, true, &web).await.unwrap();
    assert!(matches!(
        store
            .claim_apply(actor, true, duplicate.id, None, None)
            .await,
        Err(citadel_stacks::StackError::ProjectInUse)
    ));
    let apply = async |revision: &str,
                       rollback: Option<Uuid>,
                       status: StackReleaseStatus,
                       partial: bool| {
        let mut claim = store
            .claim_apply_versioned(
                actor,
                true,
                id,
                rollback,
                None,
                StackApplyOptions {
                    host_revision: rollback
                        .is_none()
                        .then(|| capture(revision).review_revision()),
                    service_names: if partial { vec!["web".into()] } else { vec![] },
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        if rollback.is_some() {
            assert!(
                matches!(&claim.spec,StackSpec::Host{snapshot:Some(s),..} if *s==capture(revision))
            );
        } else {
            claim.spec.pin_host(capture(revision)).unwrap();
        }
        let result = StackRuntimeResult {
            status,
            messages: vec![],
        };
        store
            .complete_apply(actor, &claim, &result, &[], None, None)
            .await
            .unwrap();
        if !partial && status == StackReleaseStatus::Healthy {
            store
                .complete_apply(actor, &claim, &result, &[], None, None)
                .await
                .unwrap();
        }
        claim.release_id
    };
    let first = apply("A", None, StackReleaseStatus::Healthy, false).await;
    assert!(
        store
            .claim_apply(actor, true, id, Some(first), None)
            .await
            .is_err()
    );
    let current = store.get_authorized(actor, true, id).await.unwrap();
    assert!(
        store
            .record_host_check(id, current.row_version, None, vec!["compose.yaml".into()])
            .await
            .unwrap()
    );
    assert!(
        !store
            .record_host_check(id, stack.row_version, None, vec![])
            .await
            .unwrap()
    );
    let pending = store.get_authorized(actor, true, id).await.unwrap();
    assert!(
        matches!(&pending.spec,Some(StackSpec::Host{applied:true,changed_files,..}) if changed_files==&["compose.yaml"])
    );
    assert!(scheduled().await.is_err());
    let select = async |profiles: Vec<String>| {
        let current = store.get_authorized(actor, true, id).await.unwrap();
        let mut next = current.spec.clone().unwrap();
        let StackSpec::Host { host, .. } = &mut next else {
            panic!()
        };
        host.profiles = profiles;
        let patch = UpdateStack {
            name: None,
            description: None,
            platform_id: None,
            stack_source: None,
            spec: None,
            drift_policy: None,
            row_version: Some(current.row_version),
        };
        store
            .update(actor.into(), true, id, current.row_version, &patch, &next)
            .await
            .unwrap();
    };
    select(vec!["preview".into()]).await;
    apply("B", None, StackReleaseStatus::Healthy, false).await;
    apply("C", None, StackReleaseStatus::Failed, false).await;
    apply("C", None, StackReleaseStatus::Healthy, true).await;
    assert_eq!(
        store.host_reference(id, true).await.unwrap().unwrap(),
        capture("B")
    );
    assert_eq!(store.releases(actor, true, id).await.unwrap().len(), 2);
    let a = store
        .releases(actor, true, id)
        .await
        .unwrap()
        .into_iter()
        .find(|r| matches!(&r.spec,StackSpec::Host{revision,..} if revision=="A"))
        .unwrap()
        .id;
    apply("A", Some(a), StackReleaseStatus::Failed, false).await;
    assert_eq!(
        store.host_reference(id, true).await.unwrap().unwrap(),
        capture("B")
    );
    let failed = store.get_authorized(actor, true, id).await.unwrap();
    assert!(
        matches!(&failed.spec,Some(StackSpec::Host{revision,host,..}) if revision=="B" && host.profiles==["preview"])
    );
    apply("A", Some(a), StackReleaseStatus::Healthy, false).await;
    assert_eq!(
        store.host_reference(id, true).await.unwrap().unwrap(),
        capture("A")
    );
    let encrypted: Vec<String> =
        sqlx::query_scalar("SELECT encryptedcontent FROM stackfilerevisions WHERE stackid=$1")
            .bind(id)
            .fetch_all(&pool)
            .await
            .unwrap();
    // Three durable revisions (link, A, B) plus seven activity records.
    // Failed and service-only C inputs must not become rollback points.
    assert_eq!(encrypted.len(), 10);
    assert!(encrypted.iter().all(|s| !s.contains("hidden-value")));
    let events: Vec<(Uuid,String,serde_json::Value)> = sqlx::query_as(
        "SELECT id,status,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype IN ('StackCreated','StackApplied','StackRollback') ORDER BY createdat,id",
    ).bind(id).fetch_all(&pool).await.unwrap();
    let expected = ["link", "A", "B", "C", "C", "A", "A"];
    assert_eq!(events.len(), expected.len());
    for (index, ((activity_id, status, info), rev)) in events.into_iter().zip(expected).enumerate()
    {
        assert_eq!(status == "Failure", matches!(index, 3 | 5));
        assert!(!info.to_string().contains("hidden-value"));
        if index == 4 {
            assert_eq!(
                info["Stack"]["StackRelease"]["ServiceNames"],
                serde_json::json!(["web"])
            );
        }
        let files = store
            .activity_files(
                actor,
                true,
                id,
                citadel_stacks::files::ActivityFilesQuery {
                    stack_source: StackSource::Host,
                    platform_id: platform,
                    activity_id,
                    path: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(files[0].content, capture(rev).files[0].content);
        let prior = match index {
            2 => Some("A"),
            6 => Some("B"),
            _ => None,
        };
        assert_eq!(
            files[0].original,
            prior.map(|old| capture(old).files[0].content.clone().unwrap())
        );
    }
    let desired = store.get_authorized(actor, true, id).await.unwrap();
    assert!(matches!(&desired.spec,Some(StackSpec::Host{host,..}) if host.profiles==["preview"]));
    assert!(desired.has_pending_desired_changes);
    select(vec![]).await;
    // The editor registry follows the linked project, never a release. Simulate
    // two independent writes and an interrupted batch against the same version.
    let add = async |stack: &citadel_stacks::Stack, path: &str, kind: FileKind, uncertain: bool| {
        let edit = HostEdit {
            path: path.into(),
            kind: Some(kind),
            revision: String::new(),
            content: "private editor text".into(),
        };
        let mut disk = capture("A");
        disk.save_originals.push(HostFile {
            path: path.into(),
            role: edit.editor_role().unwrap().into(),
            required: false,
            writable: true,
            revision: String::new(),
            content: None,
        });
        if uncertain {
            disk.uncertain.push(path.into());
        } else {
            disk.saved.push(path.into());
        }
        store
            .record_host_save(actor, stack, &disk, &[], &[edit], None)
            .await
    };
    assert!(matches!(
        add(&desired, "stale.env", FileKind::Environment, false)
            .await
            .unwrap(),
        (_, Some(citadel_stacks::StackError::Conflict(_)))
    ));
    assert!(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated'
            AND status='Warning' AND info::jsonb#>>'{NewStack,StackRelease,HostFileSave,LinkFailed}'='true'
            AND info::text NOT LIKE '%stale.env%')"
    ).bind(id).fetch_one(&pool).await.unwrap());
    let linked = store.get_authorized(actor, true, id).await.unwrap();
    let (env, config) = tokio::join!(
        add(&linked, "api.env", FileKind::Environment, false),
        add(&linked, "app.conf", FileKind::Config, false)
    );
    for saved in [env, config] {
        let (version, warning) = saved.unwrap();
        assert_eq!(version, linked.row_version);
        assert!(warning.is_none());
    }
    add(&linked, "uncertain.env", FileKind::Environment, true)
        .await
        .unwrap();
    let mut live = capture("A");
    live.editor_files = [
        ("api.env".to_owned(), "extra_env".to_owned()),
        ("app.conf".to_owned(), "extra_config".to_owned()),
    ]
    .into();
    assert_eq!(
        store.host_reference(id, false).await.unwrap().unwrap(),
        live
    );
    let pending: citadel_stacks::StackUpdateState = serde_json::from_value(json!({
        "$type":"WebEditor", "recreateStackOnNewImageState":{"autoUpdateStates":[{
            "serviceName":"web","imageName":"web:latest","lastCheckedAt":chrono::Utc::now(),
            "currentDigest":"sha256:old","remoteDigest":"sha256:new","updateAvailable":true,
            "imageDetails":[{"os":"linux","architecture":"amd64","rebuilt":false,"availableVersion":"2.0"}]
        }]}
    })).unwrap();
    let current = store.get_authorized(actor, true, id).await.unwrap();
    store
        .save_update_check(actor, true, &current, &pending.clone().into(), None)
        .await
        .unwrap();
    let observed = store.get_authorized(actor, true, id).await.unwrap();
    store
        .record_host_check(id, observed.row_version, None, vec![])
        .await
        .unwrap();
    let container = format!("web-{platform}");
    sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,updated,controlstate)
        VALUES(gen_random_uuid(),1,$1,'img',$1,$2,'[]',$3,'Running',1,'Idle')")
        .bind(&container).bind(platform).bind(&project).execute(&pool).await.unwrap();
    let survivor = format!("worker-{platform}");
    sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,updated,controlstate,stackid)
        VALUES(gen_random_uuid(),1,$1,'img',$1,$2,'[]',$3,'Stopped',1,'Idle',$4)")
        .bind(&survivor).bind(platform).bind(&project).bind(id).execute(&pool).await.unwrap();
    let mut membership = StackImportClaim {
        git_source: None,
        orphaned_owner_id: None,
        platform_id: platform,
        platform_name: platform.to_string(),
        project_name: project.clone(),
        import_kind: StackImportKind::ComposeProject,
        runtime_fingerprint: "sha256:fixture".into(),
        service_ids: vec![],
        service_names: vec!["web".into()],
        container_ids: vec!["stale".into()],
        container_names: vec![],
        services: vec![],
    };
    let needs_review = async || {
        let view = store.get_authorized(actor, true, id).await.unwrap();
        matches!(
            &view.spec,
            Some(StackSpec::Host {
                needs_container_review: true,
                source_problem: None,
                ..
            })
        )
    };
    assert!(needs_review().await);
    assert!(scheduled().await.is_err());
    assert!(
        store
            .refresh_host_members(actor, true, id, observed.row_version, membership.clone())
            .await
            .is_err()
    );
    membership.container_ids = vec![container.clone(), survivor];
    sqlx::query("UPDATE platforms SET platformdescriptor=(platformdescriptor::jsonb||jsonb_build_object('daemonId','replacement'))::json WHERE id=$1")
        .bind(platform).execute(&pool).await.unwrap();
    assert!(
        store
            .refresh_host_members(actor, true, id, observed.row_version, membership.clone())
            .await
            .is_err()
    );
    sqlx::query("UPDATE platforms SET platformdescriptor=(platformdescriptor::jsonb||jsonb_build_object('daemonId',$2::text))::json WHERE id=$1")
        .bind(platform).bind(platform.to_string()).execute(&pool).await.unwrap();
    let mut conflicting = membership.clone();
    conflicting.orphaned_owner_id = Some(Uuid::now_v7());
    assert!(
        store
            .refresh_host_members(actor, true, id, observed.row_version, conflicting)
            .await
            .is_err()
    );
    assert_eq!(
        store
            .get_authorized(actor, true, id)
            .await
            .unwrap()
            .stack_update_state,
        pending
    );
    store
        .refresh_host_members(actor, true, id, observed.row_version, membership.clone())
        .await
        .unwrap();
    assert!(!needs_review().await);
    let mut expected = pending;
    let citadel_stacks::StackUpdateState::WebEditor {
        recreate_stack_on_new_image_state: images,
    } = &mut expected
    else {
        unreachable!()
    };
    images.auto_update_states[0].image_details.clear();
    assert_eq!(
        store
            .get_authorized(actor, true, id)
            .await
            .unwrap()
            .stack_update_state,
        expected
    );
    assert!(matches!(
        store.claim_apply(actor, true, id, None, None).await,
        Err(citadel_stacks::StackError::Validation(_))
    ));
    let mut automatic = scheduled().await.unwrap();
    assert!(matches!(&automatic.spec,StackSpec::Host{snapshot:Some(s),..} if *s==live));
    let status = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages: vec![],
    };
    let mut stale = capture("A");
    stale.files[0].content = Some("different bytes under the same revision".into());
    automatic.spec.pin_host(stale).unwrap();
    assert!(
        store
            .complete_apply(actor, &automatic, &status, &[], None, None)
            .await
            .is_err()
    );
    automatic.spec.pin_host(capture("A")).unwrap();
    store
        .complete_apply(actor, &automatic, &status, &[], None, None)
        .await
        .unwrap();
    assert_eq!(store.host_reference(id, true).await.unwrap().unwrap(), live);
    let version = store
        .get_authorized(actor, true, id)
        .await
        .unwrap()
        .row_version;
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .detach(actor, true, id, version - 1, project.clone())
            .await
            .is_err()
    );
    assert!(
        store
            .detach(actor, true, id, version, "wrong".into())
            .await
            .is_err()
    );
    store
        .detach(actor, true, id, version, project.clone())
        .await
        .unwrap();
    assert!(!sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM stackhostsources WHERE stackid=$1 UNION ALL SELECT FROM stackfilerevisions WHERE stackid=$1 UNION ALL SELECT FROM stackswarmnamespacereservations WHERE stackid=$1)").bind(id).fetch_one(&pool).await.unwrap());

    let owner = async || {
        sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT stackid FROM containers WHERE platformid=$1 AND dockercontainerid=$2",
        )
        .bind(platform)
        .bind(&container)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    assert_eq!(owner().await, None);
    sqlx::query("UPDATE platforms SET status='Online' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let import = ImportComposeProject {
        name: project.clone(),
        platform_id: platform,
        project_name: project.clone(),
        description: None,
        spec: input.spec,
        tag_ids: vec![],
        import_kind: StackImportKind::ComposeProject,
        preview_fingerprint: membership.runtime_fingerprint.clone(),
        detected_secret_values: Default::default(),
    };
    let linked = store
        .import(actor, true, &import, &membership)
        .await
        .unwrap();
    assert_eq!(owner().await, Some(linked.id));
    assert_ne!(id, linked.id);
    // Both the running web container and the stopped worker were reattached.
    assert_eq!(linked.status, StackReleaseStatus::Degraded);
    assert!(!linked.has_applied);
    assert!(
        store
            .releases(actor, true, linked.id)
            .await
            .unwrap()
            .is_empty()
    );
    store
        .detach(actor, true, linked.id, linked.row_version, project.clone())
        .await
        .unwrap();
    sqlx::query("UPDATE containers SET state='Running' WHERE platformid=$1 AND stack=$2")
        .bind(platform)
        .bind(&project)
        .execute(&pool)
        .await
        .unwrap();
    let linked = store
        .import(actor, true, &import, &membership)
        .await
        .unwrap();
    assert_eq!(linked.status, StackReleaseStatus::Healthy);
    assert!(!linked.has_applied);
    assert!(
        store
            .host_reference(linked.id, true)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_reconnects_to_exact_native_claims_and_fences_stale_evidence() {
    use citadel_adapters::persistence::postgres::{
        backups::PostgresBackupPersistence, workflows::PostgresWorkflows,
    };
    use citadel_backups::BackupPersistence;
    use citadel_stacks::{StackApplyOptions, StackCaller};
    use citadel_workflows::{Step, Targets, WorkflowError, WorkflowRepository};

    for captured in [false, true] {
        let (pool, store, actor, stack) = concurrency_fixture().await;
        let workflows = PostgresWorkflows(pool.clone());
        let backups = PostgresBackupPersistence::new(pool.clone());
        let id = Uuid::now_v7();
        let t = Targets {
            policy: Some(Uuid::now_v7()),
            stack: Some(stack.id),
            rules: Default::default(),
        };
        let repo = Uuid::now_v7();
        let secret = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
        )
        .bind(secret)
        .bind(secret.to_string())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO backuprepositories(id,name,normalizedname,createdbyactorid,type,spec,status,passwordsecretid)
    VALUES($1,$2,$2,$3,'FileSystem','{}','Healthy',$4)").bind(repo).bind(repo.to_string()).bind(actor.value()).bind(secret).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO backuppolicies(id,name,normalizedname,createdbyactorid,runasactorid,source,backuprepositoryid)
    VALUES($1,$2,$2,$3,$3,$4,$5)").bind(t.policy).bind(t.policy.unwrap().to_string()).bind(actor.value())
        .bind(serde_json::json!({"$type":"Stack","stackId":stack.id})).bind(repo).execute(&pool).await.unwrap();
        let start = async |key| workflows.insert(key, actor, t, stack.row_version, 0).await;
        // A cancellation must roll back the entire native enqueue, even with no alert configured.
        {
            let key = Uuid::now_v7();
            start(key).await.unwrap();
            let mut denied = workflows.cancel(actor, key).await.unwrap();
            assert_eq!(
                denied.version,
                workflows.cancel(actor, key).await.unwrap().version
            );
            assert!(
                backups
                    .enqueue_workflow_backup(actor, t.policy.unwrap(), 0, key)
                    .await
                    .is_err()
            );
            assert!(
                workflows
                    .find(actor, key)
                    .await
                    .unwrap()
                    .unwrap()
                    .backup
                    .is_none()
            );
            denied.outcome = citadel_workflows::Outcome::Cancelled;
            assert!(workflows.save(&denied).await.unwrap());
            assert!(
                workflows
                    .list(actor, true, None, t.stack)
                    .await
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                workflows
                    .list(actor, true, Some(key), None)
                    .await
                    .unwrap()
                    .len(),
                1
            );
        }
        let original = start(id).await.unwrap();
        assert_eq!(
            workflows.list(actor, true, None, t.stack).await.unwrap()[0].id,
            id
        );
        assert_eq!(
            workflows
                .list(actor, true, Some(id), t.stack)
                .await
                .unwrap()[0]
                .id,
            id
        );
        assert!(
            workflows
                .list(actor, true, Some(Uuid::now_v7()), t.stack)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            workflows
                .list(actor, true, Some(Uuid::now_v7()), None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            workflows
                .insert(id, actor, t, stack.row_version + 1, 0)
                .await,
            Err(WorkflowError::Conflict)
        ));
        assert_eq!(start(id).await.unwrap().id, id);
        assert!(matches!(
            start(Uuid::now_v7()).await,
            Err(WorkflowError::Conflict)
        ));
        assert!(
            workflows
                .list(actor, true, None, None)
                .await
                .unwrap()
                .iter()
                .any(|r| r.id == id)
        );
        assert!(
            workflows
                .list(ActorId::new(Uuid::now_v7()), true, Some(id), None)
                .await
                .unwrap()
                .is_empty()
        );
        let backup = backups
            .enqueue_workflow_backup(actor, t.policy.unwrap(), 0, id)
            .await
            .unwrap();
        let reload = async || {
            PostgresWorkflows(pool.clone())
                .find(actor, id)
                .await
                .unwrap()
                .unwrap()
        };
        let mut run = reload().await;
        assert_eq!(run.backup, Some(backup.id));
        assert!(!workflows.save(&original).await.unwrap());
        sqlx::query("UPDATE backuppolicies SET controlstate='Idle',currentrunid=NULL WHERE id=$1")
            .bind(t.policy)
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            backups
                .enqueue_workflow_backup(actor, t.policy.unwrap(), 1, id)
                .await
                .is_err()
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM backupruns WHERE backuppolicyid=$1")
                .bind(t.policy)
                .fetch_one(&pool)
                .await
                .unwrap(),
            1
        );
        sqlx::query("UPDATE backupruns SET status='Succeeded',snapshotavailability='Expired',completedat=now() WHERE id=$1").bind(backup.id).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO backuprunitems(id,backuprunid,platformid,volumename,status,resticsnapshotid,completedat) VALUES($1,$2,$3,'data','Succeeded','exact',now())")
        .bind(Uuid::now_v7()).bind(backup.id).bind(stack.platform_id).execute(&pool).await.unwrap();
        run.step = Step::Deploy;
        run.snapshots = vec!["exact".into()];
        assert!(workflows.save(&run).await.unwrap());
        let claim = async || {
            store
                .claim_apply_versioned(
                    actor,
                    true,
                    t.stack.unwrap(),
                    None,
                    None,
                    StackApplyOptions {
                        expected_version: Some(stack.row_version),
                        caller: Some(StackCaller::Workflow { actor, run: id }),
                        ..Default::default()
                    },
                )
                .await
        };
        assert!(claim().await.is_err());
        assert!(reload().await.operation.is_none());
        sqlx::query("UPDATE backupruns SET snapshotavailability='Available' WHERE id=$1")
            .bind(backup.id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO backuprepositoryleases(backuprepositoryid,ownerrunid,operationtype,createdat,expiresat)
         VALUES($1,$2,'Backup',now(),now()+interval '10 minutes')")
        .bind(repo).bind(backup.id).execute(&pool).await.unwrap();
        assert!(claim().await.is_err());
        sqlx::query("DELETE FROM backuprepositoryleases WHERE backuprepositoryid=$1")
            .bind(repo)
            .execute(&pool)
            .await
            .unwrap();
        let admitted = claim().await.unwrap();
        assert!(claim().await.is_err());
        let run = reload().await;
        assert_eq!(
            run.operation,
            Some(format!("stack-{}-{}", stack.id, admitted.row_version))
        );
        assert!(workflows.settlement(&run).await.unwrap().is_none());
        let containers = captured.then(|| citadel_stacks::AppliedStackContainers {
            observed: vec!["exact-container".into()],
            applied: vec!["exact-container".into()],
            service_mounts: vec![],
        });
        store
            .complete_apply(
                actor,
                &admitted,
                &StackRuntimeResult {
                    status: StackReleaseStatus::Healthy,
                    messages: vec![],
                },
                &[],
                None,
                containers.as_ref(),
            )
            .await
            .unwrap();
        let receipt = workflows.settlement(&run).await.unwrap().unwrap();
        assert!(receipt.success);
        assert_eq!(receipt.release, Some(admitted.release_id));
        let expected = containers.map(|items| items.applied).unwrap_or_default();
        assert_eq!(receipt.containers, expected);
        assert_eq!(
            receipt.version,
            store
                .get_authorized(actor, true, stack.id)
                .await
                .unwrap()
                .row_version
        );
        sqlx::query("UPDATE stacks SET lastappliedcontainers=ARRAY['unrelated'] WHERE id=$1")
            .bind(stack.id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            workflows
                .settlement(&run)
                .await
                .unwrap()
                .unwrap()
                .containers,
            expected
        );
        sqlx::query(
            "UPDATE operationreceipts SET status='Unconfirmed',finishedat=NULL WHERE id=$1",
        )
        .bind(&run.operation)
        .execute(&pool)
        .await
        .unwrap();
        assert!(matches!(
            workflows.settlement(&run).await,
            Err(WorkflowError::NotFound)
        ));
        let cancelled = workflows.cancel(actor, id).await.unwrap();
        assert!(cancelled.cancel_requested);
        assert!(!workflows.save(&run).await.unwrap());
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_outcome_uses_exact_rule_and_atomic_channel_fanout() {
    use citadel_adapters::persistence::postgres::{
        alerts::PostgresAlertRepository, identity::authentication::store::StaticEntitlementService,
        workflows::PostgresWorkflows,
    };
    use citadel_alerts::{AlertRepository, AlertType};
    use citadel_workflows::{Outcome, OutcomeRules, Targets, WorkflowAlerts, WorkflowRepository};
    let (pool, _, actor, stack) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let alerts = PostgresAlertRepository::new(pool.clone())
        .with_entitlements(std::sync::Arc::new(StaticEntitlementService::new(true)));
    let community = PostgresAlertRepository::new(pool.clone())
        .with_entitlements(std::sync::Arc::new(StaticEntitlementService::new(false)));
    let rule_id = async |kind: &str| {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM alertrules WHERE type=$1 AND createdbyactorid=$2",
        )
        .bind(kind)
        .bind(actor.value())
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let failure = rule_id("WorkflowFailed").await;
    let success_template = rule_id("WorkflowSucceeded").await;
    let success = Uuid::now_v7();
    let custom = Uuid::now_v7();
    let user = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    // Give this fixture private channel associations, including on repeat runs.
    sqlx::query(
        "INSERT INTO alertrules(id,name,type,status,severity,createdbyactorid,limitedto,quiethours)
        SELECT $1,$2,type,status,severity,$3,limitedto,quiethours FROM alertrules WHERE id=$4",
    )
    .bind(success)
    .bind(success.to_string())
    .bind(user)
    .bind(success_template)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO alertrules(id,name,type,status,severity,createdbyactorid,limitedto,quiethours) VALUES($1,$2,'WorkflowFailed','Enabled','Warning',$3,$4,'[]')")
        .bind(custom).bind(custom.to_string()).bind(user).bind(serde_json::json!([{"resourceType":"Stack","resourceId":stack.id}])).execute(&pool).await.unwrap();
    assert!(
        alerts
            .validate(custom, AlertType::WorkflowFailed, None)
            .await
            .is_err()
    );
    assert!(
        alerts
            .validate(
                rule_id("BuildRunFailed").await,
                AlertType::WorkflowFailed,
                Some(stack.id)
            )
            .await
            .is_err()
    );
    assert!(
        alerts
            .validate(success, AlertType::WorkflowFailed, Some(stack.id))
            .await
            .is_err()
    );
    assert!(
        alerts
            .validate(custom, AlertType::WorkflowFailed, Some(Uuid::now_v7()))
            .await
            .is_err()
    );
    assert!(
        community
            .validate(custom, AlertType::WorkflowFailed, Some(stack.id))
            .await
            .is_err()
    );
    community
        .validate(failure, AlertType::WorkflowFailed, Some(stack.id))
        .await
        .unwrap();
    alerts
        .validate(custom, AlertType::WorkflowFailed, Some(stack.id))
        .await
        .unwrap();
    for _ in 0..2 {
        let channel = Uuid::now_v7();
        sqlx::query("INSERT INTO alertchannels(id,name,createdbyactorid,url,alertdestination) VALUES($1,$2,$3,'unused','Webhook')")
            .bind(channel).bind(channel.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO alertrulechannels(alertruleid,alertchannelid) VALUES($1,$3),($2,$3)",
        )
        .bind(custom)
        .bind(success)
        .bind(channel)
        .execute(&pool)
        .await
        .unwrap();
    }
    let policy = Uuid::now_v7();
    let repo = Uuid::now_v7();
    let secret = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
    )
    .bind(secret)
    .bind(secret.to_string())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO backuprepositories(id,name,normalizedname,createdbyactorid,type,spec,status,passwordsecretid)
        VALUES($1,$2,$2,$3,'FileSystem','{}','Healthy',$4)").bind(repo).bind(repo.to_string()).bind(actor.value()).bind(secret).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO backuppolicies(id,name,normalizedname,createdbyactorid,runasactorid,source,backuprepositoryid)
        VALUES($1,$2,$2,$3,$3,$4,$5)").bind(policy).bind(policy.to_string()).bind(actor.value())
        .bind(serde_json::json!({"$type":"Stack","stackId":stack.id})).bind(repo).execute(&pool).await.unwrap();
    let t = Targets {
        policy: Some(policy),
        stack: Some(stack.id),
        rules: OutcomeRules {
            success: Some(success),
            failure: Some(custom),
            ..Default::default()
        },
    };
    let finish = async |outcome| {
        let mut r = workflows
            .insert(Uuid::now_v7(), actor, t, stack.row_version, 0)
            .await
            .unwrap();
        r.outcome = outcome;
        assert!(workflows.save(&r).await.unwrap());
        workflows.find(actor, r.id).await.unwrap().unwrap()
    };
    let cancelled = finish(Outcome::Cancelled).await;
    assert!(cancelled.alert_status.is_none());
    let mut created_failure = None;
    for (outcome, expected) in [(Outcome::Failed, custom), (Outcome::Succeeded, success)] {
        let run = finish(outcome).await;
        assert_eq!(run.alert_status.as_deref(), Some("Pending"));
        alerts.evaluate(&run, true).await.unwrap();
        alerts.evaluate(&run, true).await.unwrap();
        let finished = workflows.find(actor, run.id).await.unwrap().unwrap();
        if outcome == Outcome::Failed {
            created_failure = Some(run.id);
        }
        assert_eq!(finished.outcome, outcome);
        assert_eq!(finished.alert_status.as_deref(), Some("Created"));
        let event = alerts
            .get_event(finished.alert_event_id.unwrap())
            .await
            .unwrap();
        assert_eq!(event.alert_rule_id, expected);
        assert_eq!(event.resolved_at.is_some(), outcome == Outcome::Succeeded);
        assert_eq!(event.info["WorkflowRunId"], run.id.to_string());
        assert!(event.message.contains(&stack.name));
        let deliveries: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM alertdeliveryoutbox WHERE alerteventid=$1")
                .bind(event.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(deliveries, 2);
        let events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM alertevents WHERE resourceid=$1 AND info->>'WorkflowRunId'=$2",
        )
        .bind(stack.id)
        .bind(run.id.to_string())
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(events, 1);
    }
    for (statement, allowed, result) in [
        (
            "UPDATE alertrules SET cooldownseconds=600 WHERE id=$1",
            true,
            "Suppressed",
        ),
        (
            "UPDATE alertrules SET status='Disabled' WHERE id=$1",
            true,
            "Suppressed",
        ),
        (
            "UPDATE alertrules SET status='Enabled' WHERE id=$1",
            false,
            "Failed",
        ),
        (
            r#"UPDATE alertrules SET cooldownseconds=NULL,quiethours='[{"$type":"Daily","name":"AM","startTime":"00:00","endTime":"12:00","timezone":"UTC"},{"$type":"Daily","name":"PM","startTime":"12:00","endTime":"00:00","timezone":"UTC"}]' WHERE id=$1"#,
            true,
            "Suppressed",
        ),
        ("DELETE FROM alertrules WHERE id=$1", true, "Failed"),
    ] {
        let r = finish(Outcome::Failed).await;
        sqlx::query(statement)
            .bind(custom)
            .execute(&pool)
            .await
            .unwrap();
        alerts.evaluate(&r, allowed).await.unwrap();
        let updated = workflows.find(actor, r.id).await.unwrap().unwrap();
        assert_eq!(updated.alert_status.as_deref(), Some(result));
        assert_eq!(updated.outcome, Outcome::Failed);
        assert!(updated.alert_event_id.is_none());
    }
    let previous = workflows
        .find(actor, created_failure.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(previous.alert_status.as_deref(), Some("Created"));
    assert!(previous.alert_event_id.is_none());
    assert_eq!(previous.outcome, Outcome::Failed);

    // Migration 0017 marks the old channel-only runs before Core resumes them.
    let key = Uuid::now_v7();
    let mut legacy = workflows
        .insert(
            key,
            actor,
            Targets {
                rules: Default::default(),
                ..t
            },
            stack.row_version,
            0,
        )
        .await
        .unwrap();
    sqlx::query("UPDATE workflowruns SET alertstatus='SkippedOnUpgrade' WHERE id=$1")
        .bind(key)
        .execute(&pool)
        .await
        .unwrap();
    legacy.outcome = Outcome::Succeeded;
    assert!(workflows.save(&legacy).await.unwrap());
    let saved = workflows.find(actor, key).await.unwrap().unwrap();
    assert_eq!(saved.alert_status.as_deref(), Some("SkippedOnUpgrade"));
    assert_eq!(saved.outcome, Outcome::Succeeded);
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_definition_revision_and_native_script_claim_are_durable() {
    use citadel_adapters::persistence::postgres::{
        scripts::PostgresScriptRepository, workflows::PostgresWorkflows,
    };
    use citadel_scripts::ScriptRepository;
    use citadel_workflows::{
        Definition, Node, Plan, Targets, WorkflowDefinitions, WorkflowError, WorkflowRepository,
    };
    let (pool, _, actor, stack) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let scripts = PostgresScriptRepository::new(pool.clone());
    let script = Uuid::now_v7();
    use citadel_adapters::persistence::postgres::deployments::PostgresDeploymentRepository;
    use citadel_deployments::{
        DeploymentImageInfo, DeploymentRepository, DeploymentSpec, UpdateBehavior,
    };
    let deployments = PostgresDeploymentRepository::new(pool.clone());
    let deployment = Uuid::now_v7();
    let spec = DeploymentSpec {
        image: DeploymentImageInfo::Local {
            image_id: "sha256:test".to_owned(),
        },
        update_behavior: UpdateBehavior::Disabled,
        life_cycle_spec: None,
        resource_spec: None,
        security_spec: None,
        labels: None,
        ports: None,
        volumes: None,
        networks: None,
        command: None,
        config_files: None,
        sops: None,
        environment_import: Vec::new(),
        environment_variables: None,
    };
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,$2,$3,$4,'Healthy',$5)")
        .bind(deployment).bind(deployment.to_string()).bind(stack.platform_id).bind(spec.to_storage_value().unwrap()).bind(actor.value()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO scripts(id,name,createdbyactorid,runasactorid,alertonfailure,code,enabled,scheduleenabled,scheduletimezone,timeoutseconds)
        VALUES($1,$2,$3,$3,false,'',true,false,'UTC',60)").bind(script).bind(script.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
    let t = Targets {
        policy: Some(Uuid::now_v7()),
        stack: Some(stack.id),
        rules: Default::default(),
    };
    let repo = Uuid::now_v7();
    let secret = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
    )
    .bind(secret)
    .bind(secret.to_string())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO backuprepositories(id,name,normalizedname,createdbyactorid,type,spec,status,passwordsecretid)
      VALUES($1,$2,$2,$3,'FileSystem','{}','Healthy',$4)").bind(repo).bind(repo.to_string()).bind(actor.value()).bind(secret).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO backuppolicies(id,name,normalizedname,createdbyactorid,runasactorid,source,backuprepositoryid)
      VALUES($1,$2,$2,$3,$3,$4,$5)").bind(t.policy).bind(t.policy.unwrap().to_string()).bind(actor.value())
        .bind(serde_json::json!({"$type":"Stack","stackId":stack.id})).bind(repo).execute(&pool).await.unwrap();
    let tag = Uuid::now_v7();
    sqlx::query("INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,$2,'#113355',$3)")
        .bind(tag).bind(tag.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
    let d = workflows
        .put(
            actor,
            Definition {
                graph: Default::default(),
                parallelism: Default::default(),
                description: Default::default(),
                enabled: Default::default(),
                schedule: Default::default(),
                event: Default::default(),
                id: Uuid::now_v7(),
                version: 0,
                name: "Safe deploy".into(),
                tag_ids: vec![tag],
                positions: vec![],
                targets: t,
                nodes: vec![
                    Node::Script { script_id: script },
                    Node::Deployment {
                        deployment_id: deployment,
                    },
                    Node::Delay { seconds: 60 },
                    Node::Backup {},
                ],
            },
        )
        .await
        .unwrap();
    assert_eq!(
        workflows.definition(actor, true, d.id).await.unwrap(),
        Some(d.clone())
    );
    let other = ActorId::new(Uuid::now_v7());
    assert!(
        workflows
            .catalog(other, true, None, &[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(workflows.remove(other, d.id, 1).await.is_err());
    use citadel_adapters::persistence::postgres::tags::PostgresTagRepository;
    use citadel_tags::TagRepository;
    let catalog = PostgresTagRepository::new(pool.clone());
    let usage = async |viewer| {
        catalog
            .list_tags(viewer, true)
            .await
            .unwrap()
            .into_iter()
            .find(|t| t.id == tag)
            .unwrap()
            .usage_count
    };
    assert_eq!(usage(actor).await, 1);
    assert_eq!(usage(other).await, 0);
    let name = tag.to_string().to_uppercase();
    use citadel_workflows::WorkflowTarget;
    let tagged = workflows
        .catalog(actor, true, None, std::slice::from_ref(&name))
        .await
        .unwrap();
    assert_eq!(tagged.len(), 1);
    assert_eq!(tagged[0].id, d.id);
    assert_eq!(tagged[0].step_count, 4);
    assert_eq!(tagged[0].tag_ids, [tag]);
    assert!(tagged[0].last_run.is_none());
    for target in [
        WorkflowTarget::Stack(stack.id),
        WorkflowTarget::Deployment(deployment),
    ] {
        let linked = workflows
            .catalog(actor, true, Some(target), &[])
            .await
            .unwrap();
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].id, d.id);
    }
    assert!(
        workflows
            .catalog(
                actor,
                true,
                Some(WorkflowTarget::Deployment(Uuid::now_v7())),
                &[]
            )
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        workflows
            .catalog(other, true, None, std::slice::from_ref(&name))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        workflows
            .catalog(actor, true, None, &[name, "missing".into()])
            .await
            .unwrap()
            .is_empty()
    );
    let plan = Plan {
        steps: vec![],
        trigger: None,
        definition: d.clone(),
        revisions: [(0, 0), (1, 0)].into(),
    };
    let id = Uuid::now_v7();
    let run = workflows
        .insert_plan(id, actor, t, stack.row_version, 0, Some(plan.clone()))
        .await
        .unwrap();
    assert_eq!(
        workflows
            .insert_plan(id, actor, t, stack.row_version, 0, Some(plan.clone()))
            .await
            .unwrap()
            .id,
        id
    );
    let mut create_retry = d.clone();
    create_retry.version = 0;
    assert_eq!(workflows.put(actor, create_retry.clone()).await.unwrap(), d);
    let mut invalid_tag = d.clone();
    invalid_tag.tag_ids = vec![Uuid::now_v7()];
    assert!(workflows.put(actor, invalid_tag).await.is_err());
    assert_eq!(
        workflows.definition(actor, true, d.id).await.unwrap(),
        Some(d.clone())
    );
    let mut edit = d.clone();
    edit.name = "Edited".into();
    edit.targets.stack = None;
    edit.targets.policy = None;
    edit.nodes.pop();
    let updated = workflows.put(actor, edit).await.unwrap();
    assert_eq!(updated.version, 2);
    // Removing the Stack must not let the same definition dispatch its
    // Script and Deployment again while the old snapshot is still active.
    let revised = Plan {
        steps: vec![],
        trigger: None,
        definition: updated.clone(),
        revisions: plan.revisions,
    };
    assert!(matches!(
        workflows
            .insert_plan(Uuid::now_v7(), actor, updated.targets, 0, 0, Some(revised))
            .await,
        Err(WorkflowError::Conflict)
    ));
    assert!(matches!(
        workflows.put(actor, d.clone()).await,
        Err(WorkflowError::Changed)
    ));
    assert!(workflows.remove(actor, d.id, 1).await.is_err());
    workflows.remove(actor, d.id, 2).await.unwrap();
    assert_eq!(usage(actor).await, 0);
    let events=sqlx::query_scalar::<_,String>("SELECT eventtype FROM activityevents WHERE resourceid=$1 AND resourcetype='Workflow' ORDER BY eventtype")
        .bind(d.id).fetch_all(&pool).await.unwrap();
    assert_eq!(
        events,
        ["WorkflowCreated", "WorkflowDeleted", "WorkflowUpdated"]
    );
    assert!(
        !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM resourcetags WHERE resourceid=$1)"
        )
        .bind(d.id)
        .fetch_one(&pool)
        .await
        .unwrap()
    );
    assert!(
        workflows
            .definition(actor, true, d.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(workflows.put(actor, create_retry).await.is_err());
    assert!(workflows.put(actor, updated).await.is_err());
    assert!(workflows.put(actor, d.clone()).await.is_err());
    let args = serde_json::json!({});
    assert!(
        scripts
            .enqueue_workflow(actor, script, 0, (id, 1), &args)
            .await
            .is_err()
    );
    assert!(
        scripts
            .enqueue_workflow(actor, script, 1, (id, 0), &args)
            .await
            .is_err()
    );
    // A grant can disappear between worker authorization and native admission.
    assert!(
        scripts
            .enqueue_workflow(actor, script, 0, (id, 0), &args)
            .await
            .is_err()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
      VALUES(gen_random_uuid(),$1,4,$2,13,0),(gen_random_uuid(),$1,1,$3,1,0),
      (gen_random_uuid(),$1,1,$4,2,0),(gen_random_uuid(),$1,4,$5,16,0)")
      .bind(actor.value()).bind(script).bind(deployment).bind(t.stack).bind(t.policy).execute(&pool).await.unwrap();
    assert_eq!(
        workflows
            .list(actor, false, Some(id), None)
            .await
            .unwrap()
            .len(),
        1
    );
    // Supplying the new Script version must not bypass the pinned revision.
    sqlx::query("UPDATE scripts SET rowversion=1 WHERE id=$1")
        .bind(script)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        scripts
            .enqueue_workflow(actor, script, 1, (id, 0), &args)
            .await
            .is_err()
    );
    sqlx::query("UPDATE scripts SET rowversion=0,controlstate='Running' WHERE id=$1")
        .bind(script)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        scripts
            .enqueue_workflow(actor, script, 0, (id, 0), &args)
            .await
            .is_err()
    );
    assert!(
        !workflows
            .find(actor, id)
            .await
            .unwrap()
            .unwrap()
            .awaiting_child()
    );
    sqlx::query("UPDATE scripts SET controlstate='Idle' WHERE id=$1")
        .bind(script)
        .execute(&pool)
        .await
        .unwrap();
    let child = scripts
        .enqueue_workflow(actor, script, 0, (id, 0), &args)
        .await
        .unwrap();
    assert!(!workflows.save(&run).await.unwrap());
    let mut reloaded = workflows
        .list(actor, true, Some(id), None)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(reloaded.awaiting_child());
    assert_eq!(reloaded.children[&0], child.id.to_string());
    // Tags describe the catalog entry and must never become part of a run plan.
    let expected = Definition {
        tag_ids: vec![],
        ..d
    };
    assert_eq!(run.plan.as_ref().unwrap().definition, expected);
    assert_eq!(reloaded.plan.as_ref().unwrap().definition, expected);
    assert_eq!(child.trigger, "Workflow");
    assert_eq!(
        workflows
            .script_status(actor, script, child.id)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        workflows
            .script_status(other, script, child.id)
            .await
            .unwrap(),
        Some(citadel_workflows::Outcome::Unconfirmed)
    );
    sqlx::query(
        "UPDATE scriptruns SET status='Failed',finishedat=now(),outcomeuncertain=true WHERE id=$1",
    )
    .bind(child.id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        workflows
            .script_status(actor, script, child.id)
            .await
            .unwrap(),
        Some(citadel_workflows::Outcome::Unconfirmed)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM scriptruns WHERE scriptid=$1")
            .bind(script)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );

    let claim = async |index| {
        deployments
            .claim_workflow_apply(
                actor,
                true,
                deployment,
                citadel_primitives::auto_update::ApplyVersion {
                    row_version: 0,
                    observation: None,
                },
                (id, index),
            )
            .await
    };
    assert!(claim(1).await.is_err());
    reloaded.outcome = citadel_workflows::Outcome::Succeeded;
    reloaded.advance_node(citadel_workflows::Step::Script);
    assert!(workflows.save(&reloaded).await.unwrap());
    // Even a stale administrator hint cannot override current Apply access.
    assert!(claim(1).await.is_err());
    sqlx::query(
        "UPDATE resourceaccesses SET specificpermissions=$1 WHERE actorid=$2 AND resourceid=$3",
    )
    .bind(citadel_primitives::SpecificPermission::Apply as i32)
    .bind(actor.value())
    .bind(deployment)
    .execute(&pool)
    .await
    .unwrap();
    let receipt = claim(1).await.unwrap();
    let operation = format!("deployment-{deployment}-{}", receipt.row_version);
    let mut resumed = workflows.find(actor, id).await.unwrap().unwrap();
    assert_eq!(resumed.children[&1], operation);
    assert_eq!(
        workflows
            .deployment_status(actor, deployment, &operation)
            .await
            .unwrap(),
        None
    );
    sqlx::query(
        "UPDATE operationreceipts SET status='Succeeded',finishedat=clock_timestamp() WHERE id=$1",
    )
    .bind(&operation)
    .execute(&pool)
    .await
    .unwrap();
    resumed.outcome = workflows
        .deployment_status(actor, deployment, &operation)
        .await
        .unwrap()
        .unwrap();
    resumed.advance_node(citadel_workflows::Step::Deployment);
    assert_eq!(resumed.step, citadel_workflows::Step::Delay);
    resumed.resume_at = Some(chrono::Utc::now() + chrono::Duration::minutes(1));
    assert!(workflows.save(&resumed).await.unwrap());
    assert!(
        workflows
            .find(actor, id)
            .await
            .unwrap()
            .unwrap()
            .resume_at
            .is_some()
    );
    let stopped = workflows.cancel(actor, id).await.unwrap();
    assert!(!stopped.awaiting_child());
    assert!(stopped.cancel_requested);
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_without_stack_reserves_the_definition_and_checks_script_access() {
    use citadel_adapters::persistence::postgres::workflows::PostgresWorkflows;
    use citadel_workflows::{
        Definition, Node, Plan, Targets, WorkflowDefinitions, WorkflowError, WorkflowRepository,
    };
    let (pool, _, actor, _) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let script = Uuid::now_v7();
    sqlx::query("INSERT INTO scripts(id,name,createdbyactorid,runasactorid,alertonfailure,code,enabled,scheduleenabled,scheduletimezone,timeoutseconds)
        VALUES($1,$2,$3,$3,false,'',true,false,'UTC',60)").bind(script).bind(script.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
    use citadel_adapters::persistence::postgres::{
        alerts::PostgresAlertRepository, identity::authentication::store::StaticEntitlementService,
    };
    use citadel_alerts::{AlertRepository, AlertType};
    use citadel_workflows::{OutcomeRules, WorkflowAlerts};
    let alerts = PostgresAlertRepository::new(pool.clone())
        .with_entitlements(std::sync::Arc::new(StaticEntitlementService::new(false)));
    let rule = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM alertrules WHERE type='WorkflowCancelled' AND createdbyactorid=$1",
    )
    .bind(actor.value())
    .fetch_one(&pool)
    .await
    .unwrap();
    alerts
        .validate(rule, AlertType::WorkflowCancelled, None)
        .await
        .unwrap();
    let t = Targets {
        policy: None,
        stack: None,
        rules: OutcomeRules {
            cancellation: Some(rule),
            ..Default::default()
        },
    };
    let d = workflows
        .put(
            actor,
            Definition {
                graph: Default::default(),
                parallelism: Default::default(),
                description: Default::default(),
                enabled: Default::default(),
                schedule: Default::default(),
                event: Default::default(),
                id: Uuid::now_v7(),
                name: "Check".into(),
                version: 0,
                targets: t,
                nodes: vec![Node::Script { script_id: script }],
                tag_ids: vec![],
                positions: vec![[100, 0], [0, 0]],
            },
        )
        .await
        .unwrap();
    let plan = Plan {
        steps: vec![],
        trigger: None,
        definition: d.clone(),
        revisions: [(0, 0)].into(),
    };
    assert!(
        workflows
            .insert(Uuid::now_v7(), actor, t, 0, 0)
            .await
            .is_err()
    );
    let start = async |id| {
        workflows
            .insert_plan(id, actor, t, 0, 0, Some(plan.clone()))
            .await
    };
    let id = Uuid::now_v7();
    let run = start(id).await.unwrap();
    assert_eq!(start(id).await.unwrap().id, id);
    assert!(matches!(
        start(Uuid::now_v7()).await,
        Err(WorkflowError::Conflict)
    ));
    assert!(
        workflows
            .list(actor, false, Some(id), None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        workflows
            .definition(actor, false, d.id)
            .await
            .unwrap()
            .is_none()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
      VALUES(gen_random_uuid(),$1,4,$2,13,0)").bind(actor.value()).bind(script).execute(&pool).await.unwrap();
    assert_eq!(
        workflows.definition(actor, false, d.id).await.unwrap(),
        Some(d)
    );
    let read = workflows
        .list(actor, false, Some(id), None)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(read.targets, t);
    assert_eq!(read.current_node(), run.current_node());
    assert!(
        workflows
            .list(actor, false, Some(id), Some(Uuid::now_v7()))
            .await
            .unwrap()
            .is_empty()
    );
    let mut cancelled = workflows.cancel(actor, id).await.unwrap();
    cancelled.stop_remaining();
    assert!(workflows.save(&cancelled).await.unwrap());
    let finished = workflows.find(actor, id).await.unwrap().unwrap();
    alerts.evaluate(&finished, true).await.unwrap();
    let notified = workflows.find(actor, id).await.unwrap().unwrap();
    let event = alerts
        .get_event(notified.alert_event_id.unwrap())
        .await
        .unwrap();
    assert_eq!(event.resource_type, "Script");
    assert_eq!(event.resource_id, Some(script));
    assert_eq!(event.info["WorkflowRunId"], id.to_string());
    start(Uuid::now_v7()).await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_repeated_script_only_accepts_its_own_version_changes() {
    use citadel_adapters::persistence::postgres::{
        scripts::PostgresScriptRepository, workflows::PostgresWorkflows,
    };
    use citadel_scripts::{ScriptRepository, ScriptRunResult, ScriptRunStatus};
    use citadel_workflows::{
        Definition, Node, Outcome, Plan, Step, Targets, WorkflowDefinitions, WorkflowRepository,
    };

    let (pool, _, actor, _) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let scripts = PostgresScriptRepository::new(pool.clone());
    let script = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO scripts(id,name,createdbyactorid,runasactorid,alertonfailure,code,enabled,scheduleenabled,scheduletimezone,timeoutseconds,executor)
        VALUES($1,$2,$3,$3,false,'',true,false,'UTC',60,'{"kind":"Automatic"}')"#)
        .bind(script).bind(script.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
      VALUES(gen_random_uuid(),$1,4,$2,13,0)").bind(actor.value()).bind(script).execute(&pool).await.unwrap();
    let targets = Targets {
        stack: None,
        policy: None,
        rules: Default::default(),
    };
    let definition = workflows
        .put(
            actor,
            Definition {
                graph: Default::default(),
                parallelism: Default::default(),
                description: Default::default(),
                enabled: Default::default(),
                schedule: Default::default(),
                event: Default::default(),
                id: Uuid::now_v7(),
                name: "Repeat check".into(),
                targets,
                version: 0,
                tag_ids: vec![],
                positions: vec![],
                nodes: vec![Node::Script { script_id: script }; 3],
            },
        )
        .await
        .unwrap();
    let id = Uuid::now_v7();
    let plan = Plan {
        steps: vec![],
        trigger: None,
        definition,
        revisions: [(0, 0), (1, 0), (2, 0)].into(),
    };
    workflows
        .insert_plan(id, actor, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    let args = serde_json::json!({});
    let claim = async || {
        scripts
            .claim_next(chrono::Utc::now() - chrono::Duration::minutes(10), true)
            .await
            .unwrap()
            .claim
            .unwrap()
    };
    for index in 0..2 {
        let version = scripts.get(script).await.unwrap().row_version;
        let child = scripts
            .enqueue_workflow(actor, script, version, (id, index), &args)
            .await
            .unwrap();
        // A worker is observing the just-queued Script when its native
        // start advances the revision pin. Its pending save must lose the
        // CAS, but dispatch of other ready branches must not be delayed.
        sqlx::query("UPDATE workflowruns SET nextcheck=now()+interval '5 seconds' WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let stale = workflows.find(actor, id).await.unwrap().unwrap();
        let mut active = claim().await;
        assert_eq!(active.run.id, child.id);
        assert!(!workflows.save(&stale).await.unwrap());
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT nextcheck<=clock_timestamp() FROM workflowruns WHERE id=$1"
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        );
        if index == 0 {
            scripts.defer(&active).await.unwrap();
            sqlx::query("UPDATE scriptruns SET nexteligibleat=now() WHERE id=$1")
                .bind(child.id)
                .execute(&pool)
                .await
                .unwrap();
            active = claim().await;
            assert_eq!(active.run.id, child.id);
        } else {
            // An edit during execution must not be hidden by the final Idle transition.
            sqlx::query("UPDATE scripts SET code='changed',rowversion=rowversion+1 WHERE id=$1")
                .bind(script)
                .execute(&pool)
                .await
                .unwrap();
        }
        let result = ScriptRunResult {
            status: ScriptRunStatus::Succeeded,
            exit_code: Some(0),
            logs: String::new(),
            error: None,
        };
        assert!(scripts.finish(&active, &result).await.unwrap());
        assert!(!scripts.finish(&active, &result).await.unwrap());
        let mut run = workflows.find(actor, id).await.unwrap().unwrap();
        assert_eq!(run.children[&index], child.id.to_string());
        assert_eq!(run.plan.as_ref().unwrap().revisions[&index], version);
        run.outcome = Outcome::Succeeded;
        run.advance_node(Step::Script);
        assert!(workflows.save(&run).await.unwrap());
    }
    let run = workflows.find(actor, id).await.unwrap().unwrap();
    assert_ne!(run.children[&0], run.children[&1]);
    let pin = run.plan.unwrap().revisions[&2];
    let actual = scripts.get(script).await.unwrap().row_version;
    assert_ne!(pin, actual);
    for version in [pin, actual] {
        assert!(
            scripts
                .enqueue_workflow(actor, script, version, (id, 2), &args)
                .await
                .is_err()
        );
    }
    assert_eq!(scripts.list_runs(script, 10).await.unwrap().len(), 2);
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_trigger_admission_is_private_durable_and_fenced_by_definition_revision() {
    use citadel_adapters::persistence::postgres::{
        instance::PostgresSchedules, workflows::PostgresWorkflows,
    };
    use citadel_instance::{SchedulePurpose, ScheduleReader};
    use citadel_workflows::{
        Definition, EventOutcome, Node, Plan, Schedule, ScriptEvent, Targets, WorkflowDefinitions,
        WorkflowRepository, WorkflowTriggers,
    };
    let (pool, _, actor, _) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let source = Uuid::now_v7();
    let target = Uuid::now_v7();
    for script in [source, target] {
        sqlx::query("INSERT INTO scripts(id,name,createdbyactorid,runasactorid,alertonfailure,code,enabled,scheduleenabled,scheduletimezone,timeoutseconds)
            VALUES($1,$2,$3,$3,false,'',true,false,'UTC',60)").bind(script).bind(script.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
    }
    let grant = async |script: Uuid| {
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
            VALUES(gen_random_uuid(),$1,4,$2,13,0)").bind(actor.value()).bind(script).execute(&pool).await.unwrap();
    };
    grant(target).await;
    let targets = Targets {
        stack: None,
        policy: None,
        rules: Default::default(),
    };
    let mut definition = workflows
        .put(
            actor,
            Definition {
                id: Uuid::now_v7(),
                version: 0,
                name: "Watch script".into(),
                description: None,
                enabled: Some(true),
                targets,
                graph: vec![],
                tag_ids: vec![],
                positions: vec![],
                parallelism: None,
                nodes: vec![Node::Script { script_id: target }],
                schedule: None,
                event: Some(ScriptEvent {
                    script_id: source,
                    outcome: EventOutcome::Failed,
                }),
            },
        )
        .await
        .unwrap();
    let id = definition.id;
    assert!(
        workflows
            .definition(actor, false, id)
            .await
            .unwrap()
            .is_none()
    );
    grant(source).await;
    assert_eq!(
        workflows.definition(actor, false, id).await.unwrap(),
        Some(definition.clone())
    );

    let finish = async |trigger: &str, status: &str, uncertain: bool| {
        let run = Uuid::now_v7();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("INSERT INTO scriptruns(id,scriptid,scriptname,codehash,codesnapshot,runasactorid,status,timeoutseconds,trigger)
            VALUES($1,$2,'test','','',$3,'Running',60,$4)")
            .bind(run).bind(source).bind(actor.value()).bind(trigger).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "UPDATE scriptruns SET status=$2,outcomeuncertain=$3,finishedat=now() WHERE id=$1",
        )
        .bind(run)
        .bind(status)
        .bind(uncertain)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    };
    finish("Manual", "Failed", true).await;
    finish("Workflow", "Failed", false).await;
    finish("Manual", "Succeeded", false).await;
    assert!(workflows.claim_trigger().await.unwrap().is_none());
    finish("Schedule", "Failed", false).await;
    let pending = workflows.claim_trigger().await.unwrap().unwrap();
    assert_eq!(pending.definition, definition);
    assert!(!pending.scheduled);
    // Simulate an existing pending occurrence whose source was marked
    // unconfirmed by migration after an interrupted execution.
    sqlx::query("UPDATE scriptruns SET outcomeuncertain=true WHERE id=(SELECT sourcerunid FROM workflowpending WHERE requestid=$1)")
        .bind(pending.request).execute(&pool).await.unwrap();
    let interrupted = Plan {
        definition: definition.clone(),
        trigger: Some("Event".into()),
        steps: vec![],
        revisions: [(0, 0)].into(),
    };
    assert!(matches!(
        workflows
            .insert_plan(pending.request, actor, targets, 0, 0, Some(interrupted))
            .await,
        Err(citadel_workflows::WorkflowError::Changed)
    ));
    finish("Webhook", "Failed", false).await;
    let pending_key = async || {
        sqlx::query_scalar::<_, Uuid>("SELECT requestid FROM workflowpending WHERE definitionid=$1")
            .bind(id)
            .fetch_optional(&pool)
            .await
            .unwrap()
    };
    assert_eq!(pending_key().await, Some(pending.request));
    definition.name = "Renamed".into();
    definition = workflows.put(actor, definition).await.unwrap();
    workflows
        .discard_trigger(pending.request, pending.revision)
        .await
        .unwrap();
    assert_eq!(pending_key().await, Some(pending.request));
    // A failed attempt defers the same key across a restart. Another
    // workflow can progress even if the first request keeps failing.
    let restarted = PostgresWorkflows(pool.clone());
    let mut second = definition.clone();
    second.id = Uuid::now_v7();
    second.version = 0;
    let second = workflows.put(actor, second).await.unwrap();
    finish("Manual", "Failed", false).await;
    let next = restarted.claim_trigger().await.unwrap().unwrap();
    assert_eq!(next.definition.id, second.id);
    workflows
        .remove(actor, second.id, second.version)
        .await
        .unwrap();
    assert!(restarted.next_trigger().await.unwrap().is_some());
    sqlx::query("UPDATE workflowpending SET queuedat=now() WHERE requestid=$1")
        .bind(pending.request)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        restarted.claim_trigger().await.unwrap().unwrap().request,
        pending.request
    );
    definition.enabled = Some(false);
    definition = workflows.put(actor, definition).await.unwrap();
    finish("Manual", "Failed", false).await;
    assert!(pending_key().await.is_none());

    definition.enabled = Some(true);
    definition.event = None;
    definition.schedule = Some(Schedule {
        cron: "* * * * *".into(),
        time_zone: "UTC".into(),
    });
    definition = workflows.put(actor, definition).await.unwrap();
    let schedules = PostgresSchedules::new(pool.clone(), Default::default());
    let purpose = SchedulePurpose::Workflow;
    let clock = schedules.one(purpose, id).await.unwrap().unwrap();
    assert!(clock.enabled);
    assert_eq!(clock.cron.as_deref(), Some("* * * * *"));
    assert!(
        schedules
            .page(&[purpose], "", 0, 10, &Default::default())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        schedules
            .counts("Watch script", &Default::default())
            .await
            .unwrap()
            .iter()
            .all(|count| count.purpose != purpose)
    );
    assert!(
        schedules
            .upcoming(
                &[],
                10,
                chrono::Utc::now(),
                Default::default(),
                &Default::default()
            )
            .await
            .unwrap()
            .iter()
            .all(|item| item.purpose != purpose)
    );
    assert!(!workflows.schedule(id, clock.anchor.unwrap()).await.unwrap());
    // Simulate a saved definition predating the current UTC minute.
    sqlx::query(
        "UPDATE workflowdefinitions SET lastscheduledrunat=now()-interval '2 minutes' WHERE id=$1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    let minute = async || {
        sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>("SELECT date_trunc('minute',now())")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    definition.description = Some("Scheduled".into());
    definition = workflows.put(actor, definition).await.unwrap();
    let now = minute().await;
    let (a, b) = tokio::join!(workflows.schedule(id, now), restarted.schedule(id, now));
    let accepted = [a.unwrap(), b.unwrap()];
    if !accepted.contains(&true) {
        let next = minute().await;
        assert!(next > now);
        assert!(workflows.schedule(id, next).await.unwrap());
    } else {
        assert_ne!(accepted[0], accepted[1]);
    }
    let request = workflows.claim_trigger().await.unwrap().unwrap();
    assert!(request.scheduled);
    definition.positions = vec![[1, 2], [3, 4]];
    definition = workflows.put(actor, definition).await.unwrap();
    assert_eq!(pending_key().await, Some(request.request));
    let mut plan = Plan {
        definition,
        trigger: Some("Event".into()),
        steps: vec![],
        revisions: [(0, 0)].into(),
    };
    assert!(
        workflows
            .insert_plan(request.request, actor, targets, 0, 0, Some(plan.clone()))
            .await
            .is_err()
    );
    // Failed consumption must roll back, leaving the original key usable.
    plan.trigger = Some("Schedule".into());
    let run = workflows
        .insert_plan(request.request, actor, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    assert_eq!(run.id, request.request);
    assert!(pending_key().await.is_none());
    assert!(!workflows.schedule(id, now).await.unwrap());
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_history_limits_visible_runs_after_authorization_and_keeps_old_active_runs() {
    use citadel_adapters::persistence::postgres::workflows::PostgresWorkflows;
    use citadel_primitives::ResourceType;
    use citadel_workflows::WorkflowRepository;

    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    sqlx::query("SET plan_cache_mode = force_generic_plan")
        .execute(&pool)
        .await
        .unwrap();
    let store = PostgresWorkflows(pool.clone());
    let owner = ActorId::new(Uuid::now_v7());
    let script = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(owner.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(uuidv7(),$1,4,$2,$3,0)")
        .bind(owner.value()).bind(script).bind(ResourceType::Script as i32).execute(&pool).await.unwrap();

    // All rows in each batch tie on start time. A page of newer inaccessible
    // runs must not hide the older completed or even older active runs.
    let insert = async |count: i32, days: i32, active: bool, target: Uuid| {
        let plan = json!({
            "definition":{
                "id":Uuid::now_v7(), "version":1, "name":"Check",
                "targets":{"stack":null,"policy":null,"rules":{}},
                "nodes":[{"kind":"Script","scriptId":target}]
            },
            "revisions":{"0":0}
        });
        let mut ids = sqlx::query_scalar::<_,Uuid>(
            "INSERT INTO workflowruns(id, actorid, stackversion, policyversion, stage, plan, startedat, status, finishedat)
             SELECT uuidv7(),$1,0,0,'Script',jsonb_set($5::jsonb,'{definition,id}',to_jsonb(uuidv7())),
                    now()-$3::integer*interval '1 day',
                    CASE WHEN $4::boolean THEN 'Running' ELSE 'Succeeded' END,
                    CASE WHEN NOT $4 THEN now() END
             FROM generate_series(1,$2::integer) RETURNING id")
            .bind(owner.value()).bind(count).bind(days).bind(active).bind(plan)
            .fetch_all(&pool).await.unwrap();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        ids
    };
    let restricted = Uuid::now_v7();
    let hidden_active = insert(1, 4, true, restricted).await;
    let active = insert(2, 3, true, script).await;
    let visible = insert(110, 2, false, script).await;
    let hidden = insert(105, 1, false, restricted).await;
    let recent = async |admin| {
        store
            .list(owner, admin, None, None)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(recent(false).await, [&active[..], &visible[..98]].concat());
    assert_eq!(
        recent(true).await,
        [&active[..], &hidden_active[..], &hidden[..97]].concat()
    );
    let outside_page = visible[109];
    // A previous revision can have a different target. Pick the latest
    // authorized run even beyond the global window and exclude hidden rows.
    use citadel_workflows::WorkflowDefinitions;
    sqlx::query("INSERT INTO workflowdefinitions(id,actorid,rowversion,definition)
        SELECT (plan->'definition'->>'id')::uuid,actorid,1,plan->'definition' FROM workflowruns WHERE id=$1")
        .bind(outside_page).execute(&pool).await.unwrap();
    sqlx::query("UPDATE workflowruns SET plan=jsonb_set(plan,'{definition,id}',(SELECT plan->'definition'->'id' FROM workflowruns WHERE id=$1)) WHERE id=$2")
        .bind(outside_page).bind(hidden[0]).execute(&pool).await.unwrap();
    for (admin, expected) in [(false, outside_page), (true, hidden[0])] {
        let catalog = store.catalog(owner, admin, None, &[]).await.unwrap();
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].last_run.as_ref().unwrap().id, expected);
    }
    for (run_id, allowed) in [(outside_page, true), (hidden[1], false)] {
        let definition = sqlx::query_scalar::<_, Uuid>(
            "SELECT (plan->'definition'->>'id')::uuid FROM workflowruns WHERE id=$1",
        )
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let runs = store
            .definition_runs(owner, false, definition)
            .await
            .unwrap();
        assert_eq!(
            runs.into_iter().map(|r| r.id).collect::<Vec<_>>(),
            allowed.then_some(run_id).into_iter().collect::<Vec<_>>()
        );
    }
    assert_eq!(
        store
            .list(owner, false, Some(outside_page), None)
            .await
            .unwrap()[0]
            .id,
        outside_page
    );
    assert!(
        store
            .list(owner, false, Some(hidden[0]), None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .list(
                ActorId::new(SYSTEM_ACTOR_ID),
                true,
                Some(outside_page),
                None
            )
            .await
            .unwrap()
            .is_empty()
    );
    // A type-wide read grant can make the newer revision visible, but
    // granting access to a different resource type must have no effect.
    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO roles(id,name,roletype) VALUES($1,$1::text,'Custom')")
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(owner.value())
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    for (kind, expected) in [
        (ResourceType::Deployment, outside_page),
        (ResourceType::Script, hidden[0]),
    ] {
        sqlx::query(
            "INSERT INTO permissions(id,permissionlevel,resourcetype,roleid,specificpermissions)
            VALUES(uuidv7(),1,$1,$2,0)",
        )
        .bind(kind as i32)
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
        let catalog = store.catalog(owner, false, None, &[]).await.unwrap();
        assert_eq!(catalog[0].last_run.as_ref().unwrap().id, expected);
    }
    assert_eq!(recent(false).await, recent(true).await);
    sqlx::query("UPDATE actors SET isenabled=false WHERE id=$1")
        .bind(owner.value())
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .catalog(owner, false, None, &[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(recent(true).await.is_empty());
    assert!(
        store
            .list(owner, true, Some(outside_page), None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_dispatch_excludes_busy_runs_and_preserves_a_short_delay() {
    use citadel_adapters::persistence::postgres::workflows::PostgresWorkflows;
    use citadel_workflows::WorkflowRepository;
    let (pool, _, actor, _) = concurrency_fixture().await;
    let store = PostgresWorkflows(pool.clone());
    let mut busy = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM workflowruns WHERE finishedat IS NULL OR alertstatus='Pending'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let first = Uuid::now_v7();
    let second = Uuid::now_v7();
    for id in [first, second] {
        let plan = json!({
            "definition":{"id":id,"version":1,"name":"Queue",
                "targets":{"rules":{}},
                "nodes":[{"kind":"Script","scriptId":Uuid::now_v7()},{"kind":"Delay","seconds":3}]},
            "steps":[{"id":"one","status":"Running","withinHealthWindow":false},
                {"id":"two","status":"Running","withinHealthWindow":false}],
            "revisions":{"0":1}
        });
        sqlx::query("INSERT INTO workflowruns(id, actorid, stackversion,policyversion,stage,plan,nextcheck)
            VALUES($1,$2,0,0,'Script',jsonb_set($3,'{steps,1,resumeAt}',to_jsonb(clock_timestamp()+interval '3 seconds')),now()-interval '1 minute')")
            .bind(id).bind(actor.value()).bind(plan).execute(&pool).await.unwrap();
    }
    let pending = Uuid::now_v7();
    let failed = json!({
        "definition": {"id":pending,"version":1,"name":"Alert queue",
            "targets":{"rules":{"failure":Uuid::now_v7()}},
            "nodes":[{"kind":"Script","scriptId":Uuid::now_v7()}]},
        "steps":[{"id":"one","status":"Failed","withinHealthWindow":false}],
        "revisions":{"0":1}
    });
    let deadline = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>(
        "INSERT INTO workflowruns(id,actorid,stackversion,policyversion,stage,status,plan,finishedat,alertstatus,nextcheck)
        VALUES($1,$2,0,0,'Script','Failed',$3,now(),'Pending',now()-interval '2 minutes') RETURNING nextcheck"
    )
    .bind(pending)
    .bind(actor.value())
    .bind(failed)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(store.next_check(&busy).await.unwrap(), Some(deadline));
    // A locked alert cannot stall unrelated active work. Once available,
    // the older alert must still win over the other ready run.
    let mut held = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM workflowruns WHERE id=$1 FOR UPDATE")
        .bind(pending)
        .execute(&mut *held)
        .await
        .unwrap();
    let a = tokio::time::timeout(std::time::Duration::from_secs(2), store.due(&busy))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(a.id, first);
    held.rollback().await.unwrap();
    assert_eq!(store.due(&busy).await.unwrap().unwrap().id, pending);
    busy.push(pending);
    busy.push(a.id);
    // Cancellation resets the deadline even if a controller is still reconciling.
    store.cancel(actor, a.id).await.unwrap();
    assert!(!store.save(&a).await.unwrap());
    let b = store.due(&busy).await.unwrap().unwrap();
    assert_eq!(b.id, second);
    assert_eq!(
        store.next_check(&busy).await.unwrap(),
        b.plan.as_ref().unwrap().steps[1].resume_at
    );
    busy.push(b.id);
    assert!(store.due(&busy).await.unwrap().is_none());
    assert!(store.next_check(&busy).await.unwrap().is_none());
    busy.retain(|id| *id != first);
    let cancelled = store.due(&busy).await.unwrap().unwrap();
    assert_eq!(cancelled.id, first);
    assert!(cancelled.cancel_requested);
}
