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
    let store = PostgresStackRepository::new(pool.clone());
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
    assert!(
        store
            .releases(actor, true, created.id)
            .await
            .unwrap()
            .is_empty(),
        "editing preserves the current version until the next apply"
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
    assert_eq!(releases.len(), 1);
    assert!(
        releases[0]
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
        releases[0].spec.common().project_name.as_ref(),
        Some(&first_claim.project_name)
    );
    // Releases recorded before project identity was pinned still use the deployed reservation.
    let mut historical = releases[0].spec.clone();
    historical.common_mut().project_name = None;
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(releases[0].id)
        .bind(historical.to_storage_value().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let rollback = store
        .claim_apply(actor, true, created.id, Some(releases[0].id), None)
        .await
        .unwrap();
    assert_eq!(rollback.project_name, first_claim.project_name);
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
        "SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackRollback' ORDER BY createdat DESC LIMIT 1",
    )
    .bind(created.id)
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
                stack: citadel_stacks::CreateStack {
                    name: failed_import_name.clone(),
                    platform_id,
                    description: None,
                    spec: spec("redis:alpine", Some("missing-project")),
                    tag_ids: Vec::new(),
                    stack_source: citadel_stacks::StackSource::WebEditor,
                    drift_policy: None,
                    duplicate_source: None,
                },
                project_name: format!("missing-project-{suffix}"),
                import_kind: StackImportKind::ComposeProject,
                preview_fingerprint: "sha256:fixture".to_owned(),
            },
            &StackImportClaim {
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
        stack: citadel_stacks::CreateStack {
            name: format!("compose-import-{suffix}"),
            platform_id: swarm_platform_id,
            description: None,
            spec: spec("nginx:alpine", Some(&namespace)),
            tag_ids: Vec::new(),
            stack_source: citadel_stacks::StackSource::WebEditor,
            drift_policy: None,
            duplicate_source: None,
        },
        project_name: namespace.clone(),
        import_kind: StackImportKind::ComposeProject,
        preview_fingerprint: "fixture".into(),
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
                spec: compose_input.stack.spec.clone(),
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
                stack: citadel_stacks::CreateStack {
                    name: format!("imported-{suffix}"),
                    platform_id: swarm_platform_id,
                    description: Some("Imported fixture".to_owned()),
                    spec: spec("nginx:alpine", Some(&namespace)),
                    tag_ids: Vec::new(),
                    stack_source: citadel_stacks::StackSource::WebEditor,
                    drift_policy: None,
                    duplicate_source: None,
                },
                project_name: namespace.clone(),
                import_kind: StackImportKind::SwarmStack,
                preview_fingerprint: "sha256:fixture".to_owned(),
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
    let git_stack = store
        .create(
            actor,
            true,
            &CreateStack {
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
            },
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
            Some(stacks.releases(actor, true, stack.id).await.unwrap()[0].id)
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
    let store = PostgresStackRepository::new(pool.clone());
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
        let (_pool, store, actor, stack) = concurrency_fixture().await;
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
        assert_eq!(history.len(), usize::from(mode == "failed edit"), "{mode}");
        apply(None, vec![]).await;
        let history = store.releases(actor, true, id).await.unwrap();
        assert_eq!(history.len(), 1, "{mode}");
        assert_eq!(history[0].version, "1", "{mode}");
        assert_eq!(history[0].spec.compose_file(), initial, "{mode}");
        let restored = apply(Some(history[0].id), vec![]).await;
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
    assert!(matches!(
        store
            .claim_apply(
                actor,
                true,
                stack.id,
                Some(current.current_stack_release_id),
                None
            )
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
    let store = PostgresStackRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    ));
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
                let count: i64 =
                    sqlx::query_scalar("SELECT count(*) FROM stackfilerevisions WHERE stackid=$1")
                        .bind(mixed.id)
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                assert_eq!(count, 1);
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
async fn host_link_review_and_offline_removal_do_not_authorize_apply_or_delete() {
    host_lifecycle(HostScenario::Deployment).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_pre_dispatch_denial_and_late_storage_break_cannot_confirm_or_replay() {
    host_lifecycle(HostScenario::Storage).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_temporary_overlap_does_not_transfer_an_approval_or_block_a_later_eligible_batch() {
    host_lifecycle(HostScenario::Overlap).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_revocation_before_and_after_a_permit_and_logout_never_confirm_stale_work() {
    host_lifecycle(HostScenario::Authority).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_concurrent_platform_aliases_cannot_reserve_one_project_or_source_tree_twice() {
    host_lifecycle(HostScenario::Aliases).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_reselecting_the_original_graph_keeps_private_paths_and_objects_denied() {
    host_lifecycle(HostScenario::PrivateRoles).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_restored_save_requires_fresh_recovery_and_never_resumes_the_old_claim() {
    host_lifecycle(HostScenario::RestoredSave).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_late_write_after_reselection_fences_the_old_save_and_allows_journal_review() {
    host_lifecycle(HostScenario::LateSave).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_interrupted_state_only_suspends_the_unverified_member_and_stops_the_batch() {
    host_lifecycle(HostScenario::InterruptedState).await
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn host_project_path_is_private_and_consumed_only_on_link() {
    host_lifecycle(HostScenario::ProjectFile).await
}

enum HostScenario {
    ProjectFile,
    PrivateRoles,
    RestoredSave,
    LateSave,
    InterruptedState,
    Aliases,
    Authority,
    Deployment,
    Storage,
    Overlap,
}

async fn host_lifecycle(scenario: HostScenario) {
    let late_storage = matches!(scenario, HostScenario::Storage);
    let overlap = matches!(
        scenario,
        HostScenario::Overlap | HostScenario::InterruptedState
    );
    use citadel_stacks::host::{Capture, Input, SourceAction, SourceCaller, SourceState};
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let store = PostgresStackRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    ));
    let host = store.host_sources().unwrap();
    let platform = Uuid::now_v7();
    let actor = Uuid::now_v7();
    let suffix = actor.simple().to_string();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdat,createdbyactorid,email,name) VALUES($1,$2,CURRENT_TIMESTAMP,$3,$4,$5)")
        .bind(Uuid::now_v7()).bind(actor).bind(SYSTEM_ACTOR_ID).bind(format!("host-{suffix}@example.test")).bind(format!("host-{suffix}"))
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',1,0,1,$3,0,$4,'Online',0)")
        .bind(platform).bind(format!("local-{suffix}")).bind(format!("platform-{suffix}"))
        .bind(json!({"$type":"Docker","daemonId":suffix})).execute(&pool).await.unwrap();
    let session = Uuid::now_v7();
    sqlx::query("INSERT INTO refreshtokens(id,createdat,expiresat,userid) SELECT $1,now(),now()+interval '1 hour',id FROM users WHERE actorid=$2")
        .bind(session).bind(actor).execute(&pool).await.unwrap();
    let caller = SourceCaller {
        session: citadel_stacks::host::SourceSession {
            id: session,
            expires: chrono::Utc::now().timestamp() + 1800,
        },
        actor: ActorId::new(actor),
        credential: Uuid::now_v7(),
        administrator: true,
    };
    assert!(
        host.authorize_source(caller, platform, SourceAction::Link)
            .await
            .is_err()
    );
    // Stack Create and even legacy Apply do not confer source access. A
    // grant on a second Platform must never fill a missing bit here.
    use citadel_primitives::{ResourceType, SpecificPermission};
    let role = Uuid::now_v7();
    let mut stale_session = caller;
    stale_session.session.id = Uuid::now_v7();
    assert!(matches!(
        host.authorize_source(stale_session, platform, SourceAction::Link)
            .await,
        Err(citadel_stacks::StackError::Forbidden)
    ));
    let user = SourceCaller {
        administrator: false,
        ..caller
    };
    let alias = Uuid::now_v7();
    sqlx::query("INSERT INTO roles(id,name,roletype) VALUES($1,$1::text,'Custom')")
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(actor)
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO permissions(id,permissionlevel,resourcetype,roleid,specificpermissions) VALUES($1,4,$2,$3,$4)")
        .bind(Uuid::now_v7()).bind(ResourceType::Stack as i32).bind(role)
        .bind(SpecificPermission::Apply as i32).execute(&pool).await.unwrap();
    let read = SpecificPermission::HostStackSources as i32;
    let manage = SpecificPermission::ManageHostStackSources as i32;
    for (id, bits) in [(platform, 0), (alias, read | manage)] {
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,2,$3,$4,$5)")
            .bind(Uuid::now_v7()).bind(actor).bind(id).bind(ResourceType::Platform as i32)
            .bind(bits).execute(&pool).await.unwrap();
    }
    assert!(matches!(
        host.authorize_source(user, platform, SourceAction::Discover)
            .await,
        Err(citadel_stacks::StackError::Forbidden)
    ));
    for bits in [read, read | manage, 0] {
        sqlx::query(
            "UPDATE resourceaccesses SET specificpermissions=$1 WHERE actorid=$2 AND resourceid=$3",
        )
        .bind(bits)
        .bind(actor)
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            host.authorize_source(user, platform, SourceAction::Discover)
                .await
                .is_ok(),
            bits != 0
        );
        assert_eq!(
            host.authorize_source(user, platform, SourceAction::Link)
                .await
                .is_ok(),
            bits == read | manage
        );
    }
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(actor)
        .bind(citadel_identity::ADMIN_ROLE_ID)
        .execute(&pool)
        .await
        .unwrap();
    let approval = Uuid::now_v7();
    let root = if matches!(scenario, HostScenario::ProjectFile) {
        format!("project-{}", approval.simple())
    } else {
        "apps".into()
    };
    let spec:StackSpec=serde_json::from_value(json!({"$type":"Host","rootId":root,"projectDirectory":"photos","projectName":"family_photos","composePaths":["compose.yaml"],"envMode":"None"})).unwrap();
    let StackSpec::Host(selection) = spec.clone() else {
        panic!()
    };
    let capture = |text: &str| Capture {
        private_inputs: Default::default(),
        project: None,
        model: None,
        verified_project_mapping: None,
        binds: vec![citadel_stacks::host::BindEvidence {
            object: None,
            source: "data".into(),
            target: "/data".into(),
            directory: true,
            read_only: false,
            creation: Some(true),
            effective: true,
            service: "web".into(),
            identities: vec!["1:4".into()],
        }],
        tree: "1:2".into(),
        mapping: "1:1".into(),
        selection: selection.clone(),
        inputs: vec![Input {
            optional: false,
            role: "compose".into(),
            path: "compose.yaml".into(),
            identity: "1:3".into(),
            contents: Some(text.into()),
        }],
    };
    let input = CreateStack {
        name: format!("Host-{suffix}"),
        platform_id: platform,
        description: None,
        stack_source: StackSource::Host,
        spec,
        tag_ids: vec![],
        duplicate_source: None,
        drift_policy: Some(
            StackDriftPolicy {
                mode: citadel_stacks::StackDriftMode::Disabled,
                ..Default::default()
            }
            .normalized(),
        ),
    };
    let target = || {
        host.authorize_source(
            caller,
            platform,
            selection.selection_action(SourceAction::Link),
        )
    };
    let discover = || host.authorize_source(caller, platform, SourceAction::Discover);
    if matches!(scenario, HostScenario::ProjectFile) {
        assert!(target().await.is_err());
        let ordinary = host
            .authorize_source(caller, platform, SourceAction::Link)
            .await
            .unwrap();
        let directory = citadel_stacks::host::HostDirectory {
            preview_revision: Some(selection.preview_revision(["1:3"]).unwrap()),
            approval,
            id: root,
            path: "/opt/photos".into(),
            identity: Some("1:2".into()),
            project: vec![citadel_stacks::host::ProjectGrant {
                path: "data".into(),
                directory: true,
                read_only: false,
            }],
        };
        host.stage_project(caller, ordinary, directory.clone())
            .await
            .unwrap();
        let expires: i64 = sqlx::query_scalar(
            "SELECT extract(epoch FROM expiresat)::bigint FROM hoststackprojectpaths WHERE id=$1",
        )
        .bind(approval)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(expires, caller.session.expires);
        assert!(discover().await.unwrap().directories.is_empty());
        assert!(target().await.unwrap().directories == [directory]);
        let mut stale = capture("changed");
        stale.inputs[0].identity = "1:9".into();
        assert!(matches!(
            host.preview_link(caller, target().await.unwrap(), stale, false)
                .await,
            Err(citadel_stacks::StackError::Conflict(_))
        ));
        let mut changed = capture("changed");
        changed.binds[0].read_only = true;
        assert!(matches!(
            host.preview_link(caller, target().await.unwrap(), changed, false)
                .await,
            Err(citadel_stacks::StackError::ProjectIdentityChanged)
        ));
        for other in [
            SourceCaller {
                administrator: false,
                ..caller
            },
            SourceCaller {
                credential: Uuid::now_v7(),
                ..caller
            },
        ] {
            assert!(
                host.authorize_source(other, platform, SourceAction::Project(approval))
                    .await
                    .is_err()
            );
        }
    }
    if !matches!(scenario, HostScenario::ProjectFile) {
        assert!(target().await.unwrap().directories.is_empty());
    }
    let review = host
        .preview_link(
            caller,
            target().await.unwrap(),
            capture("secret-canary"),
            false,
        )
        .await
        .unwrap();
    if matches!(scenario, HostScenario::ProjectFile) {
        // Simulate leaving the review open longer than the old five-minute limit.
        // The checks below must still reject changed files and credentials.
        let expires: i64 = sqlx::query_scalar(
            "UPDATE hoststackreviews SET issuedat=issuedat-interval '10 minutes' WHERE id=$1
             RETURNING extract(epoch FROM expiresat)::bigint",
        )
        .bind(review)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(expires, caller.session.expires);
    }
    if matches!(scenario, HostScenario::Aliases) {
        sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
            SELECT $2,$3,connectortype,cpucount,imagecount,memtotal,$4,networkcount,platformdescriptor,status,volumecount
            FROM platforms WHERE id=$1")
            .bind(platform).bind(alias).bind(format!("alias-{suffix}")).bind(format!("alias-platform-{suffix}"))
            .execute(&pool).await.unwrap();
        let other = host
            .authorize_source(caller, alias, SourceAction::Link)
            .await
            .unwrap();
        let second = host
            .preview_link(caller, other.clone(), capture("secret-canary"), false)
            .await
            .unwrap();
        let (one, two) = tokio::join!(
            host.link(
                caller,
                target().await.unwrap(),
                input.clone(),
                capture("secret-canary"),
                false,
                review
            ),
            host.link(
                caller,
                other.clone(),
                CreateStack {
                    name: format!("Alias-{suffix}"),
                    platform_id: alias,
                    ..input.clone()
                },
                capture("secret-canary"),
                false,
                second
            )
        );
        let (winner, loser) = match (one, two) {
            (Ok(id), Err(citadel_stacks::StackError::ProjectInUse)) => (id, other),
            (Err(citadel_stacks::StackError::ProjectInUse), Ok(id)) => {
                (id, target().await.unwrap())
            }
            _ => panic!("Concurrent alias reservations must have exactly one winner"),
        };
        let persisted =
            sqlx::query_scalar::<_, Uuid>("SELECT stackid FROM hoststacklinks WHERE daemonid=$1")
                .bind(&suffix)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(persisted, vec![winner]);
        assert!(
            host.authorize_source(caller, loser.platform, SourceAction::Review(winner))
                .await
                .is_err()
        );
        let mut tree = capture("secret-canary");
        tree.selection = serde_json::from_value(json!({"rootId":"apps","projectDirectory":"photos","projectName":"other_project","composePaths":["compose.yaml"],"envMode":"None"})).unwrap();
        let mut project = capture("secret-canary");
        project.tree = "1:999".into();
        for conflicting in [tree, project] {
            assert!(matches!(
                host.preview_link(caller, loser.clone(), conflicting, false)
                    .await,
                Err(citadel_stacks::StackError::ProjectInUse)
            ));
        }
        let current = store
            .get_authorized(caller.actor, true, winner)
            .await
            .unwrap();
        host.unmanage(caller, winner, current.row_version, "family_photos".into())
            .await
            .unwrap();
        pool.close().await;
        return;
    }
    assert!(store.create(caller.actor, true, &input).await.is_err());
    assert!(
        host.link(
            caller,
            target().await.unwrap(),
            input.clone(),
            capture("changed"),
            false,
            review
        )
        .await
        .is_err()
    );
    assert!(
        host.link(
            SourceCaller {
                credential: Uuid::now_v7(),
                ..caller
            },
            target().await.unwrap(),
            input.clone(),
            capture("secret-canary"),
            false,
            review
        )
        .await
        .is_err()
    );
    let id = host
        .link(
            caller,
            target().await.unwrap(),
            input.clone(),
            capture("secret-canary"),
            false,
            review,
        )
        .await
        .unwrap();
    let linked = store.get_authorized(caller.actor, true, id).await.unwrap();
    assert_eq!(linked.status, StackReleaseStatus::Created);
    assert_eq!(linked.spec.as_ref(), Some(&input.spec));
    assert!(linked.host_source_access.review && linked.host_source_access.manage);
    if matches!(scenario, HostScenario::ProjectFile) {
        assert!(target().await.is_err());
        assert!(discover().await.unwrap().directories.is_empty());
        let authorized = host
            .authorize_source(caller, platform, SourceAction::Review(id))
            .await
            .unwrap();
        assert_eq!(authorized.directories.len(), 1);
        assert_eq!(authorized.directories[0].project[0].path, "data");
        assert!(authorized.directories[0].preview_revision.is_none());
        host.unmanage(caller, id, linked.row_version, "family_photos".into())
            .await
            .unwrap();
        let present: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT FROM hoststackprojectpaths WHERE id=$1)")
                .bind(approval)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!present);
        pool.close().await;
        return;
    }
    if matches!(scenario, HostScenario::PrivateRoles) {
        let current = || host.authorize_source(caller, platform, SourceAction::Change(id));
        let graph = |include: bool| {
            let mut source = capture("secret-canary");
            if include {
                source.inputs[0].contents = Some("services: {web: {env_file: private.yml}}".into());
                source.inputs.push(Input {
                    role: "env_file".into(),
                    path: "private.yml".into(),
                    optional: false,
                    identity: "1:77:42".into(),
                    contents: Some("private-value".into()),
                });
            }
            source
        };
        let dependency = citadel_stacks::host::ProjectInput {
            path: "private.yml".into(),
            role: "env_file".into(),
        };
        let mut previous: Option<citadel_stacks::host::Target> = None;
        for include in [true, false] {
            let preview = host
                .change_selection(caller, current().await.unwrap(), id, graph(include), None)
                .await
                .unwrap();
            host.change_selection(
                caller,
                current().await.unwrap(),
                id,
                graph(include),
                preview.review,
            )
            .await
            .unwrap();
            let editor = host
                .editor_context(caller, SourceAction::Reveal(id))
                .await
                .unwrap();
            assert!(editor.target == current().await.unwrap());
            assert_eq!(dependency.matches(&editor.inputs), include);
            assert!(editor.inputs.iter().all(|file| file.content.is_none()));
            if let Some(target) = previous.take() {
                // A late successful reply or error can no longer be delivered.
                for viewed in [Some(dependency.clone()), None] {
                    assert!(matches!(
                        host.finish_input(caller, id, target.clone(), viewed).await,
                        Err(citadel_stacks::StackError::ProjectIdentityChanged)
                    ));
                }
            }
            host.finish_input(caller, id, editor.target.clone(), None)
                .await
                .unwrap();
            let viewed = host
                .finish_input(caller, id, editor.target.clone(), Some(dependency.clone()))
                .await;
            if include {
                viewed.unwrap();
            } else {
                assert!(matches!(viewed, Err(citadel_stacks::StackError::Forbidden)));
            }
            previous = Some(editor.target.clone());
            let roles = editor.target.link.unwrap().private_inputs;
            assert!(!roles.allows_document("private.yml", "1:90"));
            assert!(!roles.allows_document("renamed.yml", "1:77"));
            assert!(roles.allows_document("compose.yaml", "1:3"));
        }
        let check = host.next_observation().await.unwrap().unwrap();
        let approved = check.baseline.unwrap();
        assert_eq!(approved.inputs.len(), 1);
        assert!(
            !approved
                .private_inputs
                .allows_document("renamed.yml", "1:77")
        );
        assert!(check.comparison.is_none());
        // A verified root-to-project mapping change must preserve the
        // active graph as well as the distinct comparison baseline.
        let mut scoped = graph(false);
        scoped.verified_project_mapping = Some("scoped".into());
        host.compare(caller, current().await.unwrap(), id, scoped)
            .await
            .unwrap();
        let updated = current().await.unwrap().link.unwrap();
        assert_eq!(updated.mapping, "scoped");
        assert!(
            !updated
                .private_inputs
                .allows_document("renamed.yml", "1:77")
        );
        sqlx::query("UPDATE hoststacklinks SET nextsourcecheck=now() WHERE stackid=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let comparison = host.next_observation().await.unwrap().unwrap();
        assert_eq!(comparison.baseline.unwrap().mapping, "scoped");
        assert!(comparison.comparison.is_none());
        let version = store
            .get_authorized(caller.actor, true, id)
            .await
            .unwrap()
            .row_version;
        host.unmanage(caller, id, version, "family_photos".into())
            .await
            .unwrap();
        pool.close().await;
        return;
    }
    // Already has Stack Execute and grants on an unrelated Platform.
    sqlx::query("DELETE FROM actorroles WHERE actorid=$1 AND roleid=$2")
        .bind(actor)
        .bind(citadel_identity::ADMIN_ROLE_ID)
        .execute(&pool)
        .await
        .unwrap();
    for bits in [0, read, manage, read | manage] {
        sqlx::query(
            "UPDATE resourceaccesses SET specificpermissions=$1 WHERE actorid=$2 AND resourceid=$3",
        )
        .bind(bits)
        .bind(actor)
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
        let scoped = store.get_authorized(user.actor, false, id).await.unwrap();
        assert_eq!(scoped.host_source_access.review, bits & read != 0);
        assert_eq!(scoped.host_source_access.manage, bits & manage != 0);
        assert_eq!(
            host.authorize_source(user, platform, SourceAction::Change(id))
                .await
                .is_ok(),
            bits == read | manage
        );
        assert!(
            host.authorize_source(user, platform, SourceAction::Reveal(id))
                .await
                .is_err()
        );
        assert!(host.decisions(user, id).await.is_err());
        assert_eq!(
            host.authorized_selection(user, SourceAction::Review(id))
                .await
                .is_ok(),
            bits & read != 0
        );
        assert!(
            host.editor_context(user, SourceAction::Reveal(id))
                .await
                .is_err()
        );
        assert!(
            host.editor_context(user, SourceAction::Review(id))
                .await
                .is_err()
        );
        for (action, required) in [
            (SourceAction::Review(id), read),
            (SourceAction::Unmanage(id), manage),
        ] {
            assert_eq!(
                host.authorize_source(user, platform, action).await.is_ok(),
                bits & required != 0
            );
        }
    }
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(actor)
        .bind(citadel_identity::ADMIN_ROLE_ID)
        .execute(&pool)
        .await
        .unwrap();
    let duplicate = CreateStack {
        name: format!("duplicate-{suffix}"),
        stack_source: StackSource::WebEditor,
        spec: self::spec("test", None),
        duplicate_source: Some(citadel_stacks::DuplicateStackSource {
            id,
            name: input.name.clone(),
        }),
        ..input.clone()
    };
    assert!(matches!(
        store.create(caller.actor, true, &duplicate).await,
        Err(citadel_stacks::StackError::NotFound)
    ));
    assert!(
        store
            .claim_apply(caller.actor, true, id, None, None)
            .await
            .is_err()
    );
    assert!(store.claim_delete(caller.actor, true, &[id]).await.is_err());
    assert!(
        store
            .claim_state(
                caller.actor,
                true,
                &[id],
                citadel_stacks::StackAction::Start
            )
            .await
            .is_err()
    );
    let due = || async {
        sqlx::query("UPDATE hoststacklinks SET nextsourcecheck=now() WHERE stackid=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        host.next_observation().await.unwrap().unwrap()
    };
    let initial = due().await;
    assert_eq!(initial.stack, id);
    assert!(initial.baseline.as_ref() == Some(&capture("secret-canary")));
    assert!(host.next_observation().await.unwrap().is_none());
    assert!(
        !host
            .finish_observation(initial, SourceState::Unchanged)
            .await
            .unwrap()
            .changed
    );
    // A revalidated storage graph can coexist with byte-identical inputs.
    // Its presence alone must not create source drift or invalidate a review.
    sqlx::query("UPDATE hoststacklinks SET sealedgraph=sealedbaseline WHERE stackid=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let revalidated = due().await;
    assert!(revalidated.comparison.is_none());
    assert!(
        !host
            .finish_observation(revalidated, SourceState::Unchanged)
            .await
            .unwrap()
            .changed
    );
    sqlx::query("UPDATE hoststacklinks SET sealedgraph=NULL WHERE stackid=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let missing = due().await;
    assert!(
        host.finish_observation(missing, SourceState::Missing)
            .await
            .unwrap()
            .changed
    );
    let replacement_target = host
        .authorize_source(caller, platform, SourceAction::Review(id))
        .await
        .unwrap();
    let mut replaced = capture("secret-canary");
    replaced.binds[0].identities = vec!["1:5".into()];
    let replacement = host
        .compare(caller, replacement_target, id, replaced)
        .await
        .unwrap();
    assert!(replacement.bind_sources_changed && replacement.changed.is_empty());
    use citadel_stacks::host::BindChangeKind;
    assert_eq!(replacement.bind_changes[0].kind, BindChangeKind::Replaced);
    let stale = due().await;
    let earlier = host
        .authorize_source(caller, platform, SourceAction::Review(id))
        .await
        .unwrap();
    let current = host
        .authorize_source(caller, platform, SourceAction::Review(id))
        .await
        .unwrap();
    let diff = host
        .compare(caller, current, id, capture("new"))
        .await
        .unwrap();
    assert_eq!(diff.changed, ["compose.yaml"]);
    assert!(diff.status_changed);
    assert!(!diff.bind_sources_changed);
    assert!(matches!(
        host.compare(caller, earlier, id, capture("secret-canary"))
            .await,
        Err(citadel_stacks::StackError::ProjectIdentityChanged)
    ));
    assert!(
        !host
            .finish_observation(stale, SourceState::Unchanged)
            .await
            .unwrap()
            .changed
    );
    // Fencing an in-flight poll must not lose the prompt membership
    // reconciliation after a deployment. The stale result stays rejected.
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT nextsourcecheck<=now()+interval '3 seconds' FROM hoststacklinks WHERE stackid=$1",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap()
    );
    // A changed winning override must be visible even when the target,
    // service, kind and permissions match. The shadowed path is irrelevant.
    let mut switched = capture("new");
    let mut shadowed = switched.binds[0].clone();
    shadowed.effective = false;
    shadowed.identities = vec!["inactive".into()];
    switched.binds[0].source = "archive".into();
    switched.binds.push(shadowed);
    let fresh = || host.authorize_source(caller, platform, SourceAction::Review(id));
    let comparison = host
        .compare(caller, fresh().await.unwrap(), id, switched)
        .await
        .unwrap();
    assert!(!comparison.status_changed && !comparison.bind_sources_changed);
    assert_eq!(comparison.bind_changes.len(), 1);
    assert_eq!(
        comparison.bind_changes[0].kind,
        BindChangeKind::SourceChanged
    );
    assert_eq!(comparison.bind_changes[0].target, "/data");
    assert!(
        !serde_json::to_string(&comparison.bind_changes)
            .unwrap()
            .contains("archive")
    );
    assert!(
        !host
            .finish_observation(due().await, SourceState::Changed)
            .await
            .unwrap()
            .changed
    );
    let mut changed_options = capture("new");
    changed_options.binds[0].creation = Some(false);
    let comparison = host
        .compare(caller, fresh().await.unwrap(), id, changed_options)
        .await
        .unwrap();
    assert!(!comparison.status_changed && !comparison.bind_sources_changed);
    assert_eq!(
        comparison.bind_changes[0].kind,
        BindChangeKind::OptionsChanged
    );
    let mut moved = capture("new");
    moved.binds[0].target = "/other".into();
    let comparison = host
        .compare(caller, fresh().await.unwrap(), id, moved)
        .await
        .unwrap();
    assert_eq!(
        comparison
            .bind_changes
            .iter()
            .map(|b| b.kind)
            .collect::<Vec<_>>(),
        [BindChangeKind::Added, BindChangeKind::Removed]
    );
    // A remapped destination must not mask replacement of a registered
    // object that the new configuration still mounts.
    let mut relocated = capture("new");
    relocated.binds[0].target = "/other".into();
    relocated.binds[0].identities = vec!["replaced".into()];
    let comparison = host
        .compare(caller, fresh().await.unwrap(), id, relocated)
        .await
        .unwrap();
    assert!(comparison.bind_sources_changed);
    assert!(
        comparison
            .bind_changes
            .iter()
            .any(|change| change.target == "/other" && change.kind == BindChangeKind::Replaced)
    );
    let mut scoped = capture("new");
    scoped.verified_project_mapping = Some("project-only".into());
    let upgraded = host
        .compare(caller, fresh().await.unwrap(), id, scoped)
        .await
        .unwrap();
    assert!(!upgraded.status_changed);
    let upgraded = due().await;
    let mut original = capture("secret-canary");
    original.mapping = "project-only".into();
    assert!(upgraded.baseline.as_ref() == Some(&original));
    assert!(
        !host
            .finish_observation(upgraded, SourceState::Changed)
            .await
            .unwrap()
            .changed
    );
    let observed = store.get_authorized(caller.actor, true, id).await.unwrap();
    assert_eq!(observed.row_version, linked.row_version);
    assert!(matches!(
        observed.stack_update_state,
        citadel_stacks::StackUpdateState::Host {
            source_state: SourceState::Changed,
            last_successful_check: Some(_),
            has_verified_members: false,
            automatic_membership: false,
            deployment_authorized: false,
            pending_count: 0,
        }
    ));
    let private:bool=sqlx::query_scalar("SELECT sealedbaseline NOT LIKE '%secret-canary%' AND confirmedreleaseid IS NULL AND NOT EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=l.generation) FROM hoststacklinks l WHERE stackid=$1")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert!(private);
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let offline = due().await;
    assert!(offline.baseline.is_none());
    assert!(
        host.finish_observation(offline, SourceState::Unavailable)
            .await
            .unwrap()
            .changed
    );
    let retired = due().await;
    // Both emergency controls are available even if a command is outstanding,
    // the daemon is unreachable and the encryption key is unavailable.
    let automatic = Uuid::now_v7();
    let deployment = Uuid::now_v7();
    let independent = PostgresStackRepository::new(pool.clone());
    let offline_host = independent.host_sources().unwrap();
    let attempt = Uuid::now_v7();
    for (kind, decision) in [("Automatic", automatic), ("Deployment", deployment)] {
        sqlx::query("INSERT INTO hoststackdecisions(generation,kind,revision,administratorid,sealedscope,decisionid)
            SELECT generation,$2,1,$3,'unavailable',$4 FROM hoststacklinks WHERE stackid=$1")
            .bind(id).bind(kind).bind(actor).bind(decision).execute(&pool).await.unwrap();
    }
    sqlx::query("UPDATE hoststacklinks SET grantrevision=1,deploymentrevision=1 WHERE stackid=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO hoststackattempts(id,generation,operationkey,actorid,credentialid,purpose,claimfence,grantrevision,deploymentrevision,membershiprevision,sealedevidence,permitid,permitexpiresat)
         SELECT $2,generation,uuidv7(),$3,uuidv7(),'Apply',uuidv7(),1,1,0,'unavailable',uuidv7(),now()+interval '2 minutes' FROM hoststacklinks WHERE stackid=$1")
        .bind(id).bind(attempt).bind(actor).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO hoststackmembers(generation,daemonid,containerid,service,replica,proof,grantrevision,sealedevidence,suspended)
         SELECT generation,daemonid,repeat('b',64),'web',1,'Automatic',1,'unavailable',false FROM hoststacklinks WHERE stackid=$1")
        .bind(id).execute(&pool).await.unwrap();
    assert!(
        offline_host
            .revoke(
                user,
                id,
                automatic,
                citadel_stacks::host::HostDecision::Automatic
            )
            .await
            .is_err()
    );
    assert!(
        offline_host
            .revoke(
                caller,
                id,
                Uuid::now_v7(),
                citadel_stacks::host::HostDecision::Automatic
            )
            .await
            .is_err()
    );
    assert_eq!(
        offline_host.decisions(caller, id).await.unwrap().automatic,
        Some(automatic)
    );
    offline_host
        .revoke(
            caller,
            id,
            automatic,
            citadel_stacks::host::HostDecision::Automatic,
        )
        .await
        .unwrap();
    assert!(
        offline_host
            .revoke(
                caller,
                id,
                deployment,
                citadel_stacks::host::HostDecision::Automatic
            )
            .await
            .is_err()
    );
    // Retrying the same reference must not affect a newer decision.
    let version = store
        .get_authorized(caller.actor, true, id)
        .await
        .unwrap()
        .row_version;
    offline_host
        .revoke(
            caller,
            id,
            automatic,
            citadel_stacks::host::HostDecision::Automatic,
        )
        .await
        .unwrap();
    assert_eq!(
        version,
        store
            .get_authorized(caller.actor, true, id)
            .await
            .unwrap()
            .row_version
    );
    let current = offline_host.decisions(caller, id).await.unwrap();
    assert!(current.automatic.is_none());
    assert_eq!(current.deployment, Some(deployment));
    assert!(sqlx::query_scalar::<_,bool>("SELECT suspended AND permitid IS NULL AND settledat IS NULL FROM hoststackmembers JOIN hoststackattempts USING(generation) WHERE id=$1")
        .bind(attempt).fetch_one(&pool).await.unwrap());
    offline_host
        .revoke(
            caller,
            id,
            deployment,
            citadel_stacks::host::HostDecision::Deployment,
        )
        .await
        .unwrap();
    let revoked = offline_host.decisions(caller, id).await.unwrap();
    assert_eq!(revoked.reason.as_deref(), Some("The executor is offline"));
    assert!(revoked.last_verified.is_some());
    assert_eq!(
        revoked,
        citadel_stacks::host::HostDecisions {
            deployment: None,
            ..current
        }
    );
    let current = store.get_authorized(caller.actor, true, id).await.unwrap();
    assert!(
        host.unmanage(caller, id, current.row_version, "family_photos".into())
            .await
            .is_err()
    );
    sqlx::query("UPDATE hoststackattempts SET settledat=now(),decision='Rejected' WHERE id=$1")
        .bind(attempt)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        host.unmanage(caller, id, linked.row_version, "wrong".into())
            .await
            .is_err()
    );
    host.unmanage(caller, id, current.row_version, "family_photos".into())
        .await
        .unwrap();
    assert!(
        !host
            .finish_observation(retired, SourceState::Unavailable)
            .await
            .unwrap()
            .changed
    );
    let gone:bool=sqlx::query_scalar("SELECT NOT EXISTS(SELECT FROM stacks WHERE id=$1) AND NOT EXISTS(SELECT FROM stackswarmnamespacereservations WHERE stackid=$1) AND EXISTS(SELECT FROM activityevents WHERE resourceid=$1 AND eventtype='StackUnmanaged')").bind(id).fetch_one(&pool).await.unwrap();
    assert!(gone);
    sqlx::query("UPDATE platforms SET status='Online' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        host.link(
            caller,
            target().await.unwrap(),
            input.clone(),
            capture("secret-canary"),
            false,
            review
        )
        .await
        .is_err()
    );

    let import = |id: &str| {
        use citadel_stacks::host::{HostInstance, HostModel, HostProject, HostService};
        let mut source = capture("original-private-value");
        source.binds.clear();
        let image = "host-fixture:1".to_string();
        let service = || HostService {
            privileges: Some([1; 32]),
            environment: Default::default(),
            platform: None,
            pull_policy: "never".into(),
            anonymous_storage: false,
            image: image.clone(),
            replicas: 1,
            config_hash: "a".repeat(64),
        };
        source.model = Some(HostModel {
            networks: Default::default(),
            volumes: Default::default(),
            excluded_bindings: Vec::new(),
            consumers: Default::default(),
            scope: [1; 32],
            requires_bindings: false,
            required_bindings: vec![],
            digest: [1; 32],
            version: "5.6.1".into(),
            executable: "trusted".into(),
            cli: "docker compose config".into(),
            services: [("web".into(), service())].into(),
        });
        source.project = Some(HostProject {
            boot: Uuid::from_u128(123),
            storage_breaks: Default::default(),
            images: [(
                "web".into(),
                (format!("sha256:{}", "1".repeat(64)), [1; 32]),
            )]
            .into(),
            name: "family_photos".into(),
            resources: [2; 32],
            continuity: [2; 32],
            volume_identity: None,
            instances: [(
                id.repeat(64),
                HostInstance {
                    service: "web".into(),
                    replica: 1,
                    one_off: false,
                    image: image.clone(),
                    image_id: format!("sha256:{}", "1".repeat(64)),
                    started_at: "2026-01-02T00:00:00Z".into(),
                    state: "running".into(),
                    config_hash: "a".repeat(64),
                    security: [3; 32],
                    contract: [3; 32],
                    automatic_contract: None,
                    bind_create: Default::default(),
                    volumes: Default::default(),
                    mounts: Default::default(),
                },
            )]
            .into(),
        });
        if overlap {
            let model = source.model.as_mut().unwrap();
            model.services.insert("worker".into(), service());
            let project = source.project.as_mut().unwrap();
            project
                .images
                .insert("worker".into(), project.images["web"].clone());
            let mut worker = project.instances[&id.repeat(64)].clone();
            worker.service = "worker".into();
            project.instances.insert("f".repeat(64), worker);
        }
        source
    };
    let before = import("a");
    let mut after = import("a");
    let web = after
        .model
        .as_mut()
        .unwrap()
        .services
        .get_mut("web")
        .unwrap();
    web.privileges = Some([2; 32]);
    web.replicas = 2;
    web.image = "private-registry.invalid/confidential:2".into();
    web.environment.insert("PRIVATE_VARIABLE".into(), [3; 32]);
    let changes = after.summary_since(&before);
    assert_eq!(
        changes,
        [
            "web · replicas 1 → 2",
            "web · image, platform or pull policy changed",
            "web · review privilege settings",
            "web · environment changed · values hidden",
        ]
    );
    if overlap {
        sqlx::query("INSERT INTO containers(id,created,updated,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,composeservicename,composereplicanumber)
            VALUES(uuidv7(),1,1,repeat('f',64),'sha256:'||repeat('1',64),'family_photos-worker-1',$1,'[]','family_photos','Running','worker','1')")
            .bind(platform).execute(&pool).await.unwrap();
    }
    assert!(
        host.preview_link(caller, target().await.unwrap(), import("c"), false)
            .await
            .is_err()
    );
    let row = Uuid::now_v7();
    sqlx::query("INSERT INTO containers(id,created,updated,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,composeservicename,composereplicanumber)
        VALUES($1,1,1,repeat('c',64),'sha256:'||repeat('1',64),'family_photos-web-1',$2,'[]','family_photos','Running','web','1')")
        .bind(row).bind(platform).execute(&pool).await.unwrap();
    let review = host
        .preview_link(caller, target().await.unwrap(), import("c"), false)
        .await
        .unwrap();
    assert!(
        host.link(
            caller,
            target().await.unwrap(),
            input.clone(),
            import("d"),
            false,
            review
        )
        .await
        .is_err()
    );
    assert!(
        host.link(
            caller,
            target().await.unwrap(),
            input.clone(),
            capture("original-private-value"),
            false,
            review
        )
        .await
        .is_err()
    );
    let stack = host
        .link(
            caller,
            target().await.unwrap(),
            input,
            import("c"),
            false,
            review,
        )
        .await
        .unwrap();
    let linked = || host.authorize_source(caller, platform, SourceAction::Change(stack));
    let active = || {
        sqlx::query_scalar::<_, Option<Uuid>>("SELECT stackid FROM containers WHERE id=$1")
            .bind(row)
            .fetch_one(&pool)
    };
    assert_eq!(active().await.unwrap(), None);
    assert!(
        host.activate_import(caller, linked().await.unwrap(), stack, import("d"))
            .await
            .is_err()
    );
    assert_eq!(active().await.unwrap(), None);
    host.activate_import(caller, linked().await.unwrap(), stack, import("c"))
        .await
        .unwrap();
    assert_eq!(active().await.unwrap(), Some(stack));
    if matches!(scenario, HostScenario::InterruptedState) {
        let claim = host
            .claim_control(
                caller,
                stack,
                linked().await.unwrap(),
                citadel_stacks::StackAction::Restart,
                Uuid::from_u128(123),
            )
            .await
            .unwrap();
        assert_eq!(claim.batch.members.len(), 2);
        assert!(host.finish_control(&claim, 2, false).await.is_err());
        assert!(host.finish_control(&claim, 0, true).await.is_err());
        let permit = host.permit_control(&claim, 0).await.unwrap();
        assert_eq!(permit.id, "c".repeat(64));
        host.finish_control(&claim, 0, true).await.unwrap();
        assert_eq!(active().await.unwrap(), None);
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT dockercontainerid FROM containers c WHERE verified_stack_owner(c)=$1"
            )
            .bind(stack)
            .fetch_all(&pool)
            .await
            .unwrap(),
            ["f".repeat(64)]
        );
        assert!(host.permit_control(&claim, 1).await.is_err());
        assert!(host.finish_control(&claim, 2, false).await.is_err());
        let version = store
            .get_authorized(caller.actor, true, stack)
            .await
            .unwrap()
            .row_version;
        assert!(
            host.unmanage(caller, stack, version, "family_photos".into())
                .await
                .is_err()
        );
        pool.close().await;
        return;
    }
    assert!(
        host.activate_import(caller, linked().await.unwrap(), stack, import("c"))
            .await
            .is_err()
    );
    let resource = store
        .get_authorized(caller.actor, true, stack)
        .await
        .unwrap();
    assert!(matches!(
        resource.stack_update_state,
        citadel_stacks::StackUpdateState::Host {
            has_verified_members: true,
            ..
        }
    ));
    assert!(sqlx::query_scalar::<_,bool>("SELECT confirmedreleaseid IS NULL AND NOT EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=l.generation) FROM hoststacklinks l WHERE stackid=$1")
        .bind(stack).fetch_one(&pool).await.unwrap());
    use citadel_stacks::host::{
        EditedFile, HostDecision, HostFile, SaveFile, SaveResult, SaveStatus,
    };
    let file = linked()
        .await
        .unwrap()
        .link
        .unwrap()
        .file_id("compose.yaml");
    let original = || HostFile {
        input: import("c").inputs.remove(0),
        parent: "1:2".into(),
        writable: true,
    };
    let opened = host
        .open_file(caller, linked().await.unwrap(), stack, file, original())
        .await
        .unwrap();
    assert!(opened.writable);
    assert_eq!(opened.original.as_deref(), Some("original-private-value"));
    let operation = Uuid::now_v7();
    let draft = |review| SaveFile {
        file,
        operation,
        guard: opened.guard,
        review,
        version: opened.version,
        contents: "edited-private-value".into(),
    };
    let edit = || {
        let mut candidate = import("c");
        candidate.project = None;
        candidate.inputs[0].contents = Some("edited-private-value".into());
        EditedFile {
            original: original(),
            proposed: Some(candidate),
        }
    };
    let SaveResult::Status(preview) = host
        .save_file(caller, linked().await.unwrap(), stack, draft(None), edit())
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(preview.status, SaveStatus::Review);
    let stolen = SourceCaller {
        credential: Uuid::now_v7(),
        ..caller
    };
    assert!(
        host.save_file(
            stolen,
            linked().await.unwrap(),
            stack,
            draft(preview.review),
            edit()
        )
        .await
        .is_err()
    );
    let SaveResult::Claim(claim) = host
        .save_file(
            caller,
            linked().await.unwrap(),
            stack,
            draft(preview.review),
            edit(),
        )
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(
        host.unmanage(caller, stack, resource.row_version, "family_photos".into())
            .await
            .is_err()
    );
    assert_eq!(
        host.save_status(caller, stack, operation, Some(&draft(preview.review)))
            .await
            .unwrap()
            .unwrap()
            .status,
        SaveStatus::Prepared
    );
    // A pending write hides both document handles and dependency metadata.
    // The writer still needs its recovery handle after a reload.
    let pending = host
        .editor_context(caller, SourceAction::Reveal(stack))
        .await
        .unwrap();
    assert!(pending.selection.is_none() && pending.inputs.is_empty());
    assert_eq!(pending.pending_save, Some(operation));
    assert!(
        host.finish_input(caller, stack, claim.target.clone(), None)
            .await
            .is_err()
    );
    let mut altered = draft(preview.review);
    altered.contents.push('!');
    assert!(
        host.save_status(caller, stack, operation, Some(&altered))
            .await
            .is_err()
    );
    assert!(host.save_permit(&claim).await.is_ok());
    assert!(host.save_permit(&claim).await.is_err());
    if matches!(scenario, HostScenario::RestoredSave) {
        use citadel_stacks::host::RecoveryObservation;
        // Simulate the restored database after the issued permit has expired.
        // The backup suites independently check the actual restore transaction.
        let generation = claim.target.link.as_ref().unwrap().generation;
        sqlx::query("UPDATE hoststacklinks SET requiresreview=true,sourcestate='Unavailable' WHERE generation=$1")
            .bind(generation).execute(&pool).await.unwrap();
        sqlx::query("UPDATE hoststackattempts SET planid=claimfence,claimfence=uuidv7(),recovery='Blocked',
            permitusedat=now()-interval '2 minutes',permitexpiresat=now()-interval '1 minute' WHERE id=$1")
            .bind(claim.id).execute(&pool).await.unwrap();
        assert!(host.settle_save(&claim, SaveStatus::Saved).await.is_err());
        assert!(host.save_permit(&claim).await.is_err());
        let context = host
            .editor_context(caller, SourceAction::Reveal(stack))
            .await
            .unwrap();
        assert!(context.selection.is_none());
        assert!(context.inputs.is_empty());
        assert_eq!(context.pending_save, Some(operation));
        let request = host
            .recovery_request(caller, linked().await.unwrap(), stack, operation)
            .await
            .unwrap();
        assert_eq!(request.claim, claim.id);
        let observation = || RecoveryObservation {
            claim: claim.id,
            current: Some(original()),
            displaced: None,
        };
        let earlier = host
            .resolve_save(
                caller,
                linked().await.unwrap(),
                stack,
                operation,
                None,
                observation(),
            )
            .await
            .unwrap();
        // A policy change must invalidate the outstanding review without
        // preventing a fresh administrator acknowledgement of the same disk.
        sqlx::query("UPDATE platforms SET policyrevision=policyrevision+1 WHERE id=$1")
            .bind(platform)
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            host.resolve_save(
                caller,
                linked().await.unwrap(),
                stack,
                operation,
                earlier.review,
                observation()
            )
            .await
            .is_err()
        );
        let preview = host
            .resolve_save(
                caller,
                linked().await.unwrap(),
                stack,
                operation,
                None,
                observation(),
            )
            .await
            .unwrap();
        assert_eq!(preview.status, SaveStatus::Review);
        let mut changed = observation();
        changed.current.as_mut().unwrap().input.identity = "1:99".into();
        assert!(
            host.resolve_save(
                caller,
                linked().await.unwrap(),
                stack,
                operation,
                preview.review,
                changed
            )
            .await
            .is_err()
        );
        let resolved = host
            .resolve_save(
                caller,
                linked().await.unwrap(),
                stack,
                operation,
                preview.review,
                observation(),
            )
            .await
            .unwrap();
        assert_eq!(resolved.status, SaveStatus::Resolved);
        assert!(host.settle_save(&claim, SaveStatus::Saved).await.is_err());
        assert!(sqlx::query_scalar::<_, bool>("SELECT requiresreview AND sourcestate='Unavailable' AND confirmedreleaseid IS NULL FROM hoststacklinks WHERE generation=$1")
            .bind(generation).fetch_one(&pool).await.unwrap());
        pool.close().await;
        return;
    }
    host.settle_save(&claim, SaveStatus::Saved).await.unwrap();
    if matches!(scenario, HostScenario::LateSave) {
        let next = || {
            let mut value = import("c");
            value.selection.compose_paths[0] = "next.yaml".into();
            value.inputs[0].path = "next.yaml".into();
            value
        };
        let previous = linked().await.unwrap();
        let selection = host
            .change_selection(caller, linked().await.unwrap(), stack, next(), None)
            .await
            .unwrap();
        host.change_selection(
            caller,
            linked().await.unwrap(),
            stack,
            next(),
            selection.review,
        )
        .await
        .unwrap();
        let generation = claim.target.link.as_ref().unwrap().generation;
        assert!(
            host.finish_input(caller, stack, previous, None)
                .await
                .is_err()
        );
        let context = host
            .editor_context(caller, SourceAction::Reveal(stack))
            .await
            .unwrap();
        let (target, desired) = host
            .authorized_selection(caller, SourceAction::Review(stack))
            .await
            .unwrap();
        assert!(context.target == target);
        assert_eq!(desired.compose_paths, ["next.yaml"]);
        assert_eq!(context.selection.unwrap().compose_paths, ["next.yaml"]);
        assert!(context.pending_save.is_none());
        sqlx::query("UPDATE hoststacklinks SET requiresreview=true WHERE generation=$1")
            .bind(generation)
            .execute(&pool)
            .await
            .unwrap();
        assert!(host.changed_receipt(generation, claim.id).await.is_err());
        sqlx::query("UPDATE hoststacklinks SET requiresreview=false WHERE generation=$1")
            .bind(generation)
            .execute(&pool)
            .await
            .unwrap();
        host.changed_receipt(generation, claim.id).await.unwrap();
        sqlx::query("UPDATE hoststackattempts SET permitusedat=now()-interval '2 minutes',permitexpiresat=now()-interval '1 minute' WHERE id=$1")
            .bind(claim.id).execute(&pool).await.unwrap();
        assert!(host.settle_save(&claim, SaveStatus::Saved).await.is_err());
        assert_eq!(
            host.save_status(caller, stack, operation, None)
                .await
                .unwrap()
                .unwrap()
                .status,
            SaveStatus::Conflict
        );
        let request = host
            .recovery_request(caller, linked().await.unwrap(), stack, operation)
            .await
            .unwrap();
        assert_eq!(request.claim, claim.id);
        use citadel_stacks::host::{RecoveryDocument, RecoveryObservation};
        assert!(request.document == RecoveryDocument::Retired);
        assert_eq!(request.selection.compose_paths, ["next.yaml"]);
        let observed = |text: &str| RecoveryObservation {
            claim: claim.id,
            current: None,
            displaced: Some(Input {
                path: "exchange".into(),
                identity: "1:3".into(),
                role: "compose".into(),
                optional: true,
                contents: Some(text.into()),
            }),
        };
        let review = async |handle, evidence| {
            host.resolve_save(
                caller,
                linked().await.unwrap(),
                stack,
                operation,
                handle,
                evidence,
            )
            .await
        };
        let mut wrong = observed("late");
        wrong.current = Some(original());
        assert!(review(None, wrong).await.is_err());
        let preview = review(None, observed("late")).await.unwrap();
        assert!(preview.changed.is_empty() && preview.review.is_some());
        assert!(review(preview.review, observed("later")).await.is_err());
        let resolved = review(preview.review, observed("late")).await.unwrap();
        assert_eq!(resolved.status, SaveStatus::Resolved);
        assert!(host.settle_save(&claim, SaveStatus::Saved).await.is_err());
        let version = store
            .get_authorized(caller.actor, true, stack)
            .await
            .unwrap()
            .row_version;
        host.unmanage(caller, stack, version, "family_photos".into())
            .await
            .unwrap();
        pool.close().await;
        return;
    }
    assert_eq!(
        host.save_status(caller, stack, operation, None)
            .await
            .unwrap()
            .unwrap()
            .status,
        SaveStatus::Saved
    );
    assert!(
        host.save_status(stolen, stack, operation, None)
            .await
            .unwrap()
            .is_none()
    );
    assert!(sqlx::query_scalar::<_,bool>("SELECT sealedjournal NOT LIKE '%private-value%' AND sealedevidence NOT LIKE '%private-value%' AND decision IS NULL FROM hoststackattempts WHERE id=$1")
        .bind(claim.id).fetch_one(&pool).await.unwrap());
    let preview = host
        .policy(
            caller,
            linked().await.unwrap(),
            stack,
            import("c"),
            HostDecision::Automatic,
            None,
        )
        .await
        .unwrap();
    assert!(
        host.policy(
            caller,
            linked().await.unwrap(),
            stack,
            import("c"),
            HostDecision::Deployment,
            preview.review
        )
        .await
        .is_err()
    );
    host.policy(
        caller,
        linked().await.unwrap(),
        stack,
        import("c"),
        HostDecision::Automatic,
        preview.review,
    )
    .await
    .unwrap();
    let automatic = host
        .decisions(caller, stack)
        .await
        .unwrap()
        .automatic
        .unwrap();
    assert!(
        host.decisions(caller, stack)
            .await
            .unwrap()
            .deployment
            .is_none()
    );
    if overlap {
        let reserve = |sample: Capture| async {
            sqlx::query("UPDATE hoststacklinks SET nextsourcecheck=now() WHERE stackid=$1")
                .bind(stack)
                .execute(&pool)
                .await
                .unwrap();
            let mut check = host.next_observation().await.unwrap().unwrap();
            assert_eq!(check.stack, stack);
            check.scanned = Some(sample);
            host.finish_observation(check, SourceState::Unchanged)
                .await
                .unwrap()
        };
        let observe = |sample| async { reserve(sample).await.changed };
        let both = || {
            let mut batch = import("c");
            let project = batch.project.as_mut().unwrap();
            project
                .instances
                .insert("d".repeat(64), project.instances[&"c".repeat(64)].clone());
            batch
        };
        let admitted = || {
            sqlx::query_scalar::<_,String>("SELECT dockercontainerid FROM containers c WHERE verified_stack_owner(c)=$1 ORDER BY dockercontainerid").bind(stack).fetch_all(&pool)
        };
        // A restart fences old samples and cached membership even when
        // PostgreSQL and the Engine both remained available.
        for _ in 0..2 {
            citadel_adapters::persistence::postgres::maintenance::recover_on_startup(&pool)
                .await
                .unwrap();
            assert!(admitted().await.unwrap().is_empty());
            assert!(sqlx::query_scalar::<_, bool>("SELECT continuitylost AND lastempty IS NULL AND nextsourcecheck<=now() FROM hoststacklinks WHERE stackid=$1")
                .bind(stack).fetch_one(&pool).await.unwrap());
        }
        assert!(observe(import("c")).await);
        assert_eq!(admitted().await.unwrap(), ["c".repeat(64), "f".repeat(64)]);
        // An aborted recreation may retain the prior ID after the overlap.
        assert!(observe(both()).await);
        assert_eq!(admitted().await.unwrap(), ["f".repeat(64)]);
        assert!(
            host.claim_control(
                caller,
                stack,
                linked().await.unwrap(),
                citadel_stacks::StackAction::Restart,
                Uuid::from_u128(123)
            )
            .await
            .is_err()
        );
        assert!(observe(import("c")).await);
        assert_eq!(admitted().await.unwrap(), ["c".repeat(64), "f".repeat(64)]);
        // On completed recreation retain the worker but require two clean
        // samples before Automatic can independently admit the new ID.
        assert!(observe(both()).await);
        assert_eq!(admitted().await.unwrap(), ["f".repeat(64)]);
        sqlx::query("DELETE FROM containers WHERE id=$1")
            .bind(row)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO containers(id,created,updated,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,composeservicename,composereplicanumber)
            VALUES(uuidv7(),1,1,repeat('d',64),'sha256:'||repeat('1',64),'family_photos-web-1',$1,'[]','family_photos','Running','web','1')")
            .bind(platform).execute(&pool).await.unwrap();
        assert!(observe(import("d")).await);
        assert_eq!(admitted().await.unwrap(), ["f".repeat(64)]);
        // Lose the second sample during CLI turnover. The retry must not
        // itself grant the new ID. A sustained outage still backs off.
        for first in [true, false] {
            sqlx::query("UPDATE hoststacklinks SET nextsourcecheck=now() WHERE stackid=$1")
                .bind(stack)
                .execute(&pool)
                .await
                .unwrap();
            let check = host.next_observation().await.unwrap().unwrap();
            assert_eq!(check.stack, stack);
            host.finish_observation(check, SourceState::Unavailable)
                .await
                .unwrap();
            assert!(admitted().await.unwrap().is_empty());
            let prompt: bool = sqlx::query_scalar("SELECT nextsourcecheck < now()+interval '5 seconds' FROM hoststacklinks WHERE stackid=$1")
                .bind(stack).fetch_one(&pool).await.unwrap();
            assert_eq!(prompt, first);
        }
        assert!(observe(import("d")).await);
        assert_eq!(admitted().await.unwrap(), ["f".repeat(64)]);
        let (batch, _) = reserve(import("d")).await.admission.unwrap();
        assert_eq!(admitted().await.unwrap(), ["f".repeat(64)]);
        use citadel_adapters::persistence::postgres::platforms::PostgresPlatformReader;
        use citadel_platforms::PlatformReader;
        let reader = PostgresPlatformReader::new(pool.clone());
        let pending: Uuid = sqlx::query_scalar(
            "SELECT id FROM containers WHERE platformid=$1 AND dockercontainerid=repeat('d',64)",
        )
        .bind(platform)
        .fetch_one(&pool)
        .await
        .unwrap();
        // Pause between commit and reinspection. Services and the Stack
        // logs/terminal resolver must agree for both UUID and Docker ID.
        let check_pending = async || {
            let peers = reader.list_stack_containers(stack).await.unwrap();
            assert_eq!(peers.len(), 1);
            assert_eq!(peers[0].container_id, "f".repeat(64));
            assert!(
                reader
                    .stack_container_id(stack, &peers[0].container_id)
                    .await
                    .unwrap()
                    .is_some()
            );
            for reference in [pending.to_string(), "d".repeat(64)] {
                assert_eq!(
                    reader.stack_container_id(stack, &reference).await.unwrap(),
                    None
                );
            }
            // Platform access remains independent of the pending membership.
            assert!(reader.get_container(pending).await.unwrap().is_some());
        };
        check_pending().await;
        let hidden = reader
            .container_owners(ActorId::new(Uuid::now_v7()), false, &[pending])
            .await
            .unwrap();
        assert!(
            hidden.names.is_empty()
                && hidden.project_stacks.is_empty()
                && hidden.importable.is_empty()
        );
        let visible = reader
            .container_owners(caller.actor, true, &[pending])
            .await
            .unwrap();
        assert_eq!(visible.project_stacks.get(&pending), Some(&stack));
        assert!(visible.names.is_empty() && visible.importable.is_empty());
        assert!(
            host.preview_link(caller, target().await.unwrap(), import("d"), false)
                .await
                .is_err()
        );
        host.activate_members(batch, import("d")).await.unwrap();
        assert_eq!(admitted().await.unwrap(), ["d".repeat(64), "f".repeat(64)]);
        host.revoke(caller, stack, automatic, HostDecision::Automatic)
            .await
            .unwrap();
        assert_eq!(admitted().await.unwrap(), ["f".repeat(64)]);
        // Neither the preview nor the committed review exposes a replacement.
        // A changed attachment on the very same ID invalidates the batch.
        for change in [true, false] {
            let action = HostDecision::Admit;
            let preview = host
                .policy(
                    caller,
                    linked().await.unwrap(),
                    stack,
                    import("d"),
                    action,
                    None,
                )
                .await
                .unwrap();
            let (batch, _) = host
                .policy(
                    caller,
                    linked().await.unwrap(),
                    stack,
                    import("d"),
                    action,
                    preview.review,
                )
                .await
                .unwrap()
                .admission
                .unwrap();
            assert_eq!(admitted().await.unwrap(), ["f".repeat(64)]);
            check_pending().await;
            let mut fresh = import("d");
            if change {
                fresh
                    .project
                    .as_mut()
                    .unwrap()
                    .instances
                    .get_mut(&"d".repeat(64))
                    .unwrap()
                    .contract = [9; 32];
                assert!(host.activate_members(batch, fresh).await.is_err());
                assert!(!observe(import("d")).await);
                assert_eq!(admitted().await.unwrap(), ["f".repeat(64)]);
            } else {
                host.activate_members(batch, fresh).await.unwrap();
                assert_eq!(admitted().await.unwrap(), ["d".repeat(64), "f".repeat(64)]);
            }
        }
        let resource = store
            .get_authorized(caller.actor, true, stack)
            .await
            .unwrap();
        host.unmanage(caller, stack, resource.row_version, "family_photos".into())
            .await
            .unwrap();
        let detached = reader
            .container_owners(caller.actor, true, &[pending])
            .await
            .unwrap();
        assert!(detached.importable.contains(&pending) && detached.project_stacks.is_empty());
        pool.close().await;
        return;
    }
    host.revoke(
        caller,
        stack,
        automatic,
        citadel_stacks::host::HostDecision::Automatic,
    )
    .await
    .unwrap();

    // Deployment consent is a separate, single-purpose review, even for
    // this administrator. A confirmed release never grants membership.
    use citadel_stacks::host::{DeployRequest, Deployment, DeploymentResult};
    let binding = Uuid::now_v7();
    let binding_name = format!("BANNER_{}", binding.simple());
    let with_binding = matches!(scenario, HostScenario::Deployment);
    if with_binding {
        sqlx::query(
            "INSERT INTO resourcebindings(id,kind,name,resourceid,scope,value)
            VALUES($1,'Variable',$2,$3,'Stack','binding-canary')",
        )
        .bind(binding)
        .bind(&binding_name)
        .bind(stack)
        .execute(&pool)
        .await
        .unwrap();
    }
    let deploy_source = || {
        let mut source = import("c");
        if with_binding {
            source
                .model
                .as_mut()
                .unwrap()
                .consumers
                .insert(binding_name.clone(), vec![("web".into(), "BANNER".into())]);
            let model = source.model.as_mut().unwrap();
            model.requires_bindings = true;
            model.required_bindings.push(binding_name.clone());
            model
                .consumers
                .insert("DEFAULT_MODE".into(), vec![("web".into(), "MODE".into())]);
        }
        source
    };
    let request = DeployRequest {
        stack,
        operation: Uuid::now_v7(),
        rollback: None,
        review: None,
    };
    assert!(
        host.deploy(caller, linked().await.unwrap(), request, deploy_source())
            .await
            .is_err()
    );
    let preview = host
        .policy(
            caller,
            linked().await.unwrap(),
            stack,
            deploy_source(),
            HostDecision::Deployment,
            None,
        )
        .await
        .unwrap();
    host.policy(
        caller,
        linked().await.unwrap(),
        stack,
        deploy_source(),
        HostDecision::Deployment,
        preview.review,
    )
    .await
    .unwrap();
    let mut previous = None;
    let mut extra_turnover = with_binding;
    let cycles: &[usize] = if with_binding {
        &[0, 1, 1, 2, 3]
    } else {
        &[0, 1, 2, 3]
    };
    for &cycle in cycles {
        let fence_authority = matches!(scenario, HostScenario::Authority);
        if matches!(scenario, HostScenario::Deployment) && cycle == 2 {
            // A new save can introduce private roles without expanding
            // the monitor. Rolling back must not drop those restrictions.
            let opened = host
                .open_file(caller, linked().await.unwrap(), stack, file, original())
                .await
                .unwrap();
            let operation = Uuid::now_v7();
            let contents = "services: {web: {env_file: private.yml}}";
            let candidate = || {
                let mut value = edit();
                let source = value.proposed.as_mut().unwrap();
                source.inputs[0].contents = Some(contents.into());
                source.inputs.push(Input {
                    path: "private.yml".into(),
                    role: "env_file".into(),
                    identity: "1:77:42".into(),
                    optional: false,
                    contents: Some("private-value".into()),
                });
                value
            };
            let payload = |review| SaveFile {
                file,
                operation,
                review,
                guard: opened.guard,
                version: opened.version,
                contents: contents.into(),
            };
            let SaveResult::Status(preview) = host
                .save_file(
                    caller,
                    linked().await.unwrap(),
                    stack,
                    payload(None),
                    candidate(),
                )
                .await
                .unwrap()
            else {
                panic!()
            };
            let previous_target = linked().await.unwrap();
            let SaveResult::Claim(claim) = host
                .save_file(
                    caller,
                    previous_target.clone(),
                    stack,
                    payload(preview.review),
                    candidate(),
                )
                .await
                .unwrap()
            else {
                panic!()
            };
            // The new restriction takes effect before the permit. Even
            // an earlier authorized reader must reload the protected graph.
            assert!(
                host.finish_input(caller, stack, previous_target, None)
                    .await
                    .is_err()
            );
            assert!(linked().await.unwrap() == claim.target);
            assert!(
                !claim
                    .target
                    .link
                    .as_ref()
                    .unwrap()
                    .private_inputs
                    .allows_document("renamed.yml", "1:77")
            );
            host.save_permit(&claim).await.unwrap();
            host.settle_save(&claim, SaveStatus::Saved).await.unwrap();
            let roles = linked().await.unwrap().link.unwrap().private_inputs;
            assert!(!roles.allows_document("private.yml", "1:3"));
        }
        if fence_authority && cycle > 0 {
            let preview = host
                .policy(
                    caller,
                    linked().await.unwrap(),
                    stack,
                    deploy_source(),
                    HostDecision::Deployment,
                    None,
                )
                .await
                .unwrap();
            host.policy(
                caller,
                linked().await.unwrap(),
                stack,
                deploy_source(),
                HostDecision::Deployment,
                preview.review,
            )
            .await
            .unwrap();
        }
        let request = DeployRequest {
            operation: Uuid::now_v7(),
            rollback: if cycle >= 2 { previous } else { None },
            ..request
        };
        let Deployment::Review(preview) = host
            .deploy(caller, linked().await.unwrap(), request, deploy_source())
            .await
            .unwrap()
        else {
            panic!()
        };
        let request = DeployRequest {
            review: preview.review,
            ..request
        };
        assert!(
            host.deploy(stolen, linked().await.unwrap(), request, deploy_source())
                .await
                .is_err()
        );
        let Deployment::Claimed(claim) = host
            .deploy(caller, linked().await.unwrap(), request, deploy_source())
            .await
            .unwrap()
        else {
            panic!()
        };
        if let Some(release) = request.rollback {
            let swap = async |bytes: String| {
                sqlx::query("UPDATE hoststacksnapshots SET sealedinputs=$2 WHERE releaseid=$1")
                    .bind(release)
                    .bind(bytes)
                    .execute(&pool)
                    .await
                    .unwrap();
            };
            let original: String = sqlx::query_scalar(
                "SELECT sealedinputs FROM hoststacksnapshots WHERE releaseid=$1",
            )
            .bind(release)
            .fetch_one(&pool)
            .await
            .unwrap();
            swap("invalid historical evidence".into()).await;
            assert!(host.check_deployment_claim(&claim).await.is_err());
            assert!(host.deploy_permit(&claim).await.is_err());
            if cycle == 3 {
                // Even a verified command cannot confirm after the saved
                // evidence becomes unavailable. Restoring it cannot promote
                // the settled operation or authorize a second permit.
                swap(original.clone()).await;
                host.deploy_permit(&claim).await.unwrap();
                swap("changed after permit".into()).await;
                let effect = DeploymentResult::Finished {
                    success: true,
                    verified: true,
                    observed: Box::new(deploy_source().project.unwrap()),
                };
                let result = host
                    .settle_deployment(&claim, effect.clone())
                    .await
                    .unwrap();
                assert_eq!(result.outcome.as_deref(), Some("Unconfirmed"));
                swap(original).await;
                let repeated = host.settle_deployment(&claim, effect).await.unwrap();
                assert_eq!(repeated.outcome.as_deref(), Some("Unconfirmed"));
                assert!(host.deploy_permit(&claim).await.is_err());
                assert!(
                    sqlx::query_scalar::<_, bool>(
                        "SELECT confirmedreleaseid=$2 FROM hoststacklinks WHERE stackid=$1"
                    )
                    .bind(stack)
                    .bind(release)
                    .fetch_one(&pool)
                    .await
                    .unwrap()
                );
                break;
            }
            swap(original).await;
        }
        if fence_authority {
            host.check_deployment_claim(&claim).await.unwrap();
            let generation = claim.target.link.as_ref().unwrap().generation;
            let issued = cycle != 0;
            if issued {
                host.deploy_permit(&claim).await.unwrap();
            }
            if cycle < 2 {
                let decision:Uuid=sqlx::query_scalar("SELECT decisionid FROM hoststackdecisions WHERE generation=$1 AND kind='Deployment' AND revokedat IS NULL")
                    .bind(generation).fetch_one(&pool).await.unwrap();
                host.revoke(caller, stack, decision, HostDecision::Deployment)
                    .await
                    .unwrap();
                host.revoke(caller, stack, decision, HostDecision::Deployment)
                    .await
                    .unwrap();
            } else {
                sqlx::query("DELETE FROM refreshtokens WHERE id=$1")
                    .bind(session)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
            assert!(host.deploy_permit(&claim).await.is_err());
            assert!(host.check_deployment_claim(&claim).await.is_err());
            let effect = if issued {
                DeploymentResult::Finished {
                    success: true,
                    verified: true,
                    observed: Box::new(deploy_source().project.unwrap()),
                }
            } else {
                DeploymentResult::Rejected
            };
            for _ in 0..2 {
                let outcome = host
                    .settle_deployment(&claim, effect.clone())
                    .await
                    .unwrap();
                assert_eq!(
                    outcome.outcome.as_deref(),
                    Some(if issued { "Unconfirmed" } else { "Rejected" })
                );
            }
            assert!(sqlx::query_scalar::<_,bool>("SELECT l.confirmedreleaseid IS NULL AND (a.permitusedat IS NOT NULL)=$2
                AND a.settledat IS NOT NULL AND NOT EXISTS(SELECT FROM hoststacksnapshots WHERE stackid=l.stackid)
                FROM hoststacklinks l JOIN hoststackattempts a USING(generation) WHERE a.id=$1")
                .bind(claim.id).bind(issued).fetch_one(&pool).await.unwrap());
            if cycle == 2 {
                // Relogin with an independent session for removal. A logout
                // cannot let the prior credential hold or reclaim the link.
                let mut next = caller;
                next.session.id = Uuid::now_v7();
                next.credential = Uuid::now_v7();
                sqlx::query("INSERT INTO refreshtokens(id,createdat,expiresat,userid) SELECT $1,now(),now()+interval '1 hour',id FROM users WHERE actorid=$2")
                    .bind(next.session.id).bind(actor).execute(&pool).await.unwrap();
                let resource = store.get_authorized(next.actor, true, stack).await.unwrap();
                assert!(
                    host.unmanage(caller, stack, resource.row_version, "family_photos".into())
                        .await
                        .is_err()
                );
                host.unmanage(next, stack, resource.row_version, "family_photos".into())
                    .await
                    .unwrap();
                pool.close().await;
                return;
            }
            continue;
        }
        assert!(host.deploy_permit(&claim).await.is_ok());
        assert!(host.deploy_permit(&claim).await.is_err());
        if late_storage && cycle == 1 {
            let denied = host
                .settle_deployment(&claim, DeploymentResult::ExecutorRejected)
                .await
                .unwrap();
            assert_eq!(denied.outcome.as_deref(), Some("Rejected"));
            assert!(sqlx::query_scalar::<_,bool>("SELECT permitusedat IS NOT NULL AND dispatchedat IS NULL AND settledat IS NOT NULL AND commandoutcome IS NULL FROM hoststackattempts WHERE id=$1")
                .bind(claim.id).fetch_one(&pool).await.unwrap());
            assert!(host.deploy_permit(&claim).await.is_err());
            assert_eq!(active().await.unwrap(), Some(stack));
            continue;
        }
        if late_storage && cycle == 2 {
            let mut observed = deploy_source().project.unwrap();
            observed.storage_breaks.insert("web".to_owned());
            let effect = DeploymentResult::Finished {
                success: true,
                verified: true,
                observed: Box::new(observed),
            };
            for _ in 0..2 {
                let outcome = host
                    .settle_deployment(&claim, effect.clone())
                    .await
                    .unwrap();
                assert_eq!(outcome.outcome.as_deref(), Some("Unconfirmed"));
            }
            assert!(host.deploy_permit(&claim).await.is_err());
            assert_eq!(active().await.unwrap(), None);
            assert!(sqlx::query_scalar::<_,bool>("SELECT confirmedreleaseid=$2 AND (SELECT count(*) FROM hoststackholds h WHERE h.generation=l.generation AND reason='Storage' AND service='web')=1
                AND (SELECT count(*) FROM hoststacksnapshots s WHERE s.generation=l.generation)=1 FROM hoststacklinks l WHERE stackid=$1")
                .bind(stack).bind(previous).fetch_one(&pool).await.unwrap());
            assert!(
                host.deploy(
                    caller,
                    linked().await.unwrap(),
                    DeployRequest {
                        operation: Uuid::now_v7(),
                        review: None,
                        ..request
                    },
                    deploy_source()
                )
                .await
                .is_err()
            );
            let resource = store
                .get_authorized(caller.actor, true, stack)
                .await
                .unwrap();
            host.unmanage(caller, stack, resource.row_version, "family_photos".into())
                .await
                .unwrap();
            pool.close().await;
            return;
        }
        let completion = |verified| DeploymentResult::Finished {
            success: true,
            verified,
            observed: Box::new(deploy_source().project.unwrap()),
        };
        // Preserve the executor's verified result. An additional ID that
        // arrived and disappeared before settlement must still veto it.
        let verified = cycle != 1 || extra_turnover;
        if cycle == 1 && extra_turnover {
            extra_turnover = false;
            sqlx::query("INSERT INTO containers(id,created,updated,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,composeservicename,composereplicanumber)
                VALUES(uuidv7(),1,1,repeat('e',64),'sha256:'||repeat('1',64),'extra-web-1',$1,'[]','family_photos','Running','web','1')")
                .bind(platform).execute(&pool).await.unwrap();
            sqlx::query(
                "DELETE FROM containers WHERE platformid=$1 AND dockercontainerid=repeat('e',64)",
            )
            .bind(platform)
            .execute(&pool)
            .await
            .unwrap();
        }
        let result = host
            .settle_deployment(&claim, completion(verified))
            .await
            .unwrap();
        assert_eq!(
            result.outcome.as_deref(),
            Some(if cycle != 1 {
                "Confirmed"
            } else {
                "Unconfirmed"
            })
        );
        assert!(
            host.settle_deployment(&claim, completion(verified))
                .await
                .is_ok()
        );
        assert!(
            host.settle_deployment(&claim, completion(!verified))
                .await
                .is_err()
        );
        assert_eq!(
            host.deployment_status(caller, request)
                .await
                .unwrap()
                .unwrap()
                .outcome,
            result.outcome
        );
        let release: Uuid =
            sqlx::query_scalar("SELECT confirmedreleaseid FROM hoststacklinks WHERE stackid=$1")
                .bind(stack)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(Some(release) != previous, cycle != 1);
        assert!(
            !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM hoststackwatches WHERE attemptid=$1)"
            )
            .bind(claim.id)
            .fetch_one(&pool)
            .await
            .unwrap()
        );
        if cycle == 0 {
            let action = HostDecision::AdmitRelease(release);
            let accepted = host
                .policy(
                    caller,
                    linked().await.unwrap(),
                    stack,
                    deploy_source(),
                    action,
                    None,
                )
                .await
                .unwrap();
            assert!(accepted.review.is_some());
            for image in [true, false] {
                let mut changed = deploy_source();
                let live = changed
                    .project
                    .as_mut()
                    .unwrap()
                    .instances
                    .get_mut(&"c".repeat(64))
                    .unwrap();
                if image {
                    live.image_id = format!("sha256:{}", "9".repeat(64));
                } else {
                    live.contract = [9; 32];
                }
                assert!(
                    host.policy(
                        caller,
                        linked().await.unwrap(),
                        stack,
                        changed,
                        action,
                        None
                    )
                    .await
                    .is_err()
                );
            }
        }
        if with_binding {
            // Only confirmed full operations advance the same metadata
            // baseline that managed Stacks use for binding drift.
            let status = async || {
                store
                    .get_authorized(caller.actor, true, stack)
                    .await
                    .unwrap()
                    .resource
                    .binding_status
            };
            if cycle == 0 {
                assert!(status().await.is_none());
                assert!(sqlx::query_scalar::<_, bool>("SELECT lastappliedbindings::text NOT LIKE '%binding-canary%' FROM stacks WHERE id=$1")
                    .bind(stack).fetch_one(&pool).await.unwrap());
                sqlx::query("UPDATE resourcebindings SET value='rotated' WHERE id=$1")
                    .bind(binding)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
            assert_eq!(status().await.as_deref(), (cycle < 2).then_some("Changed"));
        }
        if request.rollback.is_some() {
            let roles = linked().await.unwrap().link.unwrap().private_inputs;
            assert!(!roles.allows_document("renamed.yml", "1:77"));
            let check = host.next_observation().await.unwrap().unwrap();
            assert_eq!(check.stack, stack);
            assert_eq!(check.baseline.as_ref().unwrap().inputs.len(), 1);
            assert!(check.comparison.is_none());
            assert!(
                sqlx::query_scalar::<_, bool>(
                    "SELECT sourcestate='Changed' FROM hoststacklinks WHERE stackid=$1"
                )
                .bind(stack)
                .fetch_one(&pool)
                .await
                .unwrap()
            );
        }
        assert!(
            host.snapshot(caller, linked().await.unwrap(), stack, Uuid::now_v7())
                .await
                .is_err()
        );
        let snapshot = host
            .snapshot(caller, linked().await.unwrap(), stack, release)
            .await
            .unwrap();
        assert!(snapshot == deploy_source());
        assert_eq!(active().await.unwrap(), Some(stack));
        previous = Some(release);
    }
    assert_eq!(
        store
            .releases(caller.actor, true, stack)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(sqlx::query_scalar::<_,bool>("SELECT COUNT(*)=2 AND bool_and(sealedinputs NOT LIKE '%private-value%') FROM hoststacksnapshots WHERE stackid=$1")
        .bind(stack).fetch_one(&pool).await.unwrap());

    // A valid historical row from a different release cannot replace this
    // release's protected inputs. Losing the key cannot fall back to disk.
    let latest = previous.unwrap();
    let snapshots:Vec<(Uuid,String)>=sqlx::query_as("SELECT releaseid,sealedinputs FROM hoststacksnapshots WHERE stackid=$1 ORDER BY releaseid=$2")
        .bind(stack).bind(latest).fetch_all(&pool).await.unwrap();
    assert_eq!(snapshots[1].0, latest);
    // A health update cannot hide a valid release. Conversely a Healthy
    // release with a matching spec but no sealed snapshot is ineligible.
    let older = snapshots[0].0;
    sqlx::query("UPDATE stackreleases SET status='Degraded' WHERE id=$1")
        .bind(older)
        .execute(&pool)
        .await
        .unwrap();
    let unrelated = Uuid::now_v7();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdbyactorid)
        SELECT $1,stackid,platformid,'Healthy','100',spec,createdbyactorid FROM stackreleases WHERE id=$2")
        .bind(unrelated).bind(older).execute(&pool).await.unwrap();
    assert!(
        host.snapshot(caller, linked().await.unwrap(), stack, unrelated)
            .await
            .is_err()
    );
    assert!(
        host.snapshot(caller, linked().await.unwrap(), stack, older)
            .await
            .is_ok()
    );
    assert_eq!(
        store
            .releases(caller.actor, true, stack)
            .await
            .unwrap()
            .len(),
        1
    );
    for unavailable in [
        PostgresStackRepository::new(pool.clone()),
        PostgresStackRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
            citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[19; 32])
                .unwrap(),
        )),
    ] {
        if let Ok(storage) = unavailable.host_sources() {
            assert!(
                storage
                    .snapshot(caller, linked().await.unwrap(), stack, latest)
                    .await
                    .is_err()
            );
        }
    }
    for (index, (_, sealed)) in snapshots.iter().enumerate() {
        sqlx::query("UPDATE hoststacksnapshots SET sealedinputs=$2 WHERE releaseid=$1")
            .bind(latest)
            .bind(sealed)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            host.snapshot(caller, linked().await.unwrap(), stack, latest)
                .await
                .is_ok(),
            index == 1
        );
    }
    assert!(
        host.approved_snapshot(caller, linked().await.unwrap(), stack, snapshots[0].0)
            .await
            .is_err()
    );

    // A Core restart or lost acknowledgement cannot reissue a permit.
    // Recovery needs a separately reviewed result from the same daemon.
    let fresh = DeployRequest {
        operation: Uuid::now_v7(),
        rollback: None,
        review: None,
        ..request
    };
    let Deployment::Review(preview) = host
        .deploy(caller, linked().await.unwrap(), fresh, deploy_source())
        .await
        .unwrap()
    else {
        panic!()
    };
    let confirmed = DeployRequest {
        review: preview.review,
        ..fresh
    };
    let Deployment::Claimed(claim) = host
        .deploy(caller, linked().await.unwrap(), confirmed, deploy_source())
        .await
        .unwrap()
    else {
        panic!()
    };
    host.deploy_permit(&claim).await.unwrap();
    host.settle_deployment(&claim, DeploymentResult::Unknown)
        .await
        .unwrap();
    assert_eq!(active().await.unwrap(), None);
    assert!(sqlx::query_scalar::<_,bool>("SELECT NOT EXISTS(SELECT FROM hoststackmembers WHERE generation=$1 AND retiredat IS NULL AND (NOT suspended OR interrupted))
        AND NOT EXISTS(SELECT FROM containers c WHERE verified_stack_owner(c)=$2)").bind(claim.target.link.as_ref().unwrap().generation)
        .bind(stack).fetch_one(&pool).await.unwrap());
    assert_eq!(
        host.settle_deployment(&claim, DeploymentResult::Unknown)
            .await
            .unwrap()
            .outcome
            .as_deref(),
        Some("Unconfirmed")
    );
    assert!(host.deploy_permit(&claim).await.is_err());
    let resource = store
        .get_authorized(caller.actor, true, stack)
        .await
        .unwrap();
    assert!(
        host.unmanage(caller, stack, resource.row_version, "family_photos".into())
            .await
            .is_err()
    );
    sqlx::query("DELETE FROM resourcebindings WHERE id=$1")
        .bind(binding)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_authorized(caller.actor, true, stack)
            .await
            .unwrap()
            .binding_status
            .as_deref(),
        Some("Missing")
    );
    let mut restarted = import("c").project.unwrap();
    restarted.boot = Uuid::now_v7();
    assert!(
        host.recover_attempt(
            caller,
            linked().await.unwrap(),
            stack,
            claim.id,
            restarted.clone(),
            None
        )
        .await
        .is_err()
    );
    sqlx::query("UPDATE hoststackattempts SET permitusedat=now()-interval '2 minutes', permitexpiresat=now()-interval '1 minute' WHERE id=$1")
        .bind(claim.id).execute(&pool).await.unwrap();
    assert!(
        host.recover_attempt(
            caller,
            linked().await.unwrap(),
            stack,
            claim.id,
            import("c").project.unwrap(),
            None
        )
        .await
        .is_err()
    );
    let review = host
        .recover_attempt(
            caller,
            linked().await.unwrap(),
            stack,
            claim.id,
            restarted.clone(),
            None,
        )
        .await
        .unwrap()
        .unwrap();
    let mut replaced = restarted.clone();
    replaced.instances.clear();
    assert!(
        host.recover_attempt(
            caller,
            linked().await.unwrap(),
            stack,
            claim.id,
            replaced,
            Some(review)
        )
        .await
        .is_err()
    );
    assert!(
        host.recover_attempt(
            caller,
            linked().await.unwrap(),
            stack,
            claim.id,
            restarted.clone(),
            Some(review)
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        host.recover_attempt(
            caller,
            linked().await.unwrap(),
            stack,
            claim.id,
            restarted,
            Some(review)
        )
        .await
        .is_err()
    );
    assert!(
        host.settle_deployment(&claim, DeploymentResult::Unknown)
            .await
            .is_err()
    );
    assert_eq!(active().await.unwrap(), None);
    assert_eq!(
        sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT confirmedreleaseid FROM hoststacklinks WHERE stackid=$1"
        )
        .bind(stack)
        .fetch_one(&pool)
        .await
        .unwrap(),
        previous
    );
    assert!(
        host.decisions(caller, stack)
            .await
            .unwrap()
            .deployment
            .is_none()
    );
    // Disconnect only after the live workflow. Losing continuity suspends
    // membership, but a committed save remains visible to its credential.
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        host.authorize_source(caller, platform, SourceAction::Save(stack))
            .await
            .is_err()
    );
    assert_eq!(
        host.save_status(caller, stack, operation, None)
            .await
            .unwrap()
            .unwrap()
            .status,
        SaveStatus::Saved
    );
    assert!(
        host.save_status(stolen, stack, operation, None)
            .await
            .unwrap()
            .is_none()
    );
    let resource = store
        .get_authorized(caller.actor, true, stack)
        .await
        .unwrap();
    host.unmanage(caller, stack, resource.row_version, "family_photos".into())
        .await
        .unwrap();
    assert_eq!(active().await.unwrap(), None);
}
