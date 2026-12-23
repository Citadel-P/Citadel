use citadel_adapters::persistence::postgres::stacks::PostgresStackRepository;
use citadel_database::MigrationRunner;
use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_primitives::ActorId;
use citadel_stacks::*;
use serde_json::json;
use uuid::Uuid;

// Ports StackWebhookDeployQueueRepositoryTests and StackWebhookDeployJobTests:
// coalescing, atomic claim, configuration fencing, bounded retries and recovery.
#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn stack_webhook_queue_is_fenced_atomic_bounded_and_settled_with_apply() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let store = PostgresStackRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    ));
    let platform = Uuid::now_v7();
    let repository = Uuid::now_v7();
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',0,0,0,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform).bind(platform.to_string()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/repository.git','Idle')")
        .bind(repository).bind(actor.value()).bind(repository.to_string()).execute(&pool).await.unwrap();
    let input = citadel_stacks::CreateStack {
        name: format!("webhook-{platform}"), platform_id: platform,
        stack_source: citadel_stacks::StackSource::Git,
        spec: serde_json::from_value(json!({
        "$type":"Git","gitRepoId":repository,"branch":"main","composePaths":["compose.yml"],"updateBehavior":"StackAutoDeploy",
        "webhook":{"enabled":true,"provider":"Generic","authScheme":"BearerToken","secret":"disposable-stack-webhook-secret"}
    })).unwrap(),
        description: None, drift_policy: None, tag_ids: vec![], duplicate_source: None,
    };
    let stack = store.create(actor, true, &input).await.unwrap();
    let commit = "a".repeat(40);
    let mut listener = sqlx::postgres::PgListener::connect(&url).await.unwrap();
    listener
        .listen(citadel_runtime::RuntimeSignal::StackWebhooks.channel())
        .await
        .unwrap();
    store
        .enqueue_webhook(&stack, Some(&commit), false)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.ready_webhooks(10).await.unwrap().len(),
        1,
        "the wakeup must expose committed queue work"
    );
    store
        .enqueue_webhook(&stack, Some(&commit.to_uppercase()), false)
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), listener.recv())
            .await
            .is_err(),
        "duplicate queued work must not wake the worker"
    );
    let jobs = store.ready_webhooks(10).await.unwrap();
    assert_eq!(jobs.len(), 1);
    // Rollback can leave a receipt for a different release with the same spec.
    // Such a receipt cannot satisfy a new delivery for the current release.
    sqlx::query("UPDATE stackwebhookdeployqueue SET expectedstackreleaseid=$2 WHERE id=$1")
        .bind(jobs[0].id)
        .bind(Uuid::now_v7())
        .execute(&pool)
        .await
        .unwrap();
    store
        .enqueue_webhook(&stack, Some(&commit), false)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv())
        .await
        .unwrap()
        .unwrap();
    let replaced = jobs[0].id;
    let jobs = store.ready_webhooks(10).await.unwrap();
    assert_eq!(jobs.len(), 1);
    let id = jobs[0].id;
    assert_ne!(id, replaced);
    // A configuration edit after reception must prevent execution at the claim boundary.
    let stored: serde_json::Value =
        sqlx::query_scalar("SELECT spec FROM stackreleases WHERE id=$1")
            .bind(stack.current_stack_release_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        !stored
            .to_string()
            .contains("disposable-stack-webhook-secret")
    );
    let mut changed = stored.clone();
    changed["Branch"] = json!("other");
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(stack.current_stack_release_id)
        .bind(changed)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store
            .claim_apply(actor, true, stack.id, None, Some(id))
            .await,
        Err(StackError::NotFound)
    ));
    assert!(
        store
            .enqueue_webhook(&stack, Some(&commit), false)
            .await
            .is_err()
    );
    let state: String = sqlx::query_scalar("SELECT controlstate FROM stacks WHERE id=$1")
        .bind(stack.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(state, "Idle");
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(stack.current_stack_release_id)
        .bind(stored)
        .execute(&pool)
        .await
        .unwrap();
    // Claim and mark Processing are one transaction; competing consumers cannot dispatch twice.
    let (a, b) = tokio::join!(
        store.claim_apply(actor, true, stack.id, None, Some(id)),
        store.claim_apply(actor, true, stack.id, None, Some(id))
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let claim = a.or(b).unwrap();
    store
        .record_webhook_revision(id, &claim, &commit)
        .await
        .unwrap();
    store
        .enqueue_webhook(&stack, Some(&commit.to_uppercase()), false)
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), listener.recv())
            .await
            .is_err(),
        "duplicate processing work must not wake the worker"
    );
    store
        .fail_apply(actor, &claim, "connection lost", true)
        .await
        .unwrap();
    assert!(
        store.ready_webhooks(10).await.unwrap().is_empty(),
        "unknown outcomes are reconciled, never retried blindly"
    );
    let recovery = store
        .stale_apply_claims(i64::MAX, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|(_, c)| c.stack_id == stack.id)
        .unwrap()
        .1;
    store
        .fail_apply(actor, &recovery, "rollout failed", false)
        .await
        .unwrap();
    let row: (String, i32) =
        sqlx::query_as("SELECT status,attempts FROM stackwebhookdeployqueue WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(row, ("Queued".into(), 1));
    assert!(
        store.ready_webhooks(10).await.unwrap().is_empty(),
        "retry has a backoff"
    );
    for attempt in 2..=3 {
        sqlx::query("UPDATE stackwebhookdeployqueue SET availableat=now() WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let claim = store
            .claim_apply(actor, true, stack.id, None, Some(id))
            .await
            .unwrap();
        store
            .fail_apply(actor, &claim, "rollout failed", false)
            .await
            .unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM stackwebhookdeployqueue WHERE id=$1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, if attempt == 3 { 0 } else { 1 });
    }
    // The existing Stack failure activity remains the durable failure explanation.
    let activities: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND status='Failure'",
    )
    .bind(stack.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(activities >= 3);
    let claim = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let stack = store.get_authorized(actor, true, stack.id).await.unwrap();
    // This notification arrives before the Apply commits, so the worker must
    // check the evidence again when it claims the already queued notification.
    store
        .enqueue_webhook(&stack, Some(&commit), false)
        .await
        .unwrap();
    let source = StackReleaseSource::from_storage_value(json!({
        "SourceType":"Git",
        "GitRepositoryId":repository,
        "Branch":"main",
        "ResolvedCommitSha":commit,
    }))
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
            Some(&source),
            None,
        )
        .await
        .unwrap();
    let duplicate = store.ready_webhooks(10).await.unwrap().remove(0);
    assert!(matches!(
        store
            .claim_apply(actor, true, stack.id, None, Some(duplicate.id))
            .await,
        Err(StackError::NotFound)
    ));
    store.discard_webhook(duplicate.id).await.unwrap();
    for status in [StackReleaseStatus::Healthy, StackReleaseStatus::Stopped] {
        if status == StackReleaseStatus::Stopped {
            let state = store
                .claim_state(actor, true, &[stack.id], StackAction::Stop)
                .await
                .unwrap()
                .remove(0);
            store
                .complete_state(
                    actor,
                    &state,
                    status,
                    &[],
                    citadel_stacks::StackStateOutcome::Completed,
                )
                .await
                .unwrap();
        }
        let current = store.get_authorized(actor, true, stack.id).await.unwrap();
        assert_eq!(current.status, status);
        assert_eq!(
            store
                .enqueue_webhook(&current, Some(&commit), false)
                .await
                .unwrap(),
            StackWebhookOutcome::AlreadyApplied,
        );
        assert!(store.ready_webhooks(10).await.unwrap().is_empty());
    }
    // A later failure can record a new source. It must not
    // erase the commit that a full Apply actually installed.
    let failed_commit = "b".repeat(40);
    let current = store.get_authorized(actor, true, stack.id).await.unwrap();
    store
        .enqueue_webhook(&current, Some(&failed_commit), false)
        .await
        .unwrap();
    let new_job = store.ready_webhooks(10).await.unwrap().remove(0);
    let mut claim = store
        .claim_apply(actor, true, stack.id, None, Some(new_job.id))
        .await
        .unwrap();
    let mut attempted_source = source.clone();
    attempted_source.resolved_commit_sha = failed_commit;
    store
        .record_apply_source(&mut claim, &attempted_source)
        .await
        .unwrap();
    store
        .fail_apply(actor, &claim, "rollout failed", false)
        .await
        .unwrap();
    let history = store.releases(actor, true, stack.id).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].source.as_ref().unwrap().resolved_commit_sha,
        commit
    );
    assert_ne!(history[0].id, claim.release_id);
    let current = store.get_authorized(actor, true, stack.id).await.unwrap();
    store
        .enqueue_webhook(&current, Some(&commit.to_uppercase()), false)
        .await
        .unwrap();
    let waiting: Uuid = sqlx::query_scalar(
        "SELECT id FROM stackwebhookdeployqueue WHERE stackid=$1 AND status='Queued'",
    )
    .bind(stack.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        waiting, new_job.id,
        "a delayed duplicate must preserve the newer retry"
    );
    store.discard_webhook(new_job.id).await.unwrap();
    assert_eq!(
        store
            .enqueue_webhook(&current, Some(&commit), false)
            .await
            .unwrap(),
        StackWebhookOutcome::Queued
    );
    let repair = store.ready_webhooks(10).await.unwrap().remove(0);
    let admitted = store
        .claim_apply(actor, true, stack.id, None, Some(repair.id))
        .await
        .unwrap();
    store
        .complete_apply(
            actor,
            &admitted,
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
    // A push back to A while another Apply is installing B is decided after B settles.
    let installing = store
        .claim_apply(actor, true, stack.id, None, None)
        .await
        .unwrap();
    let current = store.get_authorized(actor, true, stack.id).await.unwrap();
    store
        .enqueue_webhook(&current, Some(&commit), false)
        .await
        .unwrap();
    store
        .complete_apply(
            actor,
            &installing,
            &StackRuntimeResult {
                status: StackReleaseStatus::Healthy,
                messages: vec![],
            },
            &[],
            Some(&attempted_source),
            None,
        )
        .await
        .unwrap();
    // First exercise the queued SHA-bearing delivery above. Generic deliveries below
    // have no requested SHA; only the revision observed by that attempt is evidence.
    for (first, resolved, manual_source, should_retry) in [
        (true, None, &source, false),
        (false, Some(&attempted_source), &source, true),
        (false, Some(&attempted_source), &attempted_source, false),
        (false, None, &attempted_source, true),
    ] {
        if !first {
            let current = store.get_authorized(actor, true, stack.id).await.unwrap();
            store.enqueue_webhook(&current, None, false).await.unwrap();
        }
        let rollback = store.ready_webhooks(10).await.unwrap().remove(0);
        let webhook = store
            .claim_apply(actor, true, stack.id, None, Some(rollback.id))
            .await
            .unwrap();
        if let Some(resolved) = resolved {
            store
                .record_webhook_revision(rollback.id, &webhook, &resolved.resolved_commit_sha)
                .await
                .unwrap();
        }
        store
            .fail_apply(actor, &webhook, "rollout failed", false)
            .await
            .unwrap();
        let manual = store
            .claim_apply(actor, true, stack.id, None, None)
            .await
            .unwrap();
        store
            .complete_apply(
                actor,
                &manual,
                &StackRuntimeResult {
                    status: StackReleaseStatus::Healthy,
                    messages: vec![],
                },
                &[],
                Some(manual_source),
                None,
            )
            .await
            .unwrap();
        let stopped = store
            .claim_state(actor, true, &[stack.id], StackAction::Stop)
            .await
            .unwrap()
            .remove(0);
        store
            .complete_state(
                actor,
                &stopped,
                StackReleaseStatus::Stopped,
                &[],
                StackStateOutcome::Completed,
            )
            .await
            .unwrap();
        sqlx::query("UPDATE stackwebhookdeployqueue SET availableat=now() WHERE id=$1")
            .bind(rollback.id)
            .execute(&pool)
            .await
            .unwrap();
        let remaining = store.ready_webhooks(10).await.unwrap();
        if should_retry {
            assert_eq!(remaining.len(), 1);
            assert_eq!(remaining[0].id, rollback.id);
            store.discard_webhook(rollback.id).await.unwrap();
        } else {
            assert!(
                remaining.is_empty(),
                "a superseded retry must leave the Stack stopped"
            );
        }
        assert_eq!(
            store
                .get_authorized(actor, true, stack.id)
                .await
                .unwrap()
                .status,
            StackReleaseStatus::Stopped
        );
    }
    pool.close().await;
}
