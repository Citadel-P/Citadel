use crate::*;
use citadel_primitives::ActorId;
use citadel_primitives::AuthorizedResource;
use futures_util::future::BoxFuture;
use uuid::Uuid;

/// The optional version fences an automated action to the configuration that
/// was authenticated and checked, without changing ordinary interactive Apply.
#[derive(Clone)]
pub struct ServiceOperationRequest {
    pub id: Uuid,
    pub kind: ServiceOperationKind,
    pub replicas: Option<i32>,
    pub expected_version: Option<citadel_primitives::auto_update::ApplyVersion>,
}

pub enum ServiceOperationFailure<'a> {
    Rejected,
    OutcomeUnknown,
    Rollout(&'a RuntimeServiceResult),
}

pub trait SwarmServiceRepository: Send + Sync {
    /// Ownership is scoped by Platform because Docker IDs can repeat across daemons.
    fn owns_runtime_service<'a>(
        &'a self,
        platform: Uuid,
        docker_id: &'a str,
    ) -> BoxFuture<'a, Result<bool, SwarmServiceError>>;

    fn duplicate_draft(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<crate::SwarmServiceDuplicateDraft, SwarmServiceError>>;
    fn update_check_candidates(
        &self,
        after: Option<Uuid>,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, SwarmServiceError>>;
    fn begin_update_check<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        expected: &'a crate::SwarmService,
    ) -> BoxFuture<'a, Result<ServiceUpdateCheck, SwarmServiceError>>;
    fn complete_update_check<'a>(
        &'a self,
        claim: &'a ServiceUpdateCheck,
        state: Option<&'a citadel_primitives::AutoUpdateState>,
    ) -> BoxFuture<'a, Result<i64, SwarmServiceError>>;
    fn recover_update_checks(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, SwarmServiceError>>;
    fn list_authorized<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        filter: &'a SwarmServiceFilter,
    ) -> BoxFuture<'a, Result<Vec<AuthorizedResource<crate::SwarmService>>, SwarmServiceError>>;
    fn get_authorized(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError>>;
    fn create<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        input: &'a CreateSwarmService,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError>>;
    fn update<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        input: &'a UpdateSwarmService,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError>>;
    fn update_description<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        description: Option<&'a str>,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError>>;

    fn rename<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        input: &'a RenameSwarmService,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError>>;
    fn delete<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<Vec<ServiceDeletionClaim>, SwarmServiceError>>;
    fn mark_delete_attempted<'a>(
        &'a self,
        claim: &'a ServiceDeletionClaim,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>>;
    fn complete_delete<'a>(
        &'a self,
        actor_id: ActorId,
        deleted: &'a [ServiceDeletionClaim],
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>>;
    fn release_delete<'a>(
        &'a self,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>>;
    fn stale_deletion_claims(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, ServiceDeletionClaim)>, SwarmServiceError>>;
    fn claim_operation(
        &self,
        actor_id: ActorId,
        administrator: bool,
        request: ServiceOperationRequest,
    ) -> BoxFuture<'_, Result<ServiceOperationClaim, SwarmServiceError>>;
    fn mark_attempted<'a>(
        &'a self,
        claim: &'a ServiceOperationClaim,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>>;
    fn mark_accepted<'a>(
        &'a self,
        claim: &'a ServiceOperationClaim,
        result: &'a RuntimeServiceResult,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>>;
    fn complete_operation<'a>(
        &'a self,
        actor_id: ActorId,
        claim: &'a ServiceOperationClaim,
        result: &'a RuntimeServiceResult,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>>;
    fn fail_operation<'a>(
        &'a self,
        actor_id: ActorId,
        claim: &'a ServiceOperationClaim,
        message: &'a str,
        failure: ServiceOperationFailure<'a>,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>>;
    /// Keyset page of Docker-accepted rollouts; excludes in-flight dispatches.
    fn active_operation_claims(
        &self,
        after: Option<Uuid>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, ServiceOperationClaim)>, SwarmServiceError>>;
    fn stale_operation_claims(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, ServiceOperationClaim)>, SwarmServiceError>>;
}
