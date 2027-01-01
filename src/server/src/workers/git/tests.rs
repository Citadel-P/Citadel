use super::runtime::*;
use citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_git::*;
use citadel_primitives::ActorId;
use citadel_primitives::WebhookConfig;
use futures_util::future::BoxFuture;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Default)]
struct SlowStore {
    delay: Duration,
    calls: AtomicUsize,
    completed: AtomicUsize,
    schedules: AtomicUsize,
}
impl GitRepositoryExecutionPersistence for SlowStore {
    fn enqueue_workflow(
        &self,
        _actor: ActorId,
        _id: Uuid,
        _revision: i64,
        _step: (Uuid, i32),
    ) -> BoxFuture<'_, Result<(), GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn enqueue_build<'a>(
        &'a self,
        _: ActorId,
        _: Uuid,
        _: &'a str,
        _: i64,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn enqueue_webhook<'a>(
        &'a self,
        _: citadel_primitives::ActorId,
        _: Uuid,
        _: &'a str,
        _: &'a WebhookConfig,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn claim_next(
        &self,
        _: chrono::DateTime<chrono::Utc>,
    ) -> BoxFuture<'_, Result<Option<GitSyncClaim>, GitRepositoryExecutionError>> {
        Box::pin(async {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            self.completed.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        })
    }
    fn enqueue_due(
        &self,
        _: usize,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, GitRepositoryExecutionError>> {
        Box::pin(async {
            self.schedules.fetch_add(1, Ordering::SeqCst);
            Ok(vec![])
        })
    }
    fn get_source(
        &self,
        _: Uuid,
    ) -> BoxFuture<'_, Result<GitRepositorySource, GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn enqueue_sync<'a>(
        &'a self,
        _: ActorId,
        _: Uuid,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn complete<'a>(
        &'a self,
        _: &'a GitSyncClaim,
        _: &'a SyncResult,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn fail<'a>(
        &'a self,
        _: &'a GitSyncClaim,
        _: &'a str,
    ) -> BoxFuture<'a, Result<(), GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn get_ref<'a>(
        &'a self,
        _: Uuid,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Option<GitRepositoryRef>, GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn list_refs(
        &self,
        _: Uuid,
    ) -> BoxFuture<'_, Result<Vec<GitRepositoryRef>, GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn resolve_reference<'a>(
        &'a self,
        _: Uuid,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, GitRepositoryExecutionError>> {
        unreachable!()
    }
    fn get_webhook(
        &self,
        _: Uuid,
    ) -> BoxFuture<'_, Result<Option<WebhookConfig>, GitRepositoryExecutionError>> {
        unreachable!()
    }
}

#[tokio::test(start_paused = true)]
async fn schedule_ticks_do_not_drop_an_in_flight_execution() {
    // Credentials and the CLI are never reached by this pending store read.
    // A lazy pool keeps this a deterministic scheduler unit test without I/O.
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused:unused@localhost/unused")
        .unwrap();
    let accounts = Arc::new(citadel_credentials::CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool)),
        Arc::new(AesGcmSecretProtector::new(&[91; 32]).unwrap()),
    ));
    let store = Arc::new(SlowStore {
        delay: Duration::from_secs(120),
        ..Default::default()
    });
    let service = Arc::new(GitRepositoryExecutionService::new(
        store.clone(),
        accounts,
        Arc::new(GitCli::new(
            std::sync::Arc::new(citadel_processes::SystemProcess),
            std::sync::Arc::new(
                citadel_adapters::filesystem::git_workspace::LocalGitWorkspace::new(
                    citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
                ),
            ),
            Duration::from_secs(300),
        )),
        std::env::temp_dir(),
        Duration::from_secs(300),
    ));
    let cancellation = CancellationToken::new();
    let (_sender, wake) = tokio::sync::watch::channel(());
    let worker = tokio::spawn(git_repository_sync(
        citadel_runtime::admission::AdmissionGate::default(),
        cancellation.clone(),
        service,
        wake,
    ));
    tokio::task::yield_now().await;
    // Cross the staggered scheduler deadline before the execution completes.
    // Advancing straight to 120s makes both select branches ready together.
    for seconds in [61, 59] {
        tokio::time::advance(Duration::from_secs(seconds)).await;
        tokio::task::yield_now().await;
    }
    assert_eq!(store.calls.load(Ordering::SeqCst), 1);
    assert_eq!(store.completed.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.schedules.load(Ordering::SeqCst),
        0,
        "the execution worker must never act as a second scheduler"
    );
    cancellation.cancel();
    worker.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn idle_git_waits_for_committed_signals_with_a_bounded_fallback() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused:unused@localhost/unused")
        .unwrap();
    let accounts = Arc::new(citadel_credentials::CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool)),
        Arc::new(AesGcmSecretProtector::new(&[91; 32]).unwrap()),
    ));
    let store = Arc::new(SlowStore::default());
    let service = Arc::new(GitRepositoryExecutionService::new(
        store.clone(),
        accounts,
        Arc::new(GitCli::new(
            Arc::new(citadel_processes::SystemProcess),
            std::sync::Arc::new(
                citadel_adapters::filesystem::git_workspace::LocalGitWorkspace::new(
                    citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
                ),
            ),
            Duration::from_secs(300),
        )),
        std::env::temp_dir(),
        Duration::from_secs(300),
    ));
    let cancel = CancellationToken::new();
    let (sender, wake) = tokio::sync::watch::channel(());
    let worker = tokio::spawn(git_repository_sync(
        citadel_runtime::admission::AdmissionGate::default(),
        cancel.clone(),
        service,
        wake,
    ));
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
    let initial = store.calls.load(Ordering::SeqCst);
    tokio::time::advance(Duration::from_secs(10)).await;
    tokio::task::yield_now().await;
    assert_eq!(
        store.calls.load(Ordering::SeqCst),
        initial,
        "no two-second claim polling"
    );
    sender.send_modify(|_| {});
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
    assert_eq!(store.calls.load(Ordering::SeqCst), initial + 1);
    tokio::time::advance(Duration::from_secs(31)).await;
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        store.calls.load(Ordering::SeqCst),
        initial + 2,
        "lost notifications fall back within 30 seconds"
    );
    cancel.cancel();
    worker.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn maintenance_keeps_git_queued_and_does_not_drop_an_admitted_execution() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused:unused@localhost/unused")
        .unwrap();
    let store = Arc::new(SlowStore {
        delay: Duration::from_secs(120),
        ..Default::default()
    });
    let accounts = Arc::new(citadel_credentials::CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool)),
        Arc::new(AesGcmSecretProtector::new(&[91; 32]).unwrap()),
    ));
    let service = Arc::new(GitRepositoryExecutionService::new(
        store.clone(),
        accounts,
        Arc::new(GitCli::new(
            Arc::new(citadel_processes::SystemProcess),
            Arc::new(
                citadel_adapters::filesystem::git_workspace::LocalGitWorkspace::new(
                    citadel_runtime::DynamicTasks::new(CancellationToken::new()),
                ),
            ),
            Duration::from_secs(300),
        )),
        std::env::temp_dir(),
        Duration::from_secs(300),
    ));
    let admission = citadel_runtime::admission::AdmissionGate::default();
    let first = Uuid::now_v7();
    admission.close(first).unwrap();
    let cancel = CancellationToken::new();
    let (_sender, wake) = tokio::sync::watch::channel(());
    let worker = tokio::spawn(git_repository_sync(
        admission.clone(),
        cancel.clone(),
        service,
        wake,
    ));
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(180)).await;
    tokio::task::yield_now().await;
    assert_eq!(store.calls.load(Ordering::SeqCst), 0);
    assert_eq!(store.schedules.load(Ordering::SeqCst), 0);
    admission.reopen(first).unwrap();
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
    assert_eq!(store.calls.load(Ordering::SeqCst), 1);
    let second = Uuid::now_v7();
    admission.close(second).unwrap();
    assert!(matches!(
        admission
            .drain(second, Duration::from_millis(1), &cancel)
            .await,
        Err(citadel_runtime::admission::AdmissionError::Busy(_))
    ));
    assert!(!cancel.is_cancelled());
    tokio::time::advance(Duration::from_secs(120)).await;
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
    assert_eq!(store.completed.load(Ordering::SeqCst), 1);
    assert_eq!(store.calls.load(Ordering::SeqCst), 1);
    admission
        .drain(second, Duration::from_secs(1), &cancel)
        .await
        .unwrap();
    cancel.cancel();
    worker.await.unwrap().unwrap();
}
