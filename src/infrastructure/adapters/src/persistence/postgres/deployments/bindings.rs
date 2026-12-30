use std::sync::Arc;

use citadel_bindings::sops::SopsResolver;
use citadel_bindings::{ResourceBindingScope, SecretProtector, SecretValueError};
use citadel_deployments::{
    DeploymentBindingResolverPort, DeploymentBindingSnapshot, DeploymentError,
    ResolvedDeploymentBinding, ResolvedDeploymentBindings,
};
use futures_util::future::BoxFuture;
use sqlx::PgPool;
use uuid::Uuid;

use crate::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;

#[derive(Clone)]
pub struct PostgresDeploymentBindingResolver {
    secrets: PostgresSecretValueResolver,
}

impl PostgresDeploymentBindingResolver {
    pub fn with_resolver(secrets: PostgresSecretValueResolver) -> Self {
        Self { secrets }
    }

    pub fn new(pool: PgPool, protector: Arc<dyn SecretProtector>) -> Result<Self, DeploymentError> {
        Ok(Self {
            secrets: PostgresSecretValueResolver::new(pool, protector)
                .map_err(|error| DeploymentError::Storage(error.to_string()))?,
        })
    }
}

impl DeploymentBindingResolverPort for PostgresDeploymentBindingResolver {
    fn sops(&self) -> Result<&dyn SopsResolver, DeploymentError> {
        Ok(&self.secrets)
    }

    fn verify<'a>(
        &'a self,
        target: Uuid,
        evidence: &'a citadel_primitives::environment::BindingEvidence,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        Box::pin(async move {
            self.secrets
                .verify_workload(ResourceBindingScope::Deployment, target, evidence)
                .await
                .map_err(binding_error)
        })
    }

    fn resolve<'a>(
        &'a self,
        deployment_id: Uuid,
        referenced_names: &'a [String],
        links: &'a [citadel_primitives::file_binding::FileBinding],
        apply_version: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedDeploymentBindings, DeploymentError>> {
        Box::pin(async move {
            let (bindings, evidence) = self
                .secrets
                .resolve_workload(
                    ResourceBindingScope::Deployment,
                    deployment_id,
                    referenced_names,
                    links,
                    apply_version,
                )
                .await
                .map_err(binding_error)?;
            let entries = bindings
                .into_iter()
                .map(|binding| ResolvedDeploymentBinding {
                    snapshot: DeploymentBindingSnapshot {
                        value: binding.snapshot_value(),
                        name: binding.name.clone(),
                        kind: binding.kind,
                        scope: binding.scope,
                        secret_id: binding.secret_id,
                        secret_delivery_mode: binding.delivery,
                        target_path: binding.target_path,
                    },
                    name: binding.name,
                    value: binding.value,
                    secret: binding.secret_id.is_some(),
                })
                .collect();
            Ok(ResolvedDeploymentBindings { entries, evidence })
        })
    }
}

fn binding_error(error: SecretValueError) -> DeploymentError {
    match error {
        SecretValueError::Storage(message) => DeploymentError::Storage(message),
        _ => DeploymentError::Validation(error.to_string()),
    }
}
