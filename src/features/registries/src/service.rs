use crate::{
    NewRegistry, RegistryConnectionChecker, RegistryDetails, RegistryError, RegistryRepository,
};
use citadel_primitives::ActorId;

pub async fn create_registry(
    repository: &dyn RegistryRepository,
    checker: &dyn RegistryConnectionChecker,
    actor: ActorId,
    input: &mut NewRegistry,
) -> Result<RegistryDetails, RegistryError> {
    input.validate()?;
    input.checked_revision = checker.check(input).await?;
    repository.create_registry(actor, input).await
}

pub async fn update_registry(
    repository: &dyn RegistryRepository,
    checker: &dyn RegistryConnectionChecker,
    actor: ActorId,
    id: uuid::Uuid,
    patch: &crate::RegistryPatch,
    kind: crate::RegistryMutationKind,
) -> Result<RegistryDetails, RegistryError> {
    let mut patch = patch.clone();
    if kind == crate::RegistryMutationKind::Update
        && (!matches!(patch.configuration, crate::PatchField::Missing)
            || patch.registry_host.is_some()
            || !matches!(patch.credential_id, crate::PatchField::Missing))
    {
        let current = repository.get_registry(id).await?;
        if patch.row_version != Some(current.row_version) {
            return Err(RegistryError::Conflict(
                "Registry changed. Reload and retry.".into(),
            ));
        }
        let mut updated = patch.apply_to(&current);
        updated.validate()?;
        if matches!(patch.credential_id, crate::PatchField::Missing) {
            if updated.credential_id.is_some()
                && (updated.registry_host != current.registry_host
                    || updated.configuration != current.configuration)
            {
                return Err(RegistryError::Validation(
                    "Select authentication for the changed destination.".into(),
                ));
            }
        } else {
            patch.checked_revision = checker.check(&updated).await?;
        }
    }
    repository.update_registry(actor, id, &patch, kind).await
}
