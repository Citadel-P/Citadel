use super::*;
use citadel_runtime::DynamicTasks;
use citadel_server::tasks::stacks::TrackedStackTasks;
use citadel_stacks::StackRepository;

pub(super) async fn verify(pool: &sqlx::PgPool, actor: ActorId, platform: Uuid) {
    let repository = Arc::new(
        PostgresStackRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
            citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
                .unwrap(),
        )),
    );
    let before = query_counts::count(pool).await;
    let listed = repository
        .list_authorized(actor, true, &Default::default())
        .await
        .unwrap();
    assert!(!listed.is_empty());
    query_counts::assert_single_query(pool, before).await;
    let shutdown = CancellationToken::new();
    let owner = DynamicTasks::new(shutdown.clone());
    let runtime = Arc::new(CompletingStackRuntime::default());
    let service = StackService::new(
        Arc::new(TrackedStackTasks::new(owner.clone())),
        repository.clone(),
        runtime.clone(),
        Arc::new(FixtureBindings),
        Arc::new(NoopStackChangeNotifier),
        shutdown,
    );
    let stack = service.create(actor, true, citadel_stacks::CreateStack {
        name: format!("tracked-{}", Uuid::now_v7()), platform_id: platform,
        description: None, stack_source: citadel_stacks::StackSource::WebEditor,
        spec: serde_json::from_value(json!({"$type":"WebEditor","composeFile":"services:\n  web:\n    image: nginx:alpine\n"})).unwrap(),
        drift_policy: None, tag_ids: vec![], duplicate_source: None,
    }).await.unwrap();
    // Sequence increments survive rollback, so fail exactly two completion
    // transactions and verify that Docker is executed only once.
    let suffix = stack.id.simple();
    let sequence = format!("stack_completion_attempts_{suffix}");
    let function = format!("reject_stack_completion_{suffix}");
    let trigger = format!("reject_stack_completion_{suffix}");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE SEQUENCE {sequence}; CREATE FUNCTION {function}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.stackid='{}'::uuid AND NEW.status='Healthy' AND nextval('{sequence}')<=2 THEN RAISE EXCEPTION 'temporary completion failure' USING ERRCODE='40001'; END IF; RETURN NEW; END $$; CREATE TRIGGER {trigger} BEFORE UPDATE ON stackreleases FOR EACH ROW EXECUTE FUNCTION {function}();", stack.id
    ))).execute(pool).await.unwrap();
    let progress = service
        .apply(
            actor,
            true,
            citadel_stacks::ApplyStack {
                id: stack.id,
                recreate: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(owner.active(), 1);
    drop(progress); // The HTTP stream can disappear without dropping the claim owner.
    owner
        .drain(std::time::Duration::from_secs(5))
        .await
        .unwrap();
    let applied = repository
        .get_authorized(actor, true, stack.id)
        .await
        .unwrap();
    assert_eq!(applied.status, StackReleaseStatus::Healthy);
    assert_eq!(
        applied.control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 1);
    let attempts: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT last_value FROM {sequence}"
    )))
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(attempts, 3);
    let activities: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM activityevents WHERE resourceid=$1 AND eventtype='StackApplied'",
    )
    .bind(stack.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(activities, 1);
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP TRIGGER {trigger} ON stackreleases; DROP FUNCTION {function}(); DROP SEQUENCE {sequence};")))
        .execute(pool).await.unwrap();

    // Rejection happens after Stack claim acquisition. Repeated attempts must
    // release both that claim and the four-operation semaphore.
    for _ in 0..5 {
        assert!(matches!(
            service
                .apply(
                    actor,
                    true,
                    citadel_stacks::ApplyStack {
                        id: stack.id,
                        recreate: None
                    }
                )
                .await,
            Err(StackError::Cancelled)
        ));
        let rejected = repository
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap();
        assert_eq!(
            rejected.control_state,
            citadel_primitives::ResourceControlState::Idle
        );
    }
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 1);
    verify_failed_completion(pool, actor, stack.id, repository.clone()).await;
    let shutdown = CancellationToken::new();
    let cancelling_owner = DynamicTasks::new(shutdown.clone());
    let cancelling = StackService::new(
        Arc::new(TrackedStackTasks::new(cancelling_owner.clone())),
        repository.clone(),
        runtime.clone(),
        Arc::new(FixtureBindings),
        Arc::new(NoopStackChangeNotifier),
        shutdown.clone(),
    );
    runtime.hold_apply.store(1, Ordering::Relaxed);
    let progress = cancelling
        .apply(
            actor,
            true,
            citadel_stacks::ApplyStack {
                id: stack.id,
                recreate: None,
            },
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while runtime.hold_apply.load(Ordering::Relaxed) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(progress);
    shutdown.cancel();
    cancelling_owner
        .drain(std::time::Duration::from_secs(5))
        .await
        .unwrap();
    let unknown = repository
        .get_authorized(actor, true, stack.id)
        .await
        .unwrap();
    assert_eq!(
        unknown.control_state,
        citadel_primitives::ResourceControlState::Processing
    );
    assert_eq!(unknown.status, StackReleaseStatus::Applying);
    assert!(
        service
            .reconcile_stale_operations(std::time::Duration::ZERO, 100)
            .await
            .unwrap()
            >= 1
    );
    assert_eq!(
        repository
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    // The drained owner must reject control work before claiming it.
    assert!(matches!(
        service.delete(actor, true, &[stack.id]).await,
        Err(StackError::Cancelled)
    ));
    let shutdown = CancellationToken::new();
    let owner = DynamicTasks::new(shutdown.clone());
    let active = StackService::new(
        Arc::new(TrackedStackTasks::new(owner.clone())),
        repository.clone(),
        runtime.clone(),
        Arc::new(FixtureBindings),
        Arc::new(NoopStackChangeNotifier),
        shutdown,
    );
    runtime.hold_delete.store(1, Ordering::Relaxed);
    let ids = [stack.id];
    tokio::select! {
        result = active.delete(actor, true, &ids) => panic!("delete terminated before release: {result:?}"),
        () = async {
            while runtime.hold_delete.load(Ordering::Relaxed) != 0 {
                tokio::task::yield_now().await;
            }
        } => {}
        () = tokio::time::sleep(std::time::Duration::from_secs(5)) => panic!("delete never started"),
    }
    // Dropping the request above must leave the worker responsible for settlement.
    assert_eq!(owner.active(), 1);
    runtime.release_delete.notify_one();
    owner
        .drain(std::time::Duration::from_secs(5))
        .await
        .unwrap();
    assert!(matches!(
        repository.get_authorized(actor, true, stack.id).await,
        Err(StackError::NotFound)
    ));
}

async fn verify_failed_completion(
    pool: &sqlx::PgPool,
    actor: ActorId,
    id: Uuid,
    repository: Arc<PostgresStackRepository>,
) {
    let shutdown = CancellationToken::new();
    let owner = DynamicTasks::new(shutdown.clone());
    let runtime = Arc::new(CompletingStackRuntime::default());
    let service = StackService::new(
        Arc::new(TrackedStackTasks::new(owner.clone())),
        repository.clone(),
        runtime.clone(),
        Arc::new(FixtureBindings),
        Arc::new(NoopStackChangeNotifier),
        shutdown,
    );
    let previous_failures: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND status='Failure'",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    let name = format!("fail_stack_completion_{}", id.simple());
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.stackid='{id}'::uuid AND NEW.status='Healthy' THEN RAISE EXCEPTION 'completion storage unavailable' USING ERRCODE='40001'; END IF; RETURN NEW; END $$; CREATE TRIGGER {name} BEFORE UPDATE ON stackreleases FOR EACH ROW EXECUTE FUNCTION {name}();"
    ))).execute(pool).await.unwrap();
    let mut progress = service
        .apply(
            actor,
            true,
            citadel_stacks::ApplyStack { id, recreate: None },
        )
        .await
        .unwrap();
    let last = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut last = None;
        while let Some(item) = progress.recv().await {
            last = Some(item);
        }
        last.unwrap()
    })
    .await
    .unwrap();
    assert_eq!(last.stack_status, Some(StackReleaseStatus::Unknown));
    assert!(last.message.unwrap().contains("saving its result failed"));
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 1);
    let pending = repository.get_authorized(actor, true, id).await.unwrap();
    assert_eq!(
        pending.control_state,
        citadel_primitives::ResourceControlState::Processing
    );
    assert_eq!(pending.status, StackReleaseStatus::Applying);
    let failures: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND status='Failure'",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(failures, previous_failures);
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DROP TRIGGER {name} ON stackreleases; DROP FUNCTION {name}();"
    )))
    .execute(pool)
    .await
    .unwrap();
    service
        .reconcile_stale_operations(std::time::Duration::ZERO, 100)
        .await
        .unwrap();
    assert_eq!(
        repository
            .get_authorized(actor, true, id)
            .await
            .unwrap()
            .control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 1);
    let claim = repository
        .claim_state(actor, true, &[id], citadel_stacks::StackAction::Start)
        .await
        .unwrap()
        .remove(0);
    runtime.runtime_state.store(3, Ordering::Relaxed);
    service
        .reconcile_stale_operations(std::time::Duration::ZERO, 100)
        .await
        .unwrap();
    let settled = repository.get_authorized(actor, true, id).await.unwrap();
    assert_eq!(settled.status, StackReleaseStatus::Degraded);
    assert_eq!(
        settled.control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    let logged: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM activityevents WHERE resourceid=$1 AND eventtype='StackOperationUnconfirmed' AND status='Warning' AND info::jsonb->>'Reason' LIKE '%Degraded%')")
        .bind(id).fetch_one(pool).await.unwrap();
    assert!(logged);
    assert_eq!(runtime.state_commands.load(Ordering::Relaxed), 0);
    assert!(claim.operation_id.is_some());
    runtime.state_failure.store(3, Ordering::Relaxed);
    let result = service
        .change_state(actor, true, &[id], citadel_stacks::StackAction::Start)
        .await;
    assert!(matches!(result, Err(StackError::PartialState(_))));
    let settled = repository.get_authorized(actor, true, id).await.unwrap();
    assert_eq!(settled.status, StackReleaseStatus::Degraded);
    assert_eq!(
        settled.control_state,
        citadel_primitives::ResourceControlState::Idle
    );
    let audit: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM activityevents WHERE resourceid=$1 AND eventtype='StackOperationRejected' AND status='Failure' AND info::jsonb->>'Reason' LIKE '%1 of 2 commands completed%')")
        .bind(id).fetch_one(pool).await.unwrap();
    assert!(audit);
    assert_eq!(runtime.state_commands.load(Ordering::Relaxed), 1);
    runtime.runtime_state.store(2, Ordering::Relaxed);
    let result = service
        .change_state(actor, true, &[id], citadel_stacks::StackAction::Restart)
        .await;
    assert!(matches!(result, Err(StackError::PartialState(_))));
    assert_eq!(
        repository
            .get_authorized(actor, true, id)
            .await
            .unwrap()
            .status,
        StackReleaseStatus::Healthy
    );
    let rejected: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM activityevents WHERE resourceid=$1 AND eventtype='StackOperationRejected' AND status='Failure' AND info::jsonb->>'Action'='Restart' AND info::jsonb->>'Reason' LIKE '%1 of 2 commands completed%')")
        .bind(id).fetch_one(pool).await.unwrap();
    assert!(rejected);
    owner
        .drain(std::time::Duration::from_secs(5))
        .await
        .unwrap();
}

async fn webhook_worker_fixture() -> (
    sqlx::PgPool,
    Arc<PostgresStackRepository>,
    Arc<CompletingStackRuntime>,
    StackService,
    ActorId,
    Uuid,
) {
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let repository = Arc::new(
        PostgresStackRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
            citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
                .unwrap(),
        )),
    );
    let actor = ActorId::new(citadel_identity::SYSTEM_ACTOR_ID);
    let git = Uuid::now_v7();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/repository.git','Idle')")
        .bind(git).bind(actor.value()).bind(git.to_string()).execute(&pool).await.unwrap();
    let runtime = Arc::new(CompletingStackRuntime::default());
    let shutdown = CancellationToken::new();
    let service = StackService::new(
        Arc::new(TrackedStackTasks::new(DynamicTasks::new(shutdown.clone()))),
        repository.clone(),
        runtime.clone(),
        Arc::new(FixtureBindings),
        Arc::new(NoopStackChangeNotifier),
        shutdown,
    )
    .with_source_materializer(Arc::new(super::updates::GitSource::default()))
    .with_entitlements(Arc::new(super::updates::Entitlements::enabled()));
    (pool, repository, runtime, service, actor, git)
}

async fn create_webhook_stack(
    pool: &sqlx::PgPool,
    repository: &PostgresStackRepository,
    actor: ActorId,
    git: Uuid,
    kind: &str,
) -> citadel_stacks::Stack {
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',0,0,0,$2,0,$3,'Online',0)")
        .bind(platform).bind(platform.to_string()).bind(json!({"$type":kind}))
        .execute(pool).await.unwrap();
    repository.create(actor, true, &citadel_stacks::CreateStack {
        name: format!("webhook-{}", Uuid::now_v7()),
        platform_id: platform,
        description: None,
        stack_source: citadel_stacks::StackSource::Git,
        spec: serde_json::from_value(json!({
            "$type":"Git","gitRepoId":git,"branch":"main","composePaths":["compose.yml"],
            "updateBehavior":"StackAutoDeploy",
            "webhook":{"enabled":true,"provider":"Generic","authScheme":"BearerToken","secret":"disposable-stack-webhook-secret"}
        })).unwrap(),
        drift_policy: None, tag_ids: vec![], duplicate_source: None,
    }).await.unwrap().resource
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn sops_reviews_are_bounded_without_blocking_deployments() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let reader = Arc::new(super::updates::GitSource::default());
    let editor = service.clone().with_source_materializer(reader.clone());
    let spec = serde_json::from_value::<citadel_stacks::StackSpec>(json!({
        "$type": "Git", "gitRepoId": git, "branch": "main", "commitSha": "c".repeat(40),
        "composePaths": ["compose.yml"],
        "sops": {"credentialId": Uuid::now_v7(), "files": [{"path": ".env"}]}
    }))
    .unwrap();
    // Pause discovery and Test access at the same point, before any key opens.
    let mut reviews = Vec::new();
    for test in [false, true, false, true, false] {
        reader.pause_after_selection.store(true, Ordering::SeqCst);
        let mut review = Box::pin(editor.review_sops(
            (actor, true),
            stack.platform_id.unwrap(),
            None,
            spec.clone(),
            test,
            test.then_some("inputs"),
        ));
        assert!(futures_util::poll!(&mut review).is_pending());
        reviews.push(review);
    }
    assert_eq!(reader.materialized.lock().unwrap().len(), 4);
    let mut events = service
        .apply(
            actor,
            true,
            citadel_stacks::ApplyStack {
                id: stack.id,
                recreate: None,
            },
        )
        .await
        .unwrap();
    while events.recv().await.is_some() {}
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 1);

    // Dropping a cancelled editor request frees the next queued review.
    drop(reviews.remove(0));
    assert!(futures_util::poll!(reviews.last_mut().unwrap()).is_pending());
    assert_eq!(reader.materialized.lock().unwrap().len(), 5);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn editing_after_a_failed_git_rollout_never_promotes_the_failed_commit() {
    let (pool, repository, _, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let id = stack.id;
    let deploy = |sha: String| {
        branch.set_head(&sha);
        async {
            let mut events = service
                .apply(
                    actor,
                    true,
                    citadel_stacks::ApplyStack { id, recreate: None },
                )
                .await
                .unwrap();
            while events.recv().await.is_some() {}
            assert_eq!(
                repository
                    .get_authorized(actor, true, id)
                    .await
                    .unwrap()
                    .status,
                StackReleaseStatus::Healthy
            );
        }
    };
    deploy("a".repeat(40)).await;
    let mut source = repository
        .get_authorized(actor, true, id)
        .await
        .unwrap()
        .resource
        .source
        .unwrap();
    source.resolved_commit_sha = "b".repeat(40);
    let mut claim = repository
        .claim_apply(actor, true, id, None, None)
        .await
        .unwrap();
    repository
        .record_apply_source(&mut claim, &source)
        .await
        .unwrap();
    repository
        .fail_apply(actor, &claim, "runtime failed", false)
        .await
        .unwrap();
    service
        .update(
            actor,
            true,
            id,
            citadel_stacks::UpdateStack {
                name: None,
                platform_id: None,
                description: None,
                stack_source: None,
                spec: Some(json!({"branch":"release"})),
                drift_policy: None,
                row_version: None,
            },
        )
        .await
        .unwrap();
    deploy("c".repeat(40)).await;
    let history = repository.releases(actor, true, id).await.unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(
        history[0].source.as_ref().unwrap().resolved_commit_sha,
        "c".repeat(40)
    );
    assert_eq!(history[1].id, stack.current_stack_release_id);
    assert_eq!(
        history[1].source.as_ref().unwrap().resolved_commit_sha,
        "a".repeat(40)
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn git_only_releases_preserve_history_and_rollback_pins_the_deployed_revision() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    for kind in ["Docker", "DockerSwarm"] {
        let stack = create_webhook_stack(&pool, &repository, actor, git, kind).await;
        let id = stack.id;
        let current = || repository.get_authorized(actor, true, id);
        let history = || repository.releases(actor, true, id);
        let apply = || async {
            let mut events = service
                .apply(
                    actor,
                    true,
                    citadel_stacks::ApplyStack { id, recreate: None },
                )
                .await
                .unwrap();
            while events.recv().await.is_some() {}
        };
        branch.set_head(&a);
        apply().await;
        apply().await;
        let first = current().await.unwrap();
        assert_eq!(first.status, StackReleaseStatus::Healthy);
        assert_eq!(
            first.current_stack_release_id,
            stack.current_stack_release_id
        );
        let releases = history().await.unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].id, first.current_stack_release_id);
        assert_eq!(releases[0].source.as_ref().unwrap().resolved_commit_sha, a);

        branch.set_head(&b);
        if kind == "Docker" {
            // A build can redeploy just one service while the branch advances.
            // That is not evidence that the full Stack runs the new revision.
            let mut events = service
                .apply_selected(
                    actor,
                    true,
                    id,
                    citadel_stacks::StackApplyOptions {
                        service_names: vec!["web".into()],
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            while events.recv().await.is_some() {}
            let partial = current().await.unwrap();
            assert_eq!(partial.status, StackReleaseStatus::Healthy);
            assert_eq!(
                partial.current_stack_release_id,
                first.current_stack_release_id
            );
            assert_eq!(partial.source.as_ref().unwrap().resolved_commit_sha, a);
            assert!(history().await.unwrap().is_empty());
        }
        service
            .queue_webhook(&current().await.unwrap(), None, false)
            .await
            .unwrap();
        drain_webhooks(&service).await;
        let second = current().await.unwrap();
        assert_eq!(second.version.as_deref(), Some("2"));
        assert_ne!(
            second.current_stack_release_id,
            first.current_stack_release_id
        );
        assert_eq!(installed_commit(&pool, id).await.as_ref(), Some(&b));
        assert!(queued_webhooks(&pool, id).await.is_empty());
        assert!(
            runtime
                .apply_calls
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .compose
                .contains(&second.current_stack_release_id.to_string())
        );
        let releases = history().await.unwrap();
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[0].id, second.current_stack_release_id);
        assert_eq!(releases[0].source.as_ref().unwrap().resolved_commit_sha, b);
        assert_eq!(releases[1].id, first.current_stack_release_id);
        assert_eq!(releases[1].source.as_ref().unwrap().resolved_commit_sha, a);

        branch.set_head(&c);
        let mut events = service
            .rollback(
                actor,
                true,
                citadel_stacks::RollbackStack {
                    stack_id: id,
                    release_id: releases[1].id,
                },
            )
            .await
            .unwrap();
        while events.recv().await.is_some() {}
        let rolled = current().await.unwrap();
        assert_eq!(rolled.status, StackReleaseStatus::Healthy);
        assert_eq!(rolled.version.as_deref(), Some("3"));
        assert!(
            matches!(rolled.spec.as_ref(), Some(citadel_stacks::StackSpec::Git {commit_sha: Some(pin), ..}) if pin == &a)
        );
        assert_eq!(installed_commit(&pool, id).await.as_ref(), Some(&a));
        let releases = history().await.unwrap();
        assert_eq!(releases[0].id, rolled.current_stack_release_id);
        assert_eq!(releases[1].id, second.current_stack_release_id);
        apply().await;
        assert_eq!(installed_commit(&pool, id).await.as_ref(), Some(&a));
        assert_eq!(
            current().await.unwrap().current_stack_release_id,
            rolled.current_stack_release_id
        );

        // A missing historical source must never fall back to today's branch.
        sqlx::query("UPDATE stackreleases SET source=NULL WHERE id=$1")
            .bind(first.current_stack_release_id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            service
                .rollback(
                    actor,
                    true,
                    citadel_stacks::RollbackStack {
                        stack_id: id,
                        release_id: first.current_stack_release_id,
                    }
                )
                .await,
            Err(StackError::Validation(_))
        ));
        assert_eq!(
            current().await.unwrap().current_stack_release_id,
            rolled.current_stack_release_id
        );

        // Even a successful source lookup must return the pinned revision.
        let calls = runtime.apply_calls.lock().unwrap().len();
        branch.ignore_next_pin.store(true, Ordering::SeqCst);
        apply().await;
        assert_eq!(current().await.unwrap().status, StackReleaseStatus::Failed);
        assert_eq!(runtime.apply_calls.lock().unwrap().len(), calls);
        assert_eq!(installed_commit(&pool, id).await.as_ref(), Some(&a));

        service
            .update(
                actor,
                true,
                id,
                citadel_stacks::UpdateStack {
                    name: None,
                    platform_id: None,
                    description: None,
                    stack_source: None,
                    spec: Some(json!({"commitSha":null})),
                    drift_policy: None,
                    row_version: None,
                },
            )
            .await
            .unwrap();
        apply().await;
        assert_eq!(current().await.unwrap().status, StackReleaseStatus::Healthy);
        assert_eq!(installed_commit(&pool, id).await.as_ref(), Some(&c));
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn initial_apply_locks_platform_before_stack() {
    let (pool, repository, _, _, actor, git) = webhook_worker_fixture().await;
    for kind in ["Docker", "DockerSwarm"] {
        let stack = create_webhook_stack(&pool, &repository, actor, git, kind).await;
        let mut editor = pool.begin().await.unwrap();
        let editor_pid: i32 =
            sqlx::query_scalar("SELECT pg_backend_pid() FROM platforms WHERE id=$1 FOR UPDATE")
                .bind(stack.platform_id.unwrap())
                .fetch_one(&mut *editor)
                .await
                .unwrap();
        let id = stack.id;
        let store = repository.clone();
        let applying =
            tokio::spawn(async move { store.claim_apply(actor, true, id, None, None).await });
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))")
                    .bind(editor_pid).fetch_one(&pool).await.unwrap();
                if waiting { break; }
                tokio::task::yield_now().await;
            }
        }).await.expect("Apply must wait on the Platform");
        // Exception edits can now finish their membership check before releasing the Platform.
        sqlx::query("SELECT s.id FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 FOR SHARE OF s,r NOWAIT")
            .bind(id).fetch_one(&mut *editor).await.unwrap();
        editor.commit().await.unwrap();
        let claim = applying.await.unwrap().unwrap();
        repository
            .fail_apply(actor, &claim, "fixture complete", false)
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn sha_less_webhook_retry_does_not_restart_a_manually_applied_and_stopped_stack() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    service.queue_webhook(&stack, None, false).await.unwrap();
    runtime.apply_failure.store(2, Ordering::Relaxed);
    assert_eq!(service.process_webhooks().await.unwrap(), 1);
    let revision: String = sqlx::query_scalar(
        "SELECT resolvedcommitsha FROM stackwebhookdeployqueue WHERE stackid=$1 AND status='Queued' AND attempts=1",
    ).bind(stack.id).fetch_one(&pool).await.unwrap();
    assert_eq!(revision, "c".repeat(40));

    runtime.apply_failure.store(0, Ordering::Relaxed);
    let mut progress = service
        .apply(
            actor,
            true,
            citadel_stacks::ApplyStack {
                id: stack.id,
                recreate: None,
            },
        )
        .await
        .unwrap();
    while progress.recv().await.is_some() {}
    assert_eq!(
        repository
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .status,
        StackReleaseStatus::Healthy
    );
    service
        .change_state(actor, true, &[stack.id], citadel_stacks::StackAction::Stop)
        .await
        .unwrap();
    sqlx::query("UPDATE stackwebhookdeployqueue SET availableat=now() WHERE stackid=$1")
        .bind(stack.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(service.process_webhooks().await.unwrap(), 0);
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 1);
    assert_eq!(
        repository
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .status,
        StackReleaseStatus::Stopped
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn fresh_sha_less_webhook_survives_an_in_flight_apply() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    for manual in [true, false] {
        let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
        branch.set_head(&"a".repeat(40));
        let before = runtime.apply_calls.lock().unwrap().len();
        service.queue_webhook(&stack, None, false).await.unwrap();
        if manual {
            runtime.apply_failure.store(2, Ordering::Relaxed);
            assert_eq!(service.process_webhooks().await.unwrap(), 1);
            runtime.apply_failure.store(0, Ordering::Relaxed);
        }
        runtime.hold_apply.store(1, Ordering::Relaxed);
        let apply = async {
            if manual {
                let mut stream = service
                    .apply(
                        actor,
                        true,
                        citadel_stacks::ApplyStack {
                            id: stack.id,
                            recreate: None,
                        },
                    )
                    .await
                    .unwrap();
                while stream.recv().await.is_some() {}
            } else {
                assert_eq!(service.process_webhooks().await.unwrap(), 1);
            }
        };
        let deliver = async {
            while runtime.hold_apply.load(Ordering::Relaxed) != 0 {
                tokio::task::yield_now().await;
            }
            branch.set_head(&"b".repeat(40));
            for _ in 0..2 {
                service.queue_webhook(&stack, None, false).await.unwrap();
            }
            runtime.release_apply.notify_one();
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(apply, deliver);
        })
        .await
        .unwrap();
        let installed = || {
            sqlx::query_scalar::<_, String>(
                "SELECT lastappliedgitcommitsha FROM stacks WHERE id=$1",
            )
            .bind(stack.id)
            .fetch_one(&pool)
        };
        assert_eq!(installed().await.unwrap(), "a".repeat(40));
        assert_eq!(service.process_webhooks().await.unwrap(), 1);
        assert_eq!(installed().await.unwrap(), "b".repeat(40));
        assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 2);
        let pending: i64 =
            sqlx::query_scalar("SELECT count(*) FROM stackwebhookdeployqueue WHERE stackid=$1")
                .bind(stack.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(pending, 0);
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn sha_less_follow_up_for_an_unchanged_branch_keeps_a_stopped_stack() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    branch.set_head(&"a".repeat(40));
    let before = runtime.apply_calls.lock().unwrap().len();
    service.queue_webhook(&stack, None, false).await.unwrap();
    runtime.hold_apply.store(1, Ordering::Relaxed);
    let apply = async {
        assert_eq!(service.process_webhooks().await.unwrap(), 1);
    };
    let deliver = async {
        while runtime.hold_apply.load(Ordering::Relaxed) != 0 {
            tokio::task::yield_now().await;
        }
        service.queue_webhook(&stack, None, false).await.unwrap();
        runtime.release_apply.notify_one();
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(apply, deliver);
    })
    .await
    .unwrap();
    let status = || async {
        repository
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .status
    };
    assert_eq!(status().await, StackReleaseStatus::Healthy);
    service
        .change_state(actor, true, &[stack.id], citadel_stacks::StackAction::Stop)
        .await
        .unwrap();
    assert_eq!(service.process_webhooks().await.unwrap(), 1);
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 1);
    let pending: i64 =
        sqlx::query_scalar("SELECT count(*) FROM stackwebhookdeployqueue WHERE stackid=$1")
            .bind(stack.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pending, 0);
    assert_eq!(status().await, StackReleaseStatus::Stopped);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn repeated_branch_receipts_preserve_runtime_failure_budget() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    for change_head in [false, true] {
        let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
        let (b, c) = ("b".repeat(40), "c".repeat(40));
        branch.set_head(&b);
        runtime.apply_failure.store(2, Ordering::SeqCst);
        service.queue_webhook(&stack, None, false).await.unwrap();
        for attempt in 1..=2 {
            drain_webhooks(&service).await;
            let pending = || {
                sqlx::query_as::<_,(Uuid,i32,chrono::DateTime<chrono::Utc>,String)>("SELECT id,attempts,availableat,resolvedcommitsha FROM stackwebhookdeployqueue WHERE stackid=$1").bind(stack.id).fetch_one(&pool)
            };
            let before = pending().await.unwrap();
            assert_eq!(before.1, attempt);
            assert_eq!(before.3, b);
            service.queue_webhook(&stack, None, false).await.unwrap();
            assert_eq!(pending().await.unwrap(), before);
            sqlx::query("UPDATE stackwebhookdeployqueue SET availableat=now() WHERE id=$1")
                .bind(before.0)
                .execute(&pool)
                .await
                .unwrap();
        }
        if change_head {
            branch.set_head(&c);
        }
        drain_webhooks(&service).await;
        let remaining = queued_webhooks(&pool, stack.id).await;
        if change_head {
            assert_eq!(remaining, vec![(None, 1)]);
            runtime.apply_failure.store(0, Ordering::SeqCst);
            sqlx::query("UPDATE stackwebhookdeployqueue SET availableat=now() WHERE stackid=$1")
                .bind(stack.id)
                .execute(&pool)
                .await
                .unwrap();
            drain_webhooks(&service).await;
            assert_eq!(installed_commit(&pool, stack.id).await, Some(c));
        } else {
            assert!(remaining.is_empty());
        }
    }
}

async fn installed_commit(pool: &sqlx::PgPool, stack: Uuid) -> Option<String> {
    sqlx::query_scalar("SELECT lastappliedgitcommitsha FROM stacks WHERE id=$1")
        .bind(stack)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn queued_webhooks(pool: &sqlx::PgPool, stack: Uuid) -> Vec<(Option<String>, i32)> {
    sqlx::query_as(
        "SELECT dispatchedcommitsha,attempts FROM stackwebhookdeployqueue WHERE stackid=$1 ORDER BY queuedat,id",
    )
    .bind(stack)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn drain_webhooks(service: &StackService) {
    while service.process_webhooks().await.unwrap() > 0 {}
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn sha_less_delivery_during_a_branch_check_is_applied_once() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    branch.set_head(&a);
    service.queue_webhook(&stack, None, false).await.unwrap();
    drain_webhooks(&service).await;
    assert_eq!(installed_commit(&pool, stack.id).await, Some(a.clone()));
    let before = runtime.apply_calls.lock().unwrap().len();

    service.queue_webhook(&stack, None, false).await.unwrap();
    branch.pause_after_lookup.store(true, Ordering::SeqCst);
    let check = async {
        service.process_webhooks().await.unwrap();
    };
    let deliver = async {
        branch.looked_up.notified().await;
        branch.set_head(&b);
        service.queue_webhook(&stack, None, false).await.unwrap();
        branch.resume.notify_one();
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(check, deliver);
    })
    .await
    .unwrap();
    drain_webhooks(&service).await;

    assert_eq!(installed_commit(&pool, stack.id).await, Some(b.clone()));
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 1);
    assert_eq!(branch.materialized.lock().unwrap().last(), Some(&Some(b)));
    assert!(queued_webhooks(&pool, stack.id).await.is_empty());
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn sha_less_lookup_cannot_replace_a_newer_manual_apply() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    branch.set_head(&a);
    service.queue_webhook(&stack, None, false).await.unwrap();
    drain_webhooks(&service).await;
    let before = runtime.apply_calls.lock().unwrap().len();

    branch.set_head(&b);
    service.queue_webhook(&stack, None, false).await.unwrap();
    branch.pause_after_lookup.store(true, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(service.process_webhooks(), async {
            branch.looked_up.notified().await;
            branch.set_head(&c);
            let mut progress = service
                .apply(
                    actor,
                    true,
                    citadel_stacks::ApplyStack {
                        id: stack.id,
                        recreate: None,
                    },
                )
                .await
                .unwrap();
            while progress.recv().await.is_some() {}
            assert_eq!(installed_commit(&pool, stack.id).await.as_ref(), Some(&c));
            branch.resume.notify_one();
        })
        .0
        .unwrap();
    })
    .await
    .unwrap();
    drain_webhooks(&service).await;
    assert_eq!(installed_commit(&pool, stack.id).await, Some(c));
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 1);
    assert!(!branch.materialized.lock().unwrap().contains(&Some(b)));
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn sha_less_lookup_makes_progress_with_deliveries_and_skips_offline_platforms() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let a = "a".repeat(40);
    branch.set_head(&a);
    service.queue_webhook(&stack, None, false).await.unwrap();
    drain_webhooks(&service).await;
    let before = runtime.apply_calls.lock().unwrap().len();
    let syncs = branch.syncs.load(Ordering::SeqCst);
    let b = "b".repeat(40);
    branch.set_head(&b);
    service.queue_webhook(&stack, None, false).await.unwrap();
    let platform: Uuid = sqlx::query_scalar("SELECT platformid FROM stackreleases WHERE id=$1")
        .bind(stack.current_stack_release_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        assert_eq!(service.process_webhooks().await.unwrap(), 0);
    }
    assert_eq!(branch.syncs.load(Ordering::SeqCst), syncs);
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before);
    sqlx::query("UPDATE platforms SET status='Online' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();

    for _ in 0..3 {
        branch.pause_after_lookup.store(true, Ordering::SeqCst);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let (worked, ()) = tokio::join!(service.process_webhooks(), async {
                branch.looked_up.notified().await;
                let latest = repository
                    .get_authorized(actor, true, stack.id)
                    .await
                    .unwrap();
                service.queue_webhook(&latest, None, false).await.unwrap();
                branch.resume.notify_one();
            });
            assert_eq!(worked.unwrap(), 1);
        })
        .await
        .unwrap();
        assert_eq!(installed_commit(&pool, stack.id).await.as_ref(), Some(&b));
        assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 1);
        assert_eq!(queued_webhooks(&pool, stack.id).await.len(), 1);
    }
    drain_webhooks(&service).await;
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 1);

    let latest = repository
        .get_authorized(actor, true, stack.id)
        .await
        .unwrap();
    service.queue_webhook(&latest, None, false).await.unwrap();
    let before_disabled = branch.syncs.load(Ordering::SeqCst);
    let release = latest.current_stack_release_id;
    sqlx::query(
        "UPDATE stackreleases SET spec=jsonb_set(spec,'{Webhook,Enabled}','false') WHERE id=$1",
    )
    .bind(release)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(service.process_webhooks().await.unwrap(), 1);
    assert_eq!(branch.syncs.load(Ordering::SeqCst), before_disabled);
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 1);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn explicit_branch_reset_survives_an_active_branch_lookup() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    branch.set_head(&a);
    service.queue_webhook(&stack, None, false).await.unwrap();
    drain_webhooks(&service).await;
    let before = runtime.apply_calls.lock().unwrap().len();

    branch.set_head(&b);
    service.queue_webhook(&stack, None, false).await.unwrap();
    branch.pause_after_lookup.store(true, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (processed, ()) = tokio::join!(service.process_webhooks(), async {
            branch.looked_up.notified().await;
            branch.set_head(&a);
            assert!(matches!(
                service
                    .queue_webhook(&stack, Some(&a), false)
                    .await
                    .unwrap(),
                citadel_stacks::StackWebhookOutcome::Queued
            ));
            branch.resume.notify_one();
        });
        processed.unwrap();
    })
    .await
    .unwrap();
    drain_webhooks(&service).await;
    assert_eq!(installed_commit(&pool, stack.id).await, Some(a.clone()));
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 2);

    // A delayed A after B has queued must check the branch again, just like a reset.
    let latest = repository
        .get_authorized(actor, true, stack.id)
        .await
        .unwrap()
        .resource;
    service.queue_webhook(&latest, None, false).await.unwrap();
    branch.pause_after_lookup.store(true, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (processed, ()) = tokio::join!(service.process_webhooks(), async {
            branch.looked_up.notified().await;
            branch.set_head(&b);
            service
                .queue_webhook(&latest, Some(&b), false)
                .await
                .unwrap();
            service
                .queue_webhook(&latest, Some(&a), false)
                .await
                .unwrap();
            branch.resume.notify_one();
        });
        processed.unwrap();
    })
    .await
    .unwrap();
    drain_webhooks(&service).await;
    assert_eq!(installed_commit(&pool, stack.id).await, Some(b.clone()));
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 3);

    let latest = repository
        .get_authorized(actor, true, stack.id)
        .await
        .unwrap()
        .resource;
    let c = "c".repeat(40);
    branch.set_head(&c);
    branch.unrelated_changes.store(true, Ordering::SeqCst);
    sqlx::query("UPDATE stackreleases SET status='Stopped' WHERE id=$1")
        .bind(latest.current_stack_release_id)
        .execute(&pool)
        .await
        .unwrap();
    service
        .queue_webhook(&latest, Some(&c), true)
        .await
        .unwrap();
    drain_webhooks(&service).await;
    assert_eq!(installed_commit(&pool, stack.id).await, Some(b));
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 3);
    branch.unrelated_changes.store(false, Ordering::SeqCst);
    let syncs = branch.syncs.load(Ordering::SeqCst);
    service
        .queue_webhook(&latest, Some(&c), true)
        .await
        .unwrap();
    drain_webhooks(&service).await;
    assert_eq!(branch.syncs.load(Ordering::SeqCst), syncs + 1);
    assert_eq!(installed_commit(&pool, stack.id).await, Some(c));
    let latest = repository
        .get_authorized(actor, true, stack.id)
        .await
        .unwrap()
        .resource;
    let d = "d".repeat(40);
    let before = runtime.apply_calls.lock().unwrap().len();
    service
        .queue_webhook(&latest, Some(&d), true)
        .await
        .unwrap();
    branch.pause_after_lookup.store(true, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (processed, ()) = tokio::join!(service.process_webhooks(), async {
            branch.looked_up.notified().await;
            branch.set_head(&d);
            service
                .queue_webhook(&latest, Some(&d), true)
                .await
                .unwrap();
            branch.resume.notify_one();
        });
        processed.unwrap();
    })
    .await
    .unwrap();
    drain_webhooks(&service).await;
    assert_eq!(installed_commit(&pool, stack.id).await, Some(d));
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 1);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn changed_path_receipt_survives_an_unrecorded_materialized_revision() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let b = "b".repeat(40);
    branch.set_head(&"a".repeat(40));
    branch.pause_after_selection.store(true, Ordering::SeqCst);
    service
        .queue_webhook(&stack, Some(&b), false)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (processed, ()) = tokio::join!(service.process_webhooks(), async {
            branch.looked_up.notified().await;
            branch.set_head(&b);
            service
                .queue_webhook(&stack, Some(&b), false)
                .await
                .unwrap();
            branch.resume.notify_one();
        });
        processed.unwrap();
    })
    .await
    .unwrap();
    drain_webhooks(&service).await;
    assert_eq!(installed_commit(&pool, stack.id).await, Some(b));
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 2);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn offline_webhook_jobs_do_not_fill_the_ready_batch() {
    let (pool, repository, _, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    for _ in 0..10 {
        let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
        service.queue_webhook(&stack, None, false).await.unwrap();
        sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
            .bind(stack.platform_id.unwrap())
            .execute(&pool)
            .await
            .unwrap();
    }
    let online = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    service.queue_webhook(&online, None, false).await.unwrap();
    assert_eq!(service.process_webhooks().await.unwrap(), 1);
    assert_eq!(branch.syncs.load(Ordering::SeqCst), 1);
    assert!(installed_commit(&pool, online.id).await.is_some());
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn conflicting_project_receipts_leave_room_for_other_stacks() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    for _ in 0..10 {
        let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
        let platform = stack.platform_id.unwrap();
        let owner = repository
            .create(
                actor,
                true,
                &citadel_stacks::CreateStack {
                    name: format!("owner-{}", stack.id),
                    platform_id: platform,
                    description: None,
                    stack_source: citadel_stacks::StackSource::Git,
                    spec: stack.spec.clone().unwrap(),
                    drift_policy: None,
                    tag_ids: vec![],
                    duplicate_source: None,
                },
            )
            .await
            .unwrap();
        sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,createdat) VALUES($1,$2,$3,now())")
            .bind(owner.id).bind(platform).bind(citadel_stacks::normalize_project_name(&stack.name, stack.id))
            .execute(&pool).await.unwrap();
        service
            .queue_webhook(&stack, Some(&"c".repeat(40)), false)
            .await
            .unwrap();
    }
    let eligible = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    service.queue_webhook(&eligible, None, false).await.unwrap();
    assert_eq!(service.process_webhooks().await.unwrap(), 10);
    assert!(runtime.apply_calls.lock().unwrap().is_empty());
    assert_eq!(service.process_webhooks().await.unwrap(), 1);
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 1);
    assert_eq!(
        installed_commit(&pool, eligible.id).await,
        Some("c".repeat(40))
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn failed_branch_lookup_defers_without_restarting_a_stopped_stack() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    branch.set_head(&a);
    service.queue_webhook(&stack, None, false).await.unwrap();
    drain_webhooks(&service).await;
    service
        .change_state(actor, true, &[stack.id], citadel_stacks::StackAction::Stop)
        .await
        .unwrap();
    let status = || async {
        repository
            .get_authorized(actor, true, stack.id)
            .await
            .unwrap()
            .status
    };
    let make_ready = || async {
        sqlx::query("UPDATE stackwebhookdeployqueue SET availableat=now() WHERE stackid=$1")
            .bind(stack.id)
            .execute(&pool)
            .await
            .unwrap();
    };
    let before = runtime.apply_calls.lock().unwrap().len();

    service.queue_webhook(&stack, None, false).await.unwrap();
    branch.lookup_failures.store(1, Ordering::SeqCst);
    assert_eq!(service.process_webhooks().await.unwrap(), 1);
    assert_eq!(queued_webhooks(&pool, stack.id).await, vec![(None, 1)]);
    assert_eq!(service.process_webhooks().await.unwrap(), 0);
    make_ready().await;
    drain_webhooks(&service).await;
    assert!(queued_webhooks(&pool, stack.id).await.is_empty());
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before);
    assert_eq!(status().await, StackReleaseStatus::Stopped);

    service.queue_webhook(&stack, None, false).await.unwrap();
    branch.lookup_failures.store(3, Ordering::SeqCst);
    for attempt in 1..=3 {
        if attempt > 1 {
            service.queue_webhook(&stack, None, false).await.unwrap();
            assert_eq!(
                service.process_webhooks().await.unwrap(),
                0,
                "a duplicate must preserve the backoff"
            );
        }
        make_ready().await;
        branch.pause_after_lookup.store(true, Ordering::SeqCst);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let (worked, ()) = tokio::join!(service.process_webhooks(), async {
                branch.looked_up.notified().await;
                service.queue_webhook(&stack, None, false).await.unwrap();
                branch.resume.notify_one();
            });
            assert_eq!(worked.unwrap(), 1);
        })
        .await
        .unwrap();
        let expected = if attempt < 3 {
            vec![(None, attempt)]
        } else {
            vec![]
        };
        assert_eq!(queued_webhooks(&pool, stack.id).await, expected);
    }
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before);
    assert_eq!(status().await, StackReleaseStatus::Stopped);

    service.queue_webhook(&stack, Some(&b), true).await.unwrap();
    branch.lookup_failures.store(1, Ordering::SeqCst);
    assert_eq!(service.process_webhooks().await.unwrap(), 1);
    let pending = || async {
        sqlx::query_as::<_, (Uuid, i32, chrono::DateTime<chrono::Utc>)>(
            "SELECT id,attempts,availableat FROM stackwebhookdeployqueue WHERE stackid=$1 AND status='Queued'")
            .bind(stack.id).fetch_one(&pool).await.unwrap()
    };
    let deferred = pending().await;
    assert_eq!(deferred.1, 1);
    service.queue_webhook(&stack, Some(&b), true).await.unwrap();
    assert_eq!(pending().await, deferred);
    assert_eq!(service.process_webhooks().await.unwrap(), 0);
    service
        .queue_webhook(&stack, Some(&"c".repeat(40)), true)
        .await
        .unwrap();
    let replaced = pending().await;
    assert_ne!(replaced.0, deferred.0);
    assert_eq!(replaced.1, 0);
    branch.set_head(&b);
    make_ready().await;
    drain_webhooks(&service).await;
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), before + 1);
    assert_eq!(installed_commit(&pool, stack.id).await, Some(b));
    assert_eq!(status().await, StackReleaseStatus::Healthy);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn sha_less_webhook_applies_the_checked_revision_with_one_sync() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let b = "b".repeat(40);
    branch.set_head(&b);
    service.queue_webhook(&stack, None, false).await.unwrap();
    drain_webhooks(&service).await;
    assert_eq!(branch.syncs.load(Ordering::SeqCst), 1);
    assert_eq!(*branch.materialized.lock().unwrap(), vec![Some(b.clone())]);
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), 1);
    assert_eq!(installed_commit(&pool, stack.id).await, Some(b));
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn redundant_settlement_and_explicit_delivery_share_lock_order() {
    let (pool, repository, _runtime, service, actor, git) = webhook_worker_fixture().await;
    let branch = Arc::new(super::updates::GitSource::default());
    let service = service.with_source_materializer(branch.clone());
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    branch.set_head(&a);
    service.queue_webhook(&stack, None, false).await.unwrap();
    drain_webhooks(&service).await;
    let stack = repository
        .get_authorized(actor, true, stack.id)
        .await
        .unwrap();
    repository
        .enqueue_webhook(&stack, None, false)
        .await
        .unwrap();
    let job: Uuid = sqlx::query_scalar("SELECT id FROM stackwebhookdeployqueue WHERE stackid=$1")
        .bind(stack.id)
        .fetch_one(&pool)
        .await
        .unwrap();

    let version = repository.reserve_webhook(job).await.unwrap().unwrap();

    let waiting = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock'",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let wait_for = |blocked: i64| async move {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while waiting().await < blocked {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    };
    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM stackwebhookdeployqueue WHERE id=$1 FOR UPDATE")
        .bind(job)
        .execute(&mut *holder)
        .await
        .unwrap();
    let settle = tokio::spawn({
        let repository = repository.clone();
        let a = a.clone();
        async move { repository.settle_redundant_webhook(job, &a, version).await }
    });
    wait_for(1).await;
    let enqueue = tokio::spawn({
        let repository = repository.clone();
        let stack = stack.clone();
        let b = b.clone();
        async move { repository.enqueue_webhook(&stack, Some(&b), false).await }
    });
    wait_for(2).await;
    holder.commit().await.unwrap();
    let (settled, queued) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        (settle.await.unwrap(), enqueue.await.unwrap())
    })
    .await
    .unwrap();
    assert!(settled.unwrap());
    assert!(matches!(
        queued.unwrap(),
        citadel_stacks::StackWebhookOutcome::Queued
    ));
    assert_eq!(
        queued_webhooks(&pool, stack.id).await,
        vec![(Some(b.clone()), 0)]
    );
    branch.set_head(&b);
    drain_webhooks(&service).await;
    assert_eq!(installed_commit(&pool, stack.id).await, Some(b));
    assert!(queued_webhooks(&pool, stack.id).await.is_empty());
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn webhook_worker_does_not_readmit_unconfirmed_compose_or_swarm_apply() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let commit = "a".repeat(40);
    for (kind, expected) in [
        ("Docker", StackReleaseStatus::Failed),
        ("DockerSwarm", StackReleaseStatus::Unknown),
    ] {
        for dispatched in [None, Some(commit.as_str())] {
            let stack = create_webhook_stack(&pool, &repository, actor, git, kind).await;
            repository
                .enqueue_webhook(&stack, dispatched, false)
                .await
                .unwrap();
            let job = repository
                .ready_webhooks(10)
                .await
                .unwrap()
                .into_iter()
                .find(|job| job.stack_id == stack.id)
                .unwrap();
            let mut claim = repository
                .claim_apply(actor, true, stack.id, None, Some(job.id))
                .await
                .unwrap();
            let source = citadel_stacks::StackReleaseSource::from_storage_value(json!({
                "SourceType":"Git",
                "GitRepositoryId":git,
                "Branch":"main",
                "ResolvedCommitSha":commit,
            }))
            .unwrap();
            repository
                .record_apply_source(&mut claim, &source)
                .await
                .unwrap();
            let previous = runtime.observation_calls.load(Ordering::Relaxed);
            service
                .reconcile_stale_operations(std::time::Duration::ZERO, 10)
                .await
                .unwrap();

            assert_eq!(
                runtime.observation_calls.load(Ordering::Relaxed),
                previous + 1
            );
            sqlx::query("UPDATE stackwebhookdeployqueue SET availableat=now() WHERE id=$1")
                .bind(job.id)
                .execute(&pool)
                .await
                .unwrap();
            assert_eq!(service.process_webhooks().await.unwrap(), 0);
            let current = repository
                .get_authorized(actor, true, stack.id)
                .await
                .unwrap();
            assert_eq!(current.status, expected);
            assert!(runtime.apply_calls.lock().unwrap().is_empty());
        }
    }
}
