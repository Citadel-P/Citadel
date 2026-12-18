use crate::*;
use citadel_primitives::ActorId;
use futures_util::future::BoxFuture;
use uuid::Uuid;
use zeroize::Zeroizing;
type Result<T> = std::result::Result<T, CredentialError>;

pub trait CredentialProtector: Send + Sync {
    fn protect(&self, plaintext: &[u8]) -> Result<String>;
    fn unprotect(&self, envelope: &str) -> Result<Zeroizing<Vec<u8>>>;
}
pub trait CredentialRepository: Send + Sync {
    fn list(
        &self,
        actor: ActorId,
        admin: bool,
        id: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<Credential>>>;
    fn usage(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<CredentialUse>>>;
    fn material(&self, id: Uuid) -> BoxFuture<'_, Result<SealedCredential>>;
    fn create(
        &self,
        actor: ActorId,
        id: Uuid,
        name: String,
        description: Option<String>,
        sealed: SealedCredential,
        tags: Vec<Uuid>,
    ) -> BoxFuture<'_, Result<()>>;
    fn update(
        &self,
        actor: ActorId,
        id: Uuid,
        patch: UpdateCredential,
        replacement: Option<SealedCredential>,
    ) -> BoxFuture<'_, Result<()>>;
    fn begin_test(
        &self,
        actor: ActorId,
        credential_id: Uuid,
        method: Method,
        target_id: Uuid,
    ) -> BoxFuture<'_, Result<CredentialTest>>;
    fn record_test(&self, test: CredentialTest, success: bool) -> BoxFuture<'_, Result<()>>;
    fn delete<'a>(&'a self, actor: ActorId, ids: &'a [Uuid]) -> BoxFuture<'a, Result<()>>;
}

/// Resolve a provider login only for the supplied normalized registry destination.
pub trait RegistryLogin: Send + Sync {
    fn resolve_registry<'a>(
        &'a self,
        id: Uuid,
        provider: &'a str,
        host: &'a str,
    ) -> BoxFuture<'a, Result<(i64, Material)>>;
}
