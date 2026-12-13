use std::sync::Arc;

use citadel_bindings::SecretProtector;
use citadel_swarm_services::{
    ResolvedSwarmServiceBinding, ResolvedSwarmServiceBindings, SwarmServiceBindingResolverPort,
    SwarmServiceError,
};
use futures_util::future::BoxFuture;
use sqlx::{PgPool, Row};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;

#[derive(Clone)]
pub struct PostgresSwarmServiceBindingResolver {
    pool: PgPool,
    secrets: PostgresSecretValueResolver,
}

impl PostgresSwarmServiceBindingResolver {
    pub fn with_resolver(pool: PgPool, secrets: PostgresSecretValueResolver) -> Self {
        Self { pool, secrets }
    }

    pub fn new(
        pool: PgPool,
        protector: Arc<dyn SecretProtector>,
    ) -> Result<Self, SwarmServiceError> {
        Ok(Self {
            pool: pool.clone(),
            secrets: PostgresSecretValueResolver::new(pool, protector)
                .map_err(|error| SwarmServiceError::Storage(error.to_string()))?,
        })
    }
}

impl SwarmServiceBindingResolverPort for PostgresSwarmServiceBindingResolver {
    fn resolve<'a>(
        &'a self,
        service_id: Uuid,
        referenced_names: &'a [String],
        links: &'a [citadel_primitives::file_binding::FileBinding],
        apply_version: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedSwarmServiceBindings, SwarmServiceError>> {
        Box::pin(async move {
            let effective = super::super::bindings::files::effective(
                &self.pool,
                "SwarmService",
                service_id,
                referenced_names,
                links,
                true,
            )
            .await
            .map_err(storage)?
            .ok_or_else(|| {
                SwarmServiceError::Validation(super::super::bindings::files::REVIEW.into())
            })?;
            if let Some(version) = apply_version {
                super::super::bindings::files::stage_sources(
                    &self.pool,
                    "SwarmService",
                    service_id,
                    version,
                    referenced_names,
                    links,
                    &effective,
                )
                .await
                .map_err(storage)?;
            }
            let mut entries = Vec::with_capacity(effective.len());
            for row in effective {
                let name: String = row.try_get("name").map_err(storage)?;
                let secret = row.try_get::<String, _>("kind").map_err(storage)? == "Secret";
                let value = if secret {
                    if row
                        .try_get::<Option<String>, _>("secretdeliverymode")
                        .map_err(storage)?
                        .as_deref()
                        != Some("EnvironmentVariable")
                    {
                        return Err(SwarmServiceError::Validation(format!(
                            "Secret '{name}' must use environment-variable delivery for a Service."
                        )));
                    }
                    let secret_id = row
                        .try_get::<Option<Uuid>, _>("secretid")
                        .map_err(storage)?
                        .ok_or_else(|| {
                            SwarmServiceError::Validation(format!(
                                "Secret binding '{name}' has no Secret reference."
                            ))
                        })?;
                    self.secrets
                        .resolve(secret_id, "SwarmService", service_id)
                        .await
                        .map_err(|error| {
                            SwarmServiceError::Validation(format!(
                                "Secret '{name}' could not be resolved: {error}"
                            ))
                        })?
                } else {
                    Zeroizing::new(
                        row.try_get::<Option<String>, _>("value")
                            .map_err(storage)?
                            .ok_or_else(|| {
                                SwarmServiceError::Validation(format!(
                                    "Variable '{name}' has no value."
                                ))
                            })?,
                    )
                };
                entries.push(ResolvedSwarmServiceBinding {
                    name,
                    value,
                    secret,
                });
            }
            Ok(ResolvedSwarmServiceBindings { entries })
        })
    }
}

fn storage(error: impl std::fmt::Display) -> SwarmServiceError {
    SwarmServiceError::Storage(error.to_string())
}
