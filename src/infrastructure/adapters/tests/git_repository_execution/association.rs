use super::*;
use citadel_adapters::persistence::postgres::stacks::PostgresStackRepository;
use citadel_credentials::{CreateCredential, CredentialService, Material, Method, Scope};
use citadel_git::{
    CreateGitRepository, GitRepositoryExecutionError, GitRepositoryMutationKind,
    GitRepositoryPatch, GitRepositoryPersistence, GitRepositorySyncMode,
};
use citadel_primitives::PatchField;
use citadel_stacks::{StackApplyOptions, StackError, StackRepository, StackUpdateCheck};
use serde_json::json;

fn material(secret: &str) -> Material {
    Material {
        username: None,
        secret: secret.into(),
    }
}

async fn finish(
    store: &PostgresGitRepositoryExecutionPersistence,
    id: Uuid,
    branch: &str,
    commit: &str,
) {
    let claim = store
        .claim_next(Utc::now() - chrono::Duration::minutes(10))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.repository.id, id);
    assert_eq!(claim.branch, branch);
    store
        .complete(
            &claim,
            &SyncResult {
                commit: commit.into(),
                cloned: false,
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires isolated CITADEL_EXECUTION_DATABASE_URL"]
async fn replacing_a_source_invalidates_branch_checks_and_build_only_requests() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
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
    let credentials = Arc::new(CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        Arc::new(AesGcmSecretProtector::new(&[8; 32]).unwrap()),
    ));
    let mut logins = Vec::new();
    for _ in 0..2 {
        let login = credentials
            .create(
                actor,
                false,
                CreateCredential {
                    name: format!("source-{}", Uuid::now_v7()),
                    description: None,
                    tag_ids: vec![],
                    scope: Scope {
                        project: None,
                        environment: None,
                        config: None,
                        mount_path: None,
                        method: Method::Token,
                        destination: "https://git.example.test".into(),
                    },
                    material: material("fixture"),
                },
            )
            .await
            .unwrap();
        logins.push(login);
    }
    let catalog = PostgresGitRepositoryPersistence::new(pool.clone());
    let store = Arc::new(PostgresGitRepositoryExecutionPersistence::new(pool.clone()));
    let service = GitRepositoryExecutionService::new(
        store.clone(),
        credentials.clone(),
        Arc::new(GitCli::new(
            Arc::new(citadel_processes::SystemProcess),
            Arc::new(
                citadel_adapters::filesystem::git_workspace::LocalGitWorkspace::new(
                    citadel_runtime::DynamicTasks::new(CancellationToken::new()),
                ),
            ),
            Duration::from_secs(10),
        )),
        std::env::temp_dir().join(Uuid::now_v7().to_string()),
        Duration::from_secs(60),
    );
    let id = catalog
        .create_git_repository(
            actor,
            &CreateGitRepository {
                name: format!("source-{}", Uuid::now_v7()),
                description: None,
                url: "team/original".into(),
                default_branch: "main".into(),
                credential_id: Some(logins[0].id),
                sync_mode: GitRepositorySyncMode::Manual,
                sync_interval_minutes: None,
                webhook: None,
                on_clone: None,
                on_pull: None,
                tag_ids: vec![],
            },
        )
        .await
        .unwrap()
        .id;
    let main = "a".repeat(40);
    let production = "b".repeat(40);
    finish(&store, id, "main", &main).await;
    store
        .enqueue_sync(actor, id, Some("production"))
        .await
        .unwrap();
    finish(&store, id, "production", &production).await;
    let stacks = PostgresStackRepository::new(pool.clone());
    let stack_id = tracked_stack(&pool, &stacks, actor, id, &main).await;
    let version = service.source(id).await.unwrap().association_version;
    store
        .enqueue_build(actor, id, "rotate", version)
        .await
        .unwrap();
    credentials
        .replace(
            actor,
            false,
            logins[0].id,
            logins[0].row_version,
            material("rotated"),
        )
        .await
        .unwrap();
    finish(&store, id, "rotate", &main).await;
    catalog
        .update_git_repository(
            actor,
            id,
            &GitRepositoryPatch {
                name: Some(format!("renamed-{id}")),
                ..Default::default()
            },
            GitRepositoryMutationKind::Rename,
        )
        .await
        .unwrap();
    assert_eq!(
        service.source(id).await.unwrap().association_version,
        version
    );
    assert!(
        store
            .list_refs(id)
            .await
            .unwrap()
            .iter()
            .all(|r| r.status == citadel_git::GitRepositoryRefStatus::Healthy)
    );
    // Only the branch that the current, unpinned release tracks is eligible.
    let candidates = async || {
        stacks
            .update_check_candidates(Uuid::nil(), false, 100, None)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == stack_id)
    };
    for (url, credential) in [
        (Some("team/replacement".to_string()), logins[0].id),
        (None, logins[1].id),
    ] {
        let citadel_stacks::StackCheckWork::CompareGit(inputs) = candidates().await.unwrap().work
        else {
            panic!("expected a new observation")
        };
        let snapshot = stacks.get_authorized(actor, true, stack_id).await.unwrap();
        let mut check = StackUpdateCheck::from(snapshot.stack_update_state.clone());
        let citadel_stacks::StackUpdateState::Git {
            recreate_stack_on_new_commit_state: commit,
            ..
        } = &mut check.state
        else {
            panic!("expected Git state")
        };
        commit.current_commit_sha = main.clone();
        commit.remote_commit_sha = Some(production.clone());
        commit.change = Some(citadel_stacks::StackGitChange::Configuration);
        commit.last_checked_at = Utc::now();
        stacks
            .save_update_check(actor, true, &snapshot, &check, Some(inputs))
            .await
            .unwrap();
        let snapshot = stacks.get_authorized(actor, true, stack_id).await.unwrap();
        assert!(
            stacks
                .pending_git_action(stack_id, snapshot.row_version, inputs)
                .await
                .unwrap()
                .is_some()
        );
        let version = service.source(id).await.unwrap().association_version;
        store
            .enqueue_build(actor, id, "build-only", version)
            .await
            .unwrap();
        store.enqueue_apply(actor, id, "independent").await.unwrap();
        store
            .enqueue_build(actor, id, "independent", version)
            .await
            .unwrap();
        let old = catalog.get_git_repository(id).await.unwrap();
        catalog
            .update_git_repository(
                actor,
                id,
                &GitRepositoryPatch {
                    row_version: Some(old.row_version),
                    url,
                    credential_id: PatchField::Value(credential),
                    ..Default::default()
                },
                GitRepositoryMutationKind::Update,
            )
            .await
            .unwrap();
        assert_eq!(
            service.source(id).await.unwrap().association_version,
            version + 1
        );
        assert!(matches!(
            store.enqueue_build(actor, id, "build-only", version).await,
            Err(GitRepositoryExecutionError::Conflict)
        ));
        assert!(store.get_ref(id, "build-only").await.unwrap().is_none());
        for branch in ["main", "production"] {
            assert!(matches!(
                service.synchronized_ref(id, branch).await,
                Err(GitRepositoryExecutionError::NotSynchronized)
            ));
            assert!(matches!(
                store.resolve_reference(id, Some(branch)).await,
                Err(GitRepositoryExecutionError::NotSynchronized)
            ));
        }
        assert_eq!(
            store
                .resolve_reference(id, Some(&production))
                .await
                .unwrap(),
            production
        );
        let mut manual = check.clone();
        manual.git_association = Some((id, version));
        assert!(matches!(
            stacks
                .save_update_check(actor, true, &snapshot, &manual, None)
                .await,
            Err(StackError::Conflict(_))
        ));
        assert!(candidates().await.is_none());
        assert!(
            stacks
                .pending_git_action(stack_id, snapshot.row_version, inputs)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            !stacks
                .claim_git_apply_retry(stack_id, snapshot.row_version, inputs)
                .await
                .unwrap()
        );
        assert!(matches!(
            stacks
                .claim_apply_versioned(
                    actor,
                    true,
                    stack_id,
                    None,
                    None,
                    StackApplyOptions {
                        git_inputs: Some(inputs),
                        expected_version: Some(snapshot.row_version),
                        ..Default::default()
                    }
                )
                .await,
            Err(StackError::Conflict(_))
        ));
        finish(&store, id, "independent", &main).await;
        finish(&store, id, "main", &main).await;
        assert!(candidates().await.is_none());
        assert!(service.synchronized_ref(id, "production").await.is_err());
        assert!(store.claim_next(Utc::now()).await.unwrap().is_none());
        store
            .enqueue_sync(actor, id, Some("production"))
            .await
            .unwrap();
        finish(&store, id, "production", &production).await;
        assert!(matches!(
            stacks
                .save_update_check(actor, true, &snapshot, &check, Some(inputs))
                .await,
            Err(StackError::Conflict(_))
        ));
        assert_eq!(
            store
                .resolve_reference(id, Some("production"))
                .await
                .unwrap(),
            production
        );
        assert!(candidates().await.is_some());
    }
    let version = service.source(id).await.unwrap().association_version;
    catalog
        .update_git_repository(
            actor,
            id,
            &GitRepositoryPatch {
                default_branch: Some("next".into()),
                ..Default::default()
            },
            GitRepositoryMutationKind::Update,
        )
        .await
        .unwrap();
    assert_eq!(
        service.source(id).await.unwrap().association_version,
        version
    );
    for branch in ["main", "production"] {
        service.synchronized_ref(id, branch).await.unwrap();
    }
    finish(&store, id, "next", &main).await;
    sqlx::query(
        "UPDATE gitrepositoryrefs SET status='Degraded' WHERE gitrepositoryid=$1 AND branch='next'",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    let old = catalog.get_git_repository(id).await.unwrap();
    catalog
        .update_git_repository(
            actor,
            id,
            &GitRepositoryPatch {
                row_version: Some(old.row_version),
                url: Some("team/final".into()),
                credential_id: PatchField::Value(logins[1].id),
                on_pull: PatchField::Value(
                    serde_json::from_value(json!({"path":"scripts","commands":["echo review"]}))
                        .unwrap(),
                ),
                ..Default::default()
            },
            GitRepositoryMutationKind::Update,
        )
        .await
        .unwrap();
    assert!(store.enqueue_apply(actor, id, "next").await.is_err());
    assert!(store.claim_next(Utc::now()).await.unwrap().is_none());
    store.enqueue_sync(actor, id, Some("next")).await.unwrap();
    finish(&store, id, "next", &main).await;
}

async fn tracked_stack(
    pool: &sqlx::PgPool,
    stacks: &PostgresStackRepository,
    actor: ActorId,
    id: Uuid,
    applied: &str,
) -> Uuid {
    let platform = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,'http://localhost.docker/' || $1::text,'Local',0,0,0,$2,0,'{"$type":"Docker"}','Online',0)"#)
        .bind(platform).bind(format!("git-{platform}")).execute(pool).await.unwrap();
    let spec = json!({"$type":"Git","gitRepoId":id,"branch":"production","composePaths":["compose.yaml"],"updateBehavior":"StackAutoDeploy"});
    let stack = stacks
        .create(
            actor,
            true,
            &citadel_stacks::CreateStack {
                name: format!("tracked-{platform}"),
                platform_id: platform,
                stack_source: citadel_stacks::StackSource::Git,
                spec: serde_json::from_value(spec).unwrap(),
                description: None,
                drift_policy: None,
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let source:citadel_stacks::StackReleaseSource=serde_json::from_value(json!({"sourceType":"Git","gitRepositoryId":id,"branch":"production","resolvedCommitSha":applied,"composePaths":["compose.yaml"]})).unwrap();
    sqlx::query("WITH applied AS (UPDATE stackreleases SET source=$2,status='Healthy' WHERE id=$1 RETURNING id,spec)
        UPDATE stacks SET lastappliedspec=applied.spec FROM applied WHERE currentstackreleaseid=applied.id")
        .bind(stack.current_stack_release_id)
        .bind(source.to_storage_value().unwrap())
        .execute(pool)
        .await
        .unwrap();
    stack.id
}

#[tokio::test]
#[ignore = "requires isolated CITADEL_EXECUTION_DATABASE_URL"]
async fn recovered_build_request_cannot_claim_a_replacement_source() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let actor = ActorId::new(citadel_identity::SYSTEM_ACTOR_ID);
    let id = Uuid::now_v7();
    insert_repository(
        &pool,
        actor.value(),
        id,
        "https://example.test/first",
        "worker",
    )
    .await;
    let store = PostgresGitRepositoryExecutionPersistence::new(pool.clone());
    finish(&store, id, "main", &"a".repeat(40)).await;
    let version = store.get_source(id).await.unwrap().association_version;
    store
        .enqueue_build(actor, id, "release", version)
        .await
        .unwrap();
    let claim = store.claim_next(Utc::now()).await.unwrap().unwrap();
    assert_eq!(claim.branch, "release");
    // Run recovery without allowing a worker to race the source edit.
    sqlx::query("UPDATE gitrepositoryrefs SET lastsyncedat=now()-interval '1 hour' WHERE id=$1")
        .bind(claim.reference_id)
        .execute(&pool)
        .await
        .unwrap();
    let restarted = PostgresGitRepositoryExecutionPersistence::new(pool.clone());
    // Give the restarted worker an older, unrelated request to claim first.
    let other = Uuid::now_v7();
    insert_repository(
        &pool,
        actor.value(),
        other,
        "https://example.test/unrelated",
        "other",
    )
    .await;
    sqlx::query("UPDATE gitrepositoryrefs SET lastsyncedat=now()-interval '2 hours' WHERE gitrepositoryid=$1")
        .bind(other).execute(&pool).await.unwrap();
    finish(&restarted, other, "main", &"c".repeat(40)).await;
    let pending: Option<i64> = sqlx::query_scalar(
        "SELECT buildassociationversion FROM gitrepositoryrefs WHERE id=$1 AND status='Pending'",
    )
    .bind(claim.reference_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending, Some(version));
    // Bypass catalog invalidation to test the claim predicate independently.
    sqlx::query("UPDATE gitrepositories SET url='https://example.test/second' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(restarted.claim_next(Utc::now()).await.unwrap().is_none());
    store
        .enqueue_sync(actor, id, Some("release"))
        .await
        .unwrap();
    finish(&store, id, "release", &"b".repeat(40)).await;
}
