use std::sync::Arc;

use citadel_bindings::SecretProtector;
use citadel_stacks::{
    ResolvedStackBindings, ResourceBindingSnapshot, StackBinding, StackBindingResolverPort,
    StackError,
};
use futures_util::future::BoxFuture;
use sqlx::{PgPool, Row};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;

#[derive(Clone)]
pub struct PostgresStackBindingResolver {
    pool: PgPool,
    secrets: PostgresSecretValueResolver,
}

impl PostgresStackBindingResolver {
    pub fn with_resolver(pool: PgPool, secrets: PostgresSecretValueResolver) -> Self {
        Self { pool, secrets }
    }

    pub fn new(pool: PgPool, protector: Arc<dyn SecretProtector>) -> Result<Self, StackError> {
        Ok(Self {
            pool: pool.clone(),
            secrets: PostgresSecretValueResolver::new(pool, protector)
                .map_err(|error| StackError::Storage(error.to_string()))?,
        })
    }
}

impl StackBindingResolverPort for PostgresStackBindingResolver {
    fn resolve<'a>(
        &'a self,
        stack_id: Uuid,
        referenced_names: &'a [String],
        links: &'a [citadel_primitives::file_binding::FileBinding],
        apply_version: Option<i64>,
    ) -> BoxFuture<'a, Result<ResolvedStackBindings, StackError>> {
        Box::pin(async move {
            let effective = super::super::bindings::files::effective(
                &self.pool,
                "Stack",
                stack_id,
                referenced_names,
                links,
                true,
            )
            .await
            .map_err(storage)?
            .ok_or_else(|| StackError::Validation(super::super::bindings::files::REVIEW.into()))?;
            if let Some(version) = apply_version {
                super::super::bindings::files::stage_sources(
                    &self.pool,
                    "Stack",
                    stack_id,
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
                let kind: String = row.try_get("kind").map_err(storage)?;
                let scope: String = row.try_get("scope").map_err(storage)?;
                let secret_id: Option<Uuid> = row.try_get("secretid").map_err(storage)?;
                let delivery: Option<String> =
                    row.try_get("secretdeliverymode").map_err(storage)?;
                let target_path: Option<String> = row.try_get("targetpath").map_err(storage)?;
                let secret = kind == "Secret";
                let value = if secret {
                    if delivery.as_deref() != Some("EnvironmentVariable") {
                        return Err(StackError::Validation(format!(
                            "Secret '{name}' must use environment-variable delivery for this Stack."
                        )));
                    }
                    let secret_id = secret_id.ok_or_else(|| {
                        StackError::Validation(format!(
                            "Secret binding '{name}' has no Secret reference."
                        ))
                    })?;
                    self.secrets
                        .resolve(secret_id, "Stack", stack_id)
                        .await
                        .map_err(|error| {
                            if links.iter().any(|link|link.name.eq_ignore_ascii_case(&name)){
                                return StackError::Validation("A private file secret could not be resolved. Check binding access and provider availability.".into());
                            }
                            StackError::Validation(format!(
                                "Secret '{name}' could not be resolved: {error}"
                            ))
                        })?
                } else {
                    Zeroizing::new(
                        row.try_get::<Option<String>, _>("value")
                            .map_err(storage)?
                            .ok_or_else(|| {
                                StackError::Validation(format!("Variable '{name}' has no value."))
                            })?,
                    )
                };
                entries.push(StackBinding {
                    name: name.clone(),
                    value,
                    secret,
                    snapshot: ResourceBindingSnapshot {
                        name,
                        kind,
                        scope,
                        value: if secret {
                            "********".to_owned()
                        } else {
                            row.try_get::<Option<String>, _>("value")
                                .map_err(storage)?
                                .unwrap_or_default()
                        },
                        secret_id,
                        secret_delivery_mode: delivery,
                        target_path,
                    },
                });
            }
            Ok(ResolvedStackBindings { entries })
        })
    }
}

fn storage(error: impl std::fmt::Display) -> StackError {
    StackError::Storage(error.to_string())
}
