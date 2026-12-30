//! HTTP/PostgreSQL ports of CheckStackUpdates: access, persisted update state,
//! read failures and edit/Apply races, without introducing a frontend workaround.
use super::*;
use citadel_stacks::{StackUpdateScanner, StackUpdateState};

pub(super) struct Scanner {
    pool: sqlx::PgPool,
    mode: AtomicU8,
    image_observation: Mutex<Option<citadel_stacks::StackRegistryObservation>>,
    calls: std::sync::atomic::AtomicUsize,
    cached_calls: std::sync::atomic::AtomicUsize,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}
impl Scanner {
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self {
            pool,
            mode: AtomicU8::new(0),
            image_observation: Mutex::default(),
            calls: Default::default(),
            cached_calls: Default::default(),
            entered: Default::default(),
            release: Default::default(),
        }
    }
}
impl StackUpdateScanner for Scanner {
    fn scan_images<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::StackUpdateCheck, StackError>> {
        self.scan_images_cached(stack, cancel)
    }
    fn scan_cached<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::StackUpdateCheck, StackError>> {
        self.cached_calls.fetch_add(1, Ordering::SeqCst);
        self.scan(stack, cancel)
    }
    fn scan_images_cached<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::StackUpdateCheck, StackError>> {
        if !matches!(stack.spec, Some(citadel_stacks::StackSpec::Git { .. })) {
            return Box::pin(async move {
                let mut check = self.scan_cached(stack, cancel).await?;
                check.registry = self.image_observation.lock().unwrap().clone();
                Ok(check)
            });
        }
        Box::pin(async move {
            self.cached_calls.fetch_add(1, Ordering::SeqCst);
            let mut state = stack.stack_update_state.clone();
            let StackUpdateState::Git {
                recreate_stack_on_new_image_state,
                ..
            } = &mut state
            else {
                unreachable!()
            };
            recreate_stack_on_new_image_state.auto_update_states =
                vec![citadel_stacks::ImageUpdateState {
                    image_details: Vec::new(),
                    service_name: "web".into(),
                    image_name: "nginx:alpine".into(),
                    current_digest: "sha256:old".into(),
                    remote_digest: Some(format!(
                        "sha256:new-{}",
                        self.mode.load(Ordering::Relaxed)
                    )),
                    last_checked_at: chrono::Utc::now(),
                    update_available: true,
                }];
            Ok(state.into())
        })
    }
    fn scan<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::StackUpdateCheck, StackError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match self.mode.load(Ordering::Relaxed) {
                1 => {
                    sqlx::query("UPDATE stacks SET rowversion=rowversion+1 WHERE id=$1")
                        .bind(stack.id)
                        .execute(&self.pool)
                        .await
                        .unwrap();
                }
                2 => return Err(StackError::Runtime("Registry is unavailable.".into())),
                3 => {
                    self.entered.notify_one();
                    self.release.notified().await;
                }
                _ => {}
            }
            if matches!(stack.spec, Some(citadel_stacks::StackSpec::Git { .. })) {
                return Ok(StackUpdateState::Git {
                    recreate_stack_on_new_image_state: Default::default(),
                    recreate_stack_on_new_commit_state:
                        citadel_stacks::RecreateStackOnNewCommitState {
                            current_commit_sha: stack.source.as_ref().map_or_else(
                                || "a".repeat(40),
                                |source| source.resolved_commit_sha.clone(),
                            ),
                            remote_commit_sha: Some("b".repeat(40)),
                            change: Some(match self.mode.load(Ordering::Relaxed) {
                                4 => citadel_stacks::StackGitChange::MissingConfiguration,
                                5 => citadel_stacks::StackGitChange::UnsupportedSource,
                                _ => citadel_stacks::StackGitChange::Configuration,
                            }),
                            last_checked_at: chrono::Utc::now(),
                        },
                }
                .into());
            }
            Ok(StackUpdateState::WebEditor {
                recreate_stack_on_new_image_state: citadel_stacks::RecreateStackOnNewImageState {
                    auto_update_states: vec![citadel_stacks::ImageUpdateState {
                        image_details: Vec::new(),
                        service_name: "web".into(),
                        image_name: "nginx:alpine".into(),
                        current_digest: "sha256:old".into(),
                        remote_digest: Some("sha256:new".into()),
                        last_checked_at: chrono::Utc::now(),
                        update_available: true,
                    }],
                },
            }
            .into())
        })
    }
}
pub(super) async fn verify(
    app: &Router,
    pool: &sqlx::PgPool,
    stacks: &StackService,
    admin: &ActorPrincipal,
    id: Uuid,
    scanner: &Scanner,
) {
    let url = format!("/api/v1/stacks/{id}/check-updates");
    assert_eq!(
        request(app, Method::POST, &url, None, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let mut denied = admin.clone();
    denied.roles.clear();
    denied.actor_id = ActorId::new(Uuid::now_v7());
    assert_eq!(
        request(app, Method::POST, &url, Some(denied), None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let response = request(app, Method::POST, &url, Some(admin.clone()), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["controlState"], "Idle");
    assert_eq!(
        body["stackUpdateState"]["recreateStackOnNewImageState"]["autoUpdateStates"][0]["updateAvailable"],
        true
    );
    let before: Value = sqlx::query_scalar("SELECT stackupdatestate FROM stacks WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    for (mode, status) in [(1, StatusCode::CONFLICT), (2, StatusCode::BAD_GATEWAY)] {
        scanner.mode.store(mode, Ordering::Relaxed);
        assert_eq!(
            request(app, Method::POST, &url, Some(admin.clone()), None)
                .await
                .status(),
            status
        );
        assert_eq!(
            sqlx::query_scalar::<_, Value>("SELECT stackupdatestate FROM stacks WHERE id=$1")
                .bind(id)
                .fetch_one(pool)
                .await
                .unwrap(),
            before
        );
    }
    let version = body["rowVersion"].as_i64().unwrap();
    assert!(
        stacks
            .apply_versioned(admin.actor_id, true, id, version)
            .await
            .is_err(),
        "a configuration checked before an edit must not be automatically applied"
    );
    scanner.mode.store(0, Ordering::Relaxed);
    verify_single_flight(stacks, admin.actor_id, id, scanner).await;
    verify_selected_apply(pool, admin, id).await;
    verify_update_producers(pool, id, false).await;
    verify_git_update_producers(pool, admin, id).await;
}

async fn verify_single_flight(stacks: &StackService, actor: ActorId, id: Uuid, scanner: &Scanner) {
    for cancel in [false, true] {
        scanner.mode.store(3, Ordering::Relaxed);
        let before = scanner.calls.load(Ordering::SeqCst);
        let token = CancellationToken::new();
        let first = stacks.check_updates(actor, true, id, &token);
        tokio::pin!(first);
        tokio::select! {
            result = &mut first => panic!("scan unexpectedly finished: {result:?}"),
            () = scanner.entered.notified() => {},
        }
        for _ in 0..8 {
            assert!(matches!(
                stacks
                    .check_updates(actor, true, id, &CancellationToken::new())
                    .await,
                Err(StackError::Conflict(_))
            ));
        }
        assert_eq!(scanner.calls.load(Ordering::SeqCst), before + 1);
        if cancel {
            token.cancel();
            assert!(matches!(first.await, Err(StackError::Cancelled)));
        } else {
            scanner.release.notify_one();
            first.await.unwrap();
        }
        scanner.mode.store(0, Ordering::Relaxed);
        stacks
            .check_updates(actor, true, id, &CancellationToken::new())
            .await
            .unwrap();
    }
    // Dropping an HTTP-like future must also release both the key and budget.
    scanner.mode.store(3, Ordering::Relaxed);
    {
        let token = CancellationToken::new();
        let first = stacks.check_updates(actor, true, id, &token);
        tokio::pin!(first);
        tokio::select! {
            result = &mut first => panic!("scan unexpectedly finished: {result:?}"),
            () = scanner.entered.notified() => {},
        }
    }
    scanner.mode.store(0, Ordering::Relaxed);
    stacks
        .check_updates(actor, true, id, &CancellationToken::new())
        .await
        .unwrap();
}

pub(super) struct GitSource {
    pub(super) head: Mutex<String>,
    /// Branch synchronizations, each of which runs the repository's On Pull hook.
    pub(super) unrelated_changes: std::sync::atomic::AtomicBool,
    pub(super) syncs: std::sync::atomic::AtomicUsize,
    pub(super) lookup_failures: std::sync::atomic::AtomicUsize,
    pub(super) materialized: Mutex<Vec<Option<String>>>,
    pub(super) ignore_next_pin: std::sync::atomic::AtomicBool,
    pub(super) pause_after_selection: std::sync::atomic::AtomicBool,
    pub(super) pause_after_lookup: std::sync::atomic::AtomicBool,
    pub(super) looked_up: tokio::sync::Notify,
    pub(super) resume: tokio::sync::Notify,
}

impl Default for GitSource {
    fn default() -> Self {
        Self {
            head: Mutex::new("c".repeat(40)),
            unrelated_changes: Default::default(),
            syncs: Default::default(),
            lookup_failures: Default::default(),
            materialized: Mutex::default(),
            ignore_next_pin: Default::default(),
            pause_after_selection: Default::default(),
            pause_after_lookup: Default::default(),
            looked_up: Default::default(),
            resume: Default::default(),
        }
    }
}

impl GitSource {
    pub(super) fn set_head(&self, head: &str) {
        *self.head.lock().unwrap() = head.into();
    }
}
impl citadel_stacks::StackSourceMaterializerPort for GitSource {
    fn materialize<'a>(
        &'a self,
        _: Uuid,
        revision: citadel_stacks::GitRevision<'a>,
        paths: Option<&'a [String]>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<citadel_stacks::GitStackSnapshot, StackError>> {
        Box::pin(async move {
            let pinned = match revision {
                citadel_stacks::GitRevision::Cached(revision) => Some(revision.to_owned()),
                citadel_stacks::GitRevision::Synchronize { .. } => None,
            };
            if paths.is_some() {
                assert_eq!(
                    pinned,
                    Some("c".repeat(40)),
                    "drift uses the deployed commit"
                );
            }
            self.materialized.lock().unwrap().push(pinned.clone());
            if pinned.is_none() {
                self.syncs.fetch_add(1, Ordering::SeqCst);
            }
            let selected = pinned
                .filter(|_| !self.ignore_next_pin.swap(false, Ordering::SeqCst))
                .unwrap_or_else(|| self.head.lock().unwrap().clone());
            if self.pause_after_selection.swap(false, Ordering::SeqCst) {
                self.looked_up.notify_one();
                self.resume.notified().await;
            }
            Ok(citadel_stacks::GitStackSnapshot {
                files: vec![citadel_stacks::StackSourceFile {
                    relative_path: "compose.yml".into(),
                    content: b"services:\n  web:\n    image: nginx:alpine\n".to_vec(),
                }],
                resolved_commit_sha: selected,
            })
        })
    }

    fn no_relevant_webhook_changes<'a>(
        &'a self,
        _: &'a citadel_stacks::StackSpec,
        _: &'a citadel_stacks::StackReleaseSource,
        _: &'a str,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async { self.unrelated_changes.load(Ordering::SeqCst) })
    }

    fn branch_head<'a>(
        &'a self,
        _: Uuid,
        _: &'a str,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<String>, StackError>> {
        Box::pin(async move {
            self.syncs.fetch_add(1, Ordering::SeqCst);
            let head = self.head.lock().unwrap().clone();
            if self.pause_after_lookup.swap(false, Ordering::SeqCst) {
                self.looked_up.notify_one();
                self.resume.notified().await;
            }
            if self
                .lookup_failures
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok()
            {
                return Err(StackError::Runtime("Git remote is unavailable.".into()));
            }
            Ok(Some(head))
        })
    }
}

#[derive(Default)]
struct GitChanges(std::sync::atomic::AtomicUsize);
impl citadel_stacks::StackChangeNotifier for GitChanges {
    fn changed(&self, _: Uuid, _: &'static str) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

async fn verify_git_update_producers(pool: &sqlx::PgPool, admin: &ActorPrincipal, existing: Uuid) {
    use citadel_stacks::{StackRepository, StackSpec};
    let store = Arc::new(PostgresStackRepository::new(pool.clone()));
    let platform = store
        .get_authorized(admin.actor_id, true, existing)
        .await
        .unwrap()
        .platform_id;
    let repo = Uuid::now_v7();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/repository.git','Idle')")
        .bind(repo).bind(admin.actor_id.value()).bind(repo.to_string()).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO gitrepositoryrefs(id,branch,gitrepositoryid,lastsyncedat,status,resolvedcommitsha) VALUES($1,'main',$2,now(),'Healthy',$3)")
        .bind(Uuid::now_v7()).bind(repo).bind("b".repeat(40)).execute(pool).await.unwrap();
    let input: citadel_stacks::CreateStack = serde_json::from_value::<citadel_server::api::resources::stacks::requests::CreateStackInput>(json!({"name":format!("git-updates-{repo}"),"platformId":platform,"stackSource":"Git",
        "spec":{"$type":"Git","gitRepoId":repo,"branch":"main","composePaths":["compose.yml"],"updateBehavior":"Notify"}})).unwrap().try_into().unwrap();
    let stack = store.create(admin.actor_id, true, &input).await.unwrap();
    // A healthy runtime alone cannot opt a Stack into Git automation.
    sqlx::query("UPDATE stackreleases SET status='Healthy' WHERE id=$1")
        .bind(stack.current_stack_release_id)
        .execute(pool)
        .await
        .unwrap();
    assert!(
        store
            .update_check_candidates(Uuid::nil(), false, 100, None)
            .await
            .unwrap()
            .iter()
            .all(|candidate| candidate.id != stack.id)
    );
    let runtime = Arc::new(CompletingStackRuntime::default());
    let alerts = Arc::new(alert_sink::RecordedAlerts::default());
    let scanner = Arc::new(Scanner::new(pool.clone()));
    let changes = Arc::new(GitChanges::default());
    let source = Arc::new(GitSource::default());
    let entitlements = Arc::new(Entitlements::enabled());
    let service = StackService::new(
        Arc::new(citadel_server::tasks::stacks::TrackedStackTasks::new(
            citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
        )),
        store.clone(),
        runtime.clone(),
        Arc::new(FixtureBindings),
        changes.clone(),
        CancellationToken::new(),
    )
    .with_update_scanner(scanner.clone())
    .with_source_materializer(source.clone())
    .with_entitlements(entitlements.clone())
    .with_alerts(alerts.clone());
    // A Git import has a reviewed commit but no deployed release. A newer
    // branch can notify without ever admitting its configured automatic Apply.
    let reviewed = "d".repeat(40);
    let reference = json!({"project":"reviewed","services":["web"],"swarm":false,
        "git":{"sourceType":"Git","gitRepositoryId":repo,"branch":"main",
            "composePaths":["compose.yml"],"resolvedCommitSha":reviewed}});
    sqlx::query("WITH r AS (UPDATE stackreleases SET spec=spec || jsonb_build_object('ProjectName','reviewed','UpdateBehavior','StackAutoDeploy') WHERE id=$1 RETURNING stackid,spec)
        UPDATE stacks s SET importreference=$2::jsonb || jsonb_build_object('definition',stack_import_definition(r.spec))
        FROM r WHERE s.id=r.stackid")
        .bind(stack.current_stack_release_id).bind(reference).execute(pool).await.unwrap();
    service
        .run_update_checks(false, &CancellationToken::new())
        .await
        .unwrap();
    let imported = store
        .get_authorized(admin.actor_id, true, stack.id)
        .await
        .unwrap();
    assert!(runtime.apply_calls.lock().unwrap().is_empty());
    assert!(
        alerts
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|a| a.resource_id == stack.id && a.alert_type == "StackGitUpdateAvailable")
    );
    assert!(
        !imported.has_applied && !imported.has_pending_desired_changes && imported.source.is_none()
    );
    let StackUpdateState::Git {
        recreate_stack_on_new_commit_state: state,
        ..
    } = &imported.stack_update_state
    else {
        panic!("expected Git")
    };
    assert_eq!(state.current_commit_sha, reviewed);
    sqlx::query(
        "UPDATE stackreleases SET spec=spec || jsonb_build_object('Branch','other') WHERE id=$1",
    )
    .bind(stack.current_stack_release_id)
    .execute(pool)
    .await
    .unwrap();
    let edited = store
        .get_authorized(admin.actor_id, true, stack.id)
        .await
        .unwrap();
    assert!(edited.has_pending_desired_changes);
    assert!(edited.import_reference.as_ref().unwrap().git.is_none());
    sqlx::query("WITH r AS (UPDATE stackreleases SET spec=$2 WHERE id=$1 RETURNING stackid,spec)
        UPDATE stacks s SET lastappliedspec=r.spec,importreference=NULL,checkedgitinputs=NULL,stackupdatestate=$3 FROM r WHERE s.id=r.stackid")
        .bind(stack.current_stack_release_id).bind(input.spec.to_storage_value().unwrap())
        .bind(stack.stack_update_state.to_storage_value().unwrap()).execute(pool).await.unwrap();
    for (behavior, mode, failed, kind) in [
        ("StackAutoDeploy", 4, false, "StackGitUpdateAvailable"),
        ("StackAutoDeploy", 5, false, "StackGitUpdateAvailable"),
        ("Notify", 0, false, "StackGitUpdateAvailable"),
        ("StackAutoDeploy", 0, false, "StackGitAutoUpdated"),
        ("StackAutoDeploy", 0, true, "StackGitAutoDeployFailed"),
    ] {
        let unavailable = mode != 0;
        scanner.mode.store(mode, Ordering::Relaxed);
        let spec: StackSpec = serde_json::from_value(json!({"$type":"Git","gitRepoId":repo,"branch":"main","composePaths":["compose.yml"],"updateBehavior":behavior})).unwrap();
        sqlx::query("UPDATE stackreleases SET status='Healthy',spec=$2 WHERE id=$1")
            .bind(stack.current_stack_release_id)
            .bind(spec.to_storage_value().unwrap())
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("UPDATE gitrepositoryrefs SET lastsyncedat=now()+interval '1 minute' WHERE gitrepositoryid=$1")
            .bind(repo).execute(pool).await.unwrap();
        runtime
            .apply_failure
            .store(u8::from(failed), Ordering::Relaxed);
        alerts.0.lock().unwrap().clear();
        let calls = runtime.apply_calls.lock().unwrap().len();
        let cached_before = scanner.cached_calls.load(Ordering::SeqCst);
        if kind == "StackGitAutoUpdated" {
            // First observe this revision without automatic deployment. A subsequent healthy
            // sync can apply the saved observation after the entitlement becomes available.
            entitlements.automatic.store(false, Ordering::Relaxed);
            service
                .run_update_checks(false, &CancellationToken::new())
                .await
                .unwrap();
            assert_eq!(runtime.apply_calls.lock().unwrap().len(), calls);
            assert!(
                alerts
                    .0
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|event| event.alert_type == "StackGitUpdateAvailable")
            );
            entitlements.automatic.store(true, Ordering::Relaxed);
            sqlx::query("UPDATE gitrepositoryrefs SET lastsyncedat=clock_timestamp() WHERE gitrepositoryid=$1")
                .bind(repo).execute(pool).await.unwrap();
        }
        service
            .run_update_checks(false, &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(
            scanner.cached_calls.load(Ordering::SeqCst),
            cached_before + 1,
            "scheduled Git checks must use stored refs"
        );
        let persisted = store
            .get_authorized(admin.actor_id, true, stack.id)
            .await
            .unwrap();
        if kind == "StackGitAutoUpdated" {
            runtime.runtime_state.store(2, Ordering::Relaxed);
            assert!(
                !service
                    .drift(admin.actor_id, true, stack.id)
                    .await
                    .unwrap()
                    .has_drift
            );
        }
        let observations = alerts.0.lock().unwrap().clone();
        let observation = observations
            .iter()
            .find(|a| a.resource_id == stack.id && a.alert_type == kind)
            .expect(kind);
        assert_eq!(observation.info["RemoteCommitSha"], "b".repeat(40));
        if kind == "StackGitAutoUpdated" {
            assert_eq!(observation.info["UpdatedCommitSha"], "c".repeat(40));
            assert_eq!(
                persisted.source.as_ref().unwrap().resolved_commit_sha,
                "c".repeat(40)
            );
        } else {
            assert!(observation.info["UpdatedCommitSha"].is_null());
        }
        assert_eq!(observation.info["GitSourceUnavailable"], unavailable);
        if unavailable {
            assert_eq!(persisted.status, StackReleaseStatus::Healthy);
            assert!(
                observation.info["HumanMessage"]
                    .as_str()
                    .unwrap()
                    .contains(if mode == 4 {
                        "required Compose"
                    } else {
                        "symlinks"
                    })
            );
        }
        if kind == "StackGitUpdateAvailable" {
            let change_count = changes.0.load(Ordering::SeqCst);
            for _ in 0..2 {
                sqlx::query("UPDATE gitrepositoryrefs SET lastsyncedat=clock_timestamp() WHERE gitrepositoryid=$1").bind(repo).execute(pool).await.unwrap();
                alerts.0.lock().unwrap().clear();
                service
                    .run_update_checks(false, &CancellationToken::new())
                    .await
                    .unwrap();
                assert!(
                    alerts
                        .0
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|event| event.alert_type == kind)
                );
                assert_eq!(
                    store
                        .get_authorized(admin.actor_id, true, stack.id)
                        .await
                        .unwrap()
                        .row_version,
                    persisted.row_version
                );
            }
            assert_eq!(
                scanner.cached_calls.load(Ordering::SeqCst),
                cached_before + 1
            );
            assert_eq!(changes.0.load(Ordering::SeqCst), change_count);
            assert_eq!(runtime.apply_calls.lock().unwrap().len(), calls);
        }
        if unavailable {
            // The branch was reset to the deployed SHA before manual Redeploy.
            source.set_head(&"a".repeat(40));
            let mut output = service
                .apply_versioned(admin.actor_id, true, stack.id, persisted.row_version)
                .await
                .unwrap();
            while output.recv().await.is_some() {}
            let view = store
                .get_authorized(admin.actor_id, true, stack.id)
                .await
                .unwrap();
            assert_eq!(view.status, StackReleaseStatus::Healthy);
            let StackUpdateState::Git {
                recreate_stack_on_new_commit_state: commit,
                ..
            } = &view.stack_update_state
            else {
                unreachable!()
            };
            assert_eq!(commit.current_commit_sha, "a".repeat(40));
            assert!(commit.remote_commit_sha.is_none() && commit.change.is_none());
            source.set_head(&"c".repeat(40));
        }
    }
    // Image checks are independent of Git sync state and preserve branch tracking.
    sqlx::query("UPDATE gitrepositoryrefs SET status='Degraded' WHERE gitrepositoryid=$1")
        .bind(repo)
        .execute(pool)
        .await
        .unwrap();
    let renamed = store
        .rename(
            admin.actor_id,
            true,
            stack.id,
            &format!("git-images-{repo}"),
        )
        .await
        .unwrap();
    let project = renamed
        .spec
        .as_ref()
        .unwrap()
        .common()
        .project_name
        .as_deref()
        .unwrap();
    runtime.apply_failure.store(0, Ordering::Relaxed);
    let registry = Uuid::from_u128(0x100);
    let mut image_identities = Vec::new();
    for (mode, behavior, pin, alert_type) in [
        (0, "Disabled", false, None),
        (1, "Notify", false, Some("StackImageUpdateAvailable")),
        (2, "Notify", true, Some("StackImageUpdateAvailable")),
        (3, "StackAutoDeploy", false, Some("StackAutoUpdated")),
    ] {
        let spec: StackSpec = serde_json::from_value(json!({"$type":"Git","gitRepoId":repo,"branch":"main","composePaths":["compose.yml"],"updateBehavior":behavior,"registryId":registry,"projectName":project,
            "commitSha":pin.then(|| "c".repeat(40))})).unwrap();
        sqlx::query("UPDATE stackreleases SET status='Healthy',spec=$2 WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
            .bind(stack.id).bind(spec.to_storage_value().unwrap()).execute(pool).await.unwrap();
        scanner.mode.store(mode, Ordering::Relaxed);
        alerts.0.lock().unwrap().clear();
        let before = runtime.apply_calls.lock().unwrap().len();
        service
            .run_update_checks(true, &CancellationToken::new())
            .await
            .unwrap();
        let observations = alerts.0.lock().unwrap().clone();
        let matching = observations
            .iter()
            .filter(|a| a.resource_id == stack.id)
            .collect::<Vec<_>>();
        if let Some(kind) = alert_type {
            let observation = matching.iter().find(|a| a.alert_type == kind).expect(kind);
            assert_eq!(
                observation.info["Updates"][0]["LatestDigest"],
                format!("sha256:new-{mode}")
            );
            image_identities.push(observation.deduplication_component.clone());
        } else {
            assert!(matching.is_empty());
        }
        assert_eq!(
            runtime.apply_calls.lock().unwrap().len(),
            before + usize::from(behavior == "StackAutoDeploy")
        );
        let view = store
            .get_authorized(admin.actor_id, true, stack.id)
            .await
            .unwrap();
        let Some(StackSpec::Git { commit_sha, .. }) = &view.spec else {
            panic!("expected Git")
        };
        assert_eq!(
            commit_sha.is_some(),
            pin,
            "image Apply must not pin the saved specification"
        );
        assert_eq!(
            view.source.as_ref().unwrap().resolved_commit_sha,
            "c".repeat(40)
        );
        if behavior == "StackAutoDeploy" {
            assert_eq!(
                source.materialized.lock().unwrap().last(),
                Some(&Some("c".repeat(40))),
                "image Apply must materialize the applied commit"
            );
            let StackUpdateState::Git {
                recreate_stack_on_new_commit_state: commit,
                ..
            } = &view.stack_update_state
            else {
                unreachable!()
            };
            assert_eq!(
                commit.remote_commit_sha,
                Some("b".repeat(40)),
                "image-only Apply preserves the pending Git change"
            );
        }
    }
    assert_ne!(
        image_identities[0], image_identities[1],
        "new digests must have distinct alert identities"
    );
    // Saving a different Compose path must not change drift's deployment baseline.
    // A rename pins the previously implicit project name only on the release.
    sqlx::query(
        r#"WITH previous AS (UPDATE stacks SET lastappliedspec=lastappliedspec - 'ProjectName'
           WHERE id=$1 RETURNING currentstackreleaseid)
           UPDATE stackreleases SET spec=jsonb_set(spec,'{ComposePaths}','["draft.yml"]'), source=NULL
           FROM previous WHERE id=previous.currentstackreleaseid"#,
    )
    .bind(stack.id)
    .execute(pool)
    .await
    .unwrap();
    assert!(
        !service
            .drift(admin.actor_id, true, stack.id)
            .await
            .unwrap()
            .has_drift
    );
    let candidate = store
        .drift_monitor_candidates(None, 100)
        .await
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.id == stack.id)
        .unwrap();
    assert_eq!(candidate.deployed_commit, Some("c".repeat(40)));
    assert_eq!(
        candidate
            .spec
            .as_ref()
            .unwrap()
            .common()
            .project_name
            .as_deref(),
        Some(project)
    );
    assert!(matches!(
        candidate.spec,
        Some(StackSpec::Git { compose_paths, .. }) if compose_paths == ["compose.yml"]
    ));
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(stack.id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM gitrepositories WHERE id=$1")
        .bind(repo)
        .execute(pool)
        .await
        .unwrap();
}

pub(super) struct Entitlements {
    automatic: std::sync::atomic::AtomicBool,
    guardrails: std::sync::atomic::AtomicBool,
    rotate_after_check: Mutex<Option<(sqlx::PgPool, Uuid)>>,
}
impl Entitlements {
    pub(super) fn enabled() -> Self {
        Self {
            automatic: true.into(),
            guardrails: true.into(),
            rotate_after_check: Mutex::default(),
        }
    }
}

impl citadel_stacks::StackEntitlements for Entitlements {
    fn automated_operations(&self) -> BoxFuture<'_, Result<bool, StackError>> {
        Box::pin(async { Ok(self.automatic.load(Ordering::Relaxed)) })
    }
    fn operational_guardrails(&self) -> BoxFuture<'_, Result<bool, StackError>> {
        let rotation = self.rotate_after_check.lock().unwrap().take();
        Box::pin(async move {
            if let Some((pool, credential)) = rotation {
                // Entitlements are checked between the committed scan and Apply.
                sqlx::query(
                    "UPDATE credentials SET materialrevision=materialrevision+1 WHERE id=$1",
                )
                .bind(credential)
                .execute(&pool)
                .await
                .unwrap();
            }
            Ok(self.guardrails.load(Ordering::Relaxed))
        })
    }
}
pub(super) async fn verify_update_producers(pool: &sqlx::PgPool, id: Uuid, swarm: bool) {
    // Scheduled image checks require a configured Registry, as the real scanner does.
    sqlx::query("UPDATE stackreleases SET spec=jsonb_set(spec::jsonb,'{RegistryId}',to_jsonb($2::text))::json WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
        .bind(id).bind("00000000-0000-0000-0000-000000000100").execute(pool).await.unwrap();
    let runtime = Arc::new(CompletingStackRuntime::default());
    let alerts = Arc::new(alert_sink::RecordedAlerts::default());
    let entitlements = Arc::new(Entitlements::enabled());
    let scanner = Arc::new(Scanner::new(pool.clone()));
    let service = StackService::new(
        Arc::new(citadel_server::tasks::stacks::TrackedStackTasks::new(
            citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
        )),
        Arc::new(PostgresStackRepository::new(pool.clone())),
        runtime.clone(),
        Arc::new(FixtureBindings),
        Arc::new(NoopStackChangeNotifier),
        CancellationToken::new(),
    )
    .with_update_scanner(scanner.clone())
    .with_entitlements(entitlements.clone())
    .with_alerts(alerts.clone());
    for (behavior, guardrails, rejected, kind) in [
        ("Disabled", true, false, ""),
        ("Notify", true, false, "StackImageUpdateAvailable"),
        ("StackAutoDeploy", false, false, "StackImageUpdateAvailable"),
        (
            "ServiceAutoDeploy",
            false,
            false,
            "StackImageUpdateAvailable",
        ),
        ("ServiceAutoDeploy", true, false, "StackServiceAutoUpdated"),
        ("StackAutoDeploy", true, false, "StackAutoUpdated"),
        (
            "ServiceAutoDeploy",
            true,
            true,
            "StackServiceAutoDeployFailed",
        ),
        ("StackAutoDeploy", true, true, "StackAutoDeployFailed"),
    ] {
        sqlx::query("UPDATE stackreleases SET status='Healthy',spec=jsonb_set(spec::jsonb,'{UpdateBehavior}',to_jsonb($2::text))::json WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
            .bind(id).bind(behavior).execute(pool).await.unwrap();
        entitlements.guardrails.store(guardrails, Ordering::Relaxed);
        // Notify and entitlement fallback must keep scanning on Community.
        entitlements
            .automatic
            .store(guardrails && behavior != "Notify", Ordering::Relaxed);
        runtime
            .apply_failure
            .store(u8::from(rejected), Ordering::Relaxed);
        let calls = runtime.apply_calls.lock().unwrap().len();
        alerts.0.lock().unwrap().clear();
        service
            .run_update_checks(true, &CancellationToken::new())
            .await
            .unwrap();
        let observations = alerts.0.lock().unwrap();
        if behavior == "Disabled" {
            assert!(!observations.iter().any(|a| a.resource_id == id));
            assert_eq!(runtime.apply_calls.lock().unwrap().len(), calls);
            continue;
        }
        // Persisted legacy service-only settings must not trigger unsupported Swarm mutations.
        let kind = if swarm && behavior == "ServiceAutoDeploy" {
            "StackImageUpdateAvailable"
        } else {
            kind
        };
        let alert = observations
            .iter()
            .find(|a| a.resource_id == id && a.alert_type == kind)
            .expect(kind);
        assert_eq!(alert.info["Updates"][0]["ServiceName"], "web");
        assert_eq!(alert.resource_type, "Stack");
        assert!(!alert.info.to_string().contains("private-runtime-error"));
        let apply_calls = runtime.apply_calls.lock().unwrap();
        if kind == "StackImageUpdateAvailable" {
            assert_eq!(apply_calls.len(), calls);
        } else if !rejected {
            assert_eq!(apply_calls.len(), calls + 1);
            let names = &apply_calls.last().unwrap().service_names;
            if behavior == "ServiceAutoDeploy" {
                assert_eq!(names, &["web"]);
            } else {
                assert!(names.is_empty());
            }
        }
    }
    if !swarm {
        let registry = Uuid::now_v7();
        let credential = Uuid::now_v7();
        sqlx::query("INSERT INTO credentials(id,name,usage,method,destination,protectedconfiguration,createdbyactorid)
            VALUES($1,$1::text,'Registry','Custom','docker.io','fixture',$2)")
            .bind(credential).bind(SYSTEM_ACTOR_ID).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status,credentialid)
            VALUES($1,json_build_object('$type','Custom'),$2,$1::text,'docker.io','Enabled',$3)")
            .bind(registry).bind(SYSTEM_ACTOR_ID).bind(credential).execute(pool).await.unwrap();
        sqlx::query("UPDATE stackreleases SET status='Healthy',spec=spec::jsonb || jsonb_build_object('RegistryId',$2::uuid,'UpdateBehavior','StackAutoDeploy')
            WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
            .bind(id).bind(registry).execute(pool).await.unwrap();
        *scanner.image_observation.lock().unwrap() =
            Some(citadel_stacks::StackRegistryObservation {
                registry_id: registry,
                revision: "1:1".into(),
                oldest_checked_at: chrono::Utc::now(),
            });
        *entitlements.rotate_after_check.lock().unwrap() = Some((pool.clone(), credential));
        runtime.apply_failure.store(0, Ordering::Relaxed);
        let calls = runtime.apply_calls.lock().unwrap().len();
        let snapshot = || async {
            sqlx::query_as::<_, (i64, String, Value)>(
                "SELECT rowversion,controlstate,stackupdatestate FROM stacks WHERE id=$1",
            )
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
        };
        let before = snapshot().await;
        service
            .run_update_check_pass(true, &CancellationToken::new())
            .await
            .unwrap();
        let checked = snapshot().await;
        assert!(entitlements.rotate_after_check.lock().unwrap().is_none());
        assert_eq!(checked.0, before.0 + 1, "only the image check committed");
        assert_eq!(checked.1, "Idle");
        assert_eq!(
            runtime.apply_calls.lock().unwrap().len(),
            calls,
            "stale Apply must not reach Docker"
        );

        // Reusing the pre-rotation result must fail before persistence too.
        service
            .run_update_check_pass(true, &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(snapshot().await, checked);
        assert_eq!(runtime.apply_calls.lock().unwrap().len(), calls);
        // A replacement credential can have the same material revision.
        // Only the association version distinguishes the two observations.
        let replacement = Uuid::now_v7();
        sqlx::query("INSERT INTO credentials(id,name,usage,method,destination,protectedconfiguration,createdbyactorid,materialrevision)
            SELECT $2::uuid,$2::text,usage,method,destination,protectedconfiguration,createdbyactorid,materialrevision FROM credentials WHERE id=$1")
            .bind(credential).bind(replacement).execute(pool).await.unwrap();
        sqlx::query("UPDATE registries SET credentialid=$2 WHERE id=$1")
            .bind(registry)
            .bind(replacement)
            .execute(pool)
            .await
            .unwrap();
        for (revision, expected_calls) in [("1:2", calls), ("2:2", calls + 1)] {
            scanner
                .image_observation
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .revision = revision.into();
            service
                .run_update_check_pass(true, &CancellationToken::new())
                .await
                .unwrap();
            if revision == "1:2" {
                assert_eq!(snapshot().await, checked);
            }
            assert_eq!(runtime.apply_calls.lock().unwrap().len(), expected_calls);
        }
        sqlx::query("UPDATE stackreleases SET spec=jsonb_set(spec::jsonb,'{RegistryId}',to_jsonb($2::text)) WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
            .bind(id).bind("00000000-0000-0000-0000-000000000100").execute(pool).await.unwrap();
    }
    sqlx::query("UPDATE stackreleases SET status='Healthy',spec=jsonb_set(spec::jsonb,'{UpdateBehavior}','\"Disabled\"'::jsonb)::json WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
        .bind(id).execute(pool).await.unwrap();
}

async fn verify_selected_apply(pool: &sqlx::PgPool, admin: &ActorPrincipal, id: Uuid) {
    use citadel_stacks::{StackApplyOptions, StackRepository};
    let store = Arc::new(PostgresStackRepository::new(pool.clone()));
    let runtime = Arc::new(CompletingStackRuntime::default());
    let service = StackService::new(
        Arc::new(citadel_server::tasks::stacks::TrackedStackTasks::new(
            citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
        )),
        store.clone(),
        runtime.clone(),
        Arc::new(FixtureBindings),
        Arc::new(NoopStackChangeNotifier),
        CancellationToken::new(),
    );
    let before = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    assert!(
        service
            .apply_selected(
                admin.actor_id,
                true,
                id,
                StackApplyOptions {
                    host_revision: None,
                    git_inputs: None,
                    image_observation: None,
                    source_commit: None,
                    caller: None,
                    expected_version: Some(before.row_version),
                    service_names: vec!["missing".into()]
                }
            )
            .await
            .is_err()
    );
    let mut progress = service
        .apply_selected(
            admin.actor_id,
            true,
            id,
            StackApplyOptions {
                host_revision: None,
                git_inputs: None,
                image_observation: None,
                source_commit: None,
                caller: None,
                expected_version: Some(before.row_version),
                service_names: vec!["web".into()],
            },
        )
        .await
        .unwrap();
    let mut completed = false;
    while let Some(item) = progress.recv().await {
        completed |= item.exit_code == Some(0);
    }
    assert!(completed);
    assert_eq!(
        runtime.apply_calls.lock().unwrap()[0].service_names,
        vec!["web"]
    );
    let snapshot = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    let claim = store
        .claim_apply_versioned(
            admin.actor_id,
            true,
            id,
            None,
            None,
            StackApplyOptions {
                host_revision: None,
                git_inputs: None,
                image_observation: None,
                source_commit: None,
                caller: None,
                expected_version: Some(snapshot.row_version),
                service_names: vec!["web".into()],
            },
        )
        .await
        .unwrap();
    store
        .fail_apply(admin.actor_id, &claim, "transport disconnected", true)
        .await
        .unwrap();
    assert!(
        store
            .complete_apply(admin.actor_id, &claim, &healthy(), &[], None, None)
            .await
            .is_err(),
        "a completion with an old operation version cannot win recovery"
    );
    let recovery = store
        .stale_apply_claims(i64::MAX, 25)
        .await
        .unwrap()
        .into_iter()
        .find(|(_, claim)| claim.stack_id == id)
        .unwrap()
        .1;
    assert_eq!(recovery.service_names, vec!["web"]);
    store
        .complete_apply(admin.actor_id, &recovery, &healthy(), &[], None, None)
        .await
        .unwrap();
    assert!(
        sqlx::query_scalar::<_, Vec<String>>("SELECT applyservices FROM stacks WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
            .is_empty()
    );
}
