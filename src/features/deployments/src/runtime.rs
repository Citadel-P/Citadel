//! Consumer-owned runtime, binding, and entitlement capabilities.
use crate::*;
use citadel_licensing::LicenseCapability;
use citadel_primitives::auto_update::{ImageDigestObservation, ImageUpdateScopes};
use futures_util::future::BoxFuture;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
pub trait DeploymentRuntime: Send + Sync {
    fn admit_container<'a>(
        &'a self,
        platform: Uuid,
        actor: Uuid,
        command: &'a mut RuntimeDeploymentCommand,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<crate::DeploymentAdmissionMessage>, DeploymentError>>;
    /// Read the actual immutable image of the reviewed container. The selected
    /// registry tag alone is never evidence of what Docker is running.
    fn adopted_image_digest<'a>(
        &'a self,
        _deployment: &'a Deployment,
        _remote: &'a ImageDigestObservation,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, DeploymentError>> {
        Box::pin(async {
            Err(DeploymentError::Conflict(
                "The adopted image cannot be verified.".into(),
            ))
        })
    }
    fn compare_image_content<'a>(
        &'a self,
        deployment: &'a Deployment,
        _current: &'a str,
        remote: &'a ImageDigestObservation,
        _deadline: tokio::time::Instant,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<citadel_primitives::auto_update::ImageContentComparison, DeploymentError>,
    > {
        let _ = (deployment, remote, cancellation);
        Box::pin(async {
            Err(DeploymentError::Runtime(
                "Image content comparison is unavailable.".into(),
            ))
        })
    }
    fn cached_image_digest<'a>(
        &'a self,
        scopes: &'a mut ImageUpdateScopes,
        platform: Uuid,
        registry: Uuid,
        reference: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<ImageDigestObservation>, DeploymentError>> {
        let _ = scopes;
        Box::pin(async move {
            self.remote_image_digest(platform, registry, reference, cancellation)
                .await
                .map(Some)
        })
    }
    fn remote_image_digest<'a>(
        &'a self,
        platform: Uuid,
        registry: Uuid,
        reference: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ImageDigestObservation, DeploymentError>> {
        let _ = (platform, registry, reference, cancellation);
        Box::pin(async {
            Err(DeploymentError::Runtime(
                "Image update checking is unavailable.".into(),
            ))
        })
    }
    /// On recreation, verify that the replacement name is free or belongs to
    /// this exact container on the target daemon before deleting it.
    fn delete_container<'a>(
        &'a self,
        platform_id: Uuid,
        docker_container_id: &'a str,
        replacement_name: Option<&'a str>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>>;

    fn prepare_image<'a>(
        &'a self,
        platform_id: Uuid,
        image: &'a DeploymentImageInfo,
        _registry_association: Option<(Uuid, i64)>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<PreparedDeploymentImage, DeploymentError>> {
        let _ = (platform_id, image, cancellation);
        Box::pin(async {
            Err(DeploymentError::Runtime(
                "Deployment image preparation is unavailable.".to_owned(),
            ))
        })
    }

    fn apply_container<'a>(
        &'a self,
        platform_id: Uuid,
        command: &'a RuntimeDeploymentCommand,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeDeploymentResult, DeploymentError>> {
        let _ = (platform_id, command, cancellation);
        Box::pin(async {
            Err(DeploymentError::Runtime(
                "Deployment runtime Apply is unavailable.".to_owned(),
            ))
        })
    }

    /// Recovery must confirm the replacement's protections before accepting Created.
    /// An unavailable inspection leaves the claim pending for the recovery worker.
    fn verify_stopped_replacement<'a>(
        &'a self,
        _claim: &'a ApplyClaim,
        _actor: Uuid,
        _container_id: &'a str,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<bool, DeploymentError>> {
        Box::pin(async { Ok(false) })
    }

    fn observe_deployment<'a>(
        &'a self,
        platform_id: Uuid,
        deployment_id: Uuid,
        apply_version: i64,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<RuntimeDeploymentResult>, DeploymentError>> {
        let _ = (platform_id, deployment_id, apply_version, cancellation);
        Box::pin(async { Ok(None) })
    }
}

pub trait DeploymentBindingResolverPort: Send + Sync {
    fn sops(&self) -> Result<&dyn citadel_bindings::sops::SopsResolver, DeploymentError> {
        Err(DeploymentError::Forbidden)
    }

    fn verify<'a>(
        &'a self,
        _target: Uuid,
        evidence: &'a citadel_primitives::environment::BindingEvidence,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        Box::pin(async move {
            if evidence.keys.is_empty() {
                Ok(())
            } else {
                Err(DeploymentError::Validation(
                    "Cannot verify binding sources.".into(),
                ))
            }
        })
    }
    fn resolve<'a>(
        &'a self,
        deployment_id: Uuid,
        referenced_names: &'a [String],
        links: &'a [citadel_primitives::file_binding::FileBinding],
        apply_version: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedDeploymentBindings, DeploymentError>>;
}

#[derive(Default)]
pub struct EmptyDeploymentBindingResolver;

impl DeploymentBindingResolverPort for EmptyDeploymentBindingResolver {
    fn resolve<'a>(
        &'a self,
        _deployment_id: Uuid,
        _referenced_names: &'a [String],
        _: &'a [citadel_primitives::file_binding::FileBinding],
        _: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedDeploymentBindings, DeploymentError>> {
        Box::pin(async { Ok(ResolvedDeploymentBindings::default()) })
    }
}

pub trait DeploymentEntitlementPort: Send + Sync {
    fn enabled(
        &self,
        capability: LicenseCapability,
    ) -> BoxFuture<'_, Result<bool, DeploymentError>>;
}
