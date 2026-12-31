//! Platforms service construction.
use super::RuntimeContext;
use citadel_adapters::{
    connectors::routing::{
        platforms::registration::PlatformRegistrationRuntimeRouter,
        volumes::content::VolumeContentAdapter,
    },
    persistence::postgres::platforms::{
        PostgresPlatformReader, registration::PostgresPlatformRegistrationRepository,
    },
};
use citadel_identity::IdentityService;
use citadel_platforms::{PlatformReadService, PlatformRegistrationService};
use citadel_server::{api::routes::platforms as platforms_http, config::Config};
use std::sync::Arc;
pub(super) struct PlatformComponents {
    pub platform_state: platforms_http::PlatformsHttpState,
    pub platform_reads: Arc<PlatformReadService>,
    pub volume_content: Arc<VolumeContentAdapter>,
}

pub(super) fn build(
    config: &Config,
    runtime: &RuntimeContext,
    identity: &Arc<IdentityService>,
    registries: &Arc<dyn citadel_registries::RegistryRepository>,
    schedule_access: citadel_adapters::persistence::postgres::backups::scheduling::BackupScheduleAccess,
) -> PlatformComponents {
    let RuntimeContext {
        pool,
        docker,
        agent,
        edge_registry,
        realtime_hub,
        container_runtime,
        ..
    } = runtime;
    let history = Arc::new(
        citadel_adapters::persistence::postgres::platforms::history_admission::Admission::new(
            pool,
            runtime.dynamic_tasks.clone(),
        ),
    );
    let platform_reads = Arc::new(PlatformReadService::new(Arc::new(
        PostgresPlatformReader::with_admission(pool.clone(), history.clone()),
    )));
    let platform_registrations = Arc::new(PlatformRegistrationService::new(
        Arc::new(PostgresPlatformRegistrationRepository::new(pool.clone())),
        Arc::new(PlatformRegistrationRuntimeRouter::new(
            docker.clone(),
            agent.clone(),
        )),
    ));
    let container_hub = realtime_hub.clone();
    let container_mutations = Arc::new(
        container_runtime
            .clone()
            .into_service(Arc::new(
                citadel_server::tasks::platforms::TrackedContainerTasks::new(
                    runtime.dynamic_tasks.clone(),
                ),
            ))
            .with_notifier(move |claim, notice, completion_patches| {
                if let Some(hub) = &container_hub {
                    let mut platforms = std::collections::BTreeMap::<_, Vec<_>>::new();
                    match notice {
                        citadel_platforms::containers::ContainerMutationNotice::Claimed
                        | citadel_platforms::containers::ContainerMutationNotice::Released => {
                            let control_state = if notice
                                == citadel_platforms::containers::ContainerMutationNotice::Claimed
                            {
                                "Processing"
                            } else {
                                "Idle"
                            };
                            for target in &claim.targets {
                                platforms.entry(target.platform_id).or_default().push(
                                    citadel_platforms::containers::ContainerStatePatch {
                                        id: target.id,
                                        platform_id: target.platform_id,
                                        container_id: target.docker_id.clone(),
                                        state: None,
                                        control_state: Some(control_state.into()),
                                        updated: None,
                                        docker_node_id: target.node_id.clone(),
                                    },
                                );
                            }
                        }
                        citadel_platforms::containers::ContainerMutationNotice::Completed => {
                            for patch in completion_patches {
                                platforms
                                    .entry(patch.platform_id)
                                    .or_default()
                                    .push(patch.clone());
                            }
                        }
                    }
                    for (platform, patches) in platforms {
                        hub.publish_container_state_patches(platform, &patches);
                    }
                    let parent_platforms = claim
                        .targets
                        .iter()
                        .map(|target| target.platform_id)
                        .collect::<std::collections::BTreeSet<_>>();
                    if parent_platforms.is_empty() {
                        // Recovery may finish a parent whose last container vanished.
                        hub.publish_resource_changes("Deployment", &claim.deployment_ids);
                        hub.publish_resource_changes("Stack", &claim.stack_ids);
                    }
                    for platform in parent_platforms {
                        hub.publish_scoped_resource_changes(
                            platform,
                            "Deployment",
                            &claim.deployment_ids,
                        );
                        hub.publish_scoped_resource_changes(platform, "Stack", &claim.stack_ids);
                    }
                }
            }),
    );
    let mut volume_content = VolumeContentAdapter::new(
        pool.clone(),
        docker.clone(),
        agent.clone(),
        edge_registry.clone(),
        config
            .execution
            .volume_helper_image
            .clone()
            .unwrap_or_else(|| config.execution.edge_agent.image.clone()),
        runtime.dynamic_tasks.clone(),
    );
    if config.execution.volume_helper_image.is_none() {
        volume_content =
            volume_content.with_core_container(config.execution.core_container_hostname.clone());
    }
    let volume_content = Arc::new(volume_content.with_runtime_router(container_runtime.clone()));
    let image_update_hub = realtime_hub.clone();
    let platform_state = platforms_http::PlatformsHttpState {
        image_updates: Arc::new(citadel_platforms::image_updates::ImageUpdateService::new(
            Arc::new(container_runtime.runtime_router()),
            Arc::new(citadel_adapters::connectors::registries::image_updates::ImageUpdateAdapter {credentials:Some(runtime.credentials.clone()), pool: pool.clone(), runtime: container_runtime.runtime_router(), cache: runtime.image_cache.clone() }),
         Arc::new(citadel_adapters::persistence::postgres::platforms::image_updates::PostgresImageUpdateStore(pool.clone())), ).with_change_handler(Arc::new(move |platform, image| {
            if let Some(hub) = &image_update_hub { hub.publish_runtime_change(platform, "image", "update", image); }
        }))),
        backup_coverage: None,
        node_agent_store: Arc::new(citadel_adapters::persistence::postgres::platforms::node_agents::store::PostgresNodeAgentLifecycleStore::new(pool.clone(), config.node_agent_policy.clone())),
    node_agent_runtime: Arc::new(citadel_adapters::connectors::routing::node_agents::NodeAgentRuntimeRouter{runtime:container_runtime.runtime_router(),edge:edge_registry.clone()}),
    node_agent_coverage: Arc::new(citadel_adapters::persistence::postgres::platforms::node_agents::coverage::PostgresNodeAgentCoverageReader{pool:pool.clone(),sessions:edge_registry.clone()}),
    deletions: Arc::new(citadel_platforms::deletion::PlatformDeletionService::new(
        Arc::new(citadel_adapters::persistence::postgres::platforms::deletion::PostgresPlatformDeletionRepository::new(pool.clone())),
        Arc::new(edge_registry.clone()),
    )),
    management: Arc::new(citadel_platforms::management::PlatformManagementService::new(
            Arc::new(citadel_adapters::persistence::postgres::platforms::management::PostgresPlatformManagementRepository(pool.clone())),
            Arc::new(citadel_adapters::connectors::routing::platforms::management::PlatformManagementRuntimeAdapter {local:docker.clone(),agent:agent.clone(),edge:edge_registry.clone()}),
        )),
    image_store: Arc::new(citadel_adapters::persistence::postgres::platforms::images::PostgresImageMutationStore(pool.clone(),Some(runtime.credentials.clone()))),
    projections: Arc::new(citadel_adapters::persistence::postgres::platforms::inventory::store::PostgresInventoryProjectionStore::new(pool.clone()).with_node_policy(config.node_agent_policy.clone())),
        statistics: Arc::new(citadel_adapters::persistence::postgres::platforms::statistics::reader::PostgresStatisticsReader::with_admission(pool.clone(), history)),
        services: Arc::new(citadel_adapters::persistence::postgres::swarm_services::PostgresSwarmServiceRepository::new(pool.clone()).with_protector(runtime.secret_protector.clone())),
        runtime: Arc::new(container_runtime.runtime_router()),
        tasks: runtime.dynamic_tasks.clone(),
        operation_logs: super::catalog::operation_logs(pool, realtime_hub),
        volume_activity: Arc::new(citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore::new(pool.clone())),
    volume_coverage: Arc::new(citadel_adapters::persistence::postgres::backups::coverage::PostgresVolumeCoverageReader::new(pool.clone(), schedule_access)),
    registry_browser: runtime.registry_browser.clone(),
    volume_content: volume_content.clone(),
        containers: container_mutations.clone(),
        identity: Arc::clone(identity),
        platforms: Arc::clone(&platform_reads),
        registrations: platform_registrations,
        registries: Arc::clone(registries),
        security: Arc::new(citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity(pool.clone())),
        platform_metadata: Arc::new(
            citadel_adapters::persistence::postgres::platforms::PostgresPlatformMetadataRepository::new(
                pool.clone(),
            ),
        ),
        realtime: realtime_hub.clone(),
        stats_sample_max_age: config.statistics_sample_max_age(),
    };
    PlatformComponents {
        platform_state,
        platform_reads,
        volume_content,
    }
}
