use crate::AuthorizedReadError;
use crate::*;
use citadel_primitives::ActorId;
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub struct PlatformReadService {
    pub(super) store: Arc<dyn PlatformReader>,
    inventory_reads: Arc<std::sync::Mutex<BTreeMap<Uuid, std::sync::Weak<tokio::sync::Mutex<()>>>>>,
}

impl PlatformReadService {
    /// Caller must authorize Inspect on the owning Platform before this live read.
    pub async fn container_processes(
        &self,
        runtime: &dyn crate::runtime_provider::PlatformRuntimeProvider,
        container: &ContainerDetails,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<crate::containers::ContainerProcesses, RuntimeCapabilityError> {
        if container.projection_stale_since.is_some() {
            return Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::Conflict,
                "Container inventory is stale. Refresh before inspecting.",
                false,
            ));
        }
        let platform = self
            .get_platform(container.platform_id)
            .await
            .map_err(|_| {
                RuntimeCapabilityError::new(RuntimeErrorKind::Remote, "Cannot read Platform", true)
            })?
            .ok_or_else(|| {
                RuntimeCapabilityError::new(RuntimeErrorKind::NotFound, "Platform not found", false)
            })?;
        if platform.status != citadel_primitives::PlatformStatus::Online {
            return Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::Conflict,
                "Platform is disconnected or unavailable.",
                true,
            ));
        }
        if !container.state.eq_ignore_ascii_case("running")
            && !container.state.eq_ignore_ascii_case("paused")
        {
            return Ok(crate::containers::ContainerProcesses::default());
        }
        static PROCESS_READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(16);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let _permit = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(RuntimeCapabilityError::new(RuntimeErrorKind::Cancelled, "Process read cancelled", false)),
                permit = PROCESS_READS.acquire() => permit.expect("process semaphore stays open"),
            };
            runtime
                .container_inspection(
                    container.platform_id,
                    container.docker_node_id.as_deref(),
                    cancel,
                )
                .await?
                .processes(&container.container_id, cancel)
                .await
        })
        .await
        .unwrap_or_else(|_| {
            Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::Timeout,
                "Container process read timed out.",
                true,
            ))
        })
    }

    pub async fn network_containers(
        &self,
        actor: ActorId,
        administrator: bool,
        platform: Uuid,
        container: Option<Uuid>,
    ) -> Result<Vec<crate::network_usage::NetworkContainer>, AuthorizedReadError> {
        self.store
            .network_containers(actor, administrator, platform, container)
            .await
    }

    pub async fn network_usage(
        &self,
        actor: ActorId,
        administrator: bool,
        platform: Uuid,
        networks: &[crate::network_usage::NetworkUsageQuery],
        scope: crate::network_usage::NetworkUsageScope<'_>,
        inspection: Option<(
            &dyn NetworkInventoryPort,
            &tokio_util::sync::CancellationToken,
        )>,
    ) -> Result<crate::network_usage::NetworkUsageReport, AuthorizedReadError> {
        use crate::network_usage::{NetworkRelationship, NetworkUsageScope, local_network_names};

        let candidates = scope.candidates;
        let report = self
            .store
            .network_usage(actor, administrator, platform, networks, scope)
            .await?;
        // Active and non-Compose inspections usually have no inventory. Only
        // a visible short-ID match can require another daemon read.
        let (Some((runtime, cancel)), [network], [usage]) =
            (inspection, networks, report.usage.as_slice())
        else {
            return Ok(report);
        };
        if network.scope != "local" || network.docker_node_id.is_some() {
            return Ok(report);
        }
        let prefixes: Vec<_> = usage
            .entries
            .iter()
            .filter(|entry| entry.relationship == NetworkRelationship::SavedReference)
            .filter_map(|entry| entry.reference.as_deref())
            .filter(|&name| {
                name != network.name && name != network.id && network.id.starts_with(name)
            })
            .collect();
        if prefixes.is_empty() {
            return Ok(report);
        }
        let inventory = runtime
            .list_network_topology(cancel)
            .await
            .map_err(AuthorizedReadError::Runtime)?;
        let local_names = local_network_names(&inventory);
        if !prefixes.into_iter().any(|name| local_names.contains(name)) {
            return Ok(report);
        }
        // Re-evaluate the original queries before redacting endpoints. The
        // same workload may have another matching ID or project reference.
        self.store
            .network_usage(
                actor,
                administrator,
                platform,
                networks,
                NetworkUsageScope {
                    candidates,
                    local_names,
                },
            )
            .await
    }

    pub async fn container_health_history(
        &self,
        container: Uuid,
        window: crate::StatsWindow,
        now: i64,
    ) -> Result<Vec<crate::container_health::ContainerHealthTransition>, AuthorizedReadError> {
        self.store
            .container_health_history(container, window, now)
            .await
    }
    pub async fn container_owner_names(
        &self,
        actor: ActorId,
        administrator: bool,
        containers: &[Uuid],
    ) -> Result<BTreeMap<Uuid, Vec<String>>, AuthorizedReadError> {
        self.store
            .container_owner_names(actor, administrator, containers)
            .await
    }

    pub async fn container_identity(
        &self,
        container: Uuid,
    ) -> Result<Option<ContainerIdentity>, AuthorizedReadError> {
        self.store.container_identity(container).await
    }

    pub async fn container_identities(
        &self,
        platform: Uuid,
    ) -> Result<Vec<ContainerIdentity>, AuthorizedReadError> {
        self.store.container_identities(platform).await
    }
    pub async fn platform_telemetry(
        &self,
        platform: Uuid,
    ) -> Result<Option<PlatformTelemetryContext>, AuthorizedReadError> {
        self.store.platform_telemetry(platform).await
    }

    #[must_use]
    pub fn new(store: Arc<dyn PlatformReader>) -> Self {
        Self {
            store,
            inventory_reads: Default::default(),
        }
    }

    /// Coalesce concurrent lazy initialization on one Platform without serializing
    /// different Platforms or holding database locks while querying the daemon.
    pub async fn inventory_guard(&self, platform: Uuid) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self
                .inventory_reads
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            locks.retain(|_, lock| lock.strong_count() > 0);
            if let Some(lock) = locks.get(&platform).and_then(std::sync::Weak::upgrade) {
                lock
            } else {
                let lock = Arc::new(tokio::sync::Mutex::new(()));
                locks.insert(platform, Arc::downgrade(&lock));
                lock
            }
        };
        lock.lock_owned().await
    }

    pub async fn list_authorized(
        &self,
        actor_id: ActorId,
        is_administrator: bool,
        tags: &[String],
    ) -> Result<Vec<PlatformDetails>, AuthorizedReadError> {
        self.store
            .list_authorized(actor_id, is_administrator, tags)
            .await
    }

    pub async fn get_matching_platform(
        &self,
        id: Uuid,
        tags: &[String],
    ) -> Result<Option<PlatformDetails>, AuthorizedReadError> {
        self.store.get_matching_platform(id, tags).await
    }

    pub async fn get_platform(
        &self,
        id: Uuid,
    ) -> Result<Option<PlatformDetails>, AuthorizedReadError> {
        self.store.get_platform(id).await
    }

    pub async fn permissions_for_platforms(
        &self,
        actor_id: ActorId,
        platform_ids: &[Uuid],
    ) -> Result<BTreeMap<Uuid, EffectivePlatformPermission>, AuthorizedReadError> {
        self.store
            .permissions_for_platforms(actor_id, platform_ids)
            .await
    }

    pub async fn list_containers(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<ContainerDetails>, AuthorizedReadError> {
        self.store.list_containers(platform_id).await
    }

    pub async fn get_container(
        &self,
        id: Uuid,
    ) -> Result<Option<ContainerDetails>, AuthorizedReadError> {
        self.store.get_container(id).await
    }

    pub async fn containers_by_runtime_id(
        &self,
        platform_id: Uuid,
        docker_id: &str,
    ) -> Result<Vec<ContainerDetails>, AuthorizedReadError> {
        self.store
            .containers_by_runtime_id(platform_id, docker_id)
            .await
    }

    pub async fn containers_by_runtime_ids(
        &self,
        platform_id: Uuid,
        docker_ids: &[String],
    ) -> Result<Vec<ContainerDetails>, AuthorizedReadError> {
        self.store
            .containers_by_runtime_ids(platform_id, docker_ids)
            .await
    }

    pub async fn list_stack_containers(
        &self,
        stack_id: Uuid,
    ) -> Result<Vec<ContainerDetails>, AuthorizedReadError> {
        self.store.list_stack_containers(stack_id).await
    }

    pub async fn get_container_by_reference(
        &self,
        reference: &str,
    ) -> Result<Option<ContainerDetails>, AuthorizedReadError> {
        let Some(id) = self.store.resolve_container_reference(reference).await? else {
            return Ok(None);
        };
        self.store.get_container(id).await
    }

    pub async fn list_images(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<ImageDetails>, AuthorizedReadError> {
        self.store.list_images(platform_id).await
    }

    pub async fn list_node_volumes(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<NodeResourceProjection<crate::RuntimeVolumeSummary>>, AuthorizedReadError> {
        self.store.list_node_volumes(platform_id).await
    }

    pub async fn list_node_networks(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<NodeResourceProjection<crate::RuntimeNetworkSummary>>, AuthorizedReadError>
    {
        self.store.list_node_networks(platform_id).await
    }

    pub async fn list_swarm_nodes(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<SwarmNodeSummary>, AuthorizedReadError> {
        self.store.list_swarm_nodes(platform_id).await
    }

    pub async fn swarm_summary(
        &self,
        platform: Uuid,
    ) -> Result<crate::swarm_overview::SwarmSummary, AuthorizedReadError> {
        self.store.swarm_summary(platform).await
    }

    pub async fn get_swarm_node(
        &self,
        platform_id: Uuid,
        id: &str,
    ) -> Result<Option<SwarmNodeSummary>, AuthorizedReadError> {
        self.store.get_swarm_node(platform_id, id).await
    }

    pub async fn list_swarm_services(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<SwarmServiceSummary>, AuthorizedReadError> {
        self.store.list_swarm_services(platform_id).await
    }

    pub async fn get_swarm_service(
        &self,
        platform_id: Uuid,
        id: &str,
    ) -> Result<Option<SwarmServiceSummary>, AuthorizedReadError> {
        self.store.get_swarm_service(platform_id, id).await
    }

    pub async fn list_swarm_tasks(
        &self,
        platform_id: Uuid,
        service_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SwarmTaskSummary>, AuthorizedReadError> {
        self.store
            .list_swarm_tasks(platform_id, service_id, limit)
            .await
    }

    pub async fn get_swarm_task(
        &self,
        platform_id: Uuid,
        id: &str,
    ) -> Result<Option<SwarmTaskSummary>, AuthorizedReadError> {
        self.store.get_swarm_task(platform_id, id).await
    }

    pub async fn list_swarm_configs(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<SwarmConfigSummary>, AuthorizedReadError> {
        self.store.list_swarm_configs(platform_id).await
    }

    pub async fn get_swarm_config(
        &self,
        platform_id: Uuid,
        id: &str,
    ) -> Result<Option<SwarmConfigSummary>, AuthorizedReadError> {
        self.store.get_swarm_config(platform_id, id).await
    }

    pub async fn list_swarm_networks(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<SwarmNetworkSummary>, AuthorizedReadError> {
        self.store.list_swarm_networks(platform_id).await
    }

    pub async fn get_swarm_network(
        &self,
        platform_id: Uuid,
        id: &str,
    ) -> Result<Option<SwarmNetworkSummary>, AuthorizedReadError> {
        self.store.get_swarm_network(platform_id, id).await
    }

    pub async fn list_swarm_secrets(
        &self,
        platform_id: Uuid,
    ) -> Result<Vec<SwarmSecretSummary>, AuthorizedReadError> {
        self.store.list_swarm_secrets(platform_id).await
    }

    pub async fn get_swarm_secret(
        &self,
        platform_id: Uuid,
        id: &str,
    ) -> Result<Option<SwarmSecretSummary>, AuthorizedReadError> {
        self.store.get_swarm_secret(platform_id, id).await
    }
}
