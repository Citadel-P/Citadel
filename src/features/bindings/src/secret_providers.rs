use futures_util::future::BoxFuture;
use serde::Serialize;
use uuid::Uuid;

use crate::{BindingError, ExternalReference};
use citadel_credentials::{Material, Method, Scope};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub enum TestSecretProviderInput {
    Stored(Uuid),
    New(Scope, Material),
    Replacement {
        credential_id: Uuid,
        material: Material,
        vault_scope: Option<Scope>,
    },
}

/// Maximum resolved external bytes per execution, including repeated definitions.
pub const MAX_PROVIDER_BYTES: usize = 16 * 1024 * 1024;

/// One reader per scalar provider. The caller validates and opens a single
/// credential per batch. Results must follow input order, including empty values.
pub trait ProviderReader: Send + Sync {
    fn probe<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        supplied: bool,
    ) -> BoxFuture<'a, Result<SecretTestResult, crate::SecretValueError>>;
    fn read<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        keys: &'a [ExternalReference],
    ) -> BoxFuture<'a, Result<Values, crate::SecretValueError>>;
}

/// Decrypt an authorized batch in input order. Consumers select the documents,
/// check permissions and pin the credential revision. Providers receive only
/// the key and ciphertext, never a resource, host path or database handle.
pub trait FileDecryptor: Send + Sync {
    fn decrypt<'a>(
        &'a self,
        key: &'a str,
        documents: Vec<&'a [u8]>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<Vec<u8>>, FileDecryptionError>>;
}

/// Do not propagate process output or document contents to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FileDecryptionError {
    #[error("File decryption is unavailable.")]
    Unavailable,
    #[error("File decryption was cancelled.")]
    Cancelled,
    #[error("File authentication or decryption failed.")]
    Invalid,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct VaultReference {
    pub credential_id: Uuid,
    pub external_path: String,
    pub external_key: String,
    pub external_version: Option<i32>,
}

impl VaultReference {
    pub fn normalized(&self) -> Result<Self, BindingError> {
        let path = self
            .external_path
            .trim_matches(|c: char| c == '/' || c.is_whitespace());
        let key = self.external_key.trim();
        if self.credential_id.is_nil()
            || path.len() > 512
            || path.chars().any(char::is_control)
            || path.split('/').any(|s| matches!(s, "" | "." | ".."))
            || key.is_empty()
            || key.len() > 256
            || key.chars().any(char::is_control)
            || self.external_version.is_some_and(|version| version <= 0)
        {
            return Err(BindingError::Validation(
                "Enter a credential, a valid path and key, and a positive version if specified."
                    .into(),
            ));
        }
        Ok(Self {
            credential_id: self.credential_id,
            external_path: path.into(),
            external_key: key.into(),
            external_version: self.external_version,
        })
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretTestResult {
    pub success: bool,
    pub message: String,
}

impl SecretTestResult {
    pub fn new(success: bool, message: impl Into<String>) -> Self {
        Self {
            success,
            message: message.into(),
        }
    }
}

pub trait SecretProviderTester: Send + Sync {
    fn test_connection<'a>(
        &'a self,
        input: &'a TestSecretProviderInput,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>>;
    fn test_external<'a>(
        &'a self,
        input: &'a ExternalReference,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>>;
}

#[derive(Hash, PartialEq, Eq)]
pub struct VaultRecord<'a> {
    pub credential_id: Uuid,
    pub path: &'a str,
    pub version: Option<i32>,
}

impl VaultReference {
    pub fn record(&self) -> VaultRecord<'_> {
        VaultRecord {
            credential_id: self.credential_id,
            path: &self.external_path,
            version: self.external_version,
        }
    }
}

pub type Values = Vec<zeroize::Zeroizing<String>>;

/// Explicit composition keeps transports out of persistence. A credential for
/// another purpose cannot fall back to a reader.
#[derive(Clone)]
pub struct ProviderReaders {
    pub vault: Arc<dyn ProviderReader>,
    pub infisical: Arc<dyn ProviderReader>,
    pub doppler: Arc<dyn ProviderReader>,
    pub sops: Arc<dyn FileDecryptor>,
}

impl ProviderReaders {
    pub fn file_decryptor(&self, method: Method) -> Option<&dyn FileDecryptor> {
        match method {
            Method::SopsAge => Some(self.sops.as_ref()),
            _ => None,
        }
    }

    pub fn get(&self, method: Method) -> Option<&dyn ProviderReader> {
        match method {
            Method::VaultKvV2 => Some(self.vault.as_ref()),
            Method::Infisical => Some(self.infisical.as_ref()),
            Method::Doppler => Some(self.doppler.as_ref()),
            Method::SopsAge
            | Method::Basic
            | Method::Token
            | Method::SshKey
            | Method::DockerHub
            | Method::GitHub
            | Method::Custom => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_tests_use_the_same_validation_as_stored_secrets() {
        for (id, path, key, version) in [
            (Uuid::nil(), "app", "key", None),
            (Uuid::now_v7(), "", "key", None),
            (Uuid::now_v7(), "app", "", None),
            (Uuid::now_v7(), "app", "key", Some(0)),
        ] {
            assert!(
                VaultReference {
                    credential_id: id,
                    external_path: path.into(),
                    external_key: key.into(),
                    external_version: version
                }
                .normalized()
                .is_err()
            );
        }
        assert!(
            VaultReference {
                credential_id: Uuid::now_v7(),
                external_path: "app".into(),
                external_key: "key".into(),
                external_version: Some(1)
            }
            .normalized()
            .is_ok()
        );
    }

    #[test]
    fn normalized_reference_uses_the_same_record_and_field_for_all_reads() {
        let reference = VaultReference {
            credential_id: Uuid::now_v7(),
            external_path: " / apps/web / ".into(),
            external_key: " password ".into(),
            external_version: None,
        }
        .normalized()
        .unwrap();
        assert_eq!(reference.record().path, "apps/web");
        assert_eq!(reference.external_key, "password");
    }
}
