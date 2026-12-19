use std::sync::Arc;

use citadel_backups::*;

use citadel_bindings::SecretProtector;

use futures_util::future::BoxFuture;

use sqlx::PgPool;

use uuid::Uuid;

use zeroize::Zeroizing;

use crate::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;

#[derive(Clone)]
pub struct PostgresBackupSecretResolver {
    resolver: PostgresSecretValueResolver,
}

impl PostgresBackupSecretResolver {
    pub fn with_resolver(resolver: PostgresSecretValueResolver) -> Self {
        Self { resolver }
    }

    pub fn new(pool: PgPool, protector: Arc<dyn SecretProtector>) -> Result<Self, BackupError> {
        Ok(Self {
            resolver: PostgresSecretValueResolver::new(pool, protector)
                .map_err(|error| BackupError::Storage(error.to_string()))?,
        })
    }
}

impl BackupSecretResolver for PostgresBackupSecretResolver {
    fn resolve_many<'a>(
        &'a self,
        ids: &'a [Uuid],
        target: Uuid,
    ) -> BoxFuture<'a, Result<Vec<zeroize::Zeroizing<String>>, BackupError>> {
        Box::pin(async move {
            let values = self
                .resolver
                .resolve_many(ids, "BackupRepository", target)
                .await
                .map_err(|e| BackupError::Validation(e.to_string()))?;
            ids.iter()
                .map(|id| {
                    values
                        .get(id)
                        .cloned()
                        .ok_or_else(|| BackupError::Validation("Secret unavailable.".into()))
                })
                .collect()
        })
    }
    fn resolve(
        &self,
        id: Uuid,
        repository_id: Uuid,
    ) -> BoxFuture<'_, Result<Zeroizing<String>, BackupError>> {
        Box::pin(async move {
            self.resolver
                .resolve(id, "BackupRepository", repository_id)
                .await
                .map_err(|error| BackupError::Validation(error.to_string()))
        })
    }
}
