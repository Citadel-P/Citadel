use super::*;
use crate::connectors::containers::ownership::{Owner, owner as container_owner};
use crate::persistence::postgres::stacks::runtime_inventory::{self, ProjectEvidence};
use citadel_platforms::{NetworkInventoryPort, PlatformKind, SwarmInventoryPort};
use std::collections::{BTreeMap, BTreeSet};

pub(super) enum ProjectOperation {
    Apply,
    Delete,
}

/// A reviewed Host project may retain exact members of a detached Stack
/// alongside unlabelled containers recreated by the CLI.
pub(crate) fn verified_member(
    evidence: &ProjectEvidence,
    stack: Uuid,
    container: &str,
    owner: Option<Owner>,
) -> bool {
    if owner == Some(Owner::Stack(stack)) {
        return true;
    }
    let expected = evidence.former_owner.map(Owner::Stack);
    (owner == expected || (evidence.host && owner.is_none()))
        && evidence.containers.iter().any(|id| id == container)
}

impl StackRuntimeRouter {
    /// Keep the original target through failure settlement or interrupted Apply
    /// recovery. Delete still verifies every live object before removing it.
    pub(super) async fn retain_deployed_project(
        &self,
        claim: &StackOperationClaim,
        cancel: &CancellationToken,
    ) -> Result<(), StackError> {
        match self
            .project_targets(
                claim.platform_id,
                claim.stack_id,
                &claim.project_name,
                claim.platform_type,
                ProjectOperation::Apply,
                cancel,
            )
            .await
        {
            Ok((containers, services, networks))
                if containers.is_empty() && services.is_empty() && networks.is_empty() =>
            {
                Ok(())
            }
            // Mixed ownership makes the outcome ambiguous. Keep the namespace
            // reserved so editing the Stack cannot abandon any owned resources.
            Ok(_) | Err(StackError::Conflict(_) | StackError::ProjectOwnership { .. }) => {
                runtime_inventory::retain_applied_project(&self.pool, claim).await
            }
            Err(error) => Err(StackError::Runtime(format!(
                "Could not confirm project ownership after Apply: {error}"
            ))),
        }
    }

    /// Capture every target before mutating Docker. Only the captured IDs may
    /// be removed. The project label scopes the lookup, while ownership authorizes it.
    pub(super) async fn project_targets(
        &self,
        platform: Uuid,
        stack: Uuid,
        project: &str,
        kind: PlatformKind,
        operation: ProjectOperation,
        cancel: &CancellationToken,
    ) -> Result<(Vec<String>, Vec<String>, Vec<String>), StackError> {
        let owner = stack.to_string();
        let mut container_ids = Vec::new();
        let mut service_ids = Vec::new();
        let mut evidence =
            runtime_inventory::project_evidence(&self.pool, stack, platform, project).await?;
        let mut configured_network_ids = BTreeSet::new();
        let mut other_service_networks = BTreeSet::new();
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
            let (services, others): (Vec<_>, Vec<_>) = services
                .into_iter()
                .map(|service| service.normalize_ownership())
                .partition(|service| service.stack_namespace.as_deref() == Some(project));
            for service in others {
                other_service_networks.extend(service.network_ids);
            }
            if let Some(owner) = unrecorded_owner(
                stack,
                &evidence,
                &evidence.services,
                services.iter().map(|s| (&s.id, &s.labels)),
            ) {
                runtime_inventory::confirm_imported_owner(
                    &self.pool, stack, platform, project, owner, &evidence,
                )
                .await?;
                evidence.former_owner = Some(owner);
            }
            for service in services {
                let owned = service.ownership == CitadelStack && service.stack_id == Some(stack);
                let imported = evidence.services.contains(&service.id)
                    && matches!(service.ownership, DockerStackExternal | CitadelStack)
                    && container_owner(&service.labels)
                        .is_ok_and(|owner| owner == evidence.former_owner.map(Owner::Stack));
                if !owned && !imported {
                    return Err(ownership_conflict(
                        "Swarm service",
                        &service.name,
                        &service.id,
                        "shares this Stack's namespace, but Citadel cannot verify ownership. Check the service's Stack labels and namespace before retrying.",
                    ));
                }
                configured_network_ids.extend(service.network_ids);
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
            if let Some(owner) = unrecorded_owner(
                stack,
                &evidence,
                &evidence.containers,
                containers.iter().map(|c| (&c.id, &c.labels)),
            ) {
                runtime_inventory::confirm_imported_owner(
                    &self.pool, stack, platform, project, owner, &evidence,
                )
                .await?;
                evidence.former_owner = Some(owner);
            }
            for container in containers {
                let owned = container_owner(&container.labels)
                    .is_ok_and(|owner| verified_member(&evidence, stack, &container.id, owner));
                if container.is_system || container.is_swarm_task || !owned {
                    let reason = if container.is_system {
                        "is protected by Citadel. Use a separate Compose project for this Stack."
                    } else if container.is_swarm_task {
                        "is a Swarm task. Check its parent service for a conflicting Compose project label."
                    } else {
                        "shares this Compose project, but Citadel cannot verify ownership. Check the container's project and Stack labels before retrying."
                    };
                    return Err(ownership_conflict(
                        "Container",
                        &container.name,
                        &container.id,
                        reason,
                    ));
                }
                configured_network_ids.extend(container.network_ids);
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
        let former_label = evidence.former_owner.map(|id| id.to_string());
        for network in networks
            .into_iter()
            .filter(|n| n.labels.get(namespace).is_some_and(|p| p == project))
        {
            let network_owner = network.labels.get("com.citadel.stack-id");
            let outside_container = kind == PlatformKind::Docker
                && network
                    .containers
                    .keys()
                    .any(|id| !container_ids.contains(id));
            let verified_compose = kind == PlatformKind::Docker
                && (network_owner.is_none() || network_owner == former_label.as_ref())
                && network.labels.contains_key("com.docker.compose.network")
                && (evidence.networks.contains(&network.id)
                    || configured_network_ids.contains(&network.id)
                    || !network.containers.is_empty())
                && !outside_container;
            let verified_swarm = kind == PlatformKind::DockerSwarm
                && former_label.is_some()
                && network_owner == former_label.as_ref()
                && !other_service_networks.contains(&network.id)
                && (configured_network_ids.contains(&network.id)
                    || evidence.networks.contains(&network.id));
            let verified_import = verified_compose || verified_swarm;
            let protected = network.labels.contains_key("com.citadel.system")
                || network.labels.contains_key("com.citadel.system-role");
            // Docker would reject removing an owned network with external
            // endpoints after the Stack's own containers were already removed.
            let shared = outside_container || other_service_networks.contains(&network.id);
            if protected
                || (matches!(operation, ProjectOperation::Delete)
                    && shared
                    && network_owner == Some(&owner))
                || (!verified_import && network_owner.is_some_and(|id| id != &owner))
                || (!verified_import
                    && network_owner.is_none()
                    && (kind == PlatformKind::Docker || service_ids.is_empty()))
            {
                let reason = if protected {
                    "is protected by Citadel. Use a separate Docker project for this Stack."
                } else if shared {
                    "has connections outside this Stack. Review the attached workloads before retrying."
                } else if network_owner.is_some() {
                    "is labeled for another Stack. Check the network's owner and project name before retrying."
                } else if kind == PlatformKind::Docker
                    && network.container_count == 0
                    && network.containers.is_empty()
                    && !configured_network_ids.contains(&network.id)
                {
                    // Apply could reuse this network. Delete only removes captured
                    // IDs, so it can leave an unverified Compose network in Docker.
                    if matches!(operation, ProjectOperation::Delete)
                        && network.scope == "local"
                        && network.labels.contains_key("com.docker.compose.network")
                        && !network.labels.contains_key("com.docker.stack.namespace")
                    {
                        continue;
                    }
                    "already exists, but Citadel cannot verify ownership. Remove it only if you confirm it is unused, then retry."
                } else {
                    "has no verified Stack owner. Check the network's labels and attached workloads before retrying."
                };
                return Err(ownership_conflict(
                    "Network",
                    &network.name,
                    &network.id,
                    reason,
                ));
            }
            if verified_import {
                network_ids_to_remember.push(network.id.clone());
            }
            if network_owner == Some(&owner) || verified_import {
                network_ids.push(network.id);
            }
        }
        // Persist exact network IDs before removing any endpoints. A retry or a
        // recovered Delete can then verify the same network with no containers left.
        network_ids_to_remember.sort();
        if network_ids_to_remember != evidence.networks {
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

fn ownership_conflict(kind: &'static str, name: &str, id: &str, reason: &str) -> StackError {
    let name = name.trim_start_matches('/');
    let identifier = if name.is_empty() { id } else { name };
    StackError::ProjectOwnership {
        resource: kind,
        detail: format!("{kind} {identifier:?} {reason}"),
    }
}

/// A pre-upgrade import records exact Docker IDs before it knows the old label.
/// Require the whole project to agree before persisting that owner.
fn unrecorded_owner<'a>(
    stack: Uuid,
    evidence: &ProjectEvidence,
    recorded: &[String],
    live: impl Iterator<Item = (&'a String, &'a BTreeMap<String, String>)>,
) -> Option<Uuid> {
    if evidence.former_owner.is_some() || recorded.is_empty() {
        return None;
    }
    let mut ids = Vec::new();
    let mut former = None;
    for (id, labels) in live {
        let Some(Owner::Stack(owner)) = container_owner(labels).ok()? else {
            return None;
        };
        if owner == stack || former.replace(owner).is_some_and(|old| old != owner) {
            return None;
        }
        ids.push(id.as_str());
    }
    ids.sort_unstable();
    (ids == recorded).then_some(former).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn former_owner_and_cli_replacements_require_reviewed_ids() {
        let stack = Uuid::now_v7();
        let former = Uuid::now_v7();
        let mut evidence = ProjectEvidence {
            former_owner: Some(former),
            containers: vec!["old".into(), "reviewed".into()],
            ..Default::default()
        };
        assert!(!verified_member(&evidence, stack, "reviewed", None));
        evidence.host = true;
        assert!(verified_member(
            &evidence,
            stack,
            "old",
            Some(Owner::Stack(former))
        ));
        assert!(verified_member(&evidence, stack, "reviewed", None));
        assert!(!verified_member(&evidence, stack, "unreviewed", None));
        assert!(!verified_member(
            &evidence,
            stack,
            "new",
            Some(Owner::Stack(former))
        ));
        assert!(!verified_member(
            &evidence,
            stack,
            "old",
            Some(Owner::Stack(Uuid::now_v7()))
        ));
        assert!(!verified_member(
            &evidence,
            stack,
            "reviewed",
            Some(Owner::Deployment(former))
        ));
    }
}
