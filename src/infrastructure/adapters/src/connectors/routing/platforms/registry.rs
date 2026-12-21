//! Read-mostly connector snapshot and reusable channels, keyed only by persisted Platforms.
//! No authorization data is cached. PostgreSQL and the periodic refresh are authoritative.
use crate::connectors::agent::client::AgentClient;
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use tokio::sync::{RwLock, watch};
use tokio_util::sync::CancellationToken;

// Workload classes have independent capacity. Inventory is sequential inside
// each target, so the target limit is also its maximum external-operation count.
pub const HEALTH_CONCURRENCY: usize = 4;
pub const INVENTORY_CONCURRENCY: usize = 2;
pub const STATS_CONCURRENCY: usize = 8;

#[derive(Clone)]
pub struct PlatformTarget {
    pub id: uuid::Uuid,
    pub name: String,
    pub address: String,
    pub connector_type: citadel_platforms::ConnectorKind,
    pub platform_type: citadel_platforms::PlatformKind,
    pub agent: Option<Arc<AgentClient>>,
}

pub struct PlatformRuntimeRegistry {
    /// Shared by Direct/Local and Edge inventory: at most two external operations.
    pub inventory_budget: citadel_runtime::IoBudget,
    identities: Arc<crate::persistence::postgres::platforms::runtime_index::RuntimeIdentityIndex>,
    pool: PgPool,
    base: Option<AgentClient>,
    targets: RwLock<Arc<Vec<PlatformTarget>>>,
    refresh_lock: tokio::sync::Mutex<()>,
    changed: watch::Sender<u64>,
    subscriptions: watch::Sender<()>,
}

impl PlatformRuntimeRegistry {
    pub fn new(pool: PgPool, base: Option<AgentClient>) -> Arc<Self> {
        Arc::new(Self {
            inventory_budget: citadel_runtime::IoBudget::new(
                INVENTORY_CONCURRENCY.try_into().unwrap(),
                citadel_runtime::runtime_metrics::RuntimeWork::Inventory,
            ),
            identities:
                crate::persistence::postgres::platforms::runtime_index::RuntimeIdentityIndex::attach(
                    pool.clone(),
                ),
            pool,
            base,
            targets: RwLock::new(Arc::new(Vec::new())),
            refresh_lock: tokio::sync::Mutex::new(()),
            changed: watch::channel(0).0,
            subscriptions: watch::channel(()).0,
        })
    }

    pub async fn snapshot(&self) -> Arc<Vec<PlatformTarget>> {
        self.targets.read().await.clone()
    }
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    pub fn subscription_wakes(&self) -> watch::Receiver<()> {
        self.subscriptions.subscribe()
    }

    pub fn ensure_subscriptions(&self) {
        self.subscriptions.send_modify(|_| {});
    }

    pub async fn refresh(&self) -> Result<(), sqlx::Error> {
        let _refresh = self.refresh_lock.lock().await;
        if !self.identities.initialized() {
            self.identities.rebuild().await?;
        }
        let _iteration = citadel_runtime::runtime_metrics::RuntimeWork::Targets.start();
        let rows =
            crate::persistence::postgres::platforms::connection::registered_targets(&self.pool)
                .await?;
        let previous = self.snapshot().await;
        let mut by_id: std::collections::HashMap<_, _> =
            previous.iter().map(|target| (target.id, target)).collect();
        let select = self.base.as_ref().map(AgentClient::address_batch);
        let mut next = Vec::with_capacity(rows.len());
        for row in rows {
            let id = row.id;
            let address = row.address;
            let connector_type = row.connector;
            let agent = if connector_type == citadel_platforms::ConnectorKind::Agent {
                by_id
                    .get(&id)
                    .filter(|target| {
                        target.address == address && target.connector_type == connector_type
                    })
                    .and_then(|target| target.agent.clone())
                    .filter(|agent| !agent.retired())
                    .or_else(|| {
                        select
                            .as_ref()
                            .and_then(|resolve| match resolve(&address, id) {
                                Ok(client) => Some(Arc::new(client)),
                                Err(error) => {
                                    tracing::warn!(%error, %id, "Platform Agent address rejected");
                                    None
                                }
                            })
                    })
            } else {
                None
            };
            if let Some(new) = &agent
                && by_id
                    .get(&id)
                    .and_then(|old| old.agent.as_ref())
                    .is_some_and(|old| Arc::ptr_eq(old, new))
            {
                by_id.remove(&id);
            }
            next.push(PlatformTarget {
                id,
                address,
                connector_type,
                agent,
                name: row.name,
                platform_type: row.kind,
            });
        }
        let changed = previous.len() != next.len()
            || previous.iter().zip(&next).any(|(old, new)| {
                old.agent.is_some() != new.agent.is_some()
                    || old.agent.as_ref().is_some_and(|a| a.retired())
                    || old.id != new.id
                    || old.name != new.name
                    || old.address != new.address
                    || old.connector_type != new.connector_type
                    || old.platform_type != new.platform_type
            });
        let mut targets = self.targets.write().await;
        for agent in by_id.values().filter_map(|old| old.agent.as_ref()) {
            agent.retire_direct_session()
        }
        *targets = Arc::new(next);
        drop(targets);
        if changed {
            self.changed
                .send_modify(|generation| *generation = generation.wrapping_add(1));
        }
        Ok(())
    }

    pub async fn agent(&self, platform: uuid::Uuid) -> Option<AgentClient> {
        self.snapshot()
            .await
            .iter()
            .find(|target| target.id == platform)
            .and_then(|target| target.agent.as_deref())
            .filter(|agent| !agent.retired())
            .cloned()
    }

    pub async fn reconfigured(&self, id: uuid::Uuid, address: &str) {
        let mut changes = self.changes();
        loop {
            let same = self.snapshot().await.iter().any(|target| {
                target.id == id
                    && target.connector_type == citadel_platforms::ConnectorKind::Agent
                    && target.address.trim_end_matches('/') == address.trim_end_matches('/')
            });
            if !same || changes.changed().await.is_err() {
                return;
            }
        }
    }

    pub async fn run(
        self: Arc<Self>,
        cancellation: CancellationToken,
        mut updates: watch::Receiver<()>,
    ) -> Result<(), std::convert::Infallible> {
        let mut policies = self.base.as_ref().map(AgentClient::policy_changes);
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            if let Some(job) = citadel_runtime::jobs::JobHandle::current() {
                job.policy("Target changes or 60 second safety check", None);
                job.waiting("Waiting for target changes or safety check", None);
            }
            tokio::select! {
                () = cancellation.cancelled() => return Ok(()),
                _ = tick.tick() => {},
                _ = async {
                    match &mut policies {
                        Some(rx) => { let _ = rx.changed().await; }
                        None => std::future::pending::<()>().await,
                    }
                } => {},
                result = updates.changed() => if result.is_err() {
                    tokio::select! { ()=cancellation.cancelled()=>return Ok(()), _=tokio::time::sleep(Duration::from_secs(60))=>{} }
                }
            }
            // Watch coalesces arbitrarily many mutations into one refresh.
            tokio::select! { ()=cancellation.cancelled()=>return Ok(()), _=tokio::time::sleep(Duration::from_millis(100))=>{} }
            updates.borrow_and_update();
            let result = tokio::select! { ()=cancellation.cancelled()=>return Ok(()), result=citadel_runtime::jobs::observe(self.refresh())=>result };
            if let Err(error) = result {
                tracing::warn!(%error, "Platform target refresh failed; retaining last snapshot");
            }
        }
    }
}

impl crate::connectors::routing::platforms::runtime::PlatformAgentResolver
    for PlatformRuntimeRegistry
{
    fn resolve_agent<'a>(
        &'a self,
        platform: uuid::Uuid,
        address: &'a str,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Arc<AgentClient>, citadel_platforms::RuntimeCapabilityError>,
    > {
        Box::pin(async move {
            for refresh in [false, true] {
                if refresh {
                    self.refresh().await.map_err(|e| {
                        citadel_platforms::RuntimeCapabilityError::new(
                            citadel_platforms::RuntimeErrorKind::Remote,
                            e.to_string(),
                            true,
                        )
                    })?;
                }
                if let Some(client) = self
                    .snapshot()
                    .await
                    .iter()
                    .find(|t| {
                        t.id == platform
                            && t.address.trim_end_matches('/') == address.trim_end_matches('/')
                    })
                    .and_then(|t| t.agent.clone())
                    .filter(|agent| !agent.retired())
                {
                    return Ok(client);
                }
            }
            Err(citadel_platforms::RuntimeCapabilityError::new(
                citadel_platforms::RuntimeErrorKind::Unavailable,
                "Platform connection changed or is unavailable",
                true,
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires CITADEL_TEST_DATABASE_URL"]
    async fn persisted_generations_reuse_channels_and_remove_deleted_targets() {
        let url = std::env::var("CITADEL_TEST_DATABASE_URL").unwrap();
        citadel_database::MigrationRunner::migrate(&url)
            .await
            .unwrap();
        let pool = PgPool::connect(&url).await.unwrap();
        let signer =
            crate::connectors::agent::client::AgentRequestSigner::from_bytes(&[42; 32]).unwrap();
        let base = AgentClient::lazy(
            "http://localhost",
            signer.clone(),
            Duration::from_secs(1),
            true,
        )
        .unwrap();
        let registry = PlatformRuntimeRegistry::new(pool.clone(), Some(base));
        let id = uuid::Uuid::now_v7();
        sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,volumecount,platformdescriptor,status) VALUES($1,$1::text,'http://127.0.0.1:49151','Agent',0,0,0,0,0,'{\"$type\":\"Docker\"}','Offline')").bind(id).execute(&pool).await.unwrap();
        registry.refresh().await.unwrap();
        let first = registry
            .snapshot()
            .await
            .iter()
            .find(|target| target.id == id)
            .unwrap()
            .agent
            .clone()
            .unwrap();
        registry.refresh().await.unwrap();
        let unchanged = registry
            .snapshot()
            .await
            .iter()
            .find(|target| target.id == id)
            .unwrap()
            .agent
            .clone()
            .unwrap();
        assert!(Arc::ptr_eq(&first, &unchanged));
        use crate::connectors::routing::platforms::runtime::PlatformAgentResolver;
        let command = registry
            .resolve_agent(id, "http://127.0.0.1:49151")
            .await
            .unwrap();
        assert!(
            Arc::ptr_eq(&command, &first),
            "commands reuse the worker connection owner"
        );
        let router = super::super::runtime::PlatformRuntimeRouter::new(
            pool.clone(),
            citadel_docker::client::DockerClient::new(
                std::path::Path::new("/tmp/citadel-unused-registry.sock"),
                Duration::from_secs(1),
            )
            .unwrap(),
            None,
            crate::connectors::edge::EdgeRegistry::default(),
        )
        .with_agent_resolver(registry.clone());
        sqlx::query("UPDATE platforms SET address='http://127.0.0.1:49152' WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        // A request observes the changed address before the background refresh.
        let resolved = router
            .resolve(id, None, false, &CancellationToken::new())
            .await
            .unwrap();
        assert!(
            matches!(resolved, super::super::runtime::Runtime::Agent(agent) if agent.address() == "http://127.0.0.1:49152")
        );
        let changed = registry
            .snapshot()
            .await
            .iter()
            .find(|target| target.id == id)
            .unwrap()
            .agent
            .clone()
            .unwrap();
        assert!(!Arc::ptr_eq(&first, &changed));
        assert!(first.retired());
        assert!(!changed.retired());
        assert_eq!(changed.address(), "http://127.0.0.1:49152");
        // The persisted address stays the same while policy changes. HTTP cannot
        // supply a bound client. Restoring signed mode must wake subscribers too.
        use citadel_platforms::management::{DirectPolicy, DirectTarget};
        let target = DirectTarget { id, pool: false };
        signer
            .change(
                target,
                DirectPolicy {
                    revoked: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(registry.agent(id).await.is_none());
        registry.refresh().await.unwrap();
        let wake = registry.changes();
        signer
            .change(
                target,
                DirectPolicy {
                    revision: 1,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        registry.refresh().await.unwrap();
        assert!(wake.has_changed().unwrap());
        let restored = registry.agent(id).await.unwrap();
        sqlx::query("DELETE FROM platforms WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        // A deleted Platform cannot be resolved through a still-cached Agent.
        assert!(registry.agent(id).await.is_some());
        let removed = router
            .resolve(id, None, false, &CancellationToken::new())
            .await;
        assert!(
            matches!(removed, Err(error) if error.kind == citadel_platforms::RuntimeErrorKind::NotFound)
        );
        // No notification: the exact same authoritative refresh used by the timer recovers it.
        registry.refresh().await.unwrap();
        assert!(registry.agent(id).await.is_none());
        assert!(changed.retired());
        assert!(restored.retired());
        assert!(
            !registry
                .snapshot()
                .await
                .iter()
                .any(|target| target.id == id)
        );
        pool.close().await;
    }
}
