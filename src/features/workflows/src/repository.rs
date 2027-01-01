use crate::{Run, Settlement, Targets, WorkflowError};
use citadel_primitives::ActorId;
use futures_util::future::BoxFuture;
use uuid::Uuid;

pub type ResultOf<'a, T> = BoxFuture<'a, Result<T, WorkflowError>>;

pub trait WorkflowChangeNotifier: Send + Sync {
    fn definition_changed(&self, actor: ActorId, id: Uuid);
    fn run_changed(&self, actor: ActorId, id: Uuid, activity_resource: Option<Uuid>);
}

pub trait WorkflowEntitlements: Send + Sync {
    fn automated_operations(&self) -> ResultOf<'_, bool>;
}

pub trait WorkflowDefinitions: Send + Sync {
    fn definition(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
    ) -> ResultOf<'_, Option<crate::Definition>>;
    fn catalog<'a>(
        &'a self,
        actor: ActorId,
        admin: bool,
        target: Option<crate::WorkflowTarget>,
        tags: &'a [String],
    ) -> ResultOf<'a, Vec<crate::WorkflowSummary>>;
    fn put(&self, actor: ActorId, d: crate::Definition) -> ResultOf<'_, crate::Definition>;
    fn remove(&self, actor: ActorId, id: Uuid, version: i64) -> ResultOf<'_, ()>;
}
pub trait WorkflowRepository: WorkflowDefinitions + crate::WorkflowTriggers {
    fn state_status<'a>(
        &'a self,
        actor: ActorId,
        run: Uuid,
        index: i32,
        target: Uuid,
        operation: &'a str,
    ) -> ResultOf<'a, Option<crate::Outcome>>;
    fn lifecycle_revision(&self, id: Uuid, platform: Option<Uuid>) -> ResultOf<'_, i64>;
    fn git_revision(&self, repository: Uuid) -> ResultOf<'_, i64>;
    fn git_result<'a>(
        &'a self,
        actor: ActorId,
        run: Uuid,
        index: i32,
        repository: Uuid,
        operation: &'a str,
    ) -> ResultOf<'a, Option<crate::Completion>>;
    fn build_result(
        &self,
        actor: ActorId,
        workflow: Uuid,
        project: Uuid,
        run: Uuid,
    ) -> ResultOf<'_, Option<crate::Completion>>;
    fn script_result(
        &self,
        actor: ActorId,
        script: Uuid,
        run: Uuid,
    ) -> ResultOf<'_, Option<crate::Completion>>;
    fn deployment_result<'a>(
        &'a self,
        actor: ActorId,
        target: Uuid,
        operation: &'a str,
    ) -> ResultOf<'a, Option<crate::Completion>>;
    fn insert_plan(
        &self,
        id: Uuid,
        actor: ActorId,
        targets: Targets,
        stack_version: i64,
        policy_version: i64,
        plan: Option<crate::Plan>,
    ) -> ResultOf<'_, Run>;
    fn insert(
        &self,
        id: Uuid,
        actor: ActorId,
        targets: Targets,
        stack_version: i64,
        policy_version: i64,
    ) -> ResultOf<'_, Run> {
        self.insert_plan(id, actor, targets, stack_version, policy_version, None)
    }
    fn find(&self, actor: ActorId, id: Uuid) -> ResultOf<'_, Option<Run>>;
    fn list(
        &self,
        actor: ActorId,
        admin: bool,
        run_id: Option<Uuid>,
        active_stack_id: Option<Uuid>,
    ) -> ResultOf<'_, Vec<Run>>;
    /// Read-only summaries omit graph, step outputs and snapshot evidence.
    fn summaries(
        &self,
        actor: ActorId,
        admin: bool,
        definition: Option<Uuid>,
    ) -> ResultOf<'_, Vec<Run>>;
    fn definition_runs(&self, actor: ActorId, admin: bool, id: Uuid) -> ResultOf<'_, Vec<Run>>;
    fn cancel(&self, actor: ActorId, id: Uuid) -> ResultOf<'_, Run>;
    fn next_trigger(&self) -> ResultOf<'_, Option<chrono::DateTime<chrono::Utc>>>;
    fn next_check<'a>(
        &'a self,
        busy: &'a [Uuid],
    ) -> ResultOf<'a, Option<chrono::DateTime<chrono::Utc>>>;
    /// The Core lease holder excludes its active controllers even after a
    /// child completion or cancellation makes a run due again.
    fn due<'a>(&'a self, busy: &'a [Uuid]) -> ResultOf<'a, Option<Run>>;
    fn save<'a>(&'a self, run: &'a Run) -> ResultOf<'a, bool>;
    fn settlement<'a>(&'a self, run: &'a Run) -> ResultOf<'a, Option<Settlement>>;
}

pub trait WorkflowAlerts: Send + Sync {
    fn validate(
        &self,
        id: Uuid,
        kind: citadel_alerts::AlertType,
        stack: Option<Uuid>,
    ) -> ResultOf<'_, ()>;
    /// Commit the selected rule's evaluation and the run's alert result together.
    fn evaluate<'a>(&'a self, run: &'a Run, authorized: bool) -> ResultOf<'a, ()>;
}
