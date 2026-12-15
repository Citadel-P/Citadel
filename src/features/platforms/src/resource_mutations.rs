//! Native resource deletion policies. Hosting authorizes the request and publishes
//! each confirmed removal; adapters own transport selection.
use crate::{
    AuthorizedReadError, NetworkInventoryPort, NetworkMutationPort, NetworkObservationPort,
    PlatformReadService, RuntimeCapabilityError, RuntimeErrorKind, RuntimeVolumeSummary,
    VolumeNameFilter, VolumeObservation, runtime_provider::VolumeRuntimePort,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum NetworkDeletionError {
    #[error(transparent)]
    Read(#[from] AuthorizedReadError),
    #[error(transparent)]
    Runtime(#[from] RuntimeCapabilityError),
}

pub async fn delete_networks(
    reads: &PlatformReadService,
    runtime: &(impl NetworkObservationPort + NetworkInventoryPort + NetworkMutationPort + ?Sized),
    platform: Uuid,
    is_swarm: bool,
    ids: &[String],
    cancel: &CancellationToken,
    removed: impl Fn(&str) + Send + Sync,
) -> Result<(), NetworkDeletionError> {
    // Finish every preflight before sending the first irreversible operation.
    let mut inventory = None;
    let mut candidates = Vec::new();
    let mut targets = Vec::with_capacity(ids.len());
    for id in ids {
        let network =
            crate::network_usage::inspect_with_usage(runtime, id, cancel, &mut inventory).await?;
        if crate::network_usage::system_network(&network.name, network.ingress)
            || network.labels.contains_key("com.citadel.system")
            || network.labels.contains_key("com.citadel.system-role")
        {
            return Err(conflict(format!(
                "System network '{}' cannot be deleted.",
                network.name
            ))
            .into());
        }
        if network.container_count != 0 || !network.containers.is_empty() {
            return Err(conflict(format!(
                "Network '{}' is in use and cannot be deleted.",
                network.name
            ))
            .into());
        }
        if network.labels.contains_key("com.docker.stack.namespace")
            || crate::network_usage::ComposeNetwork::requires_check(&network.scope, &network.labels)
        {
            let candidate = crate::network_usage::ComposeNetwork::from_labels(
                &network.id,
                &network.name,
                &network.scope,
                &network.labels,
            )
            .filter(|_| !is_swarm)
            .ok_or_else(|| {
                conflict(format!(
                    "Network '{}' has protected or incomplete ownership labels.",
                    network.name
                ))
            })?;
            candidates.push(candidate);
        }
        if network.id.is_empty() {
            return Err(
                conflict("Docker did not return a network ID. Refresh and retry.".into()).into(),
            );
        }
        if is_swarm && !network.scope.eq_ignore_ascii_case("swarm") {
            return Err(conflict("Node-local Network deletion requires an explicit Node target and is not available.".into()).into());
        }
        if is_swarm {
            reads
                .validate_swarm_network_deletion(platform, &network.id, &network.name)
                .await?;
        }
        targets.push(network.id);
    }
    let scope = crate::network_usage::NetworkUsageScope {
        candidates: &candidates,
        local_names: crate::network_usage::local_network_names(
            inventory.as_deref().unwrap_or_default(),
        ),
    };
    let removable = reads.removable_orphan_networks(platform, scope).await?;
    if let Some(blocked) = candidates.iter().find(|n| !removable.contains(&n.id)) {
        return Err(conflict(format!(
            "Network '{}' is protected. Citadel could not confirm that its Stack owner and workload references are gone.",
            blocked.name
        )).into());
    }
    let mut deleted = 0;
    for id in &targets {
        match runtime.delete_network(id, cancel).await {
            Ok(()) => deleted += 1,
            Err(error) if error.kind == RuntimeErrorKind::NotFound => {}
            Err(error) => return Err(partial(error, deleted, ids.len(), "Networks").into()),
        }
        removed(id);
    }
    Ok(())
}

pub async fn delete_volumes(
    runtime: &(impl VolumeRuntimePort + ?Sized),
    names: &[String],
    force: bool,
    cancel: &CancellationToken,
    removed: impl Fn(&str) + Send + Sync,
) -> Result<(), RuntimeCapabilityError> {
    // Share the daemon's usage and system-storage checks across a batch.
    // A missing list entry alone cannot confirm a removal.
    let mut inventory = std::collections::HashMap::new();
    if names.len() > 1 {
        for volume in runtime.list_volumes(cancel).await? {
            inventory.insert(volume.name.clone(), volume);
        }
    }
    let mut missing = std::collections::HashSet::new();
    let mut uncertain = Vec::new();
    for name in names {
        if let Some(volume) = inventory.remove(name) {
            check_volume_removal(name, &volume)?;
            if volume.confirmed_in_use().is_none() {
                uncertain.push(name);
            }
            continue;
        }
        // Details starts a container inventory even for an absent volume.
        if names.len() > 1 && volume_is_missing(runtime, name, cancel).await? {
            missing.insert(name);
            continue;
        }
        match runtime.inspect_volume(name, cancel).await {
            Ok(volume) => check_volume_removal(name, &volume)?,
            Err(error) if error.kind == RuntimeErrorKind::NotFound => {
                // Details also reads disk usage and containers. Only a missing
                // volume on the metadata endpoint confirms an absent target.
                if !volume_is_missing(runtime, name, cancel).await? {
                    return Err(conflict(format!(
                        "Could not verify usage for volume '{name}'. Refresh and retry."
                    )));
                }
                missing.insert(name);
            }
            Err(error) => return Err(error),
        }
    }
    if !uncertain.is_empty() {
        // One names-only lookup verifies the whole uncertain subset without
        // repeating disk usage and container inventory for each volume.
        let unused: std::collections::HashSet<_> = runtime
            .list_volume_names(VolumeNameFilter::Unused, cancel)
            .await?
            .into_iter()
            .collect();
        if let Some(name) = uncertain.into_iter().find(|name| !unused.contains(*name)) {
            return Err(conflict(format!(
                "Volume '{name}' is in use or its usage could not be verified."
            )));
        }
    }
    // Absent names still need inventory invalidation, but only successful
    // Docker deletes count toward a partial failure report.
    let mut deleted = 0;
    for name in names {
        if !missing.contains(name) {
            match runtime.delete_volume(name, force, cancel).await {
                Ok(()) => deleted += 1,
                Err(error) if error.kind == RuntimeErrorKind::NotFound => {}
                Err(error) => return Err(partial(error, deleted, names.len(), "Volumes")),
            }
        }
        removed(name);
    }
    Ok(())
}

async fn volume_is_missing(
    runtime: &(impl VolumeRuntimePort + ?Sized),
    name: &str,
    cancel: &CancellationToken,
) -> Result<bool, RuntimeCapabilityError> {
    match runtime
        .observe_volume(name, VolumeObservation::Metadata, cancel)
        .await
    {
        Ok(_) => Ok(false),
        Err(error) if error.kind == RuntimeErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

fn check_volume_removal(
    name: &str,
    volume: &RuntimeVolumeSummary,
) -> Result<(), RuntimeCapabilityError> {
    if volume.name != name || volume.content_access_allowed.is_none() {
        return Err(conflict(format!(
            "Could not verify protection for volume '{name}'."
        )));
    }
    if volume.is_system {
        return Err(conflict(format!(
            "System volume '{name}' cannot be deleted."
        )));
    }
    if volume.confirmed_in_use() == Some(true) {
        return Err(conflict(format!(
            "Volume '{name}' is in use and cannot be deleted."
        )));
    }
    Ok(())
}

fn partial(
    error: RuntimeCapabilityError,
    deleted: usize,
    total: usize,
    kind: &str,
) -> RuntimeCapabilityError {
    if deleted == 0 {
        return error;
    }
    conflict(format!(
        "Deleted {deleted} of {total} {kind} before Docker rejected the operation: {}",
        error.message
    ))
}
fn conflict(message: String) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(RuntimeErrorKind::Conflict, message, false)
}
