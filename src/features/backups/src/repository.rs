use crate::*;

pub struct BackupRepositoryOperation<'a> {
    pub operation_id: Uuid,
    pub operation: &'a str,
    pub location: &'a str,
    pub platform_id: Option<Uuid>,
    pub succeeded: bool,
    pub message: Option<&'a str>,
}

/// Restrict maintenance claims to children of already committed copy operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreClaimScope {
    All,
    ResourceCopies,
}

pub trait BackupPersistence: Send + Sync {
    /// Renew only the current owner. Expiry never authorizes takeover of work
    /// whose cleanup has not been confirmed.
    fn renew_leases(
        &self,
        repository: Uuid,
        owner: Uuid,
        attempt: Uuid,
    ) -> BoxFuture<'_, Result<bool, BackupError>>;
    fn defer_backup<'a>(
        &'a self,
        claim: &'a BackupClaim,
    ) -> BoxFuture<'a, Result<bool, BackupError>>;

    fn defer_restore<'a>(
        &'a self,
        claim: &'a RestoreClaim,
    ) -> BoxFuture<'a, Result<bool, BackupError>>;

    fn create_repository<'a>(
        &'a self,
        actor: ActorId,
        input: &'a BackupRepositoryConfiguration,
    ) -> BoxFuture<'a, Result<BackupRepository, BackupError>>;
    fn list_repositories(
        &self,
        actor: ActorId,
        administrator: bool,
        owner: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<BackupRepository>, BackupError>>;
    fn get_repository(&self, id: Uuid) -> BoxFuture<'_, Result<BackupRepository, BackupError>>;
    fn update_repository<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        patch: &'a Value,
    ) -> BoxFuture<'a, Result<BackupRepository, BackupError>>;
    fn commit_repository_credentials<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        operation_id: Uuid,
        row_version: i64,
        credentials: &'a BackupRepositoryCredentials,
    ) -> BoxFuture<'a, Result<BackupRepository, BackupError>>;
    fn archive_repository(&self, id: Uuid) -> BoxFuture<'_, Result<(), BackupError>>;
    fn record_repository_operation<'a>(
        &'a self,
        id: Uuid,
        result: BackupRepositoryOperation<'a>,
    ) -> BoxFuture<'a, Result<(BackupRepository, BackupRepositoryValidation), BackupError>>;
    fn acquire_repository_operation(
        &self,
        repository_id: Uuid,
        operation_id: Uuid,
        operation: &str,
        expires_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<bool, BackupError>>;
    fn release_repository_operation(
        &self,
        repository_id: Uuid,
        operation_id: Uuid,
    ) -> BoxFuture<'_, Result<(), BackupError>>;
    fn create_policy<'a>(
        &'a self,
        actor: ActorId,
        input: &'a BackupPolicyConfiguration,
    ) -> BoxFuture<'a, Result<BackupPolicy, BackupError>>;
    fn list_policies<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        owner: Option<Uuid>,
        tag_names: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<BackupPolicy>, BackupError>>;
    fn get_policy(&self, id: Uuid) -> BoxFuture<'_, Result<BackupPolicy, BackupError>>;
    fn update_policy<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        row_version: i64,
        input: &'a BackupPolicyConfiguration,
    ) -> BoxFuture<'a, Result<BackupPolicy, BackupError>>;
    fn platform_summaries<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        platform_ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<Vec<runs::read_models::PlatformBackupSummary>, BackupError>>;
    fn rename_policy<'a>(
        &'a self,
        actor: ActorId,
        input: &'a policies::metadata::RenameBackupPolicyInput,
    ) -> BoxFuture<'a, Result<BackupPolicy, BackupError>>;
    fn update_policy_description<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        description: Option<&'a str>,
    ) -> BoxFuture<'a, Result<BackupPolicy, BackupError>>;
    fn archive_policy(&self, id: Uuid) -> BoxFuture<'_, Result<(), BackupError>>;
    fn enqueue_backup(
        &self,
        actor: ActorId,
        policy_id: Uuid,
        trigger: &str,
        expected_row_version: Option<i64>,
    ) -> BoxFuture<'_, Result<BackupRun, BackupError>>;
    fn enqueue_workflow_backup(
        &self,
        actor: ActorId,
        policy_id: Uuid,
        policy_version: i64,
        run: Uuid,
    ) -> BoxFuture<'_, Result<BackupRun, BackupError>>;
    fn enqueue_webhook<'a>(
        &'a self,
        policy_id: Uuid,
        expected_webhook: &'a citadel_primitives::WebhookConfig,
    ) -> BoxFuture<'a, Result<BackupRun, BackupError>>;
    fn enqueue_scheduled_backup(
        &self,
        policy_id: Uuid,
        scheduled_minute: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<bool, BackupError>>;
    fn claim_backup(
        &self,
        stale_before: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<Option<BackupClaim>, BackupError>>;
    fn prepare_backup_items<'a>(
        &'a self,
        claim: &'a BackupClaim,
        plan: &'a BackupSourcePlan,
    ) -> BoxFuture<'a, Result<(), BackupError>>;
    /// Returns true only for a committed Running -> terminal transition.
    /// On false, read persisted state before publishing terminal progress.
    fn finish_backup<'a>(
        &'a self,
        claim: &'a BackupClaim,
        result: &'a BackupExecutionResult,
    ) -> BoxFuture<'a, Result<bool, BackupError>>;
    fn list_runs(
        &self,
        actor: ActorId,
        administrator: bool,
        policy_id: Option<Uuid>,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<BackupRun>, BackupError>>;
    /// Resolve the permission resource without loading items or execution details.
    fn run_policy_id(&self, id: Uuid) -> BoxFuture<'_, Result<Uuid, BackupError>>;
    fn restore_policy_id(&self, id: Uuid) -> BoxFuture<'_, Result<Uuid, BackupError>>;
    fn get_run(&self, id: Uuid) -> BoxFuture<'_, Result<BackupRun, BackupError>>;
    fn backup_logs(&self, id: Uuid) -> BoxFuture<'_, Result<Vec<BackupLog>, BackupError>>;
    fn cancel_backup(&self, id: Uuid) -> BoxFuture<'_, Result<bool, BackupError>>;
    fn enqueue_restore(
        &self,
        request: BackupRestoreRequest,
    ) -> BoxFuture<'_, Result<BackupRestoreRun, BackupError>>;
    fn claim_restore(
        &self,
        stale_before: DateTime<Utc>,
        scope: RestoreClaimScope,
    ) -> BoxFuture<'_, Result<Option<RestoreClaim>, BackupError>>;
    /// Returns true only for a committed Running -> terminal transition.
    /// On false, recovery/removal may have superseded this result.
    fn finish_restore<'a>(
        &'a self,
        claim: &'a RestoreClaim,
        result: &'a RestoreExecutionResult,
    ) -> BoxFuture<'a, Result<bool, BackupError>>;
    fn list_restores(
        &self,
        actor: ActorId,
        administrator: bool,
        backup_run_id: Option<Uuid>,
        policy_id: Option<Uuid>,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<BackupRestoreRun>, BackupError>>;
    fn get_restore(&self, id: Uuid) -> BoxFuture<'_, Result<BackupRestoreRun, BackupError>>;
    fn restore_logs(&self, id: Uuid) -> BoxFuture<'_, Result<Vec<BackupLog>, BackupError>>;
    fn cancel_restore(&self, id: Uuid) -> BoxFuture<'_, Result<bool, BackupError>>;
}
