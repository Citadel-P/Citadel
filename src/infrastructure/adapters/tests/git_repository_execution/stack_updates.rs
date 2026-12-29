#[path = "stack_git_inputs.rs"]
mod stack_git_inputs;
#[path = "../fixtures/workload_image_peer.rs"]
mod stack_images;
use citadel_adapters::connectors::routing::stacks::StackRuntimeRouter;
use citadel_adapters::connectors::routing::stacks::StackUpdateRuntime;
use citadel_adapters::persistence::postgres::stacks::PostgresStackRepository;
use citadel_docker::client::DockerClient;
use citadel_git::GitRepositoryExecutionService;
use citadel_primitives::ActorId;
use citadel_stacks::{
    StackGitChange, StackReleaseSource, StackRepository, StackSpec, StackUpdateScanner,
    StackUpdateState,
};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub async fn verify(
    pool: &sqlx::PgPool,
    git: Arc<GitRepositoryExecutionService>,
    actor: ActorId,
    repository: Uuid,
    applied: &str,
    remote: &str,
    checkout: &std::path::Path,
) {
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'http://localhost.docker','Local',0,0,0,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform).bind(format!("git-update-{platform}")).execute(pool).await.unwrap();
    let store = PostgresStackRepository::new(pool.clone());
    let input = citadel_stacks::CreateStack {
        name: format!("git-update-{platform}"), platform_id: platform,
        stack_source: citadel_stacks::StackSource::Git,
        spec: serde_json::from_value(json!({"$type":"Git","gitRepoId":repository,"branch":"main","composePaths":["compose.yaml"],"updateBehavior":"Notify"})).unwrap(),
        description: None, drift_policy: None, tag_ids: vec![], duplicate_source: None,
    };
    let source: StackReleaseSource = serde_json::from_value(json!({"sourceType":"Git","gitRepositoryId":repository,"branch":"main","resolvedCommitSha":applied,"composePaths":["compose.yaml"]})).unwrap();
    let stack = store.create(actor, true, &input).await.unwrap();
    sqlx::query("WITH applied AS (UPDATE stackreleases SET source=$2,status='Healthy' WHERE id=$1 RETURNING id,spec)
        UPDATE stacks SET lastappliedspec=applied.spec FROM applied WHERE currentstackreleaseid=applied.id")
        .bind(stack.current_stack_release_id)
        .bind(source.to_storage_value().unwrap())
        .execute(pool)
        .await
        .unwrap();
    let mut stack = store.get_authorized(actor, true, stack.id).await.unwrap();
    let catalog = store
        .list_authorized(
            actor,
            true,
            &citadel_stacks::StackFilter {
                catalog: true,
                resource_ids: Some(vec![stack.id]),
                limit: Some(2),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .pop()
        .unwrap();
    let git_summary = catalog.catalog_git.as_ref().unwrap();
    assert_eq!(git_summary.branch.as_deref(), Some("main"));
    assert!(git_summary.has_matching_applied_commit);
    assert!(!git_summary.is_pinned);
    assert!(
        catalog.spec.is_none() && catalog.source.is_none() && catalog.resource_bindings.is_none()
    );
    let scanner = StackUpdateRuntime::new(
        StackRuntimeRouter::new(
            pool.clone(),
            DockerClient::new("/no-docker-needed-for-git", Duration::from_secs(1)).unwrap(),
            None,
        ),
        git.clone(),
    );
    stack_git_inputs::verify(pool, &store, &scanner, &git, actor, stack.id).await;
    // The real Git diff contains config/app.conf. A watched directory alone
    // should not prompt a configuration redeploy until the file is a stack input.
    for (relevant, configuration) in [(false, false), (true, true), (true, false)] {
        let expected = relevant.then_some(if configuration {
            StackGitChange::Configuration
        } else {
            StackGitChange::Watched
        });
        if let Some(StackSpec::Git {
            watch_paths,
            compose_env_files_from_repo,
            ..
        }) = &mut stack.resource.spec
        {
            *compose_env_files_from_repo = if configuration {
                vec!["config/app.conf".into()]
            } else {
                vec![]
            };
            *watch_paths = if relevant {
                vec!["config/**".into()]
            } else {
                vec![]
            };
        }
        let token = CancellationToken::new();
        // Scheduled checks on multiple consumers of the same repository only
        // read its committed observation: no worker or remote fetch is needed.
        let observed = git.synchronized_ref(repository, "main").await.unwrap();
        for _ in 0..2 {
            let cached =
                tokio::time::timeout(Duration::from_secs(2), scanner.scan_cached(&stack, &token))
                    .await
                    .unwrap()
                    .unwrap();
            let StackUpdateState::Git {
                recreate_stack_on_new_commit_state: cached,
                ..
            } = cached.state
            else {
                panic!("Expected Git update state");
            };
            assert_eq!(
                cached.remote_commit_sha.as_deref(),
                relevant.then_some(remote)
            );
            assert_eq!(cached.change, expected);
            assert_eq!(cached.last_checked_at, observed.last_synced_at);
            assert!(
                !git.process_one(&token).await.unwrap(),
                "cached checks must not queue a sync"
            );
        }
        let check = scanner.scan(&stack, &token);
        let worker = async {
            while !git.process_one(&token).await.unwrap() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let (state, ()) = tokio::time::timeout(Duration::from_secs(15), async {
            tokio::join!(check, worker)
        })
        .await
        .unwrap();
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state: state,
            ..
        } = state.unwrap().state
        else {
            panic!("Expected Git update state")
        };
        assert_eq!(state.current_commit_sha, applied);
        assert_eq!(state.change, expected);
        assert_eq!(
            state.remote_commit_sha.as_deref(),
            relevant.then_some(remote)
        );
    }
    // Unavailable observations must not silently fetch or advertise stale commits.
    for status in ["Pending", "Syncing", "Degraded"] {
        sqlx::query(
            "UPDATE gitrepositoryrefs SET status=$2 WHERE gitrepositoryid=$1 AND branch='main'",
        )
        .bind(repository)
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
        assert!(
            scanner
                .scan_cached(&stack, &CancellationToken::new())
                .await
                .is_err()
        );
        let queued: bool =
            sqlx::query_scalar("SELECT controlstate='Queued' FROM gitrepositories WHERE id=$1")
                .bind(repository)
                .fetch_one(pool)
                .await
                .unwrap();
        assert!(!queued);
    }
    sqlx::query(
        "UPDATE gitrepositoryrefs SET status='Healthy' WHERE gitrepositoryid=$1 AND branch='main'",
    )
    .bind(repository)
    .execute(pool)
    .await
    .unwrap();
    // Keep the Git update visible but distinguish removed inputs from edits.
    super::git(checkout, &["mv", "compose.yaml", "renamed.yaml"]);
    super::git(checkout, &["rm", "config/app.conf"]);
    super::git(
        checkout,
        &["commit", "-m", "move compose and remove environment"],
    );
    git.request_sync(actor, repository, Some("main"))
        .await
        .unwrap();
    let token = CancellationToken::new();
    assert!(git.process_one(&token).await.unwrap());
    for (compose, env) in [
        ("compose.yaml", vec![]),
        ("renamed.yaml", vec!["config/app.conf".into()]),
    ] {
        let mut edited = stack.resource.clone();
        let Some(StackSpec::Git {
            compose_paths,
            compose_env_files_from_repo,
            watch_paths,
            ..
        }) = &mut edited.spec
        else {
            unreachable!()
        };
        *compose_paths = vec![compose.into()];
        *compose_env_files_from_repo = env;
        *watch_paths = vec![
            if compose == "compose.yaml" {
                "compose.yaml"
            } else {
                "config/**"
            }
            .into(),
        ];
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state: checked,
            ..
        } = scanner.scan_cached(&edited, &token).await.unwrap().state
        else {
            unreachable!()
        };
        assert_eq!(checked.change, Some(StackGitChange::MissingConfiguration));
        assert!(checked.remote_commit_sha.is_some());
    }

    #[cfg(unix)]
    {
        let Some(StackSpec::Git { watch_paths, .. }) = &mut stack.resource.spec else {
            unreachable!()
        };
        *watch_paths = vec!["compose.yaml".into()];
        // Compare each tree against the original deployed commit. Even links
        // outside the watch scope make an otherwise relevant update unusable.
        let check = async |message: &str, expected| {
            super::git(checkout, &["commit", "-m", message]);
            git.request_sync(actor, repository, Some("main"))
                .await
                .unwrap();
            assert!(git.process_one(&token).await.unwrap());
            let StackUpdateState::Git {
                recreate_stack_on_new_commit_state: checked,
                ..
            } = scanner.scan_cached(&stack, &token).await.unwrap().state
            else {
                unreachable!()
            };
            assert_eq!(checked.change, Some(expected), "{message}");
        };
        use StackGitChange::{Configuration, UnsupportedSource};
        std::os::unix::fs::symlink("renamed.yaml", checkout.join("compose.yaml")).unwrap();
        super::git(checkout, &["add", "compose.yaml"]);
        check("replace compose with symlink", UnsupportedSource).await;

        super::git(checkout, &["mv", "compose.yaml", "other"]);
        std::fs::write(checkout.join("compose.yaml"), b"services: {}\n").unwrap();
        super::git(checkout, &["add", "compose.yaml"]);
        check("edit compose and add unrelated symlink", UnsupportedSource).await;

        super::git(checkout, &["rm", "other"]);
        super::git(
            checkout,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{applied},module"),
            ],
        );
        check("edit compose and add submodule", UnsupportedSource).await;

        super::git(checkout, &["update-index", "--force-remove", "module"]);
        std::fs::write(checkout.join("other"), b"regular").unwrap();
        super::git(checkout, &["add", "other"]);
        check("remove submodule and add regular file", Configuration).await;
    }

    if let Some(StackSpec::Git { commit_sha, .. }) = &mut stack.resource.spec {
        *commit_sha = Some(applied.into());
    }
    assert!(
        scanner
            .scan(&stack, &CancellationToken::new())
            .await
            .is_err()
    );
    // A pinned Stack with a Registry is an image candidate even when its Git
    // observation is unavailable. Discovery uses the applied local tree only.
    let registry = Uuid::now_v7();
    sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status) VALUES($1,json_build_object('$type','Custom'),$2,$1::text,'docker.io','Enabled')")
        .bind(registry).bind(actor.value()).execute(pool).await.unwrap();
    stack
        .resource
        .spec
        .as_mut()
        .unwrap()
        .common_mut()
        .registry_id = Some(registry);
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(stack.current_stack_release_id)
        .bind(stack.spec.as_ref().unwrap().to_storage_value().unwrap())
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE gitrepositoryrefs SET status='Degraded' WHERE gitrepositoryid=$1")
        .bind(repository)
        .execute(pool)
        .await
        .unwrap();
    assert!(
        store
            .update_check_candidates(Uuid::nil(), true, 100, None)
            .await
            .unwrap()
            .iter()
            .any(|row| row.id == stack.id)
    );
    assert!(
        !store
            .update_check_candidates(Uuid::nil(), false, 100, None)
            .await
            .unwrap()
            .iter()
            .any(|row| row.id == stack.id)
    );
    let cache = Arc::new(
        citadel_adapters::connectors::registries::digest_cache::ImageDigestCache::default(),
    );
    let image_scanner = citadel_adapters::connectors::routing::images::scanner::ImageScanner::new(
        pool.clone(),
        Arc::new(ImageInspector),
        cache.clone(),
    )
    .with_git(git.clone());
    assert_eq!(
        image_scanner
            .run_cycle(&CancellationToken::new())
            .await
            .unwrap(),
        1
    );
    let cached = cache
        .get(platform, registry, "docker.io/library/nginx:alpine")
        .unwrap();
    assert_eq!(cached.digest, stack_images::remote_digest());
    let mut owners = vec![stack.id];
    owners.extend((1..25).map(|_| Uuid::now_v7()));
    let edge = citadel_adapters::connectors::edge::EdgeRegistry::default();
    let (done, peer) = stack_images::start(
        pool,
        &edge,
        platform,
        owners.clone(),
        "docker.io/library/nginx",
    )
    .await;
    let image_runtime = StackUpdateRuntime::new(
        StackRuntimeRouter::new(
            pool.clone(),
            DockerClient::new("/no-local-daemon-for-edge-fixture", Duration::from_secs(2)).unwrap(),
            None,
        )
        .with_edge(edge.clone())
        .with_image_cache(cache),
        git.clone(),
    );
    let scanner = image_runtime.image_batch().unwrap();
    let state = scanner
        .scan_images_cached(&stack, &CancellationToken::new())
        .await
        .unwrap();
    let observation = state.registry.unwrap();
    assert_eq!(observation.registry_id, registry);
    assert_eq!(observation.revision, cached.revision);
    assert_eq!(observation.oldest_checked_at, cached.checked_at);
    let StackUpdateState::Git {
        recreate_stack_on_new_image_state,
        recreate_stack_on_new_commit_state,
    } = state.state
    else {
        panic!("expected Git state")
    };
    let image = &recreate_stack_on_new_image_state.auto_update_states[0];
    assert!(image.update_available);
    assert_eq!(image.image_details.len(), 1);
    assert_eq!(
        image.image_details[0].current_version.as_deref(),
        Some("2.0")
    );
    assert_eq!(
        image.image_details[0].available_version.as_deref(),
        Some("1.9")
    );
    assert!(image.image_details[0].release.is_none());
    assert_eq!(image.image_name, "nginx:alpine");
    assert_eq!(image.last_checked_at, cached.checked_at);
    assert_eq!(image.current_digest, stack_images::deployed_digest());
    assert_eq!(
        image.remote_digest.as_deref(),
        Some(stack_images::remote_digest().as_str())
    );
    let StackUpdateState::Git {
        recreate_stack_on_new_commit_state: prior,
        ..
    } = &stack.stack_update_state
    else {
        unreachable!()
    };
    assert_eq!(&recreate_stack_on_new_commit_state, prior);
    // A cached result cannot undo a newer direct check after Apply.
    let mut refreshed = stack.resource.clone();
    let StackUpdateState::Git {
        recreate_stack_on_new_image_state: refreshed_images,
        ..
    } = &mut refreshed.stack_update_state
    else {
        unreachable!()
    };
    let mut newer = image.clone();
    newer.last_checked_at = cached.checked_at + chrono::Duration::seconds(1);
    newer.remote_digest = Some(newer.current_digest.clone());
    newer.update_available = false;
    refreshed_images.auto_update_states = vec![newer];
    assert!(matches!(
        scanner
            .scan_images_cached(&refreshed, &CancellationToken::new())
            .await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    // Each Stack keeps its own tag comparison. The bounded page shares just the two catalogs.
    for id in owners.into_iter().skip(1) {
        let mut other = stack.resource.clone();
        other.id = id;
        scanner
            .scan_images_cached(&other, &CancellationToken::new())
            .await
            .unwrap();
    }
    done.send(()).unwrap();
    // Both immutable manifests are shared by the existing registry cache.
    assert_eq!(peer.await.unwrap(), (2 + 25 + 2, 1, 1));
    edge.disconnect_platform(platform);
    let (done, replacement) =
        stack_images::start(pool, &edge, platform, vec![], "docker.io/library/nginx").await;
    assert!(
        scanner
            .scan_images_cached(&stack, &CancellationToken::new())
            .await
            .is_err()
    );
    done.send(()).unwrap();
    assert_eq!(
        replacement.await.unwrap(),
        (2, 1, 1),
        "A reconnected Agent has a new inventory."
    );
    edge.disconnect_platform(platform);
    let owners = vec![Uuid::now_v7(), Uuid::now_v7()];
    sqlx::query("UPDATE platforms SET platformdescriptor=$2 WHERE id=$1")
        .bind(platform)
        .bind(json!({"$type":"DockerSwarm","clusterId":"scanner","controlAvailable":true}))
        .execute(pool)
        .await
        .unwrap();
    let (done, swarm_peer) = stack_images::start(
        pool,
        &edge,
        platform,
        owners.clone(),
        "docker.io/library/nginx",
    )
    .await;
    let swarm_page = image_runtime.image_batch().unwrap();
    for owner in owners {
        let mut member = stack.resource.clone();
        member.platform_type = citadel_platforms::PlatformKind::DockerSwarm;
        member.id = owner;
        member.name = owner.to_string();
        swarm_page
            .scan_images_cached(&member, &CancellationToken::new())
            .await
            .unwrap();
    }
    done.send(()).unwrap();
    assert_eq!(
        swarm_peer.await.unwrap(),
        (3, 0, 0),
        "Both Swarm stacks share one service, node and task list; the immutable manifests are already cached."
    );
    let queued: bool =
        sqlx::query_scalar("SELECT controlstate='Queued' FROM gitrepositories WHERE id=$1")
            .bind(repository)
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(!queued, "image discovery must not queue a Git sync");
    sqlx::query("UPDATE gitrepositoryrefs SET status='Healthy' WHERE gitrepositoryid=$1")
        .bind(repository)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(stack.id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE resourceid=$1")
        .bind(stack.id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registries WHERE id=$1")
        .bind(registry)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform)
        .execute(pool)
        .await
        .unwrap();
}

struct ImageInspector;
impl citadel_adapters::connectors::routing::images::scanner::ImageScanRuntime for ImageInspector {
    fn inspect<'a>(
        &'a self,
        task: &'a citadel_adapters::connectors::routing::images::scanner::ImageScanTask,
        _: &'a CancellationToken,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<citadel_primitives::auto_update::ImageDigestObservation, String>,
    > {
        Box::pin(async move {
            assert_eq!(task.reference, "docker.io/library/nginx:alpine");
            Ok(citadel_primitives::auto_update::ImageDigestObservation {
                digest: stack_images::remote_digest(),
                revision: "1:0".into(),
                checked_at: chrono::Utc::now(),
            })
        })
    }
}
