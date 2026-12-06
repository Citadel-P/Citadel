use super::*;
use citadel_runtime::DynamicTasks;
use citadel_server::tasks::stacks::TrackedStackTasks;
use citadel_stacks::StackRepository;

pub(super) async fn verify(pool: &sqlx::PgPool, actor: ActorId, platform: Uuid) {
    let repository = Arc::new(PostgresStackRepository::new(pool.clone()));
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
    service.delete(actor, true, &[stack.id]).await.unwrap();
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
    owner
        .drain(std::time::Duration::from_secs(5))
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
    let repository = Arc::new(PostgresStackRepository::new(pool.clone()));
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
async fn sha_less_webhook_retry_does_not_restart_a_manually_applied_and_stopped_stack() {
    let (pool, repository, runtime, service, actor, git) = webhook_worker_fixture().await;
    let stack = create_webhook_stack(&pool, &repository, actor, git, "Docker").await;
    service.queue_webhook(&stack, None).await.unwrap();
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
        *branch.0.lock().unwrap() = "a".repeat(40);
        let before = runtime.apply_calls.lock().unwrap().len();
        service.queue_webhook(&stack, None).await.unwrap();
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
            *branch.0.lock().unwrap() = "b".repeat(40);
            for _ in 0..2 {
                service.queue_webhook(&stack, None).await.unwrap();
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
    *branch.0.lock().unwrap() = "a".repeat(40);
    let before = runtime.apply_calls.lock().unwrap().len();
    service.queue_webhook(&stack, None).await.unwrap();
    runtime.hold_apply.store(1, Ordering::Relaxed);
    let apply = async {
        assert_eq!(service.process_webhooks().await.unwrap(), 1);
    };
    let deliver = async {
        while runtime.hold_apply.load(Ordering::Relaxed) != 0 {
            tokio::task::yield_now().await;
        }
        service.queue_webhook(&stack, None).await.unwrap();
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
                .enqueue_webhook(&stack, dispatched)
                .await
                .unwrap();
            let job = repository
                .ready_webhooks(10)
                .await
                .unwrap()
                .into_iter()
                .find(|job| job.stack_id == stack.id)
                .unwrap();
            let claim = repository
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
                .record_apply_source(&claim, &source)
                .await
                .unwrap();
            service
                .reconcile_stale_operations(std::time::Duration::ZERO, 10)
                .await
                .unwrap();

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
