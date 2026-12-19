use std::sync::Arc;

use citadel_bindings::{ResourceBindingScope, SecretProtector, SecretValueError};
use citadel_stacks::{
    ResolvedStackBindings, ResourceBindingSnapshot, StackBinding, StackBindingResolverPort,
    StackError,
};
use futures_util::future::BoxFuture;
use sqlx::PgPool;
use uuid::Uuid;

use crate::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;

#[derive(Clone)]
pub struct PostgresStackBindingResolver {
    secrets: PostgresSecretValueResolver,
}

impl PostgresStackBindingResolver {
    pub fn with_resolver(secrets: PostgresSecretValueResolver) -> Self {
        Self { secrets }
    }

    pub fn new(pool: PgPool, protector: Arc<dyn SecretProtector>) -> Result<Self, StackError> {
        Ok(Self {
            secrets: PostgresSecretValueResolver::new(pool, protector)
                .map_err(|error| StackError::Storage(error.to_string()))?,
        })
    }
}

impl StackBindingResolverPort for PostgresStackBindingResolver {
    fn verify<'a>(
        &'a self,
        target: Uuid,
        evidence: &'a citadel_primitives::environment::BindingEvidence,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            self.secrets
                .verify_workload(ResourceBindingScope::Stack, target, evidence)
                .await
                .map_err(binding_error)
        })
    }

    fn resolve<'a>(
        &'a self,
        stack_id: Uuid,
        referenced_names: &'a [String],
        links: &'a [citadel_primitives::file_binding::FileBinding],
        apply_version: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedStackBindings, StackError>> {
        Box::pin(async move {
            let (bindings, evidence) = self
                .secrets
                .resolve_workload(
                    ResourceBindingScope::Stack,
                    stack_id,
                    referenced_names,
                    links,
                    apply_version,
                )
                .await
                .map_err(binding_error)?;
            let entries = bindings
                .into_iter()
                .map(|binding| StackBinding {
                    snapshot: ResourceBindingSnapshot {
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
            Ok(ResolvedStackBindings { entries, evidence })
        })
    }
}

fn binding_error(error: SecretValueError) -> StackError {
    match error {
        SecretValueError::Storage(message) => StackError::Storage(message),
        _ => StackError::Validation(error.to_string()),
    }
}
