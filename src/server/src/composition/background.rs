//! Start workers in one supervisor; application shutdown cancels and joins them.
use super::ServerComponents;
use citadel_adapters::persistence::postgres::identity::service_accounts::usage::ServiceAccountLastUsedWorker;
use citadel_licensing::LicenseTransitionMonitor;
use citadel_runtime::TaskSupervisor;
use citadel_server::{config::Config, license_realtime, workers};
use std::{sync::Arc, time::Duration};

/// Background-only services and worker inputs that must be started once.
pub struct BackgroundServices {
    pub update_installation: Option<(
        citadel_updates::UpdateInstallService,
        tokio::sync::mpsc::Receiver<citadel_updates::UpdateInstallCommand>,
    )>,
    pub docker: citadel_docker::client::DockerClient,
    pub agent: Option<citadel_adapters::connectors::agent::client::AgentClient>,
    pub volume_content:
        Arc<citadel_adapters::connectors::routing::volumes::content::VolumeContentAdapter>,
    pub build_pool_targets:
        Arc<citadel_adapters::connectors::routing::build_pools::BuildPoolRuntimeRegistry>,
    pub runtime_targets:
        Arc<citadel_adapters::connectors::routing::platforms::registry::PlatformRuntimeRegistry>,
    pub image_scanner: Arc<citadel_adapters::connectors::routing::images::scanner::ImageScanner>,
    pub alert_deliveries: Arc<citadel_alerts::AlertDeliveryService>,
    pub last_used_worker: ServiceAccountLastUsedWorker,
    pub license_transition_monitor: LicenseTransitionMonitor,
    pub license_realtime_hub: license_realtime::LicenseRealtimeHub,
}

pub async fn spawn_all(
    state: &ServerComponents,
    services: BackgroundServices,
    config: &Config,
) -> Result<TaskSupervisor, sqlx::Error> {
    let ServerComponents {
        cancellation,
        edge_registry,
        pool,
        realtime_hub,
        alert_store,
        platform_state,
        metrics,
        deployments,
        swarm_services,
        stacks,
        git_execution,
        scripts,
        builds,
        backups,
        copies,
        ..
    } = state;
    let BackgroundServices {
        update_installation,
        docker,
        agent,
        volume_content,
        runtime_targets,
        build_pool_targets,
        image_scanner,
        alert_deliveries,
        last_used_worker,
        license_transition_monitor,
        license_realtime_hub,
    } = services;
    let license_changes = license_realtime_hub.changes();
    let mut supervisor = TaskSupervisor::new(cancellation.clone()).with_jobs(state.jobs.clone());
    if let (Some(client), Some(path)) = (&agent, &config.direct_enrollments_file) {
        supervisor.spawn(
            "direct-agent-enrollments",
            citadel_primitives::JobCategory::Platform,
            client
                .clone()
                .monitor_direct_enrollments(path.clone(), cancellation.child_token()),
        );
    }
    if let Some(address) = docker.packagekit_address() {
        supervisor.spawn(
            "host-package-updates",
            citadel_primitives::JobCategory::Platform,
            {
                let host = docker.clone();
                let stop = cancellation.child_token();
                async move {
                    host.monitor_host_updates(address, stop).await;
                    Ok::<(), std::io::Error>(())
                }
            },
        );
    }
    supervisor.spawn(
        "agent-updates",
        citadel_primitives::JobCategory::Updates,
        workers::updates::run_agents(state.agent_updates.clone(), cancellation.child_token()),
    );
    if let Some((service, receiver)) = update_installation {
        supervisor.spawn(
            "update-installer",
            citadel_primitives::JobCategory::Updates,
            workers::updates::run_installation(service, receiver, cancellation.child_token()),
        );
    }
    supervisor.spawn_scoped(
        "service-account-last-used",
        citadel_primitives::JobCategory::Core,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        last_used_worker.run(cancellation.child_token()),
    );
    supervisor.spawn_scoped(
        "license-transition-monitor",
        citadel_primitives::JobCategory::Core,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        license_realtime::run_license_transition_monitor(
            cancellation.child_token(),
            license_transition_monitor,
            license_realtime_hub,
            alert_store.clone(),
        ),
    );
    let stats = workers::register(
        &mut supervisor,
        cancellation,
        workers::WorkerDependencies {
            workflows:state.workflows.clone(),
            schedule_access: citadel_adapters::persistence::postgres::backups::scheduling::BackupScheduleAccess::new(state.entitlements.clone()),
            license_changes,
            instance: state.instance.clone(),
            checker: state.updates.clone(),
            agent_updates: state.agent_updates.clone(),
            admission: state.admission.clone(),
            security_runtime:citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter::new(pool.clone(),docker.clone(),agent.clone(),edge_registry.clone()).with_agent_resolver(runtime_targets.clone()),
            image_updates: platform_state.image_updates.clone(),
            targets: runtime_targets.clone(),
            build_pool_targets,
            volume_content,
            containers: platform_state.containers.clone(),
            docker,
            pool: pool.clone(),
            metrics: Arc::clone(metrics),
            agent,
            realtime: realtime_hub.clone(),
            deployments: Arc::clone(deployments),
            swarm_services: Arc::clone(swarm_services),
            stacks: Arc::clone(stacks),
            git: Arc::clone(git_execution),
            scripts: Arc::clone(scripts),
            builds: Arc::clone(builds),
            copies: Arc::clone(copies),
            backups: Arc::clone(backups),
            alerts: alert_store.clone(),
            alert_deliveries: alert_deliveries.clone(),
        },
        workers::WorkerSettings {
            node_agent_policy: config.node_agent_policy.clone(),
            stats_flush_interval: config.stats_flush_interval,
            retention_interval: config.retention_interval,
            stats_batch_size: config.stats_batch_size,
            build_tracking_slots: config.build_tracking_slots,
            build_retention_days: config.build_retention_days,
            backup_workers: config.backup_workers.clone(),
            queue_capacity: config.event_queue_capacity,
            probe_interval: config.probe_interval,
            reconciliation_interval: config.reconciliation_interval,
            agent_reconnect_delay: config
                .agent
                .as_ref()
                .map_or(Duration::from_secs(10), |agent| agent.reconnect_delay),
        },
    )
    .await?;

    supervisor.spawn_scoped(
        "edge-platform-inventory", citadel_primitives::JobCategory::Platform, citadel_runtime::jobs::JobOwnership::TargetSession,
        workers::edge::run(
            cancellation.child_token(),
            edge_registry.clone(),
            workers::edge::EdgeObservationStores {
                edge: Arc::new(citadel_adapters::persistence::postgres::platforms::edge::store::PostgresEdgeStore::new(pool.clone()).with_node_policy(config.node_agent_policy.clone())),
                projections: Arc::new(citadel_adapters::persistence::postgres::platforms::inventory::store::PostgresInventoryProjectionStore::new(pool.clone()).with_node_policy(config.node_agent_policy.clone())),
            },
            realtime_hub.clone(),
            workers::edge::InventorySettings {
                monitoring_interval: config.probe_interval,
                reconciliation_interval: config.reconciliation_interval,
            },
            runtime_targets.clone(),
            stats,
        ),
    );
    supervisor.spawn(
        "image-scanner",
        citadel_primitives::JobCategory::Image,
        workers::image_scanning::run(
            state.admission.clone(),
            cancellation.child_token(),
            image_scanner.clone(),
            deployments.clone(),
            stacks.clone(),
            swarm_services.clone(),
        ),
    );
    let core_id = citadel_adapters::external::instance_jobs::diagnostic_core_id(
        &config.execution.backups.core_data_path,
    )
    .unwrap_or_else(|_| {
        tracing::warn!("Core diagnostic identity unavailable; using a startup-specific identity");
        state.jobs.snapshot().boot_id
    });
    supervisor.spawn_scoped(
        "job-diagnostics",
        citadel_primitives::JobCategory::Core,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        workers::job_history::run(
            Arc::new(
                citadel_adapters::external::instance_jobs::RuntimeInstanceJobs(state.jobs.clone()),
            ),
            Arc::new(
                citadel_adapters::persistence::postgres::instance::PostgresJobHistory(pool.clone()),
            ),
            core_id,
            env!("CITADEL_BUILD_VERSION").into(),
            cancellation.child_token(),
        ),
    );
    supervisor.spawn(
        "job-history-maintenance",
        citadel_primitives::JobCategory::Maintenance,
        workers::job_history::run_maintenance(
            Arc::new(
                citadel_adapters::persistence::postgres::instance::PostgresJobHistory(pool.clone()),
            ),
            Arc::new(
                citadel_adapters::external::instance_jobs::RuntimeInstanceJobs(state.jobs.clone()),
            ),
            cancellation.child_token(),
        ),
    );
    Ok(supervisor)
}
