use crate::*;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BackupSourceItem {
    pub id: Uuid,
    pub platform_id: Uuid,
    pub volume_name: String,
    pub host_path: Option<String>,
    pub docker_node_id: Option<String>,
    pub node_hostname: Option<String>,
}

impl BackupSourceItem {
    pub fn source_key(&self) -> String {
        match &self.host_path {
            Some(_) => crate::spec::bind_mount_execution_key(
                self.platform_id,
                self.docker_node_id.as_deref(),
            ),
            None => crate::spec::docker_volume_source_key(
                self.platform_id,
                self.docker_node_id.as_deref(),
                &self.volume_name,
            ),
        }
    }

    #[must_use]
    pub fn new(
        platform_id: Uuid,
        volume_name: String,
        docker_node_id: Option<String>,
        node_hostname: Option<String>,
    ) -> Self {
        Self {
            id: Uuid::now_v7(),
            platform_id,
            volume_name,
            host_path: None,
            docker_node_id,
            node_hostname,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BackupSourcePlan {
    pub display_name: String,
    pub items: Vec<BackupSourceItem>,
    pub warnings: Vec<String>,
    pub local_directory: Option<PathBuf>,
}

pub trait CitadelSystemBackupBuilder: Send + Sync {
    /// Errors other than CleanupPending confirm owned processes have stopped and
    /// staging was removed. An interrupted future supplies no cleanup evidence.
    fn build<'a>(
        &'a self,
        run_id: Uuid,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<PathBuf, BackupError>>;
}

pub trait BackupExecutor: Send + Sync {
    fn reconcile_cleanup<'a>(
        &'a self,
        _after: Option<Uuid>,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<Uuid>, BackupError>> {
        Box::pin(async { Ok(None) })
    }

    fn backup_with_progress<'a>(
        &'a self,
        claim: &'a BackupClaim,
        plan: &'a BackupSourcePlan,
        cancellation: &'a CancellationToken,
        _progress: Arc<dyn Fn(BackupLog) + Send + Sync>,
        _on_retention: &'a (dyn Fn() + Sync),
    ) -> BoxFuture<'a, BackupExecutionResult> {
        self.backup(claim, plan, cancellation)
    }
    fn restore_with_progress<'a>(
        &'a self,
        claim: &'a RestoreClaim,
        cancellation: &'a CancellationToken,
        _progress: Arc<dyn Fn(BackupLog) + Send + Sync>,
    ) -> BoxFuture<'a, RestoreExecutionResult> {
        self.restore(claim, cancellation)
    }
    fn repository<'a>(
        &'a self,
        repository: &'a BackupRepository,
        _operation_id: Uuid,
        operation: &'a str,
        location: &'a str,
        platform_id: Option<Uuid>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<BackupLog>, BackupError>>;
    fn backup<'a>(
        &'a self,
        claim: &'a BackupClaim,
        plan: &'a BackupSourcePlan,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, BackupExecutionResult>;
    fn restore<'a>(
        &'a self,
        claim: &'a RestoreClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, RestoreExecutionResult>;
}

pub trait BackupSourcePlanner: Send + Sync {
    fn cleanup_staging<'a>(
        &'a self,
        claim: &'a BackupClaim,
        plan: &'a BackupSourcePlan,
    ) -> BoxFuture<'a, Result<(), BackupError>>;
    fn preview<'a>(
        &'a self,
        kind: policies::read_models::BackupPreviewKind,
        id: Uuid,
        actor: ActorId,
        administrator: bool,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<policies::read_models::BackupSourcePreview, BackupError>>;
    fn validate_source<'a>(
        &'a self,
        source: &'a crate::spec::BackupSourceSpec,
        repository: &'a BackupRepository,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), BackupError>>;
    fn plan<'a>(
        &'a self,
        claim: &'a BackupClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<BackupSourcePlan, BackupError>>;
}

pub trait BackupSecretResolver: Send + Sync {
    fn resolve_many<'a>(
        &'a self,
        ids: &'a [Uuid],
        target: Uuid,
    ) -> BoxFuture<'a, Result<Vec<zeroize::Zeroizing<String>>, BackupError>> {
        Box::pin(async move {
            let mut values = Vec::with_capacity(ids.len());
            for id in ids {
                values.push(self.resolve(*id, target).await?)
            }
            Ok(values)
        })
    }
    fn resolve(
        &self,
        id: Uuid,
        repository_id: Uuid,
    ) -> BoxFuture<'_, Result<zeroize::Zeroizing<String>, BackupError>>;
}

pub trait BackupRunAuthorizer: Send + Sync {
    fn authorize_backup<'a>(
        &'a self,
        claim: &'a BackupClaim,
    ) -> BoxFuture<'a, Result<(), BackupError>>;
    fn authorize_plan<'a>(
        &'a self,
        claim: &'a BackupClaim,
        plan: &'a BackupSourcePlan,
    ) -> BoxFuture<'a, Result<(), BackupError>>;
    fn authorize_restore<'a>(
        &'a self,
        claim: &'a RestoreClaim,
    ) -> BoxFuture<'a, Result<(), BackupError>>;
}

pub trait BackupEntitlements: Send + Sync {
    fn automated_operations(&self) -> BoxFuture<'_, Result<bool, BackupError>>;
}

/// Physical executor identity, shared by all Platform/node aliases.
#[derive(Clone)]
pub struct BackupExecutionHost {
    pub daemon_id: String,
    pub authority_id: Uuid,
    pub generation: u64,
    pub data_slots: u32,
    pub heavy_slots: u32,
}
#[derive(Clone)]
pub struct BackupDataOperation {
    pub platform_id: Uuid,
    pub node_id: Option<String>,
    pub id: Uuid,
    pub repository_id: Uuid,
    pub owner_id: Uuid,
    pub attempt_id: Uuid,
}
pub trait BackupDataAdmission: Send + Sync {
    fn pending_cleanup(
        &self,
        after: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<(BackupDataOperation, BackupExecutionHost)>, BackupError>>;
    fn finish_cleanup<'a>(
        &'a self,
        operation: &'a BackupDataOperation,
        host: &'a BackupExecutionHost,
    ) -> BoxFuture<'a, Result<(), BackupError>>;

    fn reserve<'a>(
        &'a self,
        operation: &'a BackupDataOperation,
        host: &'a BackupExecutionHost,
    ) -> BoxFuture<'a, Result<bool, BackupError>>;
    /// Only authenticated cleanup or a proven pre-execution refusal may release.
    fn release<'a>(
        &'a self,
        operation: &'a BackupDataOperation,
        host: &'a BackupExecutionHost,
    ) -> BoxFuture<'a, Result<(), BackupError>>;
}
