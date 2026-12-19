use crate::*;
use std::sync::Arc;

pub struct SecretService {
    pub(crate) store: Arc<dyn BindingRepository>,
    pub(crate) protector: Arc<dyn SecretProtector>,
    pub(crate) provider_tester: Option<Arc<dyn SecretProviderTester>>,
}

impl SecretService {
    #[must_use]
    pub fn new(store: Arc<dyn BindingRepository>, protector: Arc<dyn SecretProtector>) -> Self {
        Self {
            store,
            protector,
            provider_tester: None,
        }
    }

    pub fn with_secret_provider_tester(mut self, tester: Arc<dyn SecretProviderTester>) -> Self {
        self.provider_tester = Some(tester);
        self
    }

    pub async fn test_secret_provider(
        &self,
        input: TestSecretProviderInput,
    ) -> Result<SecretTestResult, BindingError> {
        self.provider_tester
            .as_ref()
            .ok_or_else(|| {
                BindingError::Storage("Secret provider testing is not configured.".into())
            })?
            .test_connection(&input)
            .await
    }

    pub async fn test_external_secret(
        &self,
        input: VaultReference,
    ) -> Result<SecretTestResult, BindingError> {
        self.provider_tester
            .as_ref()
            .ok_or_else(|| {
                BindingError::Storage("Secret provider testing is not configured.".into())
            })?
            .test_external(&input)
            .await
    }

    #[must_use]
    pub fn store(&self) -> &Arc<dyn BindingRepository> {
        &self.store
    }

    pub fn encrypted_source(&self, value: &str) -> Result<BindingSource, BindingError> {
        if value.is_empty() || value.len() > 256 * 1024 {
            return Err(BindingError::Validation(
                "Enter a secret between 1 and 262144 bytes.".into(),
            ));
        }
        self.protector
            .protect(value.as_bytes())
            .map(BindingSource::Encrypted)
    }
    pub async fn create_internal_secret(
        &self,
        name: &str,
        value: &str,
        scope: SecretUseScope,
    ) -> Result<SecretDefinition, BindingError> {
        validate_name(name, "Secret")?;
        if value.is_empty() || value.len() > 256 * 1024 {
            return Err(BindingError::Validation(
                "Secret value must contain between 1 and 262144 bytes.".to_owned(),
            ));
        }
        let protected = self.protector.protect(value.as_bytes())?;
        self.store
            .create_internal_secret(name.trim(), &protected, scope)
            .await
    }
}
