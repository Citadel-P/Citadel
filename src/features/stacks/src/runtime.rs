use crate::*;
use futures_util::future::BoxFuture;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub trait StackRuntime: Send + Sync {
    fn verify_host_members<'a>(
        &'a self,
        _platform: Uuid,
        _stack: Uuid,
        _project: &'a str,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn host_members<'a>(
        &'a self,
        _platform: Uuid,
        _stack: Uuid,
        _project: &'a str,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackImportClaim, StackError>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    /// One live observation for a discovered project. Only a confirmed empty
    /// result permits linking the files without importing containers.
    fn host_import_claim<'a>(
        &'a self,
        platform: Uuid,
        project: &'a str,
        host: &'a crate::host::HostSelection,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<StackImportClaim>, StackError>>;
    fn host_files<'a>(
        &'a self,
        _platform: Uuid,
        _request: crate::host::HostRequest,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<crate::host::HostSnapshot, StackError>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn apply<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        source: &'a crate::StackApplySource,
        environment: &'a [String],
        cancellation: &'a CancellationToken,
        progress: Option<&'a StackProgress>,
    ) -> BoxFuture<'a, Result<StackRuntimeResult, StackError>>;
    fn observe<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<StackRuntimeResult>, StackError>>;
    fn delete<'a>(
        &'a self,
        claim: &'a StackDeletionClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), StackError>>;
    fn prepare_state<'a>(
        &'a self,
        claim: &'a crate::StackStateClaim,
        action: StackAction,
        operation: Uuid,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<PreparedStackState, StackError>>;
    fn change_state<'a>(
        &'a self,
        platform_id: Uuid,
        prepared: &'a PreparedStackState,
        action: StackAction,
        deadline: tokio::time::Instant,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<String>, StackError>>;
    fn applied_containers<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<AppliedStackContainers, StackError>>;
    fn runtime_snapshot<'a>(
        &'a self,
        platform_id: Uuid,
        project_name: &'a str,
        orchestration: StackOrchestrationMode,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackRuntimeSnapshot, StackError>>;
    /// An atomic observation of multiple Compose projects on one daemon. An
    /// unavailable optimization falls back to fresh per-project inspection.
    fn compose_snapshots<'a>(
        &'a self,
        _platform: Uuid,
        _projects: &'a std::collections::BTreeSet<String>,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<Option<std::collections::BTreeMap<String, StackRuntimeSnapshot>>, StackError>,
    > {
        Box::pin(async { Ok(None) })
    }
    #[allow(clippy::too_many_arguments)] // The runtime boundary carries the claim and its admission evidence.
    fn reconcile<'a>(
        &'a self,
        platform_id: Uuid,
        stack_id: Uuid,
        actor: uuid::Uuid,
        operation: Uuid,
        drifts: &'a [StackDrift],
        policy: &'a crate::StackDriftPolicy,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<crate::StackReconciliationAction>, StackError>>;
    fn import_claim<'a>(
        &'a self,
        platform_id: Uuid,
        project_name: &'a str,
        import_kind: Option<crate::StackImportKind>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackImportClaim, StackError>>;
}

/// A preview or pinned release reads the local cache. Only an unpinned
/// deployment or import may enqueue a branch synchronization.
pub enum GitRevision<'a> {
    Cached(&'a str),
    Synchronize {
        actor: citadel_primitives::ActorId,
        branch: &'a str,
    },
}

pub struct GitStackSnapshot {
    pub resolved_commit_sha: String,
    pub files: Vec<StackSourceFile>,
}

pub trait StackSourceMaterializerPort: Send + Sync {
    fn materialize<'a>(
        &'a self,
        repository: Uuid,
        revision: GitRevision<'a>,
        paths: Option<&'a [String]>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<GitStackSnapshot, StackError>>;

    /// Resolve an unpinned branch head without a Stack claim; `None` when unsupported.
    fn branch_head<'a>(
        &'a self,
        _repository: Uuid,
        _branch: &'a str,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<String>, StackError>> {
        Box::pin(async { Ok(None) })
    }

    /// Return true only if a complete comparison proves the checked head has no
    /// changes to this Stack's configured inputs.
    fn no_relevant_webhook_changes<'a>(
        &'a self,
        _spec: &'a crate::StackSpec,
        _source: &'a crate::StackReleaseSource,
        _head: &'a str,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }
}

pub trait StackBindingResolverPort: Send + Sync {
    fn verify<'a>(
        &'a self,
        _target: Uuid,
        evidence: &'a citadel_primitives::environment::BindingEvidence,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            if evidence.keys.is_empty() {
                Ok(())
            } else {
                Err(StackError::Validation(
                    "Cannot verify binding sources.".into(),
                ))
            }
        })
    }
    fn resolve<'a>(
        &'a self,
        stack_id: Uuid,
        names: &'a [String],
        links: &'a [citadel_primitives::file_binding::FileBinding],
        apply_version: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedStackBindings, StackError>>;
}

pub trait StackBuildImageResolverPort: Send + Sync {
    fn resolve<'a>(
        &'a self,
        bindings: &'a [crate::StackBuildImageBinding],
    ) -> BoxFuture<'a, Result<Vec<ResolvedStackBuildImageBinding>, StackError>>;
}
