use futures_util::future::BoxFuture;
use serde::Serialize;
use uuid::Uuid;

use crate::BindingError;

use crate::ExternalReference;
use citadel_credentials::{Material, Scope};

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

pub trait ProviderReader: Send + Sync {
    fn probe<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
    ) -> BoxFuture<'a, Result<SecretTestResult, crate::SecretValueError>>;
    fn read<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        keys: &'a [ExternalReference],
    ) -> BoxFuture<'a, Result<Values, crate::SecretValueError>>;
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

pub struct VaultRead<'a> {
    pub address: &'a str,
    pub mount: &'a str,
    pub path: &'a str,
    pub version: Option<i32>,
    pub token: &'a str,
    pub fields: &'a [String],
}
pub type Values = Vec<zeroize::Zeroizing<String>>;
pub trait VaultKvV2: Send + Sync {
    fn probe<'a>(
        &'a self,
        address: &'a str,
        token: &'a str,
        supplied: bool,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>>;
    fn read<'a>(
        &'a self,
        request: VaultRead<'a>,
    ) -> BoxFuture<'a, Result<Values, crate::SecretValueError>>;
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
