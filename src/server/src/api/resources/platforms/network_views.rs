//! Actor-specific relationships shared by HTTP and daemon snapshots.
use super::views::NetworkView;
use citadel_identity::ActorPrincipal;
use citadel_platforms::{
    AuthorizedReadError, PlatformReadService,
    network_usage::{ComposeNetwork, NetworkRelationship, NetworkUsageQuery, NetworkUsageScope},
};
use uuid::Uuid;

pub(crate) async fn enrich_networks(
    reader: &PlatformReadService,
    principal: &ActorPrincipal,
    platform: Uuid,
    networks: &mut [NetworkView],
    local_names: std::collections::HashSet<String>,
    inspection: Option<(
        &dyn citadel_platforms::NetworkInventoryPort,
        &tokio_util::sync::CancellationToken,
    )>,
) -> Result<(), AuthorizedReadError> {
    let queries: Vec<_> = networks
        .iter()
        .map(|network| NetworkUsageQuery {
            id: network.id.clone(),
            name: network.name.clone(),
            scope: network.scope.clone(),
            docker_node_id: network.docker_node_id.clone(),
            container_ids: network.containers.keys().cloned().collect(),
            stack_project: network
                .labels
                .get("com.docker.stack.namespace")
                .or_else(|| network.labels.get("com.docker.compose.project"))
                .filter(|project| !project.is_empty())
                .cloned(),
        })
        .collect();
    let candidates: Vec<_> = networks
        .iter()
        .filter(|network| {
            !network.is_system
                && !network.is_stale
                && network.docker_node_id.is_none()
                && !network.in_use
                && network.containers.is_empty()
        })
        .filter_map(|network| {
            ComposeNetwork::from_labels(&network.id, &network.name, &network.scope, &network.labels)
        })
        .collect();
    let report = reader
        .network_usage(
            principal.actor_id,
            principal.is_administrator(),
            platform,
            &queries,
            NetworkUsageScope {
                candidates: &candidates,
                local_names,
            },
            inspection,
        )
        .await?;
    for (network, usage) in networks.iter_mut().zip(report.usage) {
        network.can_remove_orphan = ComposeNetwork::requires_check(&network.scope, &network.labels)
            .then(|| !usage.truncated && report.removable.contains(&network.id));
        // Counts, endpoint names and addresses must follow the same permissions
        // as workload links. Missing/unresolved ownership is not a public owner.
        network.containers.retain(|id, _| {
            usage.entries.iter().any(|entry| {
                entry.relationship == NetworkRelationship::Attachment
                    && entry.docker_container_id.as_ref() == Some(id)
            })
        });
        network.usage = Some(usage);
    }
    Ok(())
}
