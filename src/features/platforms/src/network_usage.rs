//! Actor-visible network relationships. Configuration/project references are not attachments.
use crate::{
    NetworkInventoryPort, NetworkObservationPort, RuntimeCapabilityError, RuntimeErrorKind,
    RuntimeNetworkSummary,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub fn system_network(name: &str, ingress: bool) -> bool {
    ingress
        || ["bridge", "host", "none", "nat", "docker_gwbridge"]
            .iter()
            .any(|s| s.eq_ignore_ascii_case(name))
}

/// A label alone cannot establish that the former owner is gone.
#[derive(Debug, Clone)]
pub struct ComposeNetwork {
    pub id: String,
    pub name: String,
    pub project: String,
    pub owner: Option<Uuid>,
}

impl ComposeNetwork {
    pub fn requires_check(
        scope: &str,
        labels: &std::collections::BTreeMap<String, String>,
    ) -> bool {
        labels.contains_key("com.citadel.stack-id")
            || (scope == "local" && labels.contains_key("com.docker.compose.project"))
    }

    pub fn from_labels(
        id: &str,
        name: &str,
        scope: &str,
        labels: &std::collections::BTreeMap<String, String>,
    ) -> Option<Self> {
        let project = labels.get("com.docker.compose.project")?;
        let owner = labels
            .get("com.citadel.stack-id")
            .map(|value| Uuid::parse_str(value))
            .transpose()
            .ok()?;
        if scope != "local"
            || owner.is_some_and(|id| id.is_nil())
            || id.is_empty()
            || name.is_empty()
            || project.trim().is_empty()
            || labels.get("com.docker.compose.network")?.trim().is_empty()
            || labels.contains_key("com.docker.stack.namespace")
            || labels.contains_key("com.citadel.system")
            || labels.contains_key("com.citadel.system-role")
        {
            return None;
        }
        Some(Self {
            id: id.into(),
            name: name.into(),
            project: project.clone(),
            owner,
        })
    }
}

/// Inspect omits stopped containers. Check apparently empty Compose networks
/// against the list's configured usage, sharing one inventory per delete batch.
pub async fn inspect_with_usage(
    runtime: &(impl NetworkObservationPort + NetworkInventoryPort + ?Sized),
    id: &str,
    cancel: &CancellationToken,
    inventory: &mut Option<Vec<RuntimeNetworkSummary>>,
) -> Result<RuntimeNetworkSummary, RuntimeCapabilityError> {
    let mut network = runtime.inspect_network(id, cancel).await?;
    if network.scope == "local"
        && network.container_count == 0
        && network.containers.is_empty()
        && network.labels.contains_key("com.docker.compose.project")
    {
        let networks = match inventory {
            Some(networks) => networks,
            None => inventory.insert(runtime.list_networks(cancel).await?),
        };
        let listed = networks.iter().find(|item| item.id == network.id && !network.id.is_empty())
            .ok_or_else(|| RuntimeCapabilityError::new(
                RuntimeErrorKind::Conflict,
                "The network changed while checking its usage. Refresh the network list and retry.",
                false,
            ))?;
        network.container_count = listed.container_count.max(listed.containers.len());
    }
    Ok(network)
}

/// Docker resolves an exact local name before trying a short ID. Keep
/// names from the daemon inventory even when the response or delete batch
/// contains only a subset. Without that evidence, protect all possible IDs.
#[derive(Default)]
pub struct NetworkUsageScope<'a> {
    pub candidates: &'a [ComposeNetwork],
    pub local_names: HashSet<String>,
}

impl NetworkUsageScope<'_> {
    pub fn matches_id_prefix(&self, value: &str) -> bool {
        docker_prefix(value) && !self.local_names.contains(value)
    }
}

fn docker_prefix(value: &str) -> bool {
    !value.is_empty() && value.len() < 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn local_network_names(inventory: &[RuntimeNetworkSummary]) -> HashSet<String> {
    inventory
        .iter()
        .filter(|network| {
            network.scope == "local" && !network.id.is_empty() && docker_prefix(&network.name)
        })
        .map(|network| network.name.clone())
        .collect()
}

/// Actor-visible relationships and cleanup eligibility computed in one read.
/// Only the eligibility decision may depend on hidden workload references.
#[derive(Debug, Default)]
pub struct NetworkUsageReport {
    pub usage: Vec<NetworkUsage>,
    pub removable: std::collections::BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetworkUsageQuery {
    pub id: String,
    pub name: String,
    pub scope: String,
    pub docker_node_id: Option<String>,
    pub container_ids: Vec<String>,
    /// Docker-reported Compose project or Swarm stack namespace, not an attachment.
    pub stack_project: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetworkRelationship {
    Attachment,
    ServiceNetwork,
    SavedReference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetworkWorkloadKind {
    Deployment,
    Stack,
    SwarmService,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkUsageEntry {
    pub relationship: NetworkRelationship,
    pub docker_service_id: Option<String>,
    pub service_name: Option<String>,
    pub observed_at: Option<i64>,
    pub is_stale: bool,
    pub container_id: Option<Uuid>,
    pub docker_container_id: Option<String>,
    pub docker_node_id: Option<String>,
    pub container_name: Option<String>,
    pub container_state: Option<String>,
    pub workload_kind: Option<NetworkWorkloadKind>,
    pub workload_id: Option<Uuid>,
    pub workload_name: Option<String>,
    pub workload_status: Option<String>,
    pub workload_processing: bool,
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkUsage {
    pub entries: Vec<NetworkUsageEntry>,
    /// Includes unresolved names, missing observations and actor-limited visibility.
    pub is_partial: bool,
    pub truncated: bool,
}

/// Authorized runtime identities for selecting a workload, without its configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkContainer {
    pub container_id: Uuid,
    pub docker_container_id: String,
    pub docker_node_id: Option<String>,
    pub container_name: String,
    pub container_state: Option<String>,
    pub is_stale: bool,
    pub workload_kind: Option<NetworkWorkloadKind>,
    pub workload_id: Option<Uuid>,
    pub workload_name: Option<String>,
    pub workload_status: Option<String>,
    pub workload_processing: bool,
}
