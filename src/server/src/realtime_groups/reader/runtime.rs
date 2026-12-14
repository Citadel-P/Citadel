use super::*;
use crate::api::resources::platforms::runtime_views::*;
use citadel_platforms::{AuthorizedReadError, RuntimeCapabilityError};
use tokio_util::sync::CancellationToken;

/// Enrich the existing manager/local events with the same typed projection as
/// HTTP. Only raw aggregate reads are shared; capabilities remain actor-specific.
pub(super) async fn attach_swarm_overview(
    state: &ApplicationGroupReader,
    principal: &ActorPrincipal,
    id: Uuid,
    lease: Option<&crate::realtime::AuthorizationLease>,
    event: Option<&PublishedRuntimeEvent>,
    snapshot: &mut GroupSnapshot,
) -> Result<(), RealtimeReadError> {
    let is_inventory = |target: &str| {
        matches!(
            target,
            "SwarmInventoryUpdated" | "SwarmNodeLocalResourcesUpdated"
        )
    };
    let has_inventory = snapshot
        .events
        .iter()
        .any(|event| is_inventory(event.target));
    let local_delta = event.is_some_and(|event| {
        event.platform_id == Some(id)
            && matches!(
                event.payload["dockerResourceType"].as_str(),
                Some("image" | "network" | "volume")
            )
    });
    if !has_inventory && !local_delta {
        return Ok(());
    }
    let shared_platform =
        crate::realtime::shared_reads::platform(&state.platforms, id, event).await?;
    let Some(platform) = shared_platform.as_ref().as_ref() else {
        return Ok(());
    };
    if platform.platform_type != citadel_platforms::PlatformKind::DockerSwarm {
        return Ok(());
    }
    let (capabilities, _) = match lease {
        Some(lease) => {
            lease
                .daemon_capabilities(&state.identity, principal, id)
                .await?
        }
        None => daemon_capabilities(state, principal, id).await?,
    };
    let summary = crate::realtime::shared_reads::swarm_summary(&state.platforms, id, event).await?;
    let overview =
        serde_json::to_value(crate::api::resources::platforms::swarm_views::for_platform(
            summary,
            platform,
            capabilities,
        ))
        .map_err(super::failure)?;
    if !has_inventory {
        snapshot.events.push(ClientEvent::new(
            "SwarmNodeLocalResourcesUpdated",
            vec![json!({"platformId":id,"overview":overview})],
        ));
        return Ok(());
    }
    for event in snapshot
        .events
        .iter_mut()
        .filter(|event| is_inventory(event.target))
    {
        event.arguments[0]["overview"] = overview.clone();
    }
    Ok(())
}

/// Project only the changed resource. Authorization and capabilities remain per actor;
/// event payloads are immutable observations accepted by the projection writer.
pub(crate) async fn realtime_resource_snapshot(
    state: &ApplicationGroupReader,
    principal: &ActorPrincipal,
    id: Uuid,
    lease: Option<&crate::realtime::AuthorizationLease>,
    event: &crate::realtime::PublishedRuntimeEvent,
    topic: &Topic,
) -> Result<Option<crate::realtime_groups::GroupSnapshot>, crate::realtime::RealtimeReadError> {
    use crate::{
        realtime::RealtimeReadError,
        realtime_groups::{ClientEvent, GroupRows, GroupSnapshot, RowStyle},
    };
    use citadel_platforms::jobs::ResourceDelta;
    let coverage_changed = matches!(event.resource_type, "BackupCoverage" | "License");
    if event.platform_id != Some(id) && !(coverage_changed && event.platform_id.is_none()) {
        return Ok(Some(GroupSnapshot::default()));
    }
    let kind = if coverage_changed {
        "volume"
    } else {
        event.payload["dockerResourceType"]
            .as_str()
            .unwrap_or_default()
    };
    if !matches!(kind, "image" | "network" | "volume") {
        return Ok(None);
    }
    let failure = |e: serde_json::Error| RealtimeReadError::Storage(e.to_string());
    let (platform, volume_cap) = match lease {
        Some(lease) => {
            lease
                .daemon_capabilities(&state.identity, principal, id)
                .await?
        }
        None => daemon_capabilities(state, principal, id).await?,
    };
    if kind == "image" {
        let images: Vec<_> =
            crate::realtime::shared_reads::images(&state.platforms, id, Some(event))
                .await?
                .into_iter()
                .map(|image| {
                    let mut view = crate::api::resources::platforms::views::ImageView::from(image);
                    view.capabilities = Some(image_capabilities(platform));
                    view
                })
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()
                .map_err(failure)?;
        let events = if crate::realtime::shared_reads::platform(&state.platforms, id, Some(event))
            .await?
            .as_ref()
            .as_ref()
            .is_some_and(|p| p.platform_type == citadel_platforms::PlatformKind::DockerSwarm)
        {
            vec![ClientEvent::new(
                "SwarmNodeLocalResourcesUpdated",
                vec![serde_json::json!({"platformId":id,"images":images})],
            )]
        } else {
            vec![]
        };
        return Ok(Some(GroupSnapshot {
            scope: None,
            events,
            rows: vec![GroupRows {
                target: "ImageEventReceived",
                style: RowStyle::DockerResource,
                rows: images,
            }],
        }));
    }
    if event.payload["dockerNodeId"].as_str().is_some() {
        // Node sets are durable and scoped. Never fetch manager resources to
        // publish a worker's change, and never replace a sibling resource list.
        let mut payload = serde_json::json!({"platformId":id,"nodeOnly":true});
        if kind == "volume" {
            let volumes =
                crate::realtime::shared_reads::node_volumes(&state.platforms, id, Some(event))
                    .await?
                    .into_iter()
                    .map(|v| map_node_volume(v, volume_cap))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(failure)?;
            payload["volumes"] =
                serde_json::to_value(enrich_volumes(state, principal, id, volumes).await?)
                    .map_err(failure)?;
            if matches!(topic, Topic::Volumes(_)) {
                payload["scope"] = json!("nodes");
                return super::event("VolumesUpdated", payload).map(Some);
            }
            let manager_count =
                crate::realtime::shared_reads::platform(&state.platforms, id, Some(event))
                    .await?
                    .as_ref()
                    .as_ref()
                    .map_or(0, |p| p.volume_count.max(0) as usize);
            payload["volumeCount"] = serde_json::json!(
                manager_count + payload["volumes"].as_array().map_or(0, Vec::len)
            );
        } else {
            let mut networks =
                crate::realtime::shared_reads::node_networks(&state.platforms, id, Some(event))
                    .await?
                    .into_iter()
                    .map(|v| map_node_network(v, network_capabilities(platform)))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(failure)?;
            crate::api::resources::platforms::network_views::enrich_networks(
                &state.platforms,
                principal,
                id,
                &mut networks,
                Default::default(),
                None,
            )
            .await
            .map_err(super::failure)?;
            payload["networks"] = serde_json::to_value(networks).map_err(failure)?;
        }
        return Ok(Some(GroupSnapshot {
            scope: None,
            rows: vec![],
            events: vec![ClientEvent::new(
                "SwarmNodeLocalResourcesUpdated",
                vec![payload],
            )],
        }));
    }
    let delta = event
        .payload
        .get("resourceDelta")
        .map(|v| serde_json::from_value::<ResourceDelta>(v.clone()))
        .transpose()
        .map_err(failure)?;
    let mut manager_available = true;
    let (style, networks, volumes) = match delta {
        Some(ResourceDelta::Network { id, value }) => (
            RowStyle::DaemonPatch(id),
            value.into_iter().collect(),
            vec![],
        ),
        Some(ResourceDelta::Volume { id, value }) => (
            RowStyle::DaemonPatch(id),
            vec![],
            value.into_iter().collect(),
        ),
        _ if event.payload.get("resourceSnapshot").is_some() => (
            RowStyle::Daemon,
            serde_json::from_value(
                event.payload["resourceSnapshot"]
                    .get("networks")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!([])),
            )
            .map_err(failure)?,
            serde_json::from_value(
                event.payload["resourceSnapshot"]
                    .get("volumes")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!([])),
            )
            .map_err(failure)?,
        ),
        _ => {
            // Coarse API mutation notifications have no observation. Share only
            // the relevant live read across authorized subscribers of this event.
            let networks = if kind == "network" {
                event
                    .reads
                    .networks
                    .get_or_try_init(|| async {
                        let cancel = CancellationToken::new();
                        let _guard = cancel.clone().drop_guard();
                        let runtime = state
                            .runtime
                            .inventory(id, &cancel)
                            .await
                            .map_err(|error| RealtimeReadError::Storage(error.to_string()))?;
                        runtime
                            .list_networks(&cancel)
                            .await
                            .map_err(|e| RealtimeReadError::Storage(e.to_string()))
                    })
                    .await?
                    .clone()
            } else {
                vec![]
            };
            let volumes = if kind == "volume" {
                let read = || async {
                    let cancel = CancellationToken::new();
                    let _guard = cancel.clone().drop_guard();
                    let runtime = state
                        .runtime
                        .inventory(id, &cancel)
                        .await
                        .map_err(|e| RealtimeReadError::Storage(e.to_string()))?;
                    runtime
                        .list_volumes(&cancel)
                        .await
                        .map_err(|e| RealtimeReadError::Storage(e.to_string()))
                };
                let scoped_read = || async {
                    // Global resyncs must never share one platform's inventory with another.
                    if event.platform_id == Some(id) {
                        event.reads.volumes.get_or_try_init(read).await.cloned()
                    } else {
                        read().await
                    }
                };
                if coverage_changed {
                    // Coverage is persisted independently of Docker. A disconnected daemon
                    // must not tear down the socket or erase the client's last inventory.
                    let online =
                        crate::realtime::shared_reads::platform(&state.platforms, id, Some(event))
                            .await?
                            .as_ref()
                            .as_ref()
                            .is_some_and(|p| {
                                p.status == citadel_primitives::PlatformStatus::Online
                            });
                    let refreshed = if online {
                        // This optional metadata refresh must finish before the subscription
                        // deadline; dropping it cancels the runtime read through its guard.
                        tokio::time::timeout(std::time::Duration::from_secs(2), scoped_read())
                            .await
                            .ok()
                            .and_then(Result::ok)
                    } else {
                        None
                    };
                    match refreshed {
                        Some(volumes) => volumes,
                        None => {
                            manager_available = false;
                            vec![]
                        }
                    }
                } else {
                    scoped_read().await?
                }
            } else {
                vec![]
            };
            (RowStyle::Daemon, networks, volumes)
        }
    };
    let (target, rows) = if kind == "network" {
        (
            "NetworkEventReceived",
            network_rows(
                state,
                principal,
                id,
                networks,
                network_capabilities(platform),
            )
            .await?,
        )
    } else {
        (
            "VolumeEventReceived",
            enrich_volumes(
                state,
                principal,
                id,
                volumes
                    .into_iter()
                    .map(|v| map_volume(v, volume_cap))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(failure)?,
            )
            .await?
            .into_iter()
            .map(serde_json::to_value)
            .collect::<Result<_, _>>()
            .map_err(failure)?,
        )
    };
    let mut events = vec![];
    if coverage_changed {
        let volumes =
            crate::realtime::shared_reads::node_volumes(&state.platforms, id, Some(event))
                .await?
                .into_iter()
                .map(|v| map_node_volume(v, volume_cap))
                .collect::<Result<Vec<_>, _>>()
                .map_err(failure)?;
        let volumes = enrich_volumes(state, principal, id, volumes).await?;
        events.push(if matches!(topic, Topic::Volumes(_)) {
            ClientEvent::new(
                "VolumesUpdated",
                vec![json!({"platformId":id, "scope":"nodes", "volumes":volumes})],
            )
        } else {
            ClientEvent::new(
                "SwarmNodeLocalResourcesUpdated",
                vec![json!({"platformId":id, "nodeOnly":true, "volumes":volumes})],
            )
        });
    }
    if matches!(topic, Topic::Volumes(_)) {
        if manager_available {
            let (scope, key) = match style {
                RowStyle::DaemonPatch(key) => ("one", Some(key)),
                _ => ("manager", None),
            };
            events.push(ClientEvent::new(
                "VolumesUpdated",
                vec![json!({"platformId":id,"scope":scope,"id":key,"volumes":rows})],
            ));
        }
        return Ok(Some(GroupSnapshot {
            scope: None,
            events,
            rows: vec![],
        }));
    }
    Ok(Some(GroupSnapshot {
        scope: None,
        events,
        rows: if manager_available {
            vec![GroupRows {
                target,
                style,
                rows,
            }]
        } else {
            vec![]
        },
    }))
}

pub(crate) async fn realtime_daemon_snapshot(
    state: &ApplicationGroupReader,
    principal: &ActorPrincipal,
    id: Uuid,
    lease: Option<&crate::realtime::AuthorizationLease>,
) -> Result<crate::realtime_groups::GroupSnapshot, crate::realtime::RealtimeReadError> {
    use crate::{
        realtime::RealtimeReadError,
        realtime_groups::{GroupRows, GroupSnapshot, RowStyle},
    };
    let failure = |error: RuntimeCapabilityError| RealtimeReadError::Storage(error.to_string());
    let (platform, volume_cap) = match lease {
        Some(lease) => {
            lease
                .daemon_capabilities(&state.identity, principal, id)
                .await?
        }
        None => daemon_capabilities(state, principal, id).await?,
    };
    let cancellation = CancellationToken::new();
    let runtime = state
        .runtime
        .inventory(id, &cancellation)
        .await
        .map_err(failure)?;
    let networks = runtime
        .list_networks(&cancellation)
        .await
        .map_err(failure)?;
    let volumes = runtime.list_volumes(&cancellation).await.map_err(failure)?;
    let serialize = |error: serde_json::Error| RealtimeReadError::Storage(error.to_string());
    let volumes = enrich_volumes(
        state,
        principal,
        id,
        volumes
            .into_iter()
            .map(|v| map_volume(v, volume_cap))
            .collect::<Result<Vec<_>, _>>()
            .map_err(serialize)?,
    )
    .await?;
    let mut events = vec![];
    if state
        .platforms
        .get_platform(id)
        .await
        .map_err(|error| RealtimeReadError::Storage(error.to_string()))?
        .is_some_and(|platform| {
            platform.platform_type == citadel_platforms::PlatformKind::DockerSwarm
        })
    {
        let failure = |error: AuthorizedReadError| RealtimeReadError::Storage(error.to_string());
        let mut images = state
            .platforms
            .list_images(id)
            .await
            .map(|value| {
                value
                    .into_iter()
                    .map(crate::api::resources::platforms::views::ImageView::from)
                    .collect::<Vec<_>>()
            })
            .map_err(failure)?;
        for image in &mut images {
            image.capabilities = Some(image_capabilities(platform));
        }
        let mut all_volumes = volumes.clone();
        let node_volumes = state
            .platforms
            .list_node_volumes(id)
            .await
            .map_err(failure)?
            .into_iter()
            .map(|v| map_node_volume(v, volume_cap))
            .collect::<Result<Vec<_>, _>>()
            .map_err(serialize)?;
        all_volumes.extend(enrich_volumes(state, principal, id, node_volumes).await?);
        let mut node_networks: Vec<_> = state
            .platforms
            .list_node_networks(id)
            .await
            .map_err(failure)?
            .into_iter()
            .map(|network| map_node_network(network, network_capabilities(platform)))
            .collect::<Result<_, _>>()
            .map_err(serialize)?;
        crate::api::resources::platforms::network_views::enrich_networks(
            &state.platforms,
            principal,
            id,
            &mut node_networks,
            Default::default(),
            None,
        )
        .await
        .map_err(super::failure)?;
        events.push(crate::realtime_groups::ClientEvent::new("SwarmNodeLocalResourcesUpdated", vec![serde_json::json!({
            "platformId": id, "images": images, "volumes": all_volumes, "networks": node_networks,
        })]));
    }
    Ok(GroupSnapshot {
        scope: None,
        events,
        rows: vec![
            GroupRows {
                target: "NetworkEventReceived",
                style: RowStyle::Daemon,
                rows: network_rows(
                    state,
                    principal,
                    id,
                    networks,
                    network_capabilities(platform),
                )
                .await?,
            },
            GroupRows {
                target: "VolumeEventReceived",
                style: RowStyle::Daemon,
                rows: volumes
                    .into_iter()
                    .map(serde_json::to_value)
                    .collect::<Result<_, _>>()
                    .map_err(serialize)?,
            },
        ],
    })
}
pub(super) async fn daemon_capabilities(
    state: &ApplicationGroupReader,
    principal: &ActorPrincipal,
    id: Uuid,
) -> Result<
    (
        crate::api::resources::platforms::views::PlatformCapabilitiesView,
        crate::api::resources::platforms::views::VolumeCapabilitiesView,
    ),
    RealtimeReadError,
> {
    use crate::api::resources::platforms::{
        capabilities::{permission_for, platform_capabilities},
        views::VolumeCapabilitiesView,
    };
    let permissions = if principal.is_administrator() {
        Default::default()
    } else {
        state
            .platforms
            .permissions_for_platforms(principal.actor_id, &[id])
            .await
            .map_err(failure)?
    };
    let platform = platform_capabilities(permission_for(
        &permissions,
        id,
        principal.is_administrator(),
    ));
    if !platform.can_read {
        return Err(RealtimeReadError::Authorization);
    }
    let content = if principal.is_administrator() {
        None
    } else {
        state
            .identity
            .permission_for_resource(principal, ResourceType::Volume, id)
            .await
            .map_err(failure)?
    };
    let allowed = |specific| {
        principal.is_administrator()
            || content.as_ref().is_some_and(|permission| {
                permission.level.grants(PermissionLevel::Read) && permission.has_specific(specific)
            })
    };
    Ok((
        platform,
        VolumeCapabilitiesView {
            can_read: platform.can_read,
            can_write: platform.can_write,
            can_execute: platform.can_execute,
            can_inspect: platform.can_inspect,
            can_browse: allowed(SpecificPermission::Browse),
            can_download: allowed(SpecificPermission::Download),
        },
    ))
}

pub(super) async fn enrich_volumes(
    state: &ApplicationGroupReader,
    principal: &ActorPrincipal,
    platform: Uuid,
    mut volumes: Vec<crate::api::resources::platforms::views::VolumeView>,
) -> Result<Vec<crate::api::resources::platforms::views::VolumeView>, RealtimeReadError> {
    if let Some(service) = &state.backup_coverage {
        crate::api::resources::backups::coverage::attach_volume_coverage(
            service.volume_coverage.as_ref(),
            service.identity.as_ref(),
            principal,
            platform,
            &mut volumes,
            service
                .backups
                .scheduling_available()
                .await
                .unwrap_or(false),
        )
        .await
        .map_err(failure)?;
    }
    Ok(volumes)
}

async fn network_rows(
    state: &ApplicationGroupReader,
    principal: &ActorPrincipal,
    platform: Uuid,
    networks: Vec<citadel_platforms::RuntimeNetworkSummary>,
    capabilities: crate::api::resources::platforms::views::NetworkCapabilitiesView,
) -> Result<Vec<Value>, RealtimeReadError> {
    let local_names = citadel_platforms::network_usage::local_network_names(&networks);
    let mut networks = networks
        .into_iter()
        .map(|n| map_network(n, capabilities))
        .collect::<Result<Vec<_>, _>>()
        .map_err(super::failure)?;
    crate::api::resources::platforms::network_views::enrich_networks(
        &state.platforms,
        principal,
        platform,
        &mut networks,
        local_names,
        None,
    )
    .await
    .map_err(super::failure)?;
    networks
        .into_iter()
        .map(serde_json::to_value)
        .collect::<Result<_, _>>()
        .map_err(super::failure)
}

/// Saved-reference changes refresh only networks, never unrelated volumes or containers.
pub(super) async fn network_reference_snapshot(
    state: &ApplicationGroupReader,
    principal: &ActorPrincipal,
    platform: Uuid,
    lease: Option<&crate::realtime::AuthorizationLease>,
    event: &crate::realtime::PublishedRuntimeEvent,
) -> Result<GroupSnapshot, RealtimeReadError> {
    let (capabilities, _) = match lease {
        Some(lease) => {
            lease
                .daemon_capabilities(&state.identity, principal, platform)
                .await?
        }
        None => daemon_capabilities(state, principal, platform).await?,
    };
    let read = || async {
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        state
            .runtime
            .inventory(platform, &cancel)
            .await
            .map_err(super::failure)?
            .list_networks(&cancel)
            .await
            .map_err(super::failure)
    };
    let networks = if event.platform_id == Some(platform) {
        event.reads.networks.get_or_try_init(read).await.cloned()
    } else {
        read().await
    }?;
    let mut nodes = state
        .platforms
        .list_node_networks(platform)
        .await
        .map_err(super::failure)?
        .into_iter()
        .map(|n| map_node_network(n, network_capabilities(capabilities)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(super::failure)?;
    crate::api::resources::platforms::network_views::enrich_networks(
        &state.platforms,
        principal,
        platform,
        &mut nodes,
        Default::default(),
        None,
    )
    .await
    .map_err(super::failure)?;
    Ok(GroupSnapshot {
        scope: None,
        rows: vec![GroupRows {
            target: "NetworkEventReceived",
            style: RowStyle::Daemon,
            rows: network_rows(
                state,
                principal,
                platform,
                networks,
                network_capabilities(capabilities),
            )
            .await?,
        }],
        events: vec![
            ClientEvent::new(
                "SwarmNodeLocalResourcesUpdated",
                vec![json!({"platformId":platform,"nodeOnly":true,"networks":nodes})],
            ),
            ClientEvent::new("NetworkUsageChanged", vec![json!(platform)]),
        ],
    })
}
