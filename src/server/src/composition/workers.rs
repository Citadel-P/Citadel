//! Worker dependency construction; running workers never receive a database pool.
use citadel_runtime::RuntimeSignal;
use std::sync::Arc;
use std::time::Duration;

use crate::workers::notifications::ScopedTopic;
use crate::workers::platforms::*;
use citadel_adapters::connectors::agent::client::AgentClient;
use citadel_adapters::persistence::postgres::notifications::PostgresNotifications;
use citadel_adapters::persistence::postgres::platforms::inventory::store::PostgresInventoryProjectionStore;
use citadel_alerts::{AlertDeliveryService, AlertEventSink};
use citadel_backups::BackupService;
use citadel_builds::BuildService;
use citadel_deployments::DeploymentService;
use citadel_docker::client::DockerClient;
use citadel_git::GitRepositoryExecutionService;
use citadel_runtime::{QueueOverflowPolicy, TaskSupervisor, bounded_channel};
use citadel_scripts::ScriptService;
use citadel_stacks::StackService;
use citadel_swarm_services::SwarmServiceService;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;

use citadel_adapters::connectors::routing::platforms::registry::PlatformRuntimeRegistry;

use crate::metrics::Metrics;
use crate::realtime::RealtimeHub;

pub struct WorkerSettings {
    pub node_agent_policy: citadel_platforms::node_agents::NodeAgentReconciliationPolicy,
    pub stats_flush_interval: Duration,
    pub retention_interval: Duration,
    pub stats_batch_size: usize,
    pub build_tracking_slots: usize,
    pub build_retention_days: Option<i32>,
    pub backup_workers: crate::config::BackupWorkerConfig,
    pub queue_capacity: usize,
    pub probe_interval: Duration,
    pub reconciliation_interval: Duration,
    pub agent_reconnect_delay: Duration,
}

pub struct WorkerDependencies {
    pub workflows: Arc<citadel_workflows::WorkflowService>,
    pub schedule_access:
        citadel_adapters::persistence::postgres::backups::scheduling::BackupScheduleAccess,
    pub license_changes: tokio::sync::watch::Receiver<()>,
    pub instance: Arc<citadel_instance::InstanceService>,
    pub checker: citadel_updates::ReleaseCheckService,
    pub agent_updates: citadel_updates::AgentUpdateService,
    pub admission: citadel_runtime::admission::AdmissionGate,
    pub image_updates: Arc<citadel_platforms::image_updates::ImageUpdateService>,
    pub security_runtime:
        citadel_adapters::connectors::routing::platforms::runtime::PlatformRuntimeRouter,
    pub targets: Arc<PlatformRuntimeRegistry>,
    pub build_pool_targets:
        Arc<citadel_adapters::connectors::routing::build_pools::BuildPoolRuntimeRegistry>,
    pub volume_content:
        Arc<citadel_adapters::connectors::routing::volumes::content::VolumeContentAdapter>,
    pub containers: Arc<citadel_platforms::containers::ContainerMutationService>,
    pub docker: DockerClient,
    pub pool: PgPool,
    pub metrics: Arc<Metrics>,
    pub agent: Option<AgentClient>,
    pub realtime: Option<RealtimeHub>,
    pub deployments: Arc<DeploymentService>,
    pub swarm_services: Arc<SwarmServiceService>,
    pub stacks: Arc<StackService>,
    pub git: Arc<GitRepositoryExecutionService>,
    pub scripts: Arc<ScriptService>,
    pub builds: Arc<BuildService>,
    pub backups: Arc<BackupService>,
    pub copies: Arc<citadel_resource_copies::CopyService>,
    pub alerts: Arc<citadel_adapters::persistence::postgres::alerts::PostgresAlertRepository>,
    pub alert_deliveries: Arc<AlertDeliveryService>,
}

pub async fn register(
    supervisor: &mut TaskSupervisor,
    cancellation: &CancellationToken,
    dependencies: WorkerDependencies,
    settings: WorkerSettings,
) -> Result<crate::workers::statistics::StatsIngress, sqlx::Error> {
    // Subscribe before starting inventory/event producers, so committed changes
    // cannot race past the alert/drift/pruning consumers.
    let unmanaged_listener =
        PostgresNotifications::connect(&dependencies.pool, "citadel_container_created").await?;
    let mut target_listener =
        PostgresNotifications::connect(&dependencies.pool, "citadel_platform_targets").await?;
    for signal in citadel_runtime::RuntimeSignal::ALL {
        target_listener.listen(signal.channel()).await?;
    }
    target_listener
        .listen(citadel_adapters::persistence::postgres::connection_events::CHANNEL)
        .await?;
    for channel in [
        citadel_adapters::persistence::postgres::tags::links::USAGE_CHANGED_CHANNEL,
        "citadel_credential_usage",
        "citadel_backup_coverage",
        "citadel_resource_recovery",
        "citadel_dashboard_changes",
        "citadel_alert_changes",
        "citadel_platform_findings",
        "citadel_resource_copies",
        "citadel_stack_drift",
        "citadel_schedules",
    ] {
        target_listener.listen(channel).await?;
    }
    let notifications = crate::workers::notifications::DatabaseNotificationHub::new()
        .with_realtime(dependencies.realtime.clone());
    let coverage_listener = citadel_adapters::persistence::postgres::backups::coverage::changes::PostgresCoverageChanges::from_notifications(&dependencies.pool, notifications.scoped(ScopedTopic::Coverage));
    let copy_listener = citadel_adapters::persistence::postgres::resource_copies::changes::PostgresCopyChanges::from_notifications(notifications.scoped(ScopedTopic::Copies));
    let schedule_listener = notifications.scoped(ScopedTopic::Schedules);
    let drift_listener = notifications.scoped(ScopedTopic::StackDrift);
    supervisor.spawn_scoped(
        "backup-coverage-realtime",
        citadel_primitives::JobCategory::Backup,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        crate::workers::backup_coverage::realtime_updates(
            Box::new(coverage_listener),
            dependencies.realtime.clone(),
            cancellation.child_token(),
        ),
    );
    supervisor.spawn_scoped(
        "resource-copy-realtime",
        citadel_primitives::JobCategory::ResourceCopy,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        crate::workers::resource_copies::realtime_updates(
            Box::new(copy_listener),
            dependencies.realtime.clone(),
            cancellation.child_token(),
        ),
    );
    supervisor.spawn(
        "resource-copies",
        citadel_primitives::JobCategory::ResourceCopy,
        crate::workers::resource_copies::run(
            cancellation.child_token(),
            dependencies.copies.clone(),
            notifications.copy_work(),
        ),
    );
    supervisor.spawn_scoped(
        "connection-realtime-updates",
        citadel_primitives::JobCategory::Core,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        crate::workers::connection_events::realtime_updates(
            notifications.connections.subscribe(),
            dependencies.realtime.clone(),
            cancellation.child_token(),
        ),
    );
    supervisor.spawn_scoped(
        "database-notifications",
        citadel_primitives::JobCategory::Core,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        notifications
            .clone()
            .run(Box::new(target_listener), cancellation.child_token()),
    );
    let WorkerDependencies {
        workflows,
        schedule_access,
        license_changes,
        instance,
        checker,
        agent_updates,
        admission,
        security_runtime,
        image_updates,
        targets,
        build_pool_targets,
        volume_content,
        containers,
        docker,
        pool,
        metrics,
        agent,
        realtime,
        deployments,
        swarm_services,
        stacks,
        git,
        scripts,
        builds,
        backups,
        copies: _,
        alerts,
        alert_deliveries,
    } = dependencies;
    let handlers = crate::workers::schedules::Handlers {
        realtime:realtime.clone(),
        availability: Arc::new(citadel_adapters::persistence::postgres::platforms::management::PostgresPlatformManagementRepository(pool.clone())),
        reader: Arc::new(
            citadel_adapters::persistence::postgres::instance::PostgresSchedules::new(pool.clone(), schedule_access),
        ),
        admission: admission.clone(),
        git: git.clone(),
        security:citadel_platforms::security::scan::WorkloadScanService{store:Arc::new(citadel_adapters::persistence::postgres::platforms::security::PostgresPlatformSecurity(pool.clone())),runtime:Arc::new(security_runtime)},
        images: image_updates,
        deployments: deployments.clone(),
        stacks: stacks.clone(),
        services: swarm_services.clone(),
        scripts: scripts.clone(),
        workflows: workflows.clone(),
        backups: backups.clone(),
        backups_enabled: settings.backup_workers.enabled,
        agents: agent_updates,
        checker,
        instance,
        stack_gate: Default::default(),
    };
    supervisor.spawn(
        "resource-scheduler",
        citadel_primitives::JobCategory::Core,
        crate::workers::schedules::run(
            handlers,
            schedule_listener,
            license_changes,
            cancellation.child_token(),
        ),
    );
    supervisor.spawn_scoped(
        "alert-configuration-cache",
        citadel_primitives::JobCategory::Alert,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        alerts.clone().watch_configuration(
            notifications.subscribe(RuntimeSignal::AlertRules),
            cancellation.child_token(),
        ),
    );
    let projections = Arc::new(
        PostgresInventoryProjectionStore::new(pool.clone())
            .with_node_policy(settings.node_agent_policy.clone()),
    );
    let edge =
        citadel_adapters::persistence::postgres::platforms::edge::store::PostgresEdgeStore::new(
            pool.clone(),
        );
    let container_reader = Arc::new(citadel_adapters::persistence::postgres::platforms::background::PostgresContainerMaintenanceReader(pool.clone()));
    let metric_alerts = Arc::new(citadel_adapters::persistence::postgres::alerts::platform_metrics::PostgresPlatformAlertBatchStore::new(pool.clone(), env!("CITADEL_BUILD_VERSION"), alerts.clone()));
    let maintenance = Arc::new(
        citadel_adapters::persistence::postgres::maintenance::PostgresMaintenanceStore::new(
            pool.clone(),
        ),
    );
    let stats_store = Arc::new(citadel_adapters::persistence::postgres::platforms::statistics::batch::PostgresStatsBatchStore::new(pool.clone()));
    let job_alerts = alerts.clone();
    let alerts: Arc<dyn AlertEventSink> = alerts;
    let stats = crate::workers::statistics::register(
        supervisor,
        cancellation,
        (stats_store.clone(), stats_store),
        realtime.clone(),
        settings.queue_capacity,
        settings.stats_batch_size,
        settings.stats_flush_interval,
    );
    supervisor.spawn_scoped(
        "platform-targets",
        citadel_primitives::JobCategory::Platform,
        citadel_runtime::jobs::JobOwnership::ProcessLocal,
        targets.clone().run(
            cancellation.child_token(),
            notifications.subscribe(citadel_runtime::RuntimeSignal::Targets),
        ),
    );
    supervisor.spawn(
        "job-alert-observations",
        citadel_primitives::JobCategory::Alert,
        crate::workers::alerts::observations(
            cancellation.child_token(),
            job_alerts,
            notifications.subscribe(RuntimeSignal::JobAlerts),
        ),
    );
    supervisor.spawn(
        "volume-helper-recovery",
        citadel_primitives::JobCategory::Volume,
        crate::workers::volume_helpers::reconcile(cancellation.child_token(), volume_content),
    );
    supervisor.spawn(
        "container-operation-reconciliation",
        citadel_primitives::JobCategory::Container,
        crate::workers::containers::reconcile(
            cancellation.child_token(),
            containers.clone(),
            notifications.subscribe(RuntimeSignal::ContainerRecovery),
        ),
    );
    supervisor.spawn(
        "swarm-task-pruning",
        citadel_primitives::JobCategory::SwarmService,
        crate::workers::pruning::run(
            admission.clone(),
            cancellation.child_token(),
            container_reader.clone(),
            containers,
            notifications.subscribe(RuntimeSignal::SwarmPrune),
        ),
    );
    supervisor.spawn(
        "stack-event-drift",
        citadel_primitives::JobCategory::Stack,
        crate::workers::stacks::event_drift(
            admission.clone(),
            cancellation.child_token(),
            stacks.clone(),
            drift_listener,
        ),
    );

    supervisor.spawn(
        "git-repository-sync",
        citadel_primitives::JobCategory::GitRepository,
        crate::workers::git::git_repository_sync(
            admission.clone(),
            cancellation.child_token(),
            git,
            notifications.subscribe(RuntimeSignal::Git),
        ),
    );
    supervisor.spawn(
        "scripts-runs",
        citadel_primitives::JobCategory::Script,
        crate::workers::scripts::script_runs(
            admission.clone(),
            cancellation.child_token(),
            Arc::clone(&scripts),
            notifications.subscribe(citadel_runtime::RuntimeSignal::Script),
        ),
    );
    supervisor.spawn(
        "scripts-cleanup",
        citadel_primitives::JobCategory::Script,
        crate::workers::scripts::script_cleanup(cancellation.child_token(), Arc::clone(&scripts)),
    );
    supervisor.spawn(
        "platform-threshold-alerts",
        citadel_primitives::JobCategory::Alert,
        crate::workers::stats_alerts::run(
            cancellation.child_token(),
            metric_alerts,
            settings.stats_flush_interval,
            i64::try_from(settings.stats_batch_size).unwrap_or(i64::MAX),
            notifications.subscribe(RuntimeSignal::PlatformStats),
        ),
    );
    supervisor.spawn(
        "alert-deliveries",
        citadel_primitives::JobCategory::Alert,
        crate::workers::alerts::deliveries(
            admission.clone(),
            cancellation.child_token(),
            alert_deliveries,
            notifications.subscribe(RuntimeSignal::AlertDelivery),
        ),
    );
    supervisor.spawn(
        "build-runs",
        citadel_primitives::JobCategory::Build,
        crate::workers::builds::build_runs(
            admission.clone(),
            cancellation.child_token(),
            Arc::clone(&builds),
            settings.build_tracking_slots,
            notifications.subscribe(citadel_runtime::RuntimeSignal::Builds),
        ),
    );
    supervisor.spawn(
        "build-consumers", citadel_primitives::JobCategory::Build,
        crate::workers::builds::build_consumers(
            admission.clone(),
            cancellation.child_token(),
            citadel_builds::BuildCompletionService::new(
                Arc::new(
                    citadel_adapters::persistence::postgres::builds::completion::PostgresBuildCompletionRepository::new(
                        pool.clone(),
                    ),
                ),
                Arc::new(crate::workers::build_consumers::BuildConsumers {
                    deployments: deployments.clone(),
                    stacks: stacks.clone(),
                    realtime: realtime.clone(),
                }),
                builds.clone(),
            ),
            notifications.subscribe(citadel_runtime::RuntimeSignal::BuildCompletion),
        ),
    );
    supervisor.spawn(
        "build-cleanup",
        citadel_primitives::JobCategory::Build,
        crate::workers::builds::cleanup_reservations(cancellation.child_token(), builds.clone()),
    );
    supervisor.spawn(
        "build-pool-health",
        citadel_primitives::JobCategory::Build,
        crate::workers::builds::pool_health(
            cancellation.child_token(),
            builds,
            Arc::new(edge.clone()),
            build_pool_targets,
        ),
    );
    supervisor.spawn(
        "backup-cleanup",
        citadel_primitives::JobCategory::Backup,
        crate::workers::backups::cleanup_reservations(cancellation.child_token(), backups.clone()),
    );
    supervisor.spawn(
        "backup-runs",
        citadel_primitives::JobCategory::Backup,
        crate::workers::backups::backup_runs(
            admission.clone(),
            cancellation.child_token(),
            Arc::clone(&backups),
            settings.backup_workers.clone(),
            notifications.subscribe(citadel_runtime::RuntimeSignal::Backups),
        ),
    );
    supervisor.spawn(
        "backup-restore-runs",
        citadel_primitives::JobCategory::Backup,
        crate::workers::backups::restore_runs(
            admission.clone(),
            cancellation.child_token(),
            Arc::clone(&backups),
            settings.backup_workers.clone(),
            notifications.subscribe(citadel_runtime::RuntimeSignal::Restores),
        ),
    );
    supervisor.spawn(
        "deployment-apply-reconciliation",
        citadel_primitives::JobCategory::Deployment,
        crate::workers::deployments::deployment_apply_reconciliation(
            cancellation.child_token(),
            Arc::clone(&deployments),
            notifications.subscribe(RuntimeSignal::DeploymentRecovery),
        ),
    );
    supervisor.spawn(
        "swarm-service-operation-reconciliation",
        citadel_primitives::JobCategory::SwarmService,
        crate::workers::swarm_services::swarm_service_operation_reconciliation(
            cancellation.child_token(),
            Arc::clone(&swarm_services),
            notifications.subscribe(RuntimeSignal::SwarmServiceRecovery),
        ),
    );
    supervisor.spawn(
        "swarm-service-active-operations",
        citadel_primitives::JobCategory::SwarmService,
        crate::workers::swarm_services::observe_active_operations(
            cancellation.child_token(),
            Arc::clone(&swarm_services),
            notifications.subscribe(RuntimeSignal::SwarmServiceOperations),
        ),
    );
    supervisor.spawn(
        "stack-operation-reconciliation",
        citadel_primitives::JobCategory::Stack,
        crate::workers::stacks::stack_operation_reconciliation(
            cancellation.child_token(),
            Arc::clone(&stacks),
            notifications.subscribe(RuntimeSignal::StackRecovery),
        ),
    );
    supervisor.spawn(
        "stack-drift-monitor",
        citadel_primitives::JobCategory::Stack,
        crate::workers::stacks::stack_drift_monitor(
            admission.clone(),
            cancellation.child_token(),
            Arc::clone(&stacks),
            realtime.clone(),
        ),
    );
    if let Some(hub) = realtime.clone() {
        supervisor.spawn(
            "run-output-realtime",
            citadel_primitives::JobCategory::Core,
            crate::workers::workflows::output(workflows.clone(), hub, cancellation.child_token()),
        );
    }
    supervisor.spawn(
        "workflows",
        citadel_primitives::JobCategory::Core,
        crate::workers::workflows::run(
            workflows,
            admission.clone(),
            cancellation.child_token(),
            notifications.subscribe(RuntimeSignal::Workflows),
        ),
    );
    supervisor.spawn(
        "stack-webhooks",
        citadel_primitives::JobCategory::Stack,
        crate::workers::stacks::stack_webhooks(
            admission.clone(),
            cancellation.child_token(),
            stacks.clone(),
            notifications.subscribe(RuntimeSignal::StackWebhooks),
        ),
    );
    supervisor.spawn(
        "unmanaged-container-alerts",
        citadel_primitives::JobCategory::Alert,
        crate::workers::unmanaged::run(
            cancellation.child_token(),
            container_reader,
            alerts.clone(),
            Box::new(unmanaged_listener),
        ),
    );
    crate::workers::maintenance::register(
        supervisor,
        cancellation.child_token(),
        maintenance,
        realtime.clone(),
        settings.build_retention_days,
        settings.retention_interval,
    );
    let (sender, receiver) = bounded_channel(settings.queue_capacity, QueueOverflowPolicy::Wait);
    let (local_reconcile_sender, local_reconcile_receiver) =
        bounded_channel(1, QueueOverflowPolicy::Reject);
    let (agent_reconcile_sender, agent_reconcile_receiver) =
        bounded_channel(256, QueueOverflowPolicy::Reject);

    let agent_overflow = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let agent_reconcile_sender = AgentReconciliationSignal {
        queue: agent_reconcile_sender,
        full: agent_overflow.clone(),
    };
    let (health_transitions, health_receiver) = bounded_channel(256, QueueOverflowPolicy::Wait);
    supervisor.spawn_scoped(
        "platform-health-monitor",
        citadel_primitives::JobCategory::Platform,
        citadel_runtime::jobs::JobOwnership::TargetSession,
        platform_health_monitor(
            cancellation.child_token(),
            HealthWorker {
                docker: docker.clone(),
                targets: targets.clone(),
                edge: Arc::new(edge),
                transitions: health_transitions,
            },
        ),
    );
    // Lifecycle and missed-commit recovery are independent of probe scheduling.
    let (event_refresh_sender, event_refresh_receiver) = event_refresh_channels(256);
    supervisor.spawn_scoped(
        "platform-lifecycle-coordinator",
        citadel_primitives::JobCategory::Platform,
        citadel_runtime::jobs::JobOwnership::TargetSession,
        platform_lifecycle(
            cancellation.child_token(),
            health_receiver,
            LifecycleWorker {
                targets: targets.clone(),
                store: projections.clone(),
                realtime: realtime.clone(),
                refreshes: event_refresh_sender.clone(),
                alerts: alerts.clone(),
            },
        ),
    );
    supervisor.spawn_scoped(
        "platform-deployment-catch-up",
        citadel_primitives::JobCategory::Deployment,
        citadel_runtime::jobs::JobOwnership::TargetSession,
        deployment_catch_up(
            cancellation.child_token(),
            targets.clone(),
            projections.clone(),
            realtime.clone(),
        ),
    );
    supervisor.spawn_scoped(
        "docker-event-source",
        citadel_primitives::JobCategory::Container,
        citadel_runtime::jobs::JobOwnership::TargetSession,
        event_source(
            cancellation.child_token(),
            docker.clone(),
            sender.clone(),
            Arc::clone(&metrics),
        ),
    );
    if let Some(agent) = agent.clone() {
        supervisor.spawn_scoped(
            "agent-subscriptions",
            citadel_primitives::JobCategory::Platform,
            citadel_runtime::jobs::JobOwnership::TargetSession,
            agent_subscriptions(
                cancellation.child_token(),
                agent,
                sender,
                StatsWorkerContext {
                    targets: targets.clone(),
                    ingress: stats.clone(),
                    metrics: metrics.clone(),
                    fetch_interval: settings.probe_interval,
                },
                settings.agent_reconnect_delay,
            ),
        );
    }
    supervisor.spawn_scoped(
        "event-resource-refresh",
        citadel_primitives::JobCategory::Platform,
        citadel_runtime::jobs::JobOwnership::TargetSession,
        event_resource_refresh(
            cancellation.child_token(),
            event_refresh_receiver,
            EventRefreshWorker {
                refreshes: event_refresh_sender.clone(),
                targets: targets.clone(),
                docker: docker.clone(),
                store: projections.clone(),
                realtime: realtime.clone(),
                retry_delay: settings.agent_reconnect_delay,
                swarm_interval: settings.reconciliation_interval,
            },
        ),
    );
    supervisor.spawn_scoped(
        "docker-event-consumer",
        citadel_primitives::JobCategory::Container,
        citadel_runtime::jobs::JobOwnership::TargetSession,
        event_consumer(
            cancellation.child_token(),
            receiver,
            EventWorker {
                metrics: metrics.clone(),
                docker: docker.clone(),
                store: projections.clone(),
                realtime: realtime.clone(),
                targets: targets.clone(),
                event_refresh: event_refresh_sender.clone(),
                local_reconciliation: local_reconcile_sender,
                agent_reconciliation: agent_reconcile_sender,
            },
        ),
    );
    supervisor.spawn_scoped(
        "platform-inventory-reconciliation",
        citadel_primitives::JobCategory::Platform,
        citadel_runtime::jobs::JobOwnership::TargetSession,
        inventory_reconciliation(
            cancellation.child_token(),
            InventoryReconciliationWorker {
                targets: targets.clone(),
                refreshes: event_refresh_sender,
                local_triggers: local_reconcile_receiver,
                agent_triggers: agent_reconcile_receiver,
                agent_overflow,
            },
        ),
    );
    supervisor.spawn_scoped(
        "local-container-stats",
        citadel_primitives::JobCategory::Container,
        citadel_runtime::jobs::JobOwnership::TargetSession,
        local_container_stats(
            cancellation.child_token(),
            docker,
            StatsWorkerContext {
                targets: targets.clone(),
                ingress: stats.clone(),
                metrics,
                fetch_interval: settings.probe_interval,
            },
        ),
    );
    Ok(stats)
}
