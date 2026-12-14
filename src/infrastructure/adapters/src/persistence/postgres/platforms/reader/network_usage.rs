use super::super::*;
use super::compose_networks::{CachedNetworks, NetworkNames};
use citadel_platforms::network_usage::*;
use std::collections::{BTreeSet, HashSet};

fn docker_id(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) async fn read(
    pool: &PgPool,
    cache: &super::compose_networks::ComposeNetworks,
    actor: ActorId,
    administrator: bool,
    platform: Uuid,
    networks: &[NetworkUsageQuery],
    scope: NetworkUsageScope<'_>,
) -> Result<NetworkUsageReport, AuthorizedReadError> {
    let mut result = vec![
        NetworkUsage {
            is_partial: true,
            ..Default::default()
        };
        networks.len()
    ];
    if networks.is_empty() {
        return Ok(NetworkUsageReport::default());
    }
    let (saved, removable) =
        saved_references(pool, cache, platform, Some((actor, administrator)), &scope).await?;
    let saved_count = saved.len();
    // Serialize only the admitted ID prefix, without first copying all endpoints.
    for (batch_index, batch) in networks.chunks(100).enumerate() {
        let bounded: Vec<_> = batch.iter().map(BoundedNetwork::from).collect();
        let rows = sqlx::query(concat!(
            include_str!("../../enabled_actor_scope.sql"),
            include_str!("../workload_read_grants.sql"),
            include_str!("network_usage_owners.sql"),
            include_str!("../../swarm_services/effective_health.sql"),
            include_str!("network_usage_owners_tail.sql"),
            include_str!("network_usage.sql")
        ))
        .bind(actor.value())
        .bind(administrator)
        .bind(platform)
        .bind(sqlx::types::Json(&bounded))
        .fetch_all(pool)
        .await
        .map_err(storage)?;
        let scan_truncated = rows.len() + saved_count > 2000;
        let remaining = 2000usize.saturating_sub(rows.len());
        for (i, network) in batch.iter().enumerate() {
            result[batch_index * 100 + i].truncated =
                scan_truncated || network.container_ids.len() > 500;
        }
        for row in rows.into_iter().take(2000) {
            let kind = match row.try_get::<Option<i32>, _>("kind").map_err(storage)? {
                Some(1) => Some(NetworkWorkloadKind::Deployment),
                Some(2) => Some(NetworkWorkloadKind::Stack),
                Some(20) => Some(NetworkWorkloadKind::SwarmService),
                _ => None,
            };
            let index: Option<i32> = row.try_get("network_index").map_err(storage)?;
            let entry = NetworkUsageEntry {
                docker_service_id: row.try_get("dockerserviceid").map_err(storage)?,
                service_name: row.try_get("servicename").map_err(storage)?,
                observed_at: row.try_get("observedat").map_err(storage)?,
                is_stale: row.try_get("isstale").map_err(storage)?,
                relationship: if row
                    .try_get::<Option<String>, _>("dockerserviceid")
                    .map_err(storage)?
                    .is_some()
                {
                    NetworkRelationship::ServiceNetwork
                } else if index.is_some() {
                    NetworkRelationship::Attachment
                } else {
                    NetworkRelationship::SavedReference
                },
                container_id: row.try_get("containerid").map_err(storage)?,
                docker_container_id: row.try_get("dockercontainerid").map_err(storage)?,
                docker_node_id: row.try_get("dockernodeid").map_err(storage)?,
                container_name: row.try_get("containername").map_err(storage)?,
                container_state: row.try_get("containerstate").map_err(storage)?,
                workload_kind: kind,
                workload_id: row.try_get("ownerid").map_err(storage)?,
                workload_name: row.try_get("ownername").map_err(storage)?,
                workload_status: row.try_get("ownerstatus").map_err(storage)?,
                workload_processing: row.try_get("ownerprocessing").map_err(storage)?,
                reference: None,
            };
            if let Some(index) = index {
                push(&mut result[batch_index * 100 + index as usize], entry);
                continue;
            }
        }
        for (entry, references, project) in saved.iter().take(remaining) {
            for (index, network) in batch.iter().enumerate() {
                // Saved configuration has no worker-local identity. Do not match it
                // to a same-named local network on an arbitrary Swarm node.
                if network.docker_node_id.is_some() && network.scope != "swarm" {
                    continue;
                }
                // Explicit references and Docker's project identity describe
                // configured use, even without containers or running Swarm tasks.
                let reference = references.as_ref().and_then(|names| {
                    names
                        .literals
                        .iter()
                        .chain(&names.docker_references)
                        .find(|reference| {
                            !reference.contains('$')
                                && (*reference == &network.id || *reference == &network.name)
                        })
                        .or_else(|| {
                            names.docker_references.iter().find(|reference| {
                                network.scope == "local"
                                    && network.id.starts_with(reference.as_str())
                                    && scope.matches_id_prefix(reference)
                                    && docker_id(&network.id)
                            })
                        })
                });
                let project_matches = project.as_ref().is_some_and(|project| {
                    !project.is_empty() && network.stack_project.as_ref() == Some(project)
                });
                if reference.is_some() || project_matches {
                    let mut entry = (*entry).clone();
                    // Only a checked local Compose file can establish that the
                    // project label is the sole match. Keep uncertain references.
                    entry.reference = if network.scope == "local" && references.is_some() {
                        reference.cloned()
                    } else {
                        Some(reference.unwrap_or(&network.name).clone())
                    };
                    push(&mut result[batch_index * 100 + index], entry);
                }
            }
        }
    }
    Ok(NetworkUsageReport {
        usage: result,
        removable,
    })
}

/// Keep protection independent of the actor's workload visibility. Never
/// return owner identities or configuration from this check.
pub(super) async fn removable_orphans(
    pool: &PgPool,
    cache: &super::compose_networks::ComposeNetworks,
    platform: Uuid,
    scope: NetworkUsageScope<'_>,
) -> Result<std::collections::BTreeSet<String>, AuthorizedReadError> {
    let (_, removable) = saved_references(pool, cache, platform, None, &scope).await?;
    Ok(removable)
}

async fn unowned_networks(
    pool: &PgPool,
    platform: Uuid,
    networks: &[ComposeNetwork],
) -> Result<BTreeSet<String>, AuthorizedReadError> {
    let mut removable = BTreeSet::new();
    for batch in networks.chunks(100) {
        let ids = sqlx::query_scalar::<_, String>(
            "SELECT n.id FROM unnest($2::text[], $3::uuid[]) n(id,ownerid)
             JOIN platforms p ON p.id=$1 AND COALESCE(p.platformdescriptor->>'$type','Docker') IN ('Docker','DockerStandalone')
             WHERE NOT EXISTS (SELECT 1 FROM stacks s WHERE s.id=n.ownerid)
               AND NOT EXISTS (
                 SELECT 1 FROM stackswarmnamespacereservations r WHERE r.platformid=p.id
                 AND (r.importedownerid=n.ownerid OR n.id=ANY(r.verifiednetworks))
               )",
        )
        .bind(platform)
        .bind(batch.iter().map(|n| n.id.as_str()).collect::<Vec<_>>())
        .bind(batch.iter().map(|n| n.owner).collect::<Vec<_>>())
        .fetch_all(pool).await.map_err(storage)?;
        removable.extend(ids);
    }
    Ok(removable)
}

// Resolve each admitted release once. SQL gives visible owners priority and
// marks all remaining rows for the internal protection check only.
async fn saved_references(
    pool: &PgPool,
    cache: &super::compose_networks::ComposeNetworks,
    platform: Uuid,
    viewer: Option<(ActorId, bool)>,
    scope: &NetworkUsageScope<'_>,
) -> Result<(Vec<SavedReference>, BTreeSet<String>), AuthorizedReadError> {
    let candidates = scope.candidates;
    let mut removable = unowned_networks(pool, platform, candidates).await?;
    if viewer.is_none() && removable.is_empty() {
        return Ok((Vec::new(), removable));
    }
    let snapshot = cache.snapshot(platform);
    let mut ids = Vec::new();
    let mut revisions = Vec::new();
    let mut bytes = Vec::new();
    let mut parsed = Vec::new();
    let mut blockers = Vec::new();
    for (id, document) in &snapshot {
        ids.push(*id);
        revisions.push(document.revision.as_str());
        bytes.push(document.bytes);
        parsed.push(matches!(document.networks, CachedNetworks::Parsed(_)));
        blockers.push(match &document.networks {
            CachedNetworks::Parsed(names) => names.as_ref().is_none_or(|names| names.unresolved),
            CachedNetworks::Deferred => false,
        });
    }
    let saved = sqlx::query(concat!(
        include_str!("../../enabled_actor_scope.sql"),
        include_str!("../workload_read_grants.sql"),
        include_str!("network_saved_owners.sql"),
        include_str!("../../swarm_services/effective_health.sql"),
        include_str!("network_usage_owners_tail.sql"),
        include_str!("network_saved.sql")
    ))
    .bind(viewer.map(|(actor, _)| actor.value()))
    .bind(viewer.is_some_and(|(_, administrator)| administrator))
    .bind(platform)
    .bind(ids)
    .bind(revisions)
    .bind(bytes)
    .bind(!removable.is_empty())
    .bind(parsed)
    .bind(blockers)
    .fetch_all(pool)
    .await
    .map_err(storage)?;
    // A row or byte limit, unavailable source, or unresolved binding can hide
    // an external reference even when its project differs from the candidate.
    if saved.len() > 2000 {
        removable.clear();
    }
    let mut visible = Vec::new();
    // Bound the lookup set by candidate count, not the number of references.
    let mut unused: HashSet<&str> = candidates
        .iter()
        .filter(|network| removable.contains(&network.id))
        .flat_map(|network| [network.id.as_str(), network.name.as_str()])
        .collect();
    let docker_ids: BTreeSet<_> = candidates
        .iter()
        .map(|network| network.id.as_str())
        .filter(|id| unused.contains(id) && docker_id(id))
        .collect();
    let mut processing = HashSet::new();
    for row in saved {
        let show: bool = row.try_get("visible").map_err(storage)?;
        // Even after cleanup is ruled out, retain sizes for the rest of the
        // hidden releases without parsing their configurations.
        let needed = show || !removable.is_empty();
        if !needed && row.try_get::<bool, _>("cached").map_err(storage)? {
            continue;
        }
        let reference = saved_reference(row, platform, cache, &snapshot, needed)?;
        if !removable.is_empty() {
            let (entry, names, project) = &reference;
            match names {
                Some(names) if !names.unresolved => {
                    for name in &names.literals {
                        unused.remove(name.as_str());
                    }
                    for reference in &names.docker_references {
                        unused.remove(reference.as_str());
                        if scope.matches_id_prefix(reference) {
                            // The request may cover only part of the inventory.
                            // Protect every possible match, including ambiguous IDs.
                            for id in docker_ids
                                .range(reference.as_str()..)
                                .take_while(|id| id.starts_with(reference.as_str()))
                            {
                                unused.remove(*id);
                            }
                        }
                    }
                }
                _ => removable.clear(),
            }
            if entry.workload_processing
                && let Some(project) = project
            {
                processing.insert(project.clone());
            }
        }
        if show {
            visible.push(reference);
        }
    }
    for network in candidates {
        if !unused.contains(network.id.as_str())
            || !unused.contains(network.name.as_str())
            || processing.contains(&network.project)
        {
            removable.remove(&network.id);
        }
    }
    Ok((visible, removable))
}

#[derive(serde::Serialize)]
struct BoundedNetwork<'a> {
    id: &'a str,
    scope: &'a str,
    docker_node_id: &'a Option<String>,
    container_ids: &'a [String],
}
impl<'a> From<&'a NetworkUsageQuery> for BoundedNetwork<'a> {
    fn from(value: &'a NetworkUsageQuery) -> Self {
        Self {
            id: &value.id,
            scope: &value.scope,
            docker_node_id: &value.docker_node_id,
            container_ids: &value.container_ids[..value.container_ids.len().min(500)],
        }
    }
}
type SavedReference = (NetworkUsageEntry, Option<NetworkNames>, Option<String>);
fn saved_reference(
    row: PgRow,
    platform: Uuid,
    cache: &super::compose_networks::ComposeNetworks,
    snapshot: &std::collections::HashMap<Uuid, std::sync::Arc<super::compose_networks::Document>>,
    needed: bool,
) -> Result<SavedReference, AuthorizedReadError> {
    let kind = match row.try_get::<i32, _>("kind").map_err(storage)? {
        1 => Some(NetworkWorkloadKind::Deployment),
        2 => Some(NetworkWorkloadKind::Stack),
        20 => Some(NetworkWorkloadKind::SwarmService),
        _ => None,
    };
    let entry = NetworkUsageEntry {
        docker_service_id: None,
        service_name: None,
        observed_at: None,
        is_stale: false,
        relationship: NetworkRelationship::SavedReference,
        container_id: None,
        docker_container_id: None,
        docker_node_id: None,
        container_name: None,
        container_state: None,
        workload_kind: kind,
        workload_id: row.try_get("ownerid").map_err(storage)?,
        workload_name: row.try_get("ownername").map_err(storage)?,
        workload_status: row.try_get("ownerstatus").map_err(storage)?,
        workload_processing: row.try_get("ownerprocessing").map_err(storage)?,
        reference: None,
    };
    let mut project: Option<String> = row.try_get("projectname").map_err(storage)?;
    if let Some(id) = row
        .try_get::<Option<Uuid>, _>("releaseid")
        .map_err(storage)?
    {
        let admitted = needed && row.try_get::<bool, _>("admitted").map_err(storage)?;
        let names = if row.try_get::<bool, _>("cached").map_err(storage)? {
            let doc = &snapshot[&id];
            project = doc.project.clone();
            match &doc.networks {
                CachedNetworks::Parsed(names) if admitted => names.clone(),
                _ => None,
            }
        } else if admitted {
            let names = row
                .try_get::<Option<String>, _>("compose")
                .map_err(storage)?
                .and_then(|compose| citadel_stacks::parse_compose(&[compose]).ok())
                .map(|model| NetworkNames {
                    literals: model.network_names.into_values().collect(),
                    docker_references: model.service_network_names.into_values().collect(),
                    unresolved: model.unresolved_network_names,
                });
            cache.remember(
                id,
                platform,
                row.try_get("revision").map_err(storage)?,
                row.try_get("bytes").map_err(storage)?,
                project.clone(),
                CachedNetworks::Parsed(names.clone()),
            );
            names
        } else {
            cache.remember(
                id,
                platform,
                row.try_get("revision").map_err(storage)?,
                row.try_get("bytes").map_err(storage)?,
                project.clone(),
                CachedNetworks::Deferred,
            );
            None
        };
        project = project.or_else(|| {
            entry
                .workload_name
                .as_deref()
                .zip(entry.workload_id)
                .map(|(name, id)| citadel_stacks::normalize_project_name(name, id))
        });
        return Ok((entry, names, project));
    }
    let refs: serde_json::Value = row.try_get("refs").map_err(storage)?;
    let mut literals: Vec<String> = match serde_json::from_value::<Option<Vec<String>>>(refs) {
        Ok(names) => names.unwrap_or_default(),
        Err(_) => return Ok((entry, None, project)),
    };
    // Deployments with no configured networks use Docker's default bridge.
    if kind == Some(NetworkWorkloadKind::Deployment) && literals.is_empty() {
        literals.push("bridge".into());
    }
    let mut names = NetworkNames {
        literals,
        docker_references: Vec::new(),
        unresolved: false,
    };
    if kind == Some(NetworkWorkloadKind::Deployment) {
        names.docker_references = std::mem::take(&mut names.literals);
    }
    Ok((entry, Some(names), project))
}

fn push(usage: &mut NetworkUsage, entry: NetworkUsageEntry) {
    if usage.entries.len() < 50 {
        usage.entries.push(entry);
    } else {
        usage.truncated = true;
    }
}

pub(super) async fn containers(
    pool: &PgPool,
    actor: ActorId,
    administrator: bool,
    platform: Uuid,
    container: Option<Uuid>,
) -> Result<Vec<NetworkContainer>, AuthorizedReadError> {
    sqlx::query(concat!(
        include_str!("../../enabled_actor_scope.sql"),
        include_str!("../workload_read_grants.sql"),
        include_str!("network_usage_owners.sql"),
        include_str!("../../swarm_services/effective_health.sql"),
        include_str!("network_usage_owners_tail.sql"),
        include_str!("network_containers.sql")
    ))
    .bind(actor.value())
    .bind(administrator)
    .bind(platform)
    .bind(container)
    .fetch_all(pool)
    .await
    .map_err(storage)?
    .into_iter()
    .map(|row| {
        Ok(NetworkContainer {
            container_id: row.try_get("id").map_err(storage)?,
            docker_container_id: row.try_get("dockercontainerid").map_err(storage)?,
            docker_node_id: row.try_get("dockernodeid").map_err(storage)?,
            container_name: row.try_get("name").map_err(storage)?,
            container_state: row.try_get("state").map_err(storage)?,
            is_stale: row.try_get("isstale").map_err(storage)?,
            workload_kind: match row.try_get::<Option<i32>, _>("kind").map_err(storage)? {
                Some(1) => Some(NetworkWorkloadKind::Deployment),
                Some(2) => Some(NetworkWorkloadKind::Stack),
                Some(20) => Some(NetworkWorkloadKind::SwarmService),
                _ => None,
            },
            workload_id: row.try_get("ownerid").map_err(storage)?,
            workload_name: row.try_get("ownername").map_err(storage)?,
            workload_status: row.try_get("ownerstatus").map_err(storage)?,
            workload_processing: row.try_get("ownerprocessing").map_err(storage)?,
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_payload_bounds_endpoints_before_serializing() {
        let input = NetworkUsageQuery {
            id: "id".into(),
            name: "name".into(),
            scope: "local".into(),
            docker_node_id: None,
            container_ids: (0..10_000).map(|i| i.to_string()).collect(),
            stack_project: None,
        };
        let bounded = BoundedNetwork::from(&input);
        assert_eq!(bounded.container_ids.len(), 500);
        assert_eq!(bounded.container_ids.as_ptr(), input.container_ids.as_ptr());
        let encoded = serde_json::to_value(&bounded).unwrap();
        assert_eq!(encoded["container_ids"].as_array().unwrap().len(), 500);
        assert!(encoded.get("name").is_none());
    }
}
