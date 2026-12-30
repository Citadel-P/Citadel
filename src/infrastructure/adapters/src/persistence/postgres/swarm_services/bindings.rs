use std::sync::Arc;

use citadel_bindings::{ResourceBindingScope, SecretProtector, SecretValueError};
use citadel_swarm_services::{
    ResolvedSwarmServiceBinding, ResolvedSwarmServiceBindings, SwarmServiceBindingResolverPort,
    SwarmServiceError,
};
use futures_util::future::BoxFuture;
use sqlx::PgPool;
use uuid::Uuid;

use crate::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;

#[derive(Clone)]
pub struct PostgresSwarmServiceBindingResolver {
    secrets: PostgresSecretValueResolver,
}

impl PostgresSwarmServiceBindingResolver {
    pub fn with_resolver(secrets: PostgresSecretValueResolver) -> Self {
        Self { secrets }
    }

    pub fn new(
        pool: PgPool,
        protector: Arc<dyn SecretProtector>,
    ) -> Result<Self, SwarmServiceError> {
        Ok(Self {
            secrets: PostgresSecretValueResolver::new(pool, protector)
                .map_err(|error| SwarmServiceError::Storage(error.to_string()))?,
        })
    }
}

impl SwarmServiceBindingResolverPort for PostgresSwarmServiceBindingResolver {
    fn sops(&self) -> Result<&dyn citadel_bindings::sops::SopsResolver, SwarmServiceError> {
        Ok(&self.secrets)
    }

    fn verify<'a>(
        &'a self,
        target: Uuid,
        evidence: &'a citadel_primitives::environment::BindingEvidence,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>> {
        Box::pin(async move {
            self.secrets
                .verify_workload(ResourceBindingScope::SwarmService, target, evidence)
                .await
                .map_err(binding_error)
        })
    }

    fn resolve<'a>(
        &'a self,
        service_id: Uuid,
        referenced_names: &'a [String],
        links: &'a [citadel_primitives::file_binding::FileBinding],
        apply_version: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedSwarmServiceBindings, SwarmServiceError>> {
        Box::pin(async move {
            let (bindings, evidence) = self
                .secrets
                .resolve_workload(
                    ResourceBindingScope::SwarmService,
                    service_id,
                    referenced_names,
                    links,
                    apply_version,
                )
                .await
                .map_err(binding_error)?;
            let entries = bindings
                .into_iter()
                .map(|binding| ResolvedSwarmServiceBinding {
                    name: binding.name,
                    value: binding.value,
                    secret: binding.secret_id.is_some(),
                })
                .collect();
            Ok(ResolvedSwarmServiceBindings { entries, evidence })
        })
    }
}

fn binding_error(error: SecretValueError) -> SwarmServiceError {
    match error {
        SecretValueError::Storage(message) => SwarmServiceError::Storage(message),
        _ => SwarmServiceError::Validation(error.to_string()),
    }
}
