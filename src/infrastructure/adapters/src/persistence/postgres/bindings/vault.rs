use citadel_bindings::{
    BindingError, SecretProtector, SecretProviderTester, SecretTestResult, TestSecretProviderInput,
    VaultReference,
    secret_providers::{VaultKvV2, VaultRead, VaultRecord},
};
use citadel_credentials::{CredentialError, CredentialProtector, Method, Scope, SealedCredential};
use futures_util::future::BoxFuture;
use sqlx::PgPool;
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::secret_resolver::{Resolved, unavailable};
use citadel_bindings::SecretValueError;

#[derive(Clone)]
pub(super) struct VaultSources {
    pub pool: PgPool,
    pub protector: Arc<dyn SecretProtector>,
    pub reader: Arc<dyn VaultKvV2>,
}

#[derive(Default)]
pub(super) struct VaultBatch<'a>(HashMap<VaultRecord<'a>, Vec<(Uuid, String)>>);
impl<'a> VaultBatch<'a> {
    pub fn add(&mut self, id: Uuid, reference: &'a VaultReference) {
        self.0
            .entry(reference.record())
            .or_default()
            .push((id, reference.external_key.clone()));
    }
}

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
    destination: String,
    mountpath: String,
    materialrevision: i64,
    protectedconfiguration: String,
}
impl Connection {
    fn open(
        &self,
        protector: &dyn SecretProtector,
    ) -> Result<citadel_credentials::Material, BindingError> {
        SealedCredential {
            scope: Scope {
                method: Method::VaultKvV2,
                destination: self.destination.clone(),
                mount_path: Some(self.mountpath.clone()),
            },
            revision: self.materialrevision,
            envelope: self.protectedconfiguration.clone(),
        }
        .open(self.id, &Protector(protector))
        .map_err(|_| BindingError::Credential)
    }
}
impl VaultSources {
    async fn connection(&self, id: Uuid) -> Result<Connection, BindingError> {
        sqlx::query_as("SELECT id,destination,mountpath,materialrevision,protectedconfiguration FROM credentials WHERE id=$1 AND method='VaultKvV2'")
        .bind(id).fetch_optional(&self.pool).await.map_err(super::storage)?.ok_or(BindingError::NotFound)
    }

    pub async fn read(
        &self,
        batch: VaultBatch<'_>,
        connections: &HashMap<Uuid, Connection>,
        values: &mut Resolved,
    ) -> Result<(), SecretValueError> {
        for (request, group) in batch.0 {
            let connection = connections
                .get(&request.credential_id)
                .ok_or_else(unavailable)?;
            let (definitions, fields): (Vec<_>, Vec<_>) = group.into_iter().unzip();
            let material = connection
                .open(self.protector.as_ref())
                .map_err(|_| unavailable())?;
            let record = self
                .reader
                .read(VaultRead {
                    address: &connection.destination,
                    mount: &connection.mountpath,
                    path: request.path,
                    fields: &fields,
                    version: request.version,
                    token: &material.secret,
                })
                .await?;
            if record.len() != definitions.len() {
                return Err(unavailable());
            }
            values.extend(definitions.into_iter().zip(record));
        }
        Ok(())
    }
}
impl SecretProviderTester for VaultSources {
    fn test_connection<'a>(
        &'a self,
        input: &'a TestSecretProviderInput,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        Box::pin(async move {
            let mut scope = Scope {
                method: Method::VaultKvV2,
                destination: input.address.clone(),
                mount_path: Some(input.mount_path.clone()),
            };
            scope
                .normalize()
                .map_err(|_| BindingError::Validation("Invalid Vault settings.".into()))?;
            let current = match input.credential_id {
                Some(id) => Some(self.connection(id).await?),
                None => None,
            };

            let supplied = input.token.as_deref().filter(|v| !v.is_empty());
            let material = if let Some(token) = supplied {
                let material = citadel_credentials::Material {
                    username: None,
                    secret: token.to_owned(),
                };
                scope
                    .validate_material(&material)
                    .map_err(|_| BindingError::Validation("Invalid Vault token.".into()))?;
                material
            } else {
                let c = current
                    .as_ref()
                    .filter(|c| {
                        c.destination == scope.destination
                            && Some(&c.mountpath) == scope.mount_path.as_ref()
                    })
                    .ok_or_else(|| {
                        BindingError::Validation(
                            "Provide a token for the selected destination.".into(),
                        )
                    })?;
                c.open(self.protector.as_ref())?
            };
            let result = self
                .reader
                .probe(&scope.destination, &material.secret, supplied.is_some())
                .await?;
            if let Some(c) = current
                && self.connection(c.id).await? != c
            {
                return Err(BindingError::Conflict("Connection changed.".into()));
            }
            Ok(result)
        })
    }
    fn test_external<'a>(
        &'a self,
        input: &'a VaultReference,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        Box::pin(async move {
            let input = input.normalized()?;
            let c = self.connection(input.credential_id).await?;
            let token = c.open(self.protector.as_ref())?;
            let result = self
                .reader
                .read(VaultRead {
                    address: &c.destination,
                    mount: &c.mountpath,
                    path: input.record().path,
                    version: input.external_version,
                    fields: std::slice::from_ref(&input.external_key),
                    token: &token.secret,
                })
                .await;
            if self.connection(c.id).await? != c {
                return Err(BindingError::Conflict("Connection changed.".into()));
            }
            Ok(match result {
                Ok(_) => SecretTestResult::new(true, "Access verified."),
                Err(e) => SecretTestResult::new(false, e.to_string()),
            })
        })
    }
}
