use super::providers::{Batch, Connection, ProviderSources};
pub use citadel_bindings::SecretValueError;
use citadel_bindings::{
    BindingError, ExternalReference, SecretProtector, SecretProviderTester, SecretTestResult,
    TestSecretProviderInput,
    secret_providers::{ProviderReader, VaultKvV2},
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
    providers: ProviderSources,
}

#[derive(PartialEq)]
enum Source {
    Encrypted(String),
    External(ExternalReference),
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
        Ok(Self::with_readers(
            pool,
            protector,
            crate::connectors::secret_reader()?,
            Arc::new(crate::connectors::secret_providers::RemoteReader::new()?),
        ))
    }
    pub fn with_readers(
        pool: PgPool,
        protector: Arc<dyn SecretProtector>,
        vault: Arc<dyn VaultKvV2>,
        remote: Arc<dyn ProviderReader>,
    ) -> Self {
        Self {
            providers: ProviderSources {
                pool: pool.clone(),
                protector: protector.clone(),
                vault,
                remote,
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
                    i.encryptedvalue,c.id,c.method,c.providerproject,c.providerenvironment,c.providerconfig,c.destination,c.mountpath,c.materialrevision,c.protectedconfiguration,
                    concat_ws('/',d.xmin,i.xmin,g.revisions) AS revision
             FROM secretdefinitions d
             LEFT JOIN internalsecretvalues i ON i.secretid=d.id
             LEFT JOIN credentials c ON c.id=d.credentialid AND c.method=d.credentialmethod
             JOIN LATERAL (
                 SELECT string_agg(concat_ws(':',scope,xmin),',' ORDER BY scope) AS revisions FROM secretusegrants WHERE secretid=d.id AND
                    ((scope='Global' AND resourceid='00000000-0000-0000-0000-000000000000')
                     OR (scope=$2 AND resourceid=$3)) HAVING count(*)>0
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
                kind => {
                    let reference = ExternalReference::from_columns(
                        super::rows::parse_provider_type(kind).map_err(|_| unavailable())?,
                        row.try_get("id").map_err(|_| unavailable())?,
                        row.get("externalpath"),
                        row.try_get("externalkey").map_err(|_| unavailable())?,
                        row.get("externalversion"),
                    )
                    .map_err(|_| unavailable())?;
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        snapshot.connections.entry(reference.credential_id())
                    {
                        slot.insert(sqlx::FromRow::from_row(&row).map_err(|_| unavailable())?);
                    }
                    Source::External(reference)
                }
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
        let mut batch = Batch::default();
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
                Source::External(reference) => batch
                    .entry(reference.credential_id())
                    .or_default()
                    .entry(reference.clone())
                    .or_default()
                    .push(id),
            }
        }
        self.providers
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
        timed_probe(self.providers.test_connection(input))
    }
    fn test_external<'a>(
        &'a self,
        input: &'a ExternalReference,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        timed_probe(self.providers.test_external(input))
    }
}

fn timed_probe(
    f: BoxFuture<'_, Result<SecretTestResult, BindingError>>,
) -> BoxFuture<'_, Result<SecretTestResult, BindingError>> {
    Box::pin(async move {
        tokio::time::timeout(std::time::Duration::from_secs(90), f)
            .await
            .unwrap_or_else(|_| Ok(SecretTestResult::new(false, "Provider request timed out.")))
    })
}
