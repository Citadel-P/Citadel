use super::*;
use citadel_stacks::{GitCheckInputs, StackError};

async fn candidate(store: &PostgresStackRepository, id: Uuid) -> Option<GitCheckInputs> {
    store
        .update_check_candidates(Uuid::nil(), false, 100, None)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.id == id)
        .and_then(|row| match row.work {
            citadel_stacks::StackCheckWork::CompareGit(inputs) => Some(inputs),
            _ => None,
        })
}

pub(super) async fn verify(
    pool: &sqlx::PgPool,
    store: &PostgresStackRepository,
    scanner: &StackUpdateRuntime,
    git: &GitRepositoryExecutionService,
    actor: ActorId,
    id: Uuid,
) {
    let stack = store.get_authorized(actor, true, id).await.unwrap();
    let Some(StackSpec::Git {
        git_repo_id,
        branch,
        ..
    }) = &stack.spec
    else {
        panic!("expected Git fixture")
    };
    let cancel = CancellationToken::new();
    let initial = candidate(store, id).await.unwrap();
    let reference: Uuid = sqlx::query_scalar(
        "SELECT id FROM gitrepositoryrefs WHERE gitrepositoryid=$1 AND branch=$2",
    )
    .bind(git_repo_id)
    .bind(branch)
    .fetch_one(pool)
    .await
    .unwrap();
    for (scope, expected) in [(reference, true), (Uuid::now_v7(), false)] {
        let scoped = store
            .update_check_candidates(Uuid::nil(), false, 100, Some(scope))
            .await
            .unwrap();
        assert_eq!(scoped.iter().any(|candidate| candidate.id == id), expected);
    }
    let result = scanner.scan_cached(&stack, &cancel).await.unwrap();
    let StackUpdateState::Git {
        recreate_stack_on_new_commit_state,
        ..
    } = &result.state
    else {
        panic!("expected Git observation")
    };
    assert!(
        recreate_stack_on_new_commit_state
            .remote_commit_sha
            .is_none()
    );
    store
        .save_update_check(actor, true, &stack, &result, Some(initial))
        .await
        .unwrap();
    for _ in 0..2 {
        git.request_sync(actor, *git_repo_id, Some(branch))
            .await
            .unwrap();
        assert!(git.process_one(&cancel).await.unwrap());
        assert!(candidate(store, id).await.is_none());
    }

    // A ref can fail and recover at the same SHA while a check is in flight.
    let stack = store.get_authorized(actor, true, id).await.unwrap();
    sqlx::query(
        "UPDATE gitrepositoryrefs SET status='Degraded' WHERE gitrepositoryid=$1 AND branch=$2",
    )
    .bind(git_repo_id)
    .bind(branch)
    .execute(pool)
    .await
    .unwrap();
    assert!(candidate(store, id).await.is_none());
    git.request_sync(actor, *git_repo_id, Some(branch))
        .await
        .unwrap();
    assert!(git.process_one(&cancel).await.unwrap());
    let recovered = candidate(store, id).await.unwrap();
    assert!(matches!(
        store
            .save_update_check(actor, true, &stack, &result, Some(initial))
            .await,
        Err(StackError::Conflict(_))
    ));
    let result = scanner.scan_cached(&stack, &cancel).await.unwrap();
    store
        .save_update_check(actor, true, &stack, &result, Some(recovered))
        .await
        .unwrap();
    assert!(candidate(store, id).await.is_none());

    // The earlier commit now affects the configured paths on this same release.
    let stack = store.get_authorized(actor, true, id).await.unwrap();
    let spec = stack.spec.as_ref().unwrap().to_storage_value().unwrap();
    sqlx::query("UPDATE stackreleases SET spec=jsonb_set(spec,'{WatchPaths}','[\"config/**\"]') WHERE id=$1")
        .bind(stack.current_stack_release_id).execute(pool).await.unwrap();
    let edited = candidate(store, id).await.unwrap();
    assert!(matches!(
        store
            .save_update_check(actor, true, &stack, &result, Some(recovered))
            .await,
        Err(StackError::Conflict(_))
    ));
    let stack = store.get_authorized(actor, true, id).await.unwrap();
    let result = scanner.scan_cached(&stack, &cancel).await.unwrap();
    let StackUpdateState::Git {
        recreate_stack_on_new_commit_state,
        ..
    } = &result.state
    else {
        panic!("expected Git observation")
    };
    assert!(
        recreate_stack_on_new_commit_state
            .remote_commit_sha
            .is_some()
    );
    store
        .save_update_check(actor, true, &stack, &result, Some(edited))
        .await
        .unwrap();
    assert!(candidate(store, id).await.is_none());
    let version = stack.row_version + 1;
    for _ in 0..2 {
        git.request_sync(actor, *git_repo_id, Some(branch))
            .await
            .unwrap();
        assert!(git.process_one(&cancel).await.unwrap());
        assert!(
            candidate(store, id).await.is_none(),
            "unchanged pending observation needs no comparison"
        );
        let pending = store
            .update_check_candidates(Uuid::nil(), false, 100, Some(reference))
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
            .unwrap();
        assert!(
            matches!(pending.work, citadel_stacks::StackCheckWork::PendingGit(_, observed_version) if observed_version == version)
        );
        assert!(
            !store
                .claim_git_apply_retry(id, version, edited)
                .await
                .unwrap(),
            "Notify cannot claim an Apply"
        );
    }
    // Switching to automatic deployment changes the semantic inputs. A later
    // sync at the same SHA can admit one version-fenced retry using that result.
    sqlx::query("UPDATE stackreleases SET spec=jsonb_set(spec,'{UpdateBehavior}','\"StackAutoDeploy\"') WHERE id=$1")
        .bind(stack.current_stack_release_id).execute(pool).await.unwrap();
    assert!(
        store
            .pending_git_action(id, version, edited)
            .await
            .unwrap()
            .is_none(),
        "stale pending alert is discarded after an edit"
    );
    let auto = candidate(store, id).await.unwrap();
    let stack = store.get_authorized(actor, true, id).await.unwrap();
    let next = scanner.scan_cached(&stack, &cancel).await.unwrap();
    store
        .save_update_check(actor, true, &stack, &next, Some(auto))
        .await
        .unwrap();
    git.request_sync(actor, *git_repo_id, Some(branch))
        .await
        .unwrap();
    assert!(git.process_one(&cancel).await.unwrap());
    let version = stack.row_version + 1;
    assert!(
        !store
            .claim_git_apply_retry(id, version - 1, auto)
            .await
            .unwrap()
    );
    assert!(
        !store
            .claim_git_apply_retry(id, version, edited)
            .await
            .unwrap()
    );
    assert!(
        store
            .claim_git_apply_retry(id, version, auto)
            .await
            .unwrap()
    );
    assert!(
        !store
            .claim_git_apply_retry(id, version, auto)
            .await
            .unwrap()
    );
    assert!(
        !store
            .update_check_candidates(Uuid::nil(), false, 100, Some(reference))
            .await
            .unwrap()
            .iter()
            .any(|row| row.id == id)
    );
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(stack.current_stack_release_id)
        .bind(spec)
        .execute(pool)
        .await
        .unwrap();

    // Saving tracking changes must invalidate the observation even when
    // scheduled checks are disabled and the deployed SHA does not move.
    let mut stack = store.get_authorized(actor, true, id).await.unwrap();
    let applied = stack.source.as_ref().unwrap().resolved_commit_sha.clone();
    for (patch, pending_after_save, pending_after_check) in [
        (
            json!({"composeEnvFilesFromRepo":["config/app.conf"]}),
            false,
            Some(true),
        ),
        (json!({"updateBehavior":"Disabled"}), true, Some(true)),
        (json!({"watchPaths":["other/**"]}), false, Some(false)),
        (json!({"watchPaths":[]}), false, Some(true)),
        (json!({"commitSha":applied}), false, None),
    ] {
        let mut next = serde_json::to_value(&stack.spec).unwrap();
        next.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        let spec = serde_json::from_value(next).unwrap();
        let input = citadel_stacks::UpdateStack {
            name: None,
            platform_id: None,
            description: None,
            stack_source: None,
            spec: Some(patch),
            drift_policy: None,
            row_version: Some(stack.row_version),
        };
        stack = store
            .update(actor.into(), true, id, stack.row_version, &input, &spec)
            .await
            .unwrap();
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state: commit,
            ..
        } = &stack.stack_update_state
        else {
            unreachable!()
        };
        assert_eq!(commit.current_commit_sha, applied);
        assert_eq!(commit.remote_commit_sha.is_some(), pending_after_save);
        assert_eq!(
            commit.change == Some(StackGitChange::Configuration),
            pending_after_save
        );
        if let Some(expected) = pending_after_check {
            let result = scanner.scan_cached(&stack, &cancel).await.unwrap();
            let StackUpdateState::Git {
                recreate_stack_on_new_commit_state: checked,
                ..
            } = &result.state
            else {
                unreachable!()
            };
            assert_eq!(
                checked.change == Some(StackGitChange::Configuration),
                expected
            );
            store
                .save_update_check(actor, true, &stack, &result, None)
                .await
                .unwrap();
            stack = store.get_authorized(actor, true, id).await.unwrap();
        }
    }

    let pinned = store
        .list_authorized(
            actor,
            true,
            &citadel_stacks::StackFilter {
                catalog: true,
                resource_ids: Some(vec![id]),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(pinned.catalog_git.as_ref().unwrap().is_pinned);

    // Reproduce a comparison stored before pinning began clearing stale branch results.
    use citadel_adapters::persistence::postgres::dashboards::PostgresDashboardRepository;
    use citadel_dashboards::{
        AttentionTab, DashboardRepository, DashboardViewer, FleetFilter, FleetRead,
    };
    sqlx::query("UPDATE stacks SET stackupdatestate=jsonb_set(stackupdatestate::jsonb, '{RecreateStackOnNewCommitState,RemoteCommitSha}', '\"stale-head\"')::json WHERE id=$1")
        .bind(id).execute(pool).await.unwrap();
    let dashboard = PostgresDashboardRepository::new(pool.clone());
    let updates = || {
        dashboard.fleet(
            DashboardViewer {
                actor,
                administrator: true,
                read_only: false,
            },
            FleetFilter {
                read: FleetRead::Attention,
                kinds: vec!["Stack".into()],
                tags: vec![],
                state: None,
                search: None,
                tab: AttentionTab::Updates,
                offset: 0,
                limit: 10,
            },
        )
    };
    assert!(updates().await.unwrap().rows.iter().all(|row| row.id != id));
    sqlx::query("UPDATE stackreleases SET spec=spec-'CommitSha' WHERE id=$1")
        .bind(stack.current_stack_release_id)
        .execute(pool)
        .await
        .unwrap();
    assert!(updates().await.unwrap().rows.iter().any(|row| row.id == id));
}
