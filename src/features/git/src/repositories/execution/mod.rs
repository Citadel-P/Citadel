mod browser;
mod completion;
mod credentials;
mod discovery;
mod materialization;
mod sync;
use validation::*;
#[cfg(test)]
mod tests;
mod validation;
use super::*;

const MAX_DIRECTORY_ENTRIES: usize = 1_000;

const MAX_STRUCTURED_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

const MAX_TEXT_PREVIEW_BYTES: usize = 1024 * 1024;

const MAX_STACK_SOURCE_FILES: usize = 512;

const MAX_STACK_SOURCE_BYTES: usize = 12 * 1024 * 1024;

pub struct GitRepositoryExecutionService {
    store: Arc<dyn GitRepositoryExecutionPersistence>,
    credentials: Arc<citadel_credentials::CredentialService>,
    cli: Arc<GitCli>,
    cache_root: PathBuf,
    stale_after: Duration,
    on_change: Option<Arc<dyn Fn(Option<Uuid>) + Send + Sync>>,
    completion: tokio::sync::watch::Sender<(u64, Uuid)>,
}

impl GitRepositoryExecutionService {
    #[must_use]
    pub fn new(
        store: Arc<dyn GitRepositoryExecutionPersistence>,
        credentials: Arc<citadel_credentials::CredentialService>,
        cli: Arc<GitCli>,
        cache_root: PathBuf,
        stale_after: Duration,
    ) -> Self {
        Self {
            store,
            credentials,
            cli,
            cache_root,
            stale_after,
            on_change: None,
            completion: tokio::sync::watch::channel((0, Uuid::nil())).0,
        }
    }

    #[must_use]
    pub fn with_change_notifier(
        mut self,
        on_change: Arc<dyn Fn(Option<Uuid>) + Send + Sync>,
    ) -> Self {
        self.on_change = Some(on_change);
        self
    }

    /// Coalescing wake-up after synchronization has committed to storage.
    pub fn subscribe_completion(&self) -> tokio::sync::watch::Receiver<(u64, Uuid)> {
        self.completion.subscribe()
    }

    pub(super) fn changed(&self, owner: Option<Uuid>) {
        if let Some(on_change) = &self.on_change {
            on_change(owner);
        }
    }

    pub async fn source(
        &self,
        id: Uuid,
    ) -> Result<GitRepositorySource, GitRepositoryExecutionError> {
        self.store.get_source(id).await
    }

    #[must_use]
    pub fn cache_path(&self, id: Uuid) -> PathBuf {
        self.cache_root.join(id.to_string())
    }
}
