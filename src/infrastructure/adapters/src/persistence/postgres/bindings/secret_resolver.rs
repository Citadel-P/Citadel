use super::vault::{Connection, VaultBatch, VaultSources};
pub use citadel_bindings::SecretValueError;
use citadel_bindings::{
    BindingError, SecretProtector, SecretProviderTester, SecretTestResult, TestSecretProviderInput,
    VaultReference, secret_providers::VaultKvV2,
};
use futures_util::future::BoxFuture;
use sqlx::{PgPool, Row};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct PostgresSecretValueResolver {
    pub(super) pool: PgPool,
    protector: Arc<dyn SecretProtector>,
    vault: VaultSources,
}

#[derive(PartialEq)]
enum Source {
    Encrypted(String),
    VaultKvV2(VaultReference),
}

#[derive(PartialEq, Default)]
struct Snapshot {
    definitions: HashMap<Uuid, (String, Source)>,
    connections: HashMap<Uuid, Connection>,
}

pub(super) type Resolved = HashMap<Uuid, Zeroizing<String>>;
pub(super) fn unavailable() -> SecretValueError {
    SecretValueError::Validation("Secret is unavailable or access has changed.".into())
}
impl PostgresSecretValueResolver {
    pub fn new(
        pool: PgPool,
        protector: Arc<dyn SecretProtector>,
    ) -> Result<Self, SecretValueError> {
        Ok(Self::with_reader(
            pool,
            protector,
            crate::connectors::secret_reader()?,
        ))
    }
    pub fn with_reader(
        pool: PgPool,
        protector: Arc<dyn SecretProtector>,
        reader: Arc<dyn VaultKvV2>,
    ) -> Self {
        Self {
            vault: VaultSources {
                pool: pool.clone(),
                protector: protector.clone(),
                reader,
            },
            pool,
            protector,
        }
    }
    async fn sources(
        &self,
        ids: &[Uuid],
        scope: &str,
        target: Uuid,
    ) -> Result<Snapshot, SecretValueError> {
        let rows = sqlx::query(
            "SELECT d.id AS definition,d.providertype,d.externalpath,d.externalkey,d.externalversion,
                    i.encryptedvalue,c.id,c.destination,c.mountpath,c.materialrevision,c.protectedconfiguration,
                    concat_ws('/',d.xmin,i.xmin,g.xmin) AS revision
             FROM secretdefinitions d
             LEFT JOIN internalsecretvalues i ON i.secretid=d.id
             LEFT JOIN credentials c ON c.id=d.credentialid AND c.method=d.credentialmethod
             JOIN LATERAL (
                 SELECT xmin FROM secretusegrants WHERE secretid=d.id AND
                    ((scope='Global' AND resourceid='00000000-0000-0000-0000-000000000000')
                     OR (scope=$2 AND resourceid=$3)) ORDER BY scope LIMIT 1
             ) g ON true
             WHERE d.id=ANY($1)"
        ).bind(ids).bind(scope).bind(target).fetch_all(&self.pool).await.map_err(|_|unavailable())?;
        if rows.len() != ids.iter().collect::<HashSet<_>>().len() {
            return Err(unavailable());
        }
        let mut snapshot = Snapshot::default();
        for row in rows {
            let source = match row.get::<&str, _>("providertype") {
                "InternalEncrypted" => {
                    Source::Encrypted(row.try_get("encryptedvalue").map_err(|_| unavailable())?)
                }
                "VaultCompatibleKvV2" => {
                    let reference = VaultReference {
                        credential_id: row.try_get("id").map_err(|_| unavailable())?,
                        external_path: row.try_get("externalpath").map_err(|_| unavailable())?,
                        external_key: row.try_get("externalkey").map_err(|_| unavailable())?,
                        external_version: row.get("externalversion"),
                    };
                    let reference = reference.normalized().map_err(|_| unavailable())?;
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        snapshot.connections.entry(reference.credential_id)
                    {
                        slot.insert(sqlx::FromRow::from_row(&row).map_err(|_| unavailable())?);
                    }
                    Source::VaultKvV2(reference)
                }
                _ => return Err(unavailable()),
            };
            snapshot
                .definitions
                .insert(row.get("definition"), (row.get("revision"), source));
        }
        Ok(snapshot)
    }
    pub async fn resolve(
        &self,
        id: Uuid,
        scope: &str,
        target: Uuid,
    ) -> Result<Zeroizing<String>, SecretValueError> {
        self.resolve_many(&[id], scope, target)
            .await?
            .remove(&id)
            .ok_or_else(unavailable)
    }
    pub async fn resolve_many(
        &self,
        ids: &[Uuid],
        scope: &str,
        target: Uuid,
    ) -> Result<Resolved, SecretValueError> {
        tokio::time::timeout(
            std::time::Duration::from_secs(90),
            self.resolve_batch(ids, scope, target),
        )
        .await
        .map_err(|_| SecretValueError::External("Secret resolution timed out.".into()))?
    }

    async fn resolve_batch(
        &self,
        ids: &[Uuid],
        scope: &str,
        target: Uuid,
    ) -> Result<Resolved, SecretValueError> {
        let mut values = Resolved::new();
        if ids.is_empty() {
            return Ok(values);
        }
        let sources = self.sources(ids, scope, target).await?;
        let mut batch = VaultBatch::default();
        for (&id, (_, source)) in &sources.definitions {
            match source {
                Source::Encrypted(envelope) => {
                    let bytes = self
                        .protector
                        .unprotect(envelope)
                        .map_err(|_| unavailable())?;
                    values.insert(
                        id,
                        Zeroizing::new(
                            String::from_utf8(bytes.to_vec()).map_err(|_| unavailable())?,
                        ),
                    );
                }
                Source::VaultKvV2(reference) => batch.add(id, reference),
            }
        }
        self.vault
            .read(batch, &sources.connections, &mut values)
            .await?;
        if sources != self.sources(ids, scope, target).await? {
            return Err(unavailable());
        }
        Ok(values)
    }
}

impl SecretProviderTester for PostgresSecretValueResolver {
    fn test_connection<'a>(
        &'a self,
        input: &'a TestSecretProviderInput,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        self.vault.test_connection(input)
    }
    fn test_external<'a>(
        &'a self,
        input: &'a VaultReference,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        self.vault.test_external(input)
    }
}
