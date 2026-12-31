use crate::{Run, Settlement, Targets, WorkflowError};
use citadel_primitives::ActorId;
use futures_util::future::BoxFuture;
use uuid::Uuid;

pub type ResultOf<'a, T> = BoxFuture<'a, Result<T, WorkflowError>>;

pub trait WorkflowDefinitions: Send + Sync {
    fn definitions(
        &self,
        actor: ActorId,
        admin: bool,
        id: Option<Uuid>,
    ) -> ResultOf<'_, Vec<crate::Definition>>;
    fn put(&self, actor: ActorId, d: crate::Definition) -> ResultOf<'_, crate::Definition>;
    fn remove(&self, actor: ActorId, id: Uuid, version: i64) -> ResultOf<'_, ()>;
}
pub trait WorkflowRepository: WorkflowDefinitions {
    fn deployment_status<'a>(
        &'a self,
        actor: ActorId,
        target: Uuid,
        operation: &'a str,
    ) -> ResultOf<'a, Option<crate::Outcome>>;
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
    fn cancel(&self, actor: ActorId, id: Uuid) -> ResultOf<'_, Run>;
    fn next_check(&self) -> ResultOf<'_, Option<chrono::DateTime<chrono::Utc>>>;
    fn due(&self) -> ResultOf<'_, Option<Run>>;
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
