#[path = "build_execution/admission.rs"]
mod admission;
#[path = "build_execution/attempts.rs"]
mod attempts;
#[path = "build_execution/claim_changes.rs"]
mod claim_changes;
#[path = "build_execution/completion.rs"]
mod completion;
#[path = "build_execution/history.rs"]
mod history;
#[path = "build_execution/operator_recovery.rs"]
mod operator_recovery;
use chrono::{Duration, Utc};
use citadel_adapters::external::builds::executor::LocalDockerBuildExecutor;
use citadel_adapters::persistence::postgres::builds::PostgresBuildRepository;
use citadel_adapters::persistence::postgres::builds::credentials::PostgresBuildRegistryCredentialResolver;
use citadel_adapters::persistence::postgres::builds::credentials::PostgresBuildSecretResolver;
use citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository;
use citadel_adapters::persistence::postgres::git::repositories::PostgresGitRepositoryExecutionPersistence;
use citadel_adapters::persistence::postgres::stacks::build_images::PostgresStackBuildImageResolver;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_bindings::SecretProtector;
use citadel_builds::{
    BuildExecutionResult, BuildExecutor, BuildProjectConfiguration,
    BuildRegistryCredentialResolver, BuildRepository, BuildSecretResolver,
};
use citadel_database::MigrationRunner;
use citadel_git::{GitCli, GitRepositoryExecutionService};
use citadel_primitives::ActorId;
use citadel_stacks::{StackBuildImageBinding, StackBuildImageResolverPort};
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn build_runs_claim_once_persist_results_cancel_and_recover() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    let platform = Uuid::now_v7();
    let registry = Uuid::now_v7();
    let repository = Uuid::now_v7();
    let tag = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,lower($2),'#112233',$3)")
        .bind(tag)
        .bind(format!("build-tag-{}", tag.simple()))
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'http://localhost/' || $1::text,'Local',0,0,0,$2,0,'{\"$type\":\"Docker\"}','Online',0)").bind(platform).bind(format!("build-platform-{}",platform.simple())).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status) VALUES($1,json_build_object('$type','Custom')::json,$2,$3,'docker.io','Enabled')").bind(registry).bind(actor.value()).bind(format!("build-registry-{}",registry.simple())).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/repo.git','Idle')").bind(repository).bind(actor.value()).bind(format!("build-repo-{}",repository.simple())).execute(&pool).await.unwrap();
    let store = PostgresBuildRepository::new(pool.clone());
    let mut input = BuildProjectConfiguration {
        duplicate_source_id: None,
        name: format!("build-{}", Uuid::now_v7().simple()),
        description: None,
        enabled: true,
        git_repository_id: repository,
        branch: Some("main".into()),
        context_path: None,
        dockerfile_path: None,
        target: None,
        build_args: None,
        build_secrets: None,
        platform_id: Some(platform),
        push_to_registry: true,
        registry_id: Some(registry),
        image_repository: "citadel/test".into(),
        tag_templates: None,
        webhook: None,
        timeout_seconds: Some(60),
        retention_run_count: Some(2),
        tag_ids: vec![tag],
        builder_kind: "Platform".into(),
        build_agent_pool_id: None,
    };
    input.validate().unwrap();
    claim_changes::verify(&pool, actor, &input).await;
    admission::verify_target_fairness(&pool, actor, &input).await;
    completion::verify(&pool, actor, &input).await;
    attempts::verify(&pool, actor, &input).await;
    admission::verify(&pool, actor, &input).await;
    let project = store.create(actor, &input).await.unwrap();
    assert_eq!(project.tags.len(), 1);
    assert_eq!(project.tags[0].id, tag);
    assert!(project.latest_run.is_none());
    let persisted_tags: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM resourcetags WHERE resourcetype='Build' AND resourceid=$1 AND tagid=$2",
    )
    .bind(project.id)
    .bind(tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(persisted_tags, 1);
    input.name = format!("invalid-tag-build-{}", Uuid::now_v7().simple());
    input.tag_ids = vec![Uuid::now_v7()];
    assert!(matches!(
        store.create(actor, &input).await,
        Err(citadel_builds::BuildError::Validation(_))
    ));
    let rolled_back: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM buildprojects WHERE normalizedname=$1)")
            .bind(input.name.to_uppercase())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!rolled_back);
    let queued = store.enqueue(actor, project.id, "Manual").await.unwrap();
    // Exercise every display projection; execution-only snapshots stay in claims.
    let listed = store.list(actor, true, &[]).await.unwrap();
    let latest = listed
        .into_iter()
        .find(|p| p.id == project.id)
        .unwrap()
        .latest_run
        .unwrap();
    let history = store
        .list_runs(actor, true, Some(project.id), 100)
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    for display in [
        store.get_run(queued.id).await.unwrap(),
        store.get(project.id).await.unwrap().latest_run.unwrap(),
        latest,
        history.into_iter().next().unwrap(),
    ] {
        assert_eq!(display.id, queued.id);
        assert_eq!(display.status, queued.status);
        assert_eq!(display.registry_id, queued.registry_id);
        assert_eq!(display.registry_host, queued.registry_host);
        assert_eq!(display.image_references, queued.image_references);
        assert_eq!(display.queued_at, queued.queued_at);
        assert_eq!(display.triggered_by_actor_id, queued.triggered_by_actor_id);
    }
    assert_eq!(store.run_project_id(queued.id).await.unwrap(), project.id);
    assert!(matches!(
        store.run_project_id(Uuid::now_v7()).await,
        Err(citadel_builds::BuildError::NotFound)
    ));

    let claim = store
        .claim_next(Utc::now() - Duration::minutes(5))
        .await
        .unwrap()
        .claim
        .unwrap();
    assert_eq!(claim.run.id, queued.id);
    let details = store.get(project.id).await.unwrap();
    assert_eq!(details.latest_run.as_ref().unwrap().id, queued.id);
    assert_eq!(details.tags[0].id, tag);
    assert_eq!(details.id, claim.project.id);
    assert_eq!(details.audit, claim.project.audit);
    assert!(
        store
            .claim_next(Utc::now() - Duration::minutes(5))
            .await
            .unwrap()
            .claim
            .is_none()
    );
    // A failed audit write rolls back the result and leaves the claim active.
    // The constraint is scoped to this unique Project in the disposable DB.
    let constraint = format!("reject_build_audit_{}", project.id.simple());
    let ddl = format!(
        "ALTER TABLE activityevents ADD CONSTRAINT {constraint} CHECK (resourceid <> '{}' OR eventtype <> 'BuildRunSucceeded') NOT VALID",
        project.id
    );
    // Both substitutions are locally generated, canonical UUIDs, never input.
    sqlx::raw_sql(sqlx::AssertSqlSafe(ddl.as_str()))
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .finish(&claim, &success_result('a'), None)
            .await
            .is_err()
    );
    assert_eq!(
        store.get_run(queued.id).await.unwrap().status,
        citadel_builds::BuildRunStatus::Preparing
    );
    assert_eq!(
        store.get(project.id).await.unwrap().current_run_id,
        Some(queued.id)
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(
        format!("ALTER TABLE activityevents DROP CONSTRAINT {constraint}").as_str(),
    ))
    .execute(&pool)
    .await
    .unwrap();
    store
        .finish(
            &claim,
            &BuildExecutionResult {
                status: citadel_builds::BuildRunStatus::Succeeded,
                exit_code: Some(0),
                image_digest: Some(format!("sha256:{}", "a".repeat(64))),
                resolved_commit_sha: Some("b".repeat(40)),
                image_references: vec!["citadel/test:main".into()],
                error_code: None,
                error_message: None,
                logs: vec![],
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        store.get_run(queued.id).await.unwrap().status,
        citadel_builds::BuildRunStatus::Succeeded
    );
    // Verify queued/started/terminal Activities. Late completion
    // must neither alter the result nor duplicate the terminal Activity.
    assert!(
        !store
            .finish(&claim, &success_result('a'), None)
            .await
            .unwrap()
    );
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT eventtype FROM activityevents WHERE resourceid=$1 ORDER BY createdat,id",
    )
    .bind(project.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            "BuildCreated",
            "BuildRunQueued",
            "BuildRunStarted",
            "BuildRunSucceeded"
        ]
    );
    let stack_image = PostgresStackBuildImageResolver::new(pool.clone())
        .resolve(&[StackBuildImageBinding {
            service_name: "api".to_owned(),
            build_project_id: project.id,
            redeploy_on_build: false,
            resolved_image_reference: None,
            resolved_digest: None,
            resolved_build_run_id: None,
            applied_image_reference: None,
            applied_digest: None,
            applied_build_run_id: None,
            applied_at: None,
        }])
        .await
        .unwrap();
    assert_eq!(stack_image[0].build_run_id, Some(queued.id));
    assert_eq!(
        stack_image[0].image_reference,
        format!("citadel/test@sha256:{}", "a".repeat(64))
    );
    let cancelled = store.enqueue(actor, project.id, "Manual").await.unwrap();
    assert!(store.cancel_queued(cancelled.id).await.unwrap());
    assert_eq!(
        store.get_run(cancelled.id).await.unwrap().status,
        citadel_builds::BuildRunStatus::Cancelled
    );
    let interrupted = store.enqueue(actor, project.id, "Manual").await.unwrap();
    let _ = store
        .claim_next(Utc::now() - Duration::minutes(5))
        .await
        .unwrap()
        .claim
        .unwrap();
    sqlx::query("UPDATE buildruns SET startedat=CURRENT_TIMESTAMP-INTERVAL '1 hour' WHERE id=$1")
        .bind(interrupted.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .claim_next(Utc::now() - Duration::minutes(5))
            .await
            .unwrap()
            .claim
            .is_none()
    );
    assert_eq!(
        store.get_run(interrupted.id).await.unwrap().status,
        citadel_builds::BuildRunStatus::Interrupted
    );
    let interrupted_activity: serde_json::Value = sqlx::query_scalar(
        "SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='BuildRunFailed'",
    )
    .bind(project.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(interrupted_activity["Status"], "Interrupted");
    for marker in ['c', 'd'] {
        let run = store.enqueue(actor, project.id, "Manual").await.unwrap();
        let claim = store
            .claim_next(Utc::now() - Duration::minutes(5))
            .await
            .unwrap()
            .claim
            .unwrap();
        assert_eq!(claim.run.id, run.id);
        store
            .finish(&claim, &success_result(marker), None)
            .await
            .unwrap();
    }
    let retained: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM buildruns WHERE buildprojectid=$1")
            .bind(project.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(retained, 2);
    // Local-only configuration survives create/update and is snapshotted per run.
    let mut local_input = BuildProjectConfiguration::from(&project);
    local_input.name = format!("local-build-{}", Uuid::now_v7());
    local_input.push_to_registry = false;
    local_input.validate().unwrap();
    let local = store.create(actor, &local_input).await.unwrap();
    assert!(!local.push_to_registry);
    assert!(local.registry_id.is_none());
    let queued_local = store.enqueue(actor, local.id, "Manual").await.unwrap();
    let snapshot: serde_json::Value =
        sqlx::query_scalar("SELECT registrysnapshot FROM buildruns WHERE id=$1")
            .bind(queued_local.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(snapshot.is_null());
    assert!(queued_local.registry_id.is_none());
    assert_eq!(
        queued_local.image_repository,
        format!("citadel/build-{}", local.id)
    );
    // Even an out-of-band project edit must not turn a queued local build into a push.
    sqlx::query("UPDATE buildprojects SET pushtoregistry=true,registryid=$2,imagerepository='changed/image' WHERE id=$1")
        .bind(local.id).bind(registry).execute(&pool).await.unwrap();
    let local_claim = store
        .claim_next(Utc::now() - Duration::minutes(5))
        .await
        .unwrap()
        .claim
        .unwrap();
    assert_eq!(local_claim.run.id, queued_local.id);
    assert!(!local_claim.project.push_to_registry);
    assert!(local_claim.project.registry_id.is_none());
    assert_eq!(
        local_claim.project.image_repository,
        queued_local.image_repository
    );
    #[cfg(unix)]
    assert_local_build_skips_registry(&pool, &local_claim).await;
    store
        .finish(&local_claim, &success_result('e'), None)
        .await
        .unwrap();
    let result = PostgresStackBuildImageResolver::new(pool.clone())
        .resolve(&[StackBuildImageBinding {
            service_name: "local".into(),
            build_project_id: local.id,
            redeploy_on_build: false,
            resolved_image_reference: None,
            resolved_digest: None,
            resolved_build_run_id: None,
            applied_image_reference: None,
            applied_digest: None,
            applied_build_run_id: None,
            applied_at: None,
        }])
        .await;
    assert!(
        matches!(&result, Err(citadel_stacks::StackError::Validation(message))
            if message.contains("Service 'local' needs a published image")
                && message.contains("Push to registry")),
        "expected publication guidance for the local-only build, got {result:?}"
    );
    let current = store.get(local.id).await.unwrap();
    let mut patched = current
        .apply_patch(serde_json::json!({"pushToRegistry": false}), false)
        .unwrap();
    patched.validate().unwrap();
    let updated = store
        .update(&current, &patched, actor, false)
        .await
        .unwrap();
    assert!(!updated.push_to_registry);
    assert!(updated.registry_id.is_none());
    sqlx::query("DELETE FROM buildruns WHERE buildprojectid=$1")
        .bind(local.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM buildprojects WHERE id=$1")
        .bind(local.id)
        .execute(&pool)
        .await
        .unwrap();
    // Build queue parity: different Projects cannot race past a Pool's limit.
    let mut pool_input: citadel_builds::BuildAgentPoolConfiguration = serde_json::from_value(serde_json::json!({
        "name":format!("pool-{}",Uuid::now_v7()),"enabled":true,
        "providerSpec":{"$type":"SelfManagedVm","connectionMode":"EdgeAgent"},"maxActiveBuilders":1
    })).unwrap();
    pool_input.validate().unwrap();
    let build_pool = store.create_pool(actor, &pool_input).await.unwrap();
    input.tag_ids.clear();
    input.platform_id = None;
    input.builder_kind = "BuildAgentPool".into();
    input.build_agent_pool_id = Some(build_pool.id);
    let mut pool_projects = Vec::new();
    for _ in 0..2 {
        input.name = format!("pool-build-{}", Uuid::now_v7());
        let project = store.create(actor, &input).await.unwrap();
        let patched = project
            .apply_patch(
                serde_json::json!({"dockerfilePath":"docker/Production"}),
                false,
            )
            .unwrap();
        assert_eq!(patched.git_repository_id, project.git_repository_id);
        assert_eq!(patched.branch.as_deref(), Some(project.branch.as_str()));
        assert_eq!(
            patched.dockerfile_path.as_deref(),
            Some("docker/Production")
        );
        assert!(
            project
                .apply_patch(serde_json::json!({"name":"wrong-route"}), false)
                .is_err()
        );
        assert!(
            project
                .apply_patch(serde_json::json!({"enabled":false}), true)
                .is_err()
        );
        store.enqueue(actor, project.id, "Manual").await.unwrap();
        pool_projects.push(project.id);
    }
    let (a, b) = tokio::join!(
        store.claim_next(Utc::now() - Duration::minutes(5)),
        store.claim_next(Utc::now() - Duration::minutes(5))
    );
    let claimed = [a.unwrap().claim, b.unwrap().claim]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(claimed.len(), 1);
    assert!(
        store
            .claim_next(Utc::now() - Duration::minutes(5))
            .await
            .unwrap()
            .claim
            .is_none()
    );
    store
        .finish(&claimed[0], &success_result('e'), None)
        .await
        .unwrap();
    let next = store
        .claim_next(Utc::now() - Duration::minutes(5))
        .await
        .unwrap()
        .claim
        .unwrap();
    assert_ne!(next.project.id, claimed[0].project.id);
    store
        .finish(&next, &success_result('f'), None)
        .await
        .unwrap();
    sqlx::query("DELETE FROM buildruns WHERE buildprojectid=ANY($1)")
        .bind(&pool_projects)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM buildprojects WHERE id=ANY($1)")
        .bind(&pool_projects)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM buildagentpools WHERE id=$1")
        .bind(build_pool.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE platforms SET connectortype='Agent' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let target_guard_protector = Arc::new(AesGcmSecretProtector::new(&[91_u8; 32]).unwrap());
    let git_execution = Arc::new(GitRepositoryExecutionService::new(
        Arc::new(PostgresGitRepositoryExecutionPersistence::new(pool.clone())),
        Arc::new(citadel_credentials::CredentialService::new(
            Arc::new(PostgresCredentialRepository::new(pool.clone())),
            target_guard_protector.clone(),
        )),
        Arc::new(GitCli::new(
            Arc::new(citadel_processes::SystemProcess),
            std::sync::Arc::new(
                citadel_adapters::filesystem::git_workspace::LocalGitWorkspace::new(
                    citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
                ),
            ),
            std::time::Duration::from_secs(10),
        )),
        std::env::temp_dir().join(Uuid::now_v7().to_string()),
        std::time::Duration::from_secs(60),
    ));
    let executor = LocalDockerBuildExecutor::new(
        git_execution,
        citadel_docker::client::DockerEndpoint::Unix("/var/run/docker.sock".into()),
        "docker-command-must-not-run",
        Arc::new(PostgresBuildSecretResolver::new(pool.clone(), target_guard_protector).unwrap()),
        Arc::new(PostgresBuildRegistryCredentialResolver::new(pool.clone())),
        4096,
        pool.clone(),
    );
    let rejected = executor
        .execute(
            &claim,
            &citadel_builds::NoopBuildLogSink,
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(rejected.status, citadel_builds::BuildRunStatus::Failed);
    assert!(
        rejected
            .error_message
            .as_deref()
            .is_some_and(|message| message.contains("requires Agent execution"))
    );
    sqlx::query("DELETE FROM buildrunlogs WHERE buildrunid IN (SELECT id FROM buildruns WHERE buildprojectid=$1)").bind(project.id).execute(&pool).await.unwrap();
    sqlx::query("DELETE FROM buildruns WHERE buildprojectid=$1")
        .bind(project.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM resourcetags WHERE resourcetype='Build' AND resourceid=$1")
        .bind(project.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM buildprojects WHERE id=$1")
        .bind(project.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tags WHERE id=$1")
        .bind(tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM gitrepositories WHERE id=$1")
        .bind(repository)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registries WHERE id=$1")
        .bind(registry)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
}

fn success_result(marker: char) -> BuildExecutionResult {
    BuildExecutionResult {
        status: citadel_builds::BuildRunStatus::Succeeded,
        exit_code: Some(0),
        image_digest: Some(format!("sha256:{}", marker.to_string().repeat(64))),
        resolved_commit_sha: Some(marker.to_string().repeat(40)),
        image_references: vec![format!("docker.io/citadel/test:{marker}")],
        error_code: None,
        error_message: None,
        logs: vec![],
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn build_secret_resolver_decrypts_internal_values_without_persisting_plaintext() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    let secret_id = Uuid::now_v7();
    let protector = Arc::new(AesGcmSecretProtector::new(&[73_u8; 32]).unwrap());
    let envelope = SecretProtector::protect(protector.as_ref(), b"build-secret-value").unwrap();
    assert!(!envelope.contains("build-secret-value"));
    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
    )
    .bind(secret_id)
    .bind(format!("build-secret-{}", secret_id.simple()))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2)")
        .bind(secret_id)
        .bind(&envelope)
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Global',$2)")
        .bind(secret_id)
        .bind(Uuid::nil())
        .execute(&pool)
        .await
        .unwrap();
    let resolver = PostgresBuildSecretResolver::new(pool.clone(), protector).unwrap();
    let resolved = resolver.resolve(secret_id, Uuid::nil()).await.unwrap();
    assert_eq!(resolved.as_str(), "build-secret-value");
    let stored: String =
        sqlx::query_scalar("SELECT encryptedvalue FROM internalsecretvalues WHERE secretid=$1")
            .bind(secret_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, envelope);

    sqlx::query("DELETE FROM secretdefinitions WHERE id=$1")
        .bind(secret_id)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn build_registry_credentials_are_loaded_only_for_authenticated_registries() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    let authenticated = Uuid::now_v7();
    let anonymous = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO actorroles(actorid,roleid) SELECT $1,id FROM roles WHERE name='Admin'",
    )
    .bind(actor.value())
    .execute(&pool)
    .await
    .unwrap();
    let service = Arc::new(citadel_credentials::CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        Arc::new(AesGcmSecretProtector::new(&[27; 32]).unwrap()),
    ));
    let material = |value: &str| citadel_credentials::Material {
        username: Some("builder".into()),
        secret: value.into(),
    };
    let login = service
        .create(
            actor,
            true,
            citadel_credentials::CreateCredential {
                name: format!("login-{authenticated}"),
                description: None,
                tag_ids: vec![],
                scope: citadel_credentials::Scope {
                    project: None,
                    environment: None,
                    config: None,
                    mount_path: None,
                    method: citadel_credentials::Method::Custom,
                    destination: "registry.example.test".into(),
                },
                material: material("registry-secret"),
            },
        )
        .await
        .unwrap();
    let repository = Uuid::now_v7();
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$1::uuid::text,'Local',1,0,1000,$1::uuid::text,0,'{}','Online',0)").bind(platform).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url) VALUES($1,$2,'main',$1::uuid::text,'Healthy','Manual','https://example.invalid/repo')").bind(repository).bind(actor.value()).execute(&pool).await.unwrap();
    for id in [authenticated, anonymous] {
        sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status,credentialid) VALUES($1,json_build_object('$type','Custom'),$2,$1::uuid::text,'registry.example.test','Active',$3)").bind(id).bind(actor.value()).bind((id==authenticated).then_some(login.id)).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO buildprojects(id,branch,createdbyactorid,gitrepositoryid,imagerepository,name,normalizedname,platformid) VALUES($1,'main',$2,$3,'team/app',$1::uuid::text,upper($1::uuid::text),$4)").bind(id).bind(actor.value()).bind(repository).bind(platform).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO buildruns(id,branch,buildprojectid,contextpath,dockerfilepath,gitrepositoryid,gitrepositorynamesnapshot,imagerepository,platformsnapshot,projectnamesnapshot,registrysnapshot,status,timeoutseconds,trigger,triggeredbyactorid) VALUES($1,'main',$1,'.','Dockerfile',$2,'fixture','team/app','{}','fixture',$3,'Queued',60,'Manual',$4)").bind(id).bind(repository).bind(serde_json::json!({"id":id,"registryHost":"registry.example.test","associationVersion":1})).bind(actor.value()).execute(&pool).await.unwrap();
    }
    let resolver = PostgresBuildRegistryCredentialResolver::new(pool.clone())
        .with_credentials(service.clone());
    let credentials = resolver.resolve(authenticated).await.unwrap().unwrap();
    assert_eq!(credentials.username, "builder");
    assert_eq!(credentials.password.as_str(), "registry-secret");
    assert!(resolver.resolve(anonymous).await.unwrap().is_none());
    service
        .replace(
            actor,
            true,
            login.id,
            login.row_version,
            material("next-secret"),
        )
        .await
        .unwrap();
    assert_eq!(
        resolver
            .resolve(authenticated)
            .await
            .unwrap()
            .unwrap()
            .password
            .as_str(),
        "next-secret"
    );
    sqlx::query("UPDATE registries SET credentialid=NULL WHERE id=$1")
        .bind(authenticated)
        .execute(&pool)
        .await
        .unwrap();
    assert!(resolver.resolve(authenticated).await.is_err());
    for statement in [
        "DELETE FROM buildruns WHERE id=ANY($1)",
        "DELETE FROM buildprojects WHERE id=ANY($1)",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .bind([authenticated, anonymous])
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM gitrepositories WHERE id=$1")
        .bind(repository)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    service.delete(actor, &[login.id]).await.unwrap();
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actorroles WHERE actorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registries WHERE id=ANY($1)")
        .bind([authenticated, anonymous])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
}

// Run the actual local executor with a committed Git fixture and a Docker CLI
// stub that accepts only build. Any login or push makes the test fail.
#[cfg(unix)]
async fn assert_local_build_skips_registry(
    pool: &sqlx::PgPool,
    claim: &citadel_builds::BuildClaim,
) {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("citadel-local-build-{}", Uuid::now_v7()));
    let checkout = root.join(claim.run.git_repository_id.to_string());
    std::fs::create_dir_all(&checkout).unwrap();
    std::fs::write(checkout.join("Dockerfile"), "FROM scratch\n").unwrap();
    for args in [
        vec!["init", "-b", "main"],
        vec!["add", "Dockerfile"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "-m",
            "fixture",
        ],
        vec!["update-ref", "refs/remotes/origin/main", "HEAD"],
        vec!["remote", "add", "origin", "https://example.test/repo.git"],
    ] {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&checkout)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let docker = root.join("docker-stub");
    std::fs::write(
        &docker,
        "#!/bin/sh\n[ \"$1\" = build ] || exit 97\nprintf '%s\\n' \"$@\" > \"$0.args\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o700)).unwrap();
    // Only network fetch is stubbed; the normal Git worker still validates and
    // publishes the committed fixture through its durable completion path.
    let git_cli = root.join("git-stub");
    std::fs::write(
        &git_cli,
        "#!/bin/sh\nfor arg in \"$@\"; do [ \"$arg\" != fetch ] || exit 0; done\nexec git \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&git_cli, std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown = CancellationToken::new();
    let stopped = shutdown.clone();
    let daemon_id = format!("local-build-fixture-{}", Uuid::now_v7());
    let daemon = tokio::spawn(async move {
        axum::serve(listener, axum::Router::new().fallback(move |uri: axum::http::Uri| async move {
            use axum::response::IntoResponse;
            if uri.path().ends_with("/version") {
                return axum::Json(serde_json::json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})).into_response();
            }
            if uri.path().ends_with("/info") {
                return axum::Json(serde_json::json!({"ID": daemon_id, "Name": "fixture", "ServerVersion": "29"})).into_response();
            }
            axum::http::StatusCode::NOT_FOUND.into_response()
        })).with_graceful_shutdown(stopped.cancelled_owned()).await.unwrap();
    });
    let protector = Arc::new(AesGcmSecretProtector::new(&[91_u8; 32]).unwrap());
    let git = Arc::new(GitRepositoryExecutionService::new(
        Arc::new(PostgresGitRepositoryExecutionPersistence::new(pool.clone())),
        Arc::new(citadel_credentials::CredentialService::new(
            Arc::new(PostgresCredentialRepository::new(pool.clone())),
            protector.clone(),
        )),
        Arc::new(GitCli::with_process(
            Arc::new(citadel_processes::SystemProcess),
            Arc::new(
                citadel_adapters::filesystem::git_workspace::LocalGitWorkspace::new(
                    citadel_runtime::DynamicTasks::new(CancellationToken::new()),
                ),
            ),
            git_cli,
            std::time::Duration::from_secs(10),
        )),
        root.clone(),
        std::time::Duration::from_secs(60),
    ));
    let executor = LocalDockerBuildExecutor::new(
        git.clone(),
        citadel_docker::client::DockerEndpoint::Tcp(format!("http://{address}").parse().unwrap()),
        docker.as_os_str(),
        Arc::new(PostgresBuildSecretResolver::new(pool.clone(), protector).unwrap()),
        Arc::new(PostgresBuildRegistryCredentialResolver::new(pool.clone())),
        4096,
        pool.clone(),
    );
    let token = CancellationToken::new();
    let execution = executor.execute(claim, &citadel_builds::NoopBuildLogSink, &token);
    let synchronize = async {
        loop {
            if git.process_one(&token).await.unwrap() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::pin!(execution);
        tokio::select! {
            result = &mut execution => result,
            () = synchronize => execution.await,
        }
    })
    .await;
    let result = result.expect("local build and Git synchronization finish");
    assert_eq!(
        result.status,
        citadel_builds::BuildRunStatus::Succeeded,
        "{:?}",
        result.error_message
    );
    assert!(result.image_digest.is_none());
    assert_eq!(result.image_references.len(), 1);
    assert!(
        result.image_references[0]
            .starts_with(&format!("citadel/build-{}:main-", claim.project.id))
    );
    let args = std::fs::read_to_string(root.join("docker-stub.args")).unwrap();
    assert!(args.contains(&result.image_references[0]));
    let store = PostgresBuildRepository::new(pool.clone());
    assert!(store.finish(claim, &result, None).await.unwrap());
    for scenario in ["context", "dockerfile", "secret", "source"] {
        let mut input = BuildProjectConfiguration::from(&claim.project);
        input.name = format!("invalid-{scenario}-{}", Uuid::now_v7());
        if scenario == "context" {
            input.context_path = Some("missing-context".into());
        }
        if scenario == "source" {
            input.branch = Some("build-only".into());
        }
        if scenario == "dockerfile" {
            input.dockerfile_path = Some("missing-Dockerfile".into());
        }
        let project = store
            .create(ActorId::new(claim.run.triggered_by_actor_id), &input)
            .await
            .unwrap();
        store
            .enqueue(
                ActorId::new(claim.run.triggered_by_actor_id),
                project.id,
                "Manual",
            )
            .await
            .unwrap();
        let mut invalid = store
            .claim_next(Utc::now() - Duration::minutes(5))
            .await
            .unwrap()
            .claim
            .unwrap();
        if scenario == "secret" {
            invalid
                .project
                .build_secrets
                .push(citadel_builds::BuildSecretSpec {
                    id: "missing".into(),
                    secret_id: Uuid::now_v7(),
                });
        }
        std::fs::remove_file(root.join("docker-stub.args")).ok();
        let edit = EditAtSync {
            pool,
            repository: claim.run.git_repository_id,
        };
        let logs: &dyn citadel_builds::BuildLogSink = if scenario == "source" {
            &edit
        } else {
            &citadel_builds::NoopBuildLogSink
        };
        let execution = executor.execute(&invalid, logs, &token);
        let synchronize = async {
            loop {
                if git.process_one(&token).await.unwrap() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        let failed = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            tokio::pin!(execution);
            if scenario == "source" {
                // A stale request must fail before waiting for a worker.
                execution.await
            } else {
                tokio::select! {result=&mut execution=>result,()=synchronize=>execution.await}
            }
        })
        .await
        .unwrap();
        assert_eq!(
            failed.status,
            citadel_builds::BuildRunStatus::Failed,
            "{scenario}"
        );
        assert!(
            !root.join("docker-stub.args").exists(),
            "invalid preparation must not dispatch Docker"
        );
        if scenario == "source" {
            let state:(i64,String,bool)=sqlx::query_as("SELECT associationversion,controlstate,EXISTS(SELECT FROM gitrepositoryrefs WHERE gitrepositoryid=$1 AND branch='build-only') FROM gitrepositories WHERE id=$1")
                .bind(claim.run.git_repository_id).fetch_one(pool).await.unwrap();
            assert_eq!(
                state,
                (invalid.git_association_version + 1, "Idle".into(), false)
            );
            assert!(
                failed
                    .error_message
                    .as_deref()
                    .unwrap()
                    .contains(&citadel_git::GitRepositoryExecutionError::Conflict.to_string())
            );
        }
        assert!(store.finish(&invalid, &failed, None).await.unwrap());
        let held: i64 =
            sqlx::query_scalar("SELECT count(*) FROM buildexecutorreservations WHERE runid=$1")
                .bind(invalid.run.id)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(held, 0, "{scenario}");
        let retry = store
            .enqueue(
                ActorId::new(claim.run.triggered_by_actor_id),
                project.id,
                "Manual",
            )
            .await
            .unwrap();
        let next = store
            .claim_next(Utc::now() - Duration::minutes(5))
            .await
            .unwrap()
            .claim
            .unwrap();
        assert_eq!(next.run.id, retry.id);
        assert!(store.finish(&next, &failed, None).await.unwrap());
        sqlx::query("DELETE FROM activityevents WHERE resourceid=$1")
            .bind(project.id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM buildruns WHERE buildprojectid=$1")
            .bind(project.id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM resourcetags WHERE resourcetype='Build' AND resourceid=$1")
            .bind(project.id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM buildprojects WHERE id=$1")
            .bind(project.id)
            .execute(pool)
            .await
            .unwrap();
    }
    shutdown.cancel();
    daemon.await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
struct EditAtSync<'a> {
    pool: &'a sqlx::PgPool,
    repository: Uuid,
}

#[cfg(unix)]
impl citadel_builds::BuildLogSink for EditAtSync<'_> {
    fn append<'a>(
        &'a self,
        _: &'a str,
        message: &'a str,
    ) -> futures_util::future::BoxFuture<'a, Result<(), citadel_builds::BuildError>> {
        Box::pin(async move {
            if message == "Synchronizing Build Git source..." {
                // Change only the locked association, isolating the enqueue race
                // from the catalog edit's own default branch refresh.
                sqlx::query(
                    "UPDATE gitrepositories SET url='https://example.test/other.git' WHERE id=$1",
                )
                .bind(self.repository)
                .execute(self.pool)
                .await
                .unwrap();
            }
            Ok(())
        })
    }
}
