use crate::*;
use futures_util::future::BoxFuture;
use uuid::Uuid;
use zeroize::Zeroizing;
pub trait SecretProtector: Send + Sync {
    fn protect(&self, plaintext: &[u8]) -> Result<String, BindingError>;
    fn unprotect(&self, envelope: &str) -> Result<Zeroizing<Vec<u8>>, BindingError>;
}
pub struct BindingMutation<T> {
    pub value: T,
    pub credential_usage_changed: bool,
}

pub trait BindingRepository: Send + Sync {
    fn global_usage(
        &self,
        actor: citadel_primitives::ActorId,
        consumer: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<BindingUse>, BindingError>>;

    fn replace_internal_secret<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        id: Uuid,
        expected: &'a str,
        protected_value: &'a str,
    ) -> BoxFuture<'a, Result<(), BindingError>>;

    fn get_bindings<'a>(
        &'a self,
        scope: ResourceBindingScope,
        resource_id: Option<Uuid>,
    ) -> BoxFuture<'a, Result<ResourceBindings, BindingError>>;

    fn change_binding(
        &self,
        change: BindingChange,
    ) -> BoxFuture<'_, Result<BindingMutation<ResourceBindings>, BindingError>>;

    fn unassigned_secrets(
        &self,
        actor: citadel_primitives::ActorId,
    ) -> BoxFuture<'_, Result<Vec<SecretDefinition>, BindingError>>;

    fn secret_definition(
        &self,
        id: Uuid,
        scope: SecretUseScope,
    ) -> BoxFuture<'_, Result<SecretDefinition, BindingError>>;

    fn list_secret_definitions<'a>(
        &'a self,
        scope: SecretUseScope,
    ) -> BoxFuture<'a, Result<Vec<SecretDefinition>, BindingError>>;

    fn create_internal_secret<'a>(
        &'a self,
        name: &'a str,
        protected_value: &'a str,
        scope: SecretUseScope,
    ) -> BoxFuture<'a, Result<SecretDefinition, BindingError>>;

    fn create_external_secret<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        input: &'a ExternalSecretInput,
    ) -> BoxFuture<'a, Result<SecretDefinition, BindingError>>;

    fn update_external_secret<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        id: Uuid,
        input: &'a ExternalSecretPatch,
    ) -> BoxFuture<'a, Result<BindingMutation<SecretDefinition>, BindingError>>;

    fn delete_secret_definition<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        id: Uuid,
    ) -> BoxFuture<'a, Result<BindingMutation<()>, BindingError>>;
}
