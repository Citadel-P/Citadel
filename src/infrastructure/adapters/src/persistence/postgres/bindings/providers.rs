use super::secret_resolver::{PostgresSecretValueResolver, Resolved, unavailable};
use citadel_bindings::{
    BindingError, ExternalReference, SecretProtector, SecretProviderTester, SecretTestResult,
    SecretValueError, TestSecretProviderInput,
    secret_providers::{FileDecryptor, MAX_PROVIDER_BYTES, Values},
};
use citadel_credentials::{
    CredentialError, CredentialProtector, Material, Method, Scope, SealedCredential,
};
use futures_util::future::BoxFuture;
use sqlx::{Postgres, Transaction};
use std::collections::HashMap;
use uuid::Uuid;
use zeroize::Zeroizing;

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
}

impl PostgresSecretValueResolver {
    fn open_connection(
        &self,
        connection: &Connection,
        scope: &Scope,
    ) -> Result<Material, BindingError> {
        self.open_provider(
            connection.id,
            scope,
            connection.materialrevision,
            connection.protectedconfiguration.clone(),
        )
    }

    fn open_provider(
        &self,
        id: Uuid,
        scope: &Scope,
        revision: i64,
        envelope: String,
    ) -> Result<Material, BindingError> {
        SealedCredential {
            scope: scope.clone(),
            revision,
            envelope,
        }
        .open(id, &Protector(self.protector.as_ref()))
        .map_err(|_| BindingError::Credential)
    }

    /// The consumer has authorized the source and locked the credential for share.
    /// Open its material in that transaction, then release the lock before I/O.
    pub(in crate::persistence::postgres) async fn file_provider(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
        scope: &Scope,
        revision: i64,
    ) -> Result<(&dyn FileDecryptor, Material), BindingError> {
        let decryptor = self
            .readers
            .file_decryptor(scope.method)
            .ok_or(BindingError::Credential)?;
        let envelope = sqlx::query_scalar(
            "SELECT protectedconfiguration FROM credentials
             WHERE id=$1 AND method=$2 AND usage=$3 AND materialrevision=$4",
        )
        .bind(id)
        .bind(scope.method.name())
        .bind(scope.method.usage())
        .bind(revision)
        .fetch_one(&mut **tx)
        .await
        .map_err(super::storage)?;
        Ok((
            decryptor,
            self.open_provider(id, scope, revision, envelope)?,
        ))
    }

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
        let values = self
            .readers
            .get(scope.method)
            .ok_or_else(unavailable)?
            .read(scope, material, keys)
            .await?;
        if values.len() != keys.len() {
            return Err(unavailable());
        }
        Ok(values)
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
            let material = self.open_connection(c, &scope).map_err(|_| unavailable())?;
            prepared.push((scope, material, group));
        }
        let mut bytes = 0usize;
        for (scope, material, group) in prepared {
            let (keys, ids): (Vec<_>, Vec<_>) = group.into_iter().unzip();
            let results = self.read_group(&scope, &material, &keys).await?;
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
                let scope = c.scope()?;
                stored = self.open_connection(c, &scope)?;
                (scope, &stored)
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
        let result = self
            .readers
            .get(scope.method)
            .ok_or(BindingError::Credential)?
            .probe(&scope, material, !matches!(input, Stored(_)))
            .await
            .unwrap_or_else(|e| SecretTestResult::new(false, e.to_string()));
        if let Some(c) = current
            && self.connection(c.id).await? != c
        {
            return Err(BindingError::Conflict("Connection changed.".into()));
        }
        Ok(result)
    }
}
impl SecretProviderTester for PostgresSecretValueResolver {
    fn test_connection<'a>(
        &'a self,
        input: &'a TestSecretProviderInput,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        timed_probe(self.probe(input))
    }
    fn test_external<'a>(
        &'a self,
        input: &'a ExternalReference,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        timed_probe(async move {
            let key = input.normalized()?;
            let c = self.connection(key.credential_id()).await?;
            let scope = c.scope()?;
            super::changes::check_method(&key, scope.method)?;
            let material = self.open_connection(&c, &scope)?;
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

fn timed_probe<'a>(
    f: impl Future<Output = Result<SecretTestResult, BindingError>> + Send + 'a,
) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
    Box::pin(async move {
        tokio::time::timeout(std::time::Duration::from_secs(90), f)
            .await
            .unwrap_or_else(|_| Ok(SecretTestResult::new(false, "Provider request timed out.")))
    })
}
