use crate::{BindingError, SecretDefinition, SecretProviderType, VaultReference};
use citadel_credentials::Method;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExternalReference {
    VaultKvV2(VaultReference),
    Infisical {
        credential_id: Uuid,
        folder: String,
        key: String,
    },
    Doppler {
        credential_id: Uuid,
        key: String,
    },
}

impl ExternalReference {
    pub fn credential_id(&self) -> Uuid {
        match self {
            Self::VaultKvV2(v) => v.credential_id,
            Self::Infisical { credential_id, .. } | Self::Doppler { credential_id, .. } => {
                *credential_id
            }
        }
    }
    pub fn method(&self) -> Method {
        match self {
            Self::VaultKvV2(_) => Method::VaultKvV2,
            Self::Infisical { .. } => Method::Infisical,
            Self::Doppler { .. } => Method::Doppler,
        }
    }
    pub fn provider_type(&self) -> &'static str {
        match self {
            Self::VaultKvV2(_) => "VaultCompatibleKvV2",
            Self::Infisical { .. } => "Infisical",
            Self::Doppler { .. } => "Doppler",
        }
    }
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::VaultKvV2(v) => Some(&v.external_path),
            Self::Infisical { folder, .. } => Some(folder),
            Self::Doppler { .. } => None,
        }
    }
    pub fn key(&self) -> &str {
        match self {
            Self::VaultKvV2(v) => &v.external_key,
            Self::Infisical { key, .. } | Self::Doppler { key, .. } => key,
        }
    }
    pub fn version(&self) -> Option<i32> {
        match self {
            Self::VaultKvV2(v) => v.external_version,
            _ => None,
        }
    }
    pub fn from_columns(
        provider: SecretProviderType,
        credential_id: Uuid,
        path: Option<String>,
        key: String,
        version: Option<i32>,
    ) -> Result<Self, BindingError> {
        match provider {
            SecretProviderType::VaultCompatibleKvV2 => Self::VaultKvV2(VaultReference {
                credential_id,
                external_path: path.ok_or(BindingError::NotFound)?,
                external_key: key,
                external_version: version,
            }),
            SecretProviderType::Infisical if version.is_none() => Self::Infisical {
                credential_id,
                folder: path.ok_or(BindingError::NotFound)?,
                key,
            },
            SecretProviderType::Doppler if version.is_none() && path.is_none() => {
                Self::Doppler { credential_id, key }
            }
            _ => return Err(BindingError::NotFound),
        }
        .normalized()
    }
    pub fn normalized(&self) -> Result<Self, BindingError> {
        if let Self::VaultKvV2(v) = self {
            return Ok(Self::VaultKvV2(v.normalized()?));
        }
        let key = self.key();
        let invalid = || {
            BindingError::Validation(
                "Choose a credential, a valid provider key and an absolute Infisical folder."
                    .into(),
            )
        };
        if self.credential_id().is_nil()
            || key.is_empty()
            || key.len() > 256
            || key.trim() != key
            || key.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        match self {
            Self::Infisical { folder, .. } => {
                if matches!(key, "." | "..")
                    || key.contains(['/', '\\', '%'])
                    || !folder.starts_with('/')
                    || folder.len() > 512
                    || folder.contains(['\\', '%'])
                    || folder.chars().any(char::is_control)
                    || (folder != "/"
                        && folder[1..]
                            .split('/')
                            .any(|s| matches!(s, "" | "." | "..") || s.trim() != s))
                {
                    return Err(invalid());
                }
            }
            Self::Doppler { .. }
                if key.contains(',')
                    || matches!(
                        key,
                        "DOPPLER_PROJECT" | "DOPPLER_CONFIG" | "DOPPLER_ENVIRONMENT"
                    ) =>
            {
                return Err(invalid());
            }
            _ => {}
        }
        Ok(self.clone())
    }
}
impl SecretDefinition {
    pub fn reference(&self) -> Result<ExternalReference, BindingError> {
        ExternalReference::from_columns(
            self.provider_type,
            self.credential_id.ok_or(BindingError::NotFound)?,
            self.external_path.clone(),
            self.external_key.clone().ok_or(BindingError::NotFound)?,
            self.external_version,
        )
    }
}
