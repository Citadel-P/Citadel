use super::*;

impl ResourceBindingScope {
    #[must_use]
    pub const fn as_database_str(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Stack => "Stack",
            Self::Deployment => "Deployment",
            Self::SwarmService => "SwarmService",
        }
    }
}

pub fn validate_binding(input: BindingValidation<'_>) -> Result<(), BindingError> {
    validate_name(input.name, "Resource binding")?;
    if (input.scope == ResourceBindingScope::Global) != input.resource_id.is_none() {
        return Err(BindingError::Validation(
            "Global bindings cannot target a resource and resource bindings require one."
                .to_owned(),
        ));
    }
    match input.kind {
        ResourceBindingKind::Variable => {
            if input.value.is_none()
                || input.secret_id.is_some()
                || input.delivery.is_some()
                || input.target_path.is_some()
            {
                return Err(BindingError::Validation(
                    "Variable bindings require a value and cannot reference secret delivery metadata."
                        .to_owned(),
                ));
            }
        }
        ResourceBindingKind::Secret => {
            if input.value.is_some() || input.secret_id.is_none() || input.delivery.is_none() {
                return Err(BindingError::Validation(
                    "Secret bindings require a Secret and delivery mode and cannot store plaintext."
                        .to_owned(),
                ));
            }
            if input.delivery != Some(SecretDeliveryMode::EnvironmentVariable)
                || input.target_path.is_some()
            {
                return Err(BindingError::Validation(
                    "Only environment variable delivery is supported.".into(),
                ));
            }
        }
    }
    Ok(())
}

impl ExternalSecretInput {
    pub fn normalized(&self) -> Result<Self, BindingError> {
        validate_name(&self.name, "Secret")?;
        Ok(Self {
            name: self.name.trim().into(),
            reference: self.reference.normalized()?,
        })
    }
}
impl ExternalSecretPatch {
    pub fn replacement(
        &self,
        current: &SecretDefinition,
    ) -> Result<ExternalSecretInput, BindingError> {
        let reference = match &self.reference {
            Some(reference) => reference.clone(),
            None => current.reference()?,
        };
        ExternalSecretInput {
            name: self.name.clone().unwrap_or_else(|| current.name.clone()),
            reference,
        }
        .normalized()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_bindings_never_accept_plaintext_or_unsafe_mounts() {
        let secret_id = Uuid::now_v7();
        let input = |value, delivery, target_path| BindingValidation {
            name: "TOKEN",
            kind: ResourceBindingKind::Secret,
            scope: ResourceBindingScope::Deployment,
            resource_id: Some(Uuid::now_v7()),
            value,
            secret_id: Some(secret_id),
            delivery,
            target_path,
        };
        assert!(
            validate_binding(input(
                Some("plaintext"),
                Some(SecretDeliveryMode::EnvironmentVariable),
                None,
            ))
            .is_err()
        );
        assert!(
            validate_binding(input(
                None,
                Some(SecretDeliveryMode::EnvironmentVariable),
                Some("/proc/token"),
            ))
            .is_err()
        );
        assert!(
            validate_binding(input(
                None,
                Some(SecretDeliveryMode::EnvironmentVariable),
                Some("/run/secrets/token"),
            ))
            .is_err()
        );
    }

    #[test]
    fn global_bindings_are_environment_only_and_have_no_resource_id() {
        let valid = BindingValidation {
            name: "TOKEN",
            kind: ResourceBindingKind::Secret,
            scope: ResourceBindingScope::Global,
            resource_id: None,
            value: None,
            secret_id: Some(Uuid::now_v7()),
            delivery: Some(SecretDeliveryMode::EnvironmentVariable),
            target_path: None,
        };
        assert!(validate_binding(valid).is_ok());
        assert!(
            validate_binding(BindingValidation {
                delivery: Some(SecretDeliveryMode::EnvironmentVariable),
                target_path: Some("/run/secrets/token"),
                ..valid
            })
            .is_err()
        );
    }

    #[test]
    fn only_complete_reference_replacement_clears_vault_version() {
        let current = SecretDefinition {
            id: Uuid::now_v7(),
            name: "TOKEN".into(),
            provider_type: SecretProviderType::VaultCompatibleKvV2,
            credential_id: Some(Uuid::now_v7()),
            external_path: Some("services/citadel".into()),
            external_key: Some("token".into()),
            external_version: Some(3),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            revision: "revision".into(),
            credential_name: None,
            global: true,
        };
        let mut patch = ExternalSecretPatch {
            name: Some("RENAMED".into()),
            ..Default::default()
        };
        assert_eq!(
            patch.replacement(&current).unwrap().reference.version(),
            Some(3)
        );
        patch.reference = Some(ExternalReference::Doppler {
            credential_id: Uuid::now_v7(),
            key: "PRIMARY".into(),
        });
        let next = patch.replacement(&current).unwrap();
        assert_eq!(next.reference.version(), None);
        assert_eq!(next.reference.path(), None);
    }
}
