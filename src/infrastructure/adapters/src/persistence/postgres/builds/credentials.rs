use std::sync::Arc;

use citadel_bindings::SecretProtector;

use citadel_builds::{
    BuildError, BuildRegistryCredentialResolver, BuildRegistryCredentials, BuildSecretResolver,
};

use futures_util::future::BoxFuture;

use sqlx::PgPool;

use uuid::Uuid;

use zeroize::Zeroizing;

use crate::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;

#[derive(Clone)]
pub struct PostgresBuildSecretResolver {
    resolver: PostgresSecretValueResolver,
}

impl PostgresBuildSecretResolver {
    pub fn with_resolver(resolver: PostgresSecretValueResolver) -> Self {
        Self { resolver }
    }

    pub fn new(pool: PgPool, protector: Arc<dyn SecretProtector>) -> Result<Self, BuildError> {
        Ok(Self {
            resolver: PostgresSecretValueResolver::new(pool, protector)
                .map_err(|error| BuildError::Storage(error.to_string()))?,
        })
    }
}

impl BuildSecretResolver for PostgresBuildSecretResolver {
    fn resolve_many<'a>(
        &'a self,
        ids: &'a [Uuid],
        target: Uuid,
    ) -> BoxFuture<'a, Result<Vec<zeroize::Zeroizing<String>>, BuildError>> {
        Box::pin(async move {
            let values = self
                .resolver
                .resolve_many(ids, "Build", target)
                .await
                .map_err(|e| BuildError::Validation(e.to_string()))?;
            ids.iter()
                .map(|id| {
                    values
                        .get(id)
                        .cloned()
                        .ok_or_else(|| BuildError::Validation("Secret unavailable.".into()))
                })
                .collect()
        })
    }
    fn resolve(
        &self,
        secret_id: Uuid,
        build_id: Uuid,
    ) -> BoxFuture<'_, Result<Zeroizing<String>, BuildError>> {
        Box::pin(async move {
            self.resolver
                .resolve(secret_id, "Build", build_id)
                .await
                .map_err(|error| BuildError::Validation(error.to_string()))
        })
    }
}

#[derive(Clone)]
pub struct PostgresBuildRegistryCredentialResolver {
    credentials: Option<Arc<citadel_credentials::CredentialService>>,
    pool: PgPool,
}

impl PostgresBuildRegistryCredentialResolver {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            credentials: None,
        }
    }
    pub fn with_credentials(
        mut self,
        credentials: Arc<citadel_credentials::CredentialService>,
    ) -> Self {
        self.credentials = Some(credentials);
        self
    }
}

impl BuildRegistryCredentialResolver for PostgresBuildRegistryCredentialResolver {
    fn resolve(
        &self,
        run_id: Uuid,
    ) -> BoxFuture<'_, Result<Option<BuildRegistryCredentials>, BuildError>> {
        Box::pin(async move {
            let invalid =
                || BuildError::Validation("Build Registry was changed or is unavailable.".into());
            let (registry_id,version,host,image):(Uuid,i64,String,String)=sqlx::query_as("SELECT (registrysnapshot->>'id')::uuid,(registrysnapshot->>'associationVersion')::bigint,registrysnapshot->>'registryHost',imagerepository FROM buildruns WHERE id=$1").bind(run_id).fetch_one(&self.pool).await.map_err(build_storage)?;
            let registry =
                super::super::registries::pull_configuration::load(&self.pool, registry_id)
                    .await
                    .map_err(build_storage)?
                    .ok_or_else(invalid)?;
            if registry.association_version != version
                || registry.host != host
                || registry.status == "Disabled"
            {
                return Err(invalid());
            }
            crate::connectors::registries::credentials::qualify(
                &registry,
                &format!("{host}/{image}"),
            )
            .map_err(|_| invalid())?;
            let material = crate::connectors::registries::credentials::login(
                &registry,
                self.credentials.as_deref(),
            )
            .await
            .map_err(|_| invalid())?;
            Ok(material.map(|m| BuildRegistryCredentials {
                username: m.username.clone().unwrap_or_default(),
                password: Zeroizing::new(m.secret.clone()),
            }))
        })
    }
}

fn build_storage(error: impl std::fmt::Display) -> BuildError {
    BuildError::Storage(error.to_string())
}
