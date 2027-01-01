use crate::*;
use citadel_activities::ActivityEventInfo;
use citadel_primitives::ActorId;
use citadel_primitives::AuthorizedResource;
use futures_util::future::BoxFuture;
use uuid::Uuid;

/// Identifies the release configuration and healthy Git ref evaluated by a scheduled check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitCheckInputs {
    pub release_revision: Uuid,
    pub ref_revision: Uuid,
}

pub struct StackCheckCandidate {
    pub id: Uuid,
    pub work: StackCheckWork,
}

pub enum StackCheckWork {
    Images,
    CompareGit(GitCheckInputs),
    PendingGit(GitCheckInputs, i64),
}

pub enum StackStateOutcome<'a> {
    Completed,
    Failed(&'a str),
    Unconfirmed(&'a str),
}

pub trait StackRepository: Send + Sync {
    /// Recheck current Host access. None requires type-wide Stack permissions.
    fn authorize_host_files(
        &self,
        _actor: ActorId,
        _administrator: bool,
        _platform: Uuid,
        _stack: Option<Uuid>,
    ) -> BoxFuture<'_, Result<(), StackError>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }

    /// Reject known conflicts before publishing a new directory on the executor.
    fn check_host_creation<'a>(
        &'a self,
        _actor: ActorId,
        _administrator: bool,
        _input: &'a CreateStack,
        _daemon: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }

    fn activity_files(
        &self,
        _actor: ActorId,
        _administrator: bool,
        _id: Uuid,
        _query: crate::files::ActivityFilesQuery,
    ) -> BoxFuture<'_, Result<Vec<crate::files::FileComparison>, StackError>> {
        Box::pin(async { Err(StackError::NotFound) })
    }
    fn release_files(
        &self,
        _actor: ActorId,
        _administrator: bool,
        _id: Uuid,
        _query: crate::host::ReleaseFilesQuery,
    ) -> BoxFuture<'_, Result<Vec<crate::files::FileComparison>, StackError>> {
        Box::pin(async { Err(StackError::NotFound) })
    }
    /// Encrypted original inputs for the last full Apply, or the initial link until then.
    fn host_reference(
        &self,
        _id: Uuid,
        _applied_only: bool,
    ) -> BoxFuture<'_, Result<Option<crate::host::HostSnapshot>, StackError>> {
        Box::pin(async { Err(StackError::NotFound) })
    }
    fn host_candidates(
        &self,
        _after: Option<Uuid>,
        _limit: i64,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, StackError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// Return the committed Stack version and any warning after the file writes.
    /// A link warning can occur even when the settings update succeeded.
    fn record_host_save<'a>(
        &'a self,
        _actor: ActorId,
        _stack: &'a Stack,
        _disk: &'a crate::host::HostSnapshot,
        _changed: &'a [String],
        _edits: &'a [crate::host::HostEdit],
        _settings: Option<&'a crate::host::HostSettingsUpdate>,
    ) -> BoxFuture<'a, Result<(i64, Option<StackError>), StackError>> {
        Box::pin(async { Err(StackError::NotFound) })
    }
    fn record_host_check(
        &self,
        _id: Uuid,
        _version: i64,
        _problem: Option<String>,
        _changed: Vec<String>,
    ) -> BoxFuture<'_, Result<bool, StackError>> {
        Box::pin(async { Err(StackError::NotFound) })
    }
    fn detach(
        &self,
        _actor: ActorId,
        _admin: bool,
        _id: Uuid,
        _version: i64,
        _confirmation: String,
    ) -> BoxFuture<'_, Result<(), StackError>> {
        Box::pin(async { Err(StackError::NotFound) })
    }
    fn refresh_host_members(
        &self,
        _actor: ActorId,
        _admin: bool,
        _id: Uuid,
        _version: i64,
        _claim: StackImportClaim,
    ) -> BoxFuture<'_, Result<(), StackError>> {
        Box::pin(async { Err(StackError::NotFound) })
    }
    fn can_read_platform(
        &self,
        actor: ActorId,
        platform: Uuid,
    ) -> BoxFuture<'_, Result<bool, StackError>>;

    fn update_check_candidates(
        &self,
        after: Uuid,
        images: bool,
        limit: i64,
        reference: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<StackCheckCandidate>, StackError>>;
    fn pending_git_action(
        &self,
        id: Uuid,
        row_version: i64,
        inputs: GitCheckInputs,
    ) -> BoxFuture<'_, Result<Option<crate::StackUpdateAction>, StackError>>;
    fn claim_git_apply_retry(
        &self,
        id: Uuid,
        row_version: i64,
        inputs: GitCheckInputs,
    ) -> BoxFuture<'_, Result<bool, StackError>>;
    fn save_update_check<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        expected: &'a crate::Stack,
        check: &'a crate::StackUpdateCheck,
        git_inputs: Option<GitCheckInputs>,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn claim_apply_versioned(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        rollback: Option<Uuid>,
        webhook: Option<Uuid>,
        options: crate::StackApplyOptions,
    ) -> BoxFuture<'_, Result<StackOperationClaim, StackError>> {
        if options.expected_version.is_some() || !options.service_names.is_empty() {
            return Box::pin(async {
                Err(StackError::Conflict(
                    "Versioned Stack Apply is unavailable.".into(),
                ))
            });
        }
        self.claim_apply(actor, administrator, id, rollback, webhook)
    }
    fn enqueue_webhook<'a>(
        &'a self,
        expected: &'a crate::Stack,
        commit: Option<&'a str>,
        compare_paths: bool,
    ) -> BoxFuture<'a, Result<StackWebhookOutcome, StackError>>;
    fn record_webhook_revision<'a>(
        &'a self,
        job: Uuid,
        claim: &'a StackOperationClaim,
        commit: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn ready_webhooks(
        &self,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<crate::StackWebhookJob>, StackError>>;
    /// Reserve one branch lookup and return the Stack version it observes.
    fn reserve_webhook(&self, id: Uuid) -> BoxFuture<'_, Result<Option<i64>, StackError>>;
    fn discard_webhook(&self, id: Uuid) -> BoxFuture<'_, Result<(), StackError>>;
    /// Re-queue a commit-less job whose branch lookup failed, with backoff, and close
    /// it after the bounded number of attempts.
    fn defer_webhook<'a>(
        &'a self,
        _job: Uuid,
        _error: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async { Ok(()) })
    }
    /// Delete an unstarted commit-less job when `head` is the last successful full
    /// Apply of the same configuration. Returns whether the job was settled.
    fn settle_redundant_webhook<'a>(
        &'a self,
        _job: Uuid,
        _head: &'a str,
        _expected_version: i64,
    ) -> BoxFuture<'a, Result<bool, StackError>> {
        Box::pin(async { Ok(false) })
    }
    fn record_drift<'a>(
        &'a self,
        expected: &'a crate::StackDriftContext,
        status: StackReleaseStatus,
        info: ActivityEventInfo,
    ) -> BoxFuture<'a, Result<bool, StackError>>;
    fn drift_monitor_candidates(
        &self,
        after: Option<Uuid>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<crate::StackDriftContext>, StackError>>;
    fn list_authorized<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        filter: &'a StackFilter,
    ) -> BoxFuture<'a, Result<Vec<AuthorizedResource<crate::Stack>>, StackError>>;
    fn files(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        request: crate::files::FileRequest,
    ) -> BoxFuture<'_, Result<Vec<crate::files::StackFile>, StackError>>;
    fn get_authorized(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<AuthorizedResource<crate::Stack>, StackError>>;
    fn create<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        input: &'a CreateStack,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Stack>, StackError>>;
    fn update<'a>(
        &'a self,
        caller: crate::StackCaller,
        administrator: bool,
        id: Uuid,
        expected_row_version: i64,
        input: &'a UpdateStack,
        spec: &'a StackSpec,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Stack>, StackError>>;
    fn update_metadata<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        description: Option<&'a str>,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Stack>, StackError>>;
    fn rename<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        name: &'a str,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Stack>, StackError>>;
    fn releases(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<StackRelease>, StackError>>;
    fn claim_apply(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        rollback_release_id: Option<Uuid>,
        webhook_job_id: Option<Uuid>,
    ) -> BoxFuture<'_, Result<StackOperationClaim, StackError>>;
    fn record_apply_finding<'a>(
        &'a self,
        stack: Uuid,
        release: Uuid,
        version: i64,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    /// Persist the resolved Git revision and update the claim's release ID
    /// before generating runtime ownership labels.
    fn record_apply_source<'a>(
        &'a self,
        claim: &'a mut StackOperationClaim,
        source: &'a crate::StackReleaseSource,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn complete_apply<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        result: &'a StackRuntimeResult,
        bindings: &'a [crate::ResourceBindingSnapshot],
        source: Option<&'a crate::StackReleaseSource>,
        container_ids: Option<&'a AppliedStackContainers>,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    /// Rejected before Docker could change any of the selected services.
    fn reject_apply<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        message: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn fail_apply<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        message: &'a str,
        unknown: bool,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn expire_apply<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        message: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn stale_apply_claims(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackOperationClaim)>, StackError>>;
    fn stale_delete_claims(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackDeletionClaim)>, StackError>>;
    fn claim_delete<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<Vec<StackDeletionClaim>, StackError>>;
    fn complete_delete<'a>(
        &'a self,
        actor: ActorId,
        claims: &'a [StackDeletionClaim],
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn release_delete<'a>(&'a self, ids: &'a [Uuid]) -> BoxFuture<'a, Result<(), StackError>>;
    fn claim_state<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        ids: &'a [Uuid],
        action: crate::StackAction,
    ) -> BoxFuture<'a, Result<Vec<StackStateClaim>, StackError>>;
    fn claim_workflow_state(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        action: StackAction,
        version: i64,
        node: (Uuid, i32),
    ) -> BoxFuture<'_, Result<Vec<StackStateClaim>, StackError>>;
    fn complete_state<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackStateClaim,
        status: StackReleaseStatus,
        container_ids: &'a [String],
        outcome: StackStateOutcome<'a>,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn release_state<'a>(
        &'a self,
        claims: &'a [StackStateClaim],
        rejection: Option<crate::StackStateRejection<'a>>,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn settle_repair<'a>(
        &'a self,
        stack: Uuid,
        operation: Uuid,
        outcome: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn stale_state_claims(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackStateClaim)>, StackError>>;
    fn import<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        input: &'a ImportComposeProject,
        claim: &'a StackImportClaim,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Stack>, StackError>>;
    fn find_import_owner(
        &self,
        platform_id: Uuid,
        project_name: &str,
    ) -> BoxFuture<'_, Result<Option<Uuid>, StackError>>;
}
