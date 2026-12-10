use super::*;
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
                sqlx::query_scalar(
                    "SELECT dockerserviceid FROM swarmserviceprojections
                    WHERE platformid=$1 AND stackid=$2 AND dockerstacknamespace=$3
                      AND ownership='CitadelStack' AND swarmserviceid IS NULL AND NOT isstale",
                )
                .bind(platform)
                .bind(stack)
                .bind(project)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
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
            let adopted = if containers
                .iter()
                .any(|c| !c.labels.contains_key("com.citadel.stack-id"))
            {
                crate::persistence::postgres::stacks::runtime_inventory::compose_state_container_ids(
                    &self.pool, platform, stack, project,
                ).await?
            } else {
                Vec::new()
            };
            for container in containers {
                if container.is_system
                    || container.is_swarm_task
                    || container.labels.contains_key("com.citadel.deployment-id")
                    || !container
                        .labels
                        .get("com.citadel.stack-id")
                        .map_or_else(|| adopted.contains(&container.id), |id| id == &owner)
                {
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
        for network in networks
            .into_iter()
            .filter(|n| n.labels.get(namespace).is_some_and(|p| p == project))
        {
            let network_owner = network.labels.get("com.citadel.stack-id");
            if network.labels.contains_key("com.citadel.system")
                || network.labels.contains_key("com.citadel.system-role")
                || network_owner.is_some_and(|id| id != &owner)
                || (network_owner.is_none() && container_ids.is_empty() && service_ids.is_empty())
            {
                return Err(ownership_conflict());
            }
            if network_owner.is_some() {
                network_ids.push(network.id);
            }
        }
        Ok((container_ids, service_ids, network_ids))
    }
}

fn ownership_conflict() -> StackError {
    StackError::Conflict("Docker project ownership could not be verified for this Stack.".into())
}
