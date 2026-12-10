use super::{
    ExceptionChange, HostRequest, LimitException, PolicyError, StoredPolicy, WorkloadPolicy,
    WorkloadTarget,
};

#[derive(Clone, Debug)]
pub struct WorkloadFinding {
    pub resource_id: uuid::Uuid,
    pub resource_type: citadel_primitives::ResourceType,
    pub name: String,
    pub revision: i64,
    pub mixed_revisions: bool,
    pub evaluated_at: chrono::DateTime<chrono::Utc>,
    pub reasons: Vec<String>,
}

pub struct WorkloadFindings {
    pub runtime: RuntimeScanSummary,
    pub items: Vec<WorkloadFinding>,
    pub unevaluated: i64,
    pub affected: i64,
}

pub struct WorkloadExceptionSummary {
    pub id: uuid::Uuid,
    pub kind: citadel_primitives::ResourceType,
    pub name: String,
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub trait PlatformSecurityRepository: Send + Sync {
    fn exception_workloads(
        &self,
        platform: uuid::Uuid,
        actor: citadel_primitives::ActorId,
        administrator: bool,
    ) -> futures_util::future::BoxFuture<'_, Result<Vec<WorkloadExceptionSummary>, PolicyError>>;

    fn host_requests(
        &self,
        target: WorkloadTarget,
    ) -> futures_util::future::BoxFuture<'_, Result<Vec<HostRequest>, PolicyError>>;
    fn limit_exceptions(
        &self,
        target: WorkloadTarget,
        actor: uuid::Uuid,
        manage: bool,
    ) -> futures_util::future::BoxFuture<'_, Result<Vec<LimitException>, PolicyError>>;
    fn change_exception(
        &self,
        target: WorkloadTarget,
        actor: uuid::Uuid,
        revision: i64,
        change: ExceptionChange,
    ) -> futures_util::future::BoxFuture<'_, Result<(), PolicyError>>;

    fn host_updates<'a>(
        &'a self,
        platform: uuid::Uuid,
        node: Option<&'a str>,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Option<crate::host_updates::HostUpdates>, PolicyError>,
    >;

    fn request_scan(
        &self,
        platform: uuid::Uuid,
    ) -> futures_util::future::BoxFuture<'_, Result<bool, PolicyError>>;
    fn findings(
        &self,
        platform: uuid::Uuid,
        actor: citadel_primitives::ActorId,
        administrator: bool,
    ) -> futures_util::future::BoxFuture<'_, Result<WorkloadFindings, PolicyError>>;

    fn read_policy(
        &self,
        platform: uuid::Uuid,
    ) -> futures_util::future::BoxFuture<'_, Result<StoredPolicy, PolicyError>>;
    /// Return the policy only if the saved workload belongs to this Platform.
    fn workload_policy(
        &self,
        platform: uuid::Uuid,
        resource_type: citadel_primitives::ResourceType,
        resource_id: uuid::Uuid,
    ) -> futures_util::future::BoxFuture<'_, Result<StoredPolicy, PolicyError>>;
    fn replace_policy(
        &self,
        platform: uuid::Uuid,
        revision: i64,
        actor: uuid::Uuid,
        policy: WorkloadPolicy,
    ) -> futures_util::future::BoxFuture<'_, Result<StoredPolicy, PolicyError>>;
}

pub struct RuntimeScanSummary {
    pub total: i64,
    pub drafts: i64,
    pub unmanaged: Option<i64>,
    pub complete: i64,
    pub deviations: i64,
    pub coverage_valid_until: Option<chrono::DateTime<chrono::Utc>>,
    pub next_at: Option<chrono::DateTime<chrono::Utc>>,
    pub latest: Option<chrono::DateTime<chrono::Utc>>,
    pub queued: bool,
    pub running: bool,
    pub truncated: bool,
    pub items: Vec<RuntimeScanFinding>,
}

pub struct RuntimeScanFinding {
    pub resource_id: uuid::Uuid,
    pub resource_type: String,
    pub name: String,
    pub state: String,
    pub template: bool,
    pub raised_limits: bool,
    pub revision: Option<i64>,
    pub observed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_attempt_at: Option<chrono::DateTime<chrono::Utc>>,
    pub attempt_issue: Option<String>,
    pub completed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub valid_until: Option<chrono::DateTime<chrono::Utc>>,
    pub findings: Vec<String>,
    pub truncated: bool,
}
