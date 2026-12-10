use super::*;
use crate::connectors::containers::ownership::{Owner, owner as container_owner};
use citadel_platforms::{NetworkInventoryPort, PlatformKind, SwarmInventoryPort};

impl StackRuntimeRouter {
    /// Capture every target before mutating Docker. Only the captured IDs may
    /// be removed. The project label scopes the lookup, while ownership authorizes it.
    pub(super) async fn project_targets(
        &self,
        platform: Uuid,
        stack: Uuid,
        project: &str,
        kind: PlatformKind,
        cancel: &CancellationToken,
    ) -> Result<(Vec<String>, Vec<String>, Vec<String>), StackError> {
        let owner = stack.to_string();
        let mut container_ids = Vec::new();
        let mut service_ids = Vec::new();
        let mut former_owner = None;
        let mut verified_networks = Vec::new();
        let networks = if kind == PlatformKind::DockerSwarm {
            let runtime = self
                .runtime
                .swarm(platform, cancel)
                .await
                .map_err(agent_error)?;
            use citadel_swarm_services::SwarmServiceOwnership::{
                CitadelStack, DockerStackExternal,
            };
            let services = runtime
                .list_swarm_services(cancel)
                .await
                .map_err(agent_error)?;
            // The Agent caps its list at 500 and returns no truncation flag.
            if services.len() >= 500
                && self.platform(platform).await?.connector
                    != citadel_platforms::ConnectorKind::Local
            {
                return Err(StackError::Conflict(
                    "The Agent's Swarm inventory may be incomplete. Could not verify Stack ownership.".into(),
                ));
            }
            let services: Vec<_> = services
                .into_iter()
                .map(|service| service.normalize_ownership())
                .filter(|service| service.stack_namespace.as_deref() == Some(project))
                .collect();
            let adopted: Vec<String> = if services
                .iter()
                .any(|service| service.ownership == DockerStackExternal)
            {
                crate::persistence::postgres::stacks::runtime_inventory::imported_swarm_service_ids(
                    &self.pool, platform, stack, project,
                )
                .await?
            } else {
                Vec::new()
            };
            for service in services {
                let owned = service.ownership == CitadelStack && service.stack_id == Some(stack);
                let imported =
                    service.ownership == DockerStackExternal && adopted.contains(&service.id);
                if !owned && !imported {
                    return Err(ownership_conflict());
                }
                service_ids.push(service.id);
            }
            runtime.list_networks(cancel).await.map_err(agent_error)?
        } else {
            let containers = self
                .containers_with_label(
                    platform,
                    &format!("com.docker.compose.project={project}"),
                    cancel,
                )
                .await?;
            let evidence =
                crate::persistence::postgres::stacks::runtime_inventory::project_evidence(
                    &self.pool, stack, platform, project,
                )
                .await?;
            former_owner = evidence.former_owner;
            verified_networks = evidence.networks;
            let imported_ids = evidence.containers;
            let adopted = if imported_ids.is_empty()
                && containers
                    .iter()
                    .any(|c| !c.labels.contains_key("com.citadel.stack-id"))
            {
                crate::persistence::postgres::stacks::runtime_inventory::compose_state_container_ids(
                    &self.pool, platform, stack, project,
                ).await?
            } else {
                imported_ids
            };
            for container in containers {
                let owned = match container_owner(&container.labels) {
                    Ok(Some(Owner::Stack(id))) => {
                        id == stack || (Some(id) == former_owner && adopted.contains(&container.id))
                    }
                    Ok(None) => former_owner.is_none() && adopted.contains(&container.id),
                    _ => false,
                };
                if container.is_system || container.is_swarm_task || !owned {
                    return Err(ownership_conflict());
                }
                container_ids.push(container.id);
            }
            self.runtime
                .networks(platform, None, cancel)
                .await
                .map_err(agent_error)?
                .list_networks(cancel)
                .await
                .map_err(agent_error)?
        };
        let namespace = if kind == PlatformKind::DockerSwarm {
            "com.docker.stack.namespace"
        } else {
            "com.docker.compose.project"
        };
        let mut network_ids = Vec::new();
        let mut network_ids_to_remember = Vec::new();
        let former_label = former_owner.map(|id| id.to_string());
        for network in networks
            .into_iter()
            .filter(|n| n.labels.get(namespace).is_some_and(|p| p == project))
        {
            let network_owner = network.labels.get("com.citadel.stack-id");
            let verified_legacy = kind == PlatformKind::Docker
                && (network_owner.is_none() || network_owner == former_label.as_ref())
                && network.labels.contains_key("com.docker.compose.network")
                && (verified_networks.contains(&network.id) || !network.containers.is_empty())
                && network
                    .containers
                    .keys()
                    .all(|id| container_ids.contains(id));
            if network.labels.contains_key("com.citadel.system")
                || network.labels.contains_key("com.citadel.system-role")
                || (!verified_legacy && network_owner.is_some_and(|id| id != &owner))
                || (!verified_legacy
                    && network_owner.is_none()
                    && (kind == PlatformKind::Docker || service_ids.is_empty()))
            {
                return Err(ownership_conflict());
            }
            if verified_legacy {
                network_ids_to_remember.push(network.id.clone());
            }
            if network_owner == Some(&owner) || verified_legacy {
                network_ids.push(network.id);
            }
        }
        // Persist exact network IDs before removing any endpoints. A retry or a
        // recovered Delete can then verify the same network with no containers left.
        network_ids_to_remember.sort();
        if kind == PlatformKind::Docker && network_ids_to_remember != verified_networks {
            crate::persistence::postgres::stacks::runtime_inventory::remember_project_networks(
                &self.pool,
                stack,
                platform,
                project,
                &network_ids_to_remember,
            )
            .await?;
        }
        Ok((container_ids, service_ids, network_ids))
    }
}

fn ownership_conflict() -> StackError {
    StackError::Conflict("Docker project ownership could not be verified for this Stack.".into())
}
