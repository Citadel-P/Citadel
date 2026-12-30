#![forbid(unsafe_code)]

mod compose;
pub mod environment;
mod file_bindings;
pub mod files;
pub mod host;
mod model;
mod service;
pub mod sops;
mod updates;
mod webhooks;

mod repository;
mod runtime;

pub mod permissions;

mod tasks;
pub use tasks::StackTaskSpawner;

mod commands;

mod read_models;

pub use model::{
    AppliedStackContainers, ComposeProjectImportValidation, ComposeProjectRuntimeService,
    ComposeProjectServiceComparison, ImageUpdateState, LimitViolation, PreparedStackState,
    RecreateStackOnNewCommitState, RecreateStackOnNewImageState, ResolvedStackBindings,
    ResolvedStackBuildImageBinding, ResourceBindingSnapshot, Stack, StackAction,
    StackAdoptionIssue, StackApplyEventType, StackApplySource, StackBinding,
    StackBuildImageBinding, StackCommand, StackDeletionClaim, StackDrift, StackDriftContext,
    StackDriftMode, StackDriftMonitorFailure, StackDriftMonitorResult, StackDriftPolicy,
    StackDriftReport, StackError, StackImportClaim, StackImportKind, StackImportReference,
    StackOperationClaim, StackOrchestrationMode, StackPolicyRule, StackProgressItem,
    StackReconciliationAction, StackReconciliationActionType, StackReconciliationResult,
    StackReconciliationStatus, StackRelease, StackReleaseSource, StackReleaseStatus,
    StackRuntimeContainer, StackRuntimeResult, StackRuntimeService, StackRuntimeSnapshot,
    StackSource, StackSourceFile, StackSpec, StackSpecCommon, StackStateClaim, StackStateRejection,
    StackUpdateBehavior, StackUpdateState, StackWebhookConfig, normalize_project_name,
};

pub use commands::{
    ApplyStack, CreateStack, DuplicateStackSource, ImportComposeProject, RenameStack,
    RollbackStack, StackApplyOptions, StackCaller, UpdateStack,
};

pub use read_models::{
    ComposeProjectImportDraft, ComposeProjectImportSource, ComposeProjectStackDraft,
    DuplicateDraftWarning, StackCatalogGit, StackConfig, StackDraft, StackDuplicateDraft,
    StackFilter, StackUpdateAction,
};

pub use compose::{
    ComposeModel, ComposeService, SwarmStackCompatibilityIssue, SwarmStackCompatibilityReport,
    SwarmStackCompatibilitySeverity, analyze_swarm_compatibility, compose_digest,
    create_ownership_labels_override, inject_ownership_labels, is_reserved_compose_label,
    parse_compose, resolve_compose_merges,
};

pub use service::{
    DriftPass, HostImport, HostImportProgress, HostImportReview, NoopStackChangeNotifier,
    StackChangeNotifier, StackProgress, StackService, StackUpdateScanner, calculate_drift,
    import_runtime_fingerprint,
};

pub use repository::{
    GitCheckInputs, StackCheckCandidate, StackCheckWork, StackRepository, StackStateOutcome,
};

pub use runtime::{
    GitRevision, GitStackSnapshot, StackBindingResolverPort, StackBuildImageResolverPort,
    StackRuntime, StackSourceMaterializerPort,
};

pub use updates::{
    ManualStackImageCheck, ManualStackUpdateEvaluation, STACK_UPDATE_TIMEOUT, StackImageKey,
    StackImageUpdateItem, StackRegistryObservation, StackUpdateCheck, build_manual_stack_checks,
    build_stack_image_checks, evaluate_manual_stack_updates, stack_checks_for_compose, state_key,
};

pub use webhooks::{
    StackEntitlements, StackGitChange, StackWebhookJob, StackWebhookOutcome,
    can_queue_stack_webhook, stack_git_change, stack_git_path_matches, stack_webhook_fingerprint,
};

use model::*;

pub mod health;
