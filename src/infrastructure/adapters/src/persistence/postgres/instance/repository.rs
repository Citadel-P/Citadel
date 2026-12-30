use crate::persistence::postgres::identity::authorization_cache::AuthorizationCache;
use chrono::{DateTime, Utc};
use citadel_identity::ActorPrincipal;
use citadel_instance::{
    InstallationSettings, InstanceError, InstanceRepository, PatchInstallationSettings,
};
use futures_util::future::BoxFuture;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Clone)]
pub struct PostgresInstanceRepository {
    pub(super) pool: PgPool,
    pub(super) authorization: Arc<AuthorizationCache>,
    pub(super) on_tool_change: Option<Arc<dyn Fn() + Send + Sync>>,
}
impl PostgresInstanceRepository {
    pub fn new(pool: PgPool) -> Self {
        Self {
            authorization: AuthorizationCache::attach(&pool),
            on_tool_change: None,
            pool,
        }
    }

    pub fn with_tool_change_notifier(mut self, notifier: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.on_tool_change = Some(notifier);
        self
    }
}
impl InstanceRepository for PostgresInstanceRepository {
    fn database_security(&self) -> BoxFuture<'_, citadel_instance::DatabaseSecurity> {
        Box::pin(super::database::security(&self.pool))
    }

    fn database_connections(
        &self,
    ) -> BoxFuture<'_, Result<citadel_instance::DatabaseConnections, InstanceError>> {
        Box::pin(async { Ok(super::database::snapshot(&self.pool).await) })
    }
    fn installation_settings(&self) -> BoxFuture<'_, Result<InstallationSettings, InstanceError>> {
        Box::pin(super::settings::load(&self.pool))
    }
    fn patch_installation_settings<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
        patch: &'a PatchInstallationSettings,
        now: DateTime<Utc>,
    ) -> BoxFuture<'a, Result<InstallationSettings, InstanceError>> {
        Box::pin(super::settings::patch(self, principal, patch, now))
    }
}

pub(super) fn storage(error: impl std::fmt::Display) -> InstanceError {
    InstanceError::Storage(error.to_string())
}
