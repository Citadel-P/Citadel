use crate::*;

pub trait BuildRepository: Send + Sync {
    /// Earliest future retry or queue-expiry deadline; an uncached scheduling hint.
    fn next_retry_at(&self) -> BoxFuture<'_, Result<Option<DateTime<Utc>>, BuildError>>;

    fn health_pools(
        &self,
        after: Uuid,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<BuildAgentPool>, BuildError>>;
    fn record_pool_health<'a>(
        &'a self,
        pool: &'a BuildAgentPool,
        result: &'a BuildPoolCheck,
    ) -> BoxFuture<'a, Result<bool, BuildError>>;
    fn project_permissions<'a>(
        &'a self,
        actor: ActorId,
        ids: &'a [Uuid],
    ) -> BoxFuture<
        'a,
        Result<
            std::collections::BTreeMap<Uuid, citadel_primitives::EffectivePermission>,
            BuildError,
        >,
    >;
    fn create_pool<'a>(
        &'a self,
        actor: ActorId,
        input: &'a BuildAgentPoolConfiguration,
    ) -> BoxFuture<'a, Result<BuildAgentPool, BuildError>>;
    fn list_pools<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        tags: &'a [String],
        owner: Option<Uuid>,
    ) -> BoxFuture<'a, Result<Vec<BuildAgentPool>, BuildError>>;
    fn get_pool<'a>(&'a self, id: Uuid) -> BoxFuture<'a, Result<BuildAgentPool, BuildError>>;
    fn pool_permissions<'a>(
        &'a self,
        actor: ActorId,
        ids: &'a [Uuid],
    ) -> BoxFuture<
        'a,
        Result<std::collections::BTreeMap<Uuid, citadel_primitives::PermissionLevel>, BuildError>,
    >;
    fn archive_pool<'a>(
        &'a self,
        id: Uuid,
        actor: ActorId,
    ) -> BoxFuture<'a, Result<(), BuildError>>;
    fn update_pool<'a>(
        &'a self,
        current: &'a BuildAgentPool,
        input: &'a BuildAgentPoolConfiguration,
        actor: ActorId,
    ) -> BoxFuture<'a, Result<BuildAgentPool, BuildError>>;
    fn claim_pool_test(
        &self,
        id: Uuid,
        actor: ActorId,
    ) -> BoxFuture<'_, Result<BuildAgentPool, BuildError>>;
    fn finish_pool_test<'a>(
        &'a self,
        claim: &'a BuildAgentPool,
        result: &'a BuildPoolCheck,
    ) -> BoxFuture<'a, Result<BuildAgentPool, BuildError>>;
    fn create<'a>(
        &'a self,
        actor: ActorId,
        input: &'a BuildProjectConfiguration,
    ) -> BoxFuture<'a, Result<BuildProject, BuildError>>;
    fn list<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        tags: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<BuildProject>, BuildError>>;
    fn get<'a>(&'a self, id: Uuid) -> BoxFuture<'a, Result<BuildProject, BuildError>> {
        self.get_matching_project(id, &[])
    }
    fn get_matching_project<'a>(
        &'a self,
        id: Uuid,
        tags: &'a [String],
    ) -> BoxFuture<'a, Result<BuildProject, BuildError>>;
    fn update<'a>(
        &'a self,
        current: &'a BuildProject,
        input: &'a BuildProjectConfiguration,
        actor: ActorId,
        metadata_only: bool,
    ) -> BoxFuture<'a, Result<BuildProject, BuildError>>;
    fn archive<'a>(&'a self, id: Uuid, actor: ActorId) -> BoxFuture<'a, Result<(), BuildError>>;
    fn enqueue<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        trigger: &'a str,
    ) -> BoxFuture<'a, Result<BuildRun, BuildError>>;
    fn enqueue_workflow(
        &self,
        actor: ActorId,
        id: Uuid,
        revision: i64,
        step: (Uuid, i32),
    ) -> BoxFuture<'_, Result<BuildRun, BuildError>>;
    fn enqueue_webhook<'a>(
        &'a self,
        current: &'a BuildProject,
        branch: &'a str,
        commit: Option<&'a str>,
    ) -> BoxFuture<'a, Result<BuildRun, BuildError>>;
    fn claim_next<'a>(
        &'a self,
        stale_before: DateTime<Utc>,
    ) -> BoxFuture<'a, Result<BuildClaimOutcome, BuildError>>;
    /// Atomically finish the owned active attempt and enqueue its optional observation.
    /// A Queued capacity-wait result instead defers proven-not-started work,
    /// preserving its pinned commit and original queue deadline.
    /// `false` means the run no longer owns the project or is no longer active;
    /// a replaced attempt also returns `false`. Callers may read terminal state
    /// but must not retry a no-op as a write error.
    fn finish<'a>(
        &'a self,
        claim: &'a BuildClaim,
        result: &'a BuildExecutionResult,
        observation: Option<&'a citadel_alerts::AlertObservation>,
    ) -> BoxFuture<'a, Result<bool, BuildError>>;
    fn list_runs<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        project_id: Option<Uuid>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<BuildRun>, BuildError>>;
    /// Resolve the permission resource without loading execution details.
    fn run_project_id(&self, id: Uuid) -> BoxFuture<'_, Result<Uuid, BuildError>>;
    fn get_run<'a>(&'a self, id: Uuid) -> BoxFuture<'a, Result<BuildRun, BuildError>>;
    fn logs<'a>(&'a self, id: Uuid) -> BoxFuture<'a, Result<Vec<BuildLogEntry>, BuildError>>;
    /// Append redacted output only while this attempt owns the active run/project.
    fn append_log<'a>(
        &'a self,
        run_id: Uuid,
        attempt_id: Uuid,
        log: &'a BuildLog,
    ) -> BoxFuture<'a, Result<BuildLogEntry, BuildError>>;
    /// Append one bounded batch under the same attempt fence, before publication.
    fn append_logs<'a>(
        &'a self,
        run_id: Uuid,
        attempt_id: Uuid,
        logs: &'a [BuildLog],
    ) -> BoxFuture<'a, Result<Vec<BuildLogEntry>, BuildError>> {
        Box::pin(async move {
            let mut entries = Vec::with_capacity(logs.len());
            for log in logs {
                entries.push(self.append_log(run_id, attempt_id, log).await?);
            }
            Ok(entries)
        })
    }
    fn cancel_queued<'a>(&'a self, id: Uuid) -> BoxFuture<'a, Result<bool, BuildError>>;
}
