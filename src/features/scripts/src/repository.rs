use crate::*;
use chrono::{DateTime, Utc};
use citadel_primitives::ActorId;
use citadel_primitives::WebhookConfig;
use futures_util::future::BoxFuture;
use serde_json::Value;
use uuid::Uuid;

pub trait ScriptRepository: Send + Sync {
    fn permissions<'a>(
        &'a self,
        actor: ActorId,
        ids: &'a [Uuid],
    ) -> BoxFuture<
        'a,
        Result<std::collections::BTreeMap<Uuid, citadel_primitives::PermissionLevel>, ScriptError>,
    >;
    fn create<'a>(
        &'a self,
        actor: ActorId,
        input: &'a ScriptConfiguration,
    ) -> BoxFuture<'a, Result<Script, ScriptError>>;
    fn list<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        tags: &'a [String],
        owner: Option<Uuid>,
    ) -> BoxFuture<'a, Result<Vec<crate::ScriptSummary>, ScriptError>>;
    /// The caller authorizes every distinct target before this read.
    fn execution_specs<'a>(
        &'a self,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<std::collections::BTreeMap<Uuid, ScriptExecutionSpec>, ScriptError>>;
    fn get<'a>(&'a self, id: Uuid) -> BoxFuture<'a, Result<Script, ScriptError>>;
    fn update<'a>(
        &'a self,
        current: &'a Script,
        input: &'a ScriptConfiguration,
        actor: ActorId,
        metadata_only: bool,
    ) -> BoxFuture<'a, Result<Script, ScriptError>>;
    fn rename<'a>(
        &'a self,
        id: Uuid,
        name: &'a str,
        actor: ActorId,
    ) -> BoxFuture<'a, Result<Script, ScriptError>>;
    fn delete<'a>(&'a self, id: Uuid, actor: ActorId) -> BoxFuture<'a, Result<(), ScriptError>>;
    fn enqueue_workflow<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        version: i64,
        node: (Uuid, i32),
        args: &'a serde_json::Value,
    ) -> BoxFuture<'a, Result<ScriptRun, ScriptError>>;
    fn enqueue<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        trigger: &'a str,
        args: &'a Value,
        timeout_seconds: Option<i32>,
    ) -> BoxFuture<'a, Result<ScriptRun, ScriptError>>;
    fn enqueue_with_draft<'a>(
        &'a self,
        actor: ActorId,
        id: Uuid,
        trigger: &'a str,
        args: &'a Value,
        timeout_seconds: Option<i32>,
        draft: Option<&'a ScriptDraft>,
    ) -> BoxFuture<'a, Result<ScriptRun, ScriptError>>;
    fn enqueue_webhook<'a>(
        &'a self,
        id: Uuid,
        expected_webhook: &'a WebhookConfig,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<ScriptRun, ScriptError>>;
    fn claim_next<'a>(
        &'a self,
        stale_before: DateTime<Utc>,
        remote: bool,
    ) -> BoxFuture<'a, Result<ScriptClaimResult, ScriptError>>;
    /// A cancellation request is durable across the queued-to-running transition.
    fn cancellation_requested(&self, run_id: Uuid) -> BoxFuture<'_, Result<bool, ScriptError>>;
    fn defer<'a>(
        &'a self,
        claim: &'a ScriptRunClaim,
    ) -> BoxFuture<'a, Result<ScriptRunStatus, ScriptError>>;
    fn finish<'a>(
        &'a self,
        claim: &'a ScriptRunClaim,
        result: &'a ScriptRunResult,
    ) -> BoxFuture<'a, Result<bool, ScriptError>>;
    fn list_runs<'a>(
        &'a self,
        script_id: Uuid,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ScriptRun>, ScriptError>>;
    /// Narrow reconciliation read; execution payload and logs are fetched only at completion.
    fn run_status(
        &self,
        script_id: Uuid,
        run_id: Uuid,
    ) -> BoxFuture<'_, Result<ScriptRunStatus, ScriptError>>;
    /// Same projection as run history, without source or logs.
    fn get_run_summary(
        &self,
        script_id: Uuid,
        run_id: Uuid,
    ) -> BoxFuture<'_, Result<ScriptRun, ScriptError>>;
    fn get_run<'a>(
        &'a self,
        script_id: Uuid,
        run_id: Uuid,
    ) -> BoxFuture<'a, Result<ScriptRun, ScriptError>>;
    fn enqueue_scheduled<'a>(
        &'a self,
        script_id: Uuid,
        scheduled_minute: DateTime<Utc>,
        max_timeout_seconds: i32,
        access: crate::ScriptExecutionAccess,
    ) -> BoxFuture<'a, Result<Option<ScriptRun>, ScriptError>>;
    fn cancel<'a>(
        &'a self,
        script_id: Uuid,
        run_id: Uuid,
    ) -> BoxFuture<'a, Result<(), ScriptError>>;
}
