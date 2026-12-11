//! Deployment resource state, specification, claims, and runtime observations.
mod operations;
mod resource;
mod spec;
#[cfg(test)]
mod tests;
pub use operations::{
    APPLY_VERSION_LABEL, ApplyClaim, DeletionClaim, DeploymentAdmissionMessage,
    DeploymentApplyError, DeploymentBindingSnapshot, DeploymentProgress, ImagePullProgress,
    PreparedDeploymentImage, ResolvedDeploymentBinding, ResolvedDeploymentBindings,
    ResolvedDeploymentBuild, RuntimeContainerState, RuntimeDeploymentCommand,
    RuntimeDeploymentResult, check_deployment_admission_deadline,
};
pub use resource::{Deployment, DeploymentError};
pub use spec::{
    ContainerRestartPolicy, DeploymentImageInfo, DeploymentSecuritySpec, DeploymentSpec,
    LifeCycleSpec, ResourceSpec, StopSignal, UpdateBehavior,
};
