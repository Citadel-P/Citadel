use super::secret_resolver::{Resolved, unavailable};
use citadel_bindings::{
    BindingError, ExternalReference, SecretProtector, SecretProviderTester, SecretTestResult,
    SecretValueError, TestSecretProviderInput,
    secret_providers::{
        MAX_PROVIDER_BYTES, ProviderReader, Values, VaultKvV2, VaultRead, VaultRecord,
    },
};
use citadel_credentials::{
    CredentialError, CredentialProtector, Material, Method, Scope, SealedCredential,
};
use futures_util::future::BoxFuture;
use sqlx::PgPool;
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone)]
pub(super) struct ProviderSources {
    pub pool: PgPool,
    pub protector: Arc<dyn SecretProtector>,
    pub vault: Arc<dyn VaultKvV2>,
    pub remote: Arc<dyn ProviderReader>,
}
pub(super) type Batch = HashMap<Uuid, HashMap<ExternalReference, Vec<Uuid>>>;
struct Protector<'a>(&'a dyn SecretProtector);
impl CredentialProtector for Protector<'_> {
    fn protect(&self, value: &[u8]) -> Result<String, CredentialError> {
        self.0
            .protect(value)
            .map_err(|_| CredentialError::Credential)
    }
    fn unprotect(&self, value: &str) -> Result<Zeroizing<Vec<u8>>, CredentialError> {
        self.0
            .unprotect(value)
            .map_err(|_| CredentialError::Credential)
    }
}

#[derive(sqlx::FromRow, PartialEq)]
pub(super) struct Connection {
    id: Uuid,
    method: String,
    destination: String,
    mountpath: Option<String>,
    providerproject: Option<String>,
    providerenvironment: Option<String>,
    providerconfig: Option<String>,
    materialrevision: i64,
    protectedconfiguration: String,
}
impl Connection {
    pub(super) fn scope(&self) -> Result<Scope, BindingError> {
        let mut scope = Scope {
            method: serde_json::from_value(self.method.clone().into())
                .map_err(|_| BindingError::Credential)?,
            destination: self.destination.clone(),
            mount_path: self.mountpath.clone(),
            project: self.providerproject.clone(),
            environment: self.providerenvironment.clone(),
            config: self.providerconfig.clone(),
        };
        let original = scope.clone();
        scope.normalize().map_err(|_| BindingError::Credential)?;
        if original != scope || !scope.method.is_secret_provider() {
            return Err(BindingError::Credential);
        }
        Ok(scope)
    }
    fn open(&self, protector: &dyn SecretProtector) -> Result<Material, BindingError> {
        SealedCredential {
            scope: self.scope()?,
            revision: self.materialrevision,
            envelope: self.protectedconfiguration.clone(),
        }
        .open(self.id, &Protector(protector))
        .map_err(|_| BindingError::Credential)
    }
}
impl ProviderSources {
    async fn connection(&self, id: Uuid) -> Result<Connection, BindingError> {
        sqlx::query_as("SELECT id,method,destination,mountpath,providerproject,providerenvironment,providerconfig,materialrevision,protectedconfiguration FROM credentials WHERE id=$1 AND usage='SecretProvider'")
            .bind(id).fetch_optional(&self.pool).await.map_err(super::storage)?.ok_or(BindingError::NotFound)
    }
    async fn read_group(
        &self,
        scope: &Scope,
        material: &Material,
        keys: &[ExternalReference],
    ) -> Result<Values, SecretValueError> {
        if keys.iter().any(|key| key.method() != scope.method) {
            return Err(unavailable());
        }
        if scope.method != Method::VaultKvV2 {
            return self.remote.read(scope, material, keys).await;
        }
        let mut records: HashMap<VaultRecord<'_>, Vec<(usize, String)>> = HashMap::new();
        for (i, key) in keys.iter().enumerate() {
            let ExternalReference::VaultKvV2(reference) = key else {
                return Err(unavailable());
            };
            records
                .entry(reference.record())
                .or_default()
                .push((i, reference.external_key.clone()));
        }
        let mut bytes = 0usize;
        let mut result = vec![None; keys.len()];
        for (record, group) in records {
            let (indices, fields): (Vec<_>, Vec<_>) = group.into_iter().unzip();
            let values = self
                .vault
                .read(VaultRead {
                    address: &scope.destination,
                    mount: scope.mount_path.as_deref().ok_or_else(unavailable)?,
                    path: record.path,
                    fields: &fields,
                    version: record.version,
                    token: &material.secret,
                })
                .await?;
            if values.len() != indices.len() {
                return Err(unavailable());
            }
            for (idx, value) in indices.into_iter().zip(values) {
                bytes = bytes.saturating_add(value.len());
                if bytes > MAX_PROVIDER_BYTES {
                    return Err(unavailable());
                }
                result[idx] = Some(value)
            }
        }
        result
            .into_iter()
            .map(|v| v.ok_or_else(unavailable))
            .collect()
    }
    pub(super) async fn read(
        &self,
        batch: Batch,
        connections: &HashMap<Uuid, Connection>,
        values: &mut Resolved,
    ) -> Result<(), SecretValueError> {
        let mut prepared = Vec::new();
        // Validate and open every authorized credential before starting any I/O.
        for (id, group) in batch {
            let c = connections.get(&id).ok_or_else(unavailable)?;
            let scope = c.scope().map_err(|_| unavailable())?;
            if group.keys().any(|k| k.method() != scope.method) {
                return Err(unavailable());
            }
            prepared.push((
                scope,
                c.open(self.protector.as_ref()).map_err(|_| unavailable())?,
                group,
            ));
        }
        let mut bytes = 0usize;
        for (scope, material, group) in prepared {
            let (keys, ids): (Vec<_>, Vec<_>) = group.into_iter().unzip();
            let results = self.read_group(&scope, &material, &keys).await?;
            if results.len() != keys.len() {
                return Err(unavailable());
            }
            for (definitions, value) in ids.into_iter().zip(results) {
                bytes = bytes.saturating_add(value.len().saturating_mul(definitions.len()));
                if bytes > MAX_PROVIDER_BYTES {
                    return Err(SecretValueError::External(
                        "Resolved secrets exceeded the batch size limit.".into(),
                    ));
                }
                for id in definitions {
                    values.insert(id, value.clone());
                }
            }
        }
        Ok(())
    }
    async fn probe(
        &self,
        input: &TestSecretProviderInput,
    ) -> Result<SecretTestResult, BindingError> {
        use TestSecretProviderInput::*;
        let current = match input {
            New(..) => None,
            Stored(id)
            | Replacement {
                credential_id: id, ..
            } => Some(self.connection(*id).await?),
        };
        let stored;
        let (mut scope, material) = match input {
            Stored(_) => {
                let c = current.as_ref().ok_or(BindingError::NotFound)?;
                stored = c.open(self.protector.as_ref())?;
                (c.scope()?, &stored)
            }
            New(scope, material) => (scope.clone(), material),
            Replacement {
                material,
                vault_scope,
                ..
            } => {
                let mut scope = current.as_ref().ok_or(BindingError::NotFound)?.scope()?;
                if let Some(v) = vault_scope {
                    if v.method != Method::VaultKvV2 || scope.method != Method::VaultKvV2 {
                        return Err(BindingError::Credential);
                    }
                    scope = v.clone();
                }
                (scope, material)
            }
        };
        if !scope.method.is_secret_provider() {
            return Err(BindingError::Credential);
        }
        scope
            .normalize()
            .and_then(|_| scope.validate_material(material))
            .map_err(|_| {
                BindingError::Validation("Invalid provider settings or login material.".into())
            })?;
        let result = if scope.method == Method::VaultKvV2 {
            self.vault
                .probe(
                    &scope.destination,
                    material.secret.as_str(),
                    !matches!(input, Stored(_)),
                )
                .await
        } else {
            Ok(self
                .remote
                .probe(&scope, material)
                .await
                .unwrap_or_else(|e| SecretTestResult::new(false, e.to_string())))
        };
        if let Some(c) = current
            && self.connection(c.id).await? != c
        {
            return Err(BindingError::Conflict("Connection changed.".into()));
        }
        result
    }
}
impl SecretProviderTester for ProviderSources {
    fn test_connection<'a>(
        &'a self,
        input: &'a TestSecretProviderInput,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        Box::pin(self.probe(input))
    }
    fn test_external<'a>(
        &'a self,
        input: &'a ExternalReference,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        Box::pin(async move {
            let key = input.normalized()?;
            let c = self.connection(key.credential_id()).await?;
            let scope = c.scope()?;
            super::changes::check_method(&key, scope.method)?;
            let material = c.open(self.protector.as_ref())?;
            let result = self.read_group(&scope, &material, &[key]).await.map(drop);
            if self.connection(c.id).await? != c {
                return Err(BindingError::Conflict("Connection changed.".into()));
            }
            Ok(match result {
                Ok(()) => SecretTestResult::new(true, "Access verified."),
                Err(e) => SecretTestResult::new(false, e.to_string()),
            })
        })
    }
}
