//! One-time composition graph, consumed into narrow HTTP states and owned jobs.
mod alerts;
pub(crate) mod background;
mod backups;
mod builds;
mod catalog;
mod connectors;
mod identity;
mod instance;
pub(crate) use instance::load_instance_configuration;
mod licensing;
mod platforms;
mod scripts;
pub(crate) mod updates;
mod workloads;
use citadel_activities::ActivityService;
use citadel_adapters::connectors::agent::client::AgentClient;
use citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore;
use citadel_adapters::persistence::postgres::alerts::PostgresAlertRepository;
use citadel_adapters::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;
use citadel_adapters::persistence::postgres::connection as postgres_runtime;
use citadel_adapters::persistence::postgres::git::repositories::PostgresGitRepositoryPersistence;
use citadel_adapters::persistence::postgres::licensing::store::PostgresLicenseEntitlementService;
use citadel_backups::BackupService;
use citadel_bindings::SecretService;
use citadel_builds::BuildService;
use citadel_deployments::DeploymentService;
use citadel_docker::client::DockerClient;
use citadel_git::GitRepositoryExecutionService;
use citadel_identity::{
    IdentityService, MfaService, OidcService, ProfileService, RoleMutationService, RoleReadService,
    ServiceAccountService, TeamMutationService, TeamReadService, UserReadService,
};
use citadel_licensing::LicenseService;
use citadel_scripts::ScriptService;
use citadel_server::{
    Readiness,
    api::routes::platforms as platforms_http,
    config::Config,
    license_realtime,
    metrics::Metrics,
    realtime::{IdentityRealtimeReader, RealtimeHub, RealtimeService},
};
use citadel_stacks::StackService;
use citadel_swarm_services::SwarmServiceService;
use sqlx::PgPool;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
pub(super) struct RuntimeContext {
    pub secret_protector: Arc<dyn citadel_identity::SecretProtector>,
    pub credentials: Arc<citadel_credentials::CredentialService>,
    pub registry_browser: Arc<dyn citadel_registries::registry_images::RegistryBrowsePort>,
    pub secret_values: PostgresSecretValueResolver,
    pub local_execution_authority: uuid::Uuid,
    pub local_heavy_work: citadel_runtime::IoBudget,
    pub image_cache: Arc<citadel_adapters::connectors::registries::digest_cache::ImageDigestCache>,
    pub pool: PgPool,
    pub docker: DockerClient,
    pub agent: Option<AgentClient>,
    pub platform_targets:
        Arc<citadel_adapters::connectors::routing::platforms::registry::PlatformRuntimeRegistry>,
    pub build_pool_targets:
        Arc<citadel_adapters::connectors::routing::build_pools::BuildPoolRuntimeRegistry>,
    pub edge_registry: citadel_adapters::connectors::edge::EdgeRegistry,
    pub cancellation: CancellationToken,
    pub dynamic_tasks: citadel_runtime::DynamicTasks,
    pub realtime_hub: Option<RealtimeHub>,
    pub container_runtime:
        citadel_adapters::connectors::routing::containers::ContainerRuntimeRouter,
}

pub struct ServerComponents {
    pub workflows: Arc<citadel_workflows::WorkflowService>,
    pub restart: crate::restart::RestartControl,
    pub admission: citadel_runtime::admission::AdmissionGate,
    pub database_health: Arc<dyn citadel_runtime::database_health::DatabaseHealth>,
    pub git_repositories: Arc<dyn citadel_git::GitRepositoryPersistence>,
    pub backup_coverage: Arc<citadel_server::api::resources::backups::coverage::BackupCoverageService>,
    pub edge_service: citadel_contracts::citadel::edge::v1::edge_agent_service_server::EdgeAgentServiceServer<citadel_adapters::connectors::edge::EdgeIntake>,
    pub updates: citadel_updates::ReleaseCheckService,
    pub agent_updates: citadel_updates::AgentUpdateService,
    pub update_installation: Option<citadel_updates::UpdateInstallService>,
    pub docker: DockerClient,
    pub pool: PgPool,
    pub cancellation: CancellationToken,
    pub dynamic_tasks: citadel_runtime::DynamicTasks,
    pub readiness: Arc<Readiness>,
    pub metrics: Arc<Metrics>,
    pub realtime_hub: Option<RealtimeHub>,
    pub identity: Arc<IdentityService>,
    pub instance: Arc<citadel_instance::InstanceService>,
    pub jobs: citadel_runtime::jobs::JobCatalog,
    pub licenses: Arc<LicenseService>,
    pub entitlements: Arc<PostgresLicenseEntitlementService>,
    pub mfa: Arc<MfaService>,
    pub oidc: Arc<OidcService>,
    pub service_accounts: Arc<ServiceAccountService>,
    pub profiles: Arc<ProfileService>,
    pub activities: Arc<ActivityService>,
    pub secrets: Arc<SecretService>,
    pub dashboards: Arc<dyn citadel_dashboards::DashboardRepository>,
    pub tags: Arc<dyn citadel_tags::TagRepository>,
    pub registries: Arc<dyn citadel_registries::RegistryRepository>,
    pub registry_connections: Arc<dyn citadel_registries::RegistryConnectionChecker>,
    pub credentials: Arc<citadel_credentials::CredentialService>,
    pub git_execution: Arc<GitRepositoryExecutionService>,
    pub agent_setup: Arc<citadel_server::api::resources::platforms::views::AgentSetupView>,
    pub agent_setup_context: platforms_http::AgentSetupContext,
    pub edge_context: citadel_server::api::resources::platforms::edge::EdgeHttpContext,
    pub edge_registry: citadel_adapters::connectors::edge::EdgeRegistry,
    pub alert_store: Arc<PostgresAlertRepository>,
    pub alert_delivery: Arc<dyn citadel_alerts::AlertDelivery>,
    pub scripts: Arc<ScriptService>,
    pub backups: Arc<BackupService>,
    pub copies: Arc<citadel_resource_copies::CopyService>,
    pub users: Arc<UserReadService>,
    pub user_mutations: Arc<citadel_identity::UserMutationService>,
    pub teams: Arc<TeamReadService>,
    pub team_mutations: Arc<TeamMutationService>,
    pub roles: Arc<RoleReadService>,
    pub role_mutations: Arc<RoleMutationService>,
    pub builds: Arc<BuildService>,
    pub deployments: Arc<DeploymentService>,
    pub swarm_services: Arc<SwarmServiceService>,
    pub stacks: Arc<StackService>,
    pub platform_state: platforms_http::PlatformsHttpState,
    pub realtime: Option<RealtimeService>,
    pub license_realtime_service: Option<license_realtime::LicenseRealtimeService>,
    pub search:
        Arc<citadel_adapters::persistence::postgres::discovery::search::PostgresGlobalSearchStore>,
    pub actors:
        Arc<citadel_adapters::persistence::postgres::identity::actors::repository::PostgresActorRepository>,
    pub lookup:
        Arc<citadel_adapters::persistence::postgres::discovery::lookup::PostgresLookupStore>,
    pub audit: Arc<PostgresActivityStore>,
}

impl ServerComponents {
    /// Build shared services and the single-owner inputs for background jobs.
    /// The database schema must have been migrated first.
    pub async fn build(
        config: &Config,
    ) -> Result<(Self, background::BackgroundServices), Box<dyn std::error::Error>> {
        let pool = connect_database(config).await?;
        let database_health = Arc::new(postgres_runtime::PostgresDatabaseHealth(pool.clone()));
        let docker = DockerClient::with_host_root(
            &config.docker_socket,
            config.docker_request_timeout,
            &config.execution.paths.host_root,
        )?;
        let cancellation = CancellationToken::new();
        let admission = citadel_runtime::admission::AdmissionGate::default();
        let readiness = Arc::new(Readiness::default());
        let dynamic_tasks = citadel_runtime::DynamicTasks::new(cancellation.clone());
        let docker = docker.with_terminal_tasks(dynamic_tasks.clone());
        let metrics = Arc::new(Metrics::default().with_dynamic_tasks(dynamic_tasks.clone()));
        let realtime_hub = config
            .realtime
            .as_ref()
            .map(|settings| RealtimeHub::new(settings.queue_capacity, Arc::clone(&metrics)));
        let licensing::LicensingComponents {
            licenses,
            entitlements,
            license_transition_monitor,
            license_realtime_hub,
        } = licensing::build(&pool, &realtime_hub);
        let schedule_access =
            citadel_adapters::persistence::postgres::backups::scheduling::BackupScheduleAccess::new(
                entitlements.clone(),
            );
        let (instance, jobs) =
            instance::build(config, &pool, realtime_hub.clone(), schedule_access.clone());
        let restart = crate::restart::RestartControl::new(instance.restart().cloned());
        let identity::IdentityComponents {
            identity,
            mfa,
            oidc,
            service_accounts,
            profiles,
            users,
            user_mutations,
            teams,
            team_mutations,
            roles,
            role_mutations,
            secret_protector,
            last_used_worker,
        } = identity::build(config, &pool, &entitlements).await?;
        let git_repositories: Arc<dyn citadel_git::GitRepositoryPersistence> = Arc::new(
            PostgresGitRepositoryPersistence::new(pool.clone())
                .with_protector(secret_protector.clone()),
        );
        let catalog::CatalogComponents {
            activities,
            dashboards,
            tags,
            registries,
            registry_connections,
            secrets,
            secret_values,
            credentials,
            git_execution,
            search,
            actors,
            lookup,
            audit,
        } = catalog::build(
            config,
            &pool,
            &secret_protector,
            &realtime_hub,
            &dynamic_tasks,
            schedule_access.clone(),
        )?;
        let connectors::ConnectorComponents {
            agent,
            agent_setup,
            agent_setup_context,
            edge_context,
            edge_registry,
            edge_service,
            runtime_targets,
            build_pool_targets,
            container_runtime,
        } = connectors::build(config, &pool, &docker).await?;
        let runtime = RuntimeContext {
            secret_protector: secret_protector.clone(),
            credentials: credentials.clone(),
            registry_browser: registry_connections.clone(),
            secret_values,
            local_execution_authority: uuid::Uuid::now_v7(),
            local_heavy_work: citadel_runtime::IoBudget::new(
                2.try_into().expect("positive capacity"),
                citadel_runtime::runtime_metrics::RuntimeWork::LocalHeavyWork,
            ),
            image_cache: Arc::new(Default::default()),
            pool: pool.clone(),
            docker: docker.clone(),
            agent: agent.clone(),
            build_pool_targets: build_pool_targets.clone(),
            platform_targets: runtime_targets.clone(),
            edge_registry: edge_registry.clone(),
            cancellation: cancellation.clone(),
            dynamic_tasks: dynamic_tasks.clone(),
            realtime_hub: realtime_hub.clone(),
            container_runtime,
        };
        let alerts::AlertComponents {
            alert_store,
            alert_delivery,
            alert_deliveries,
        } = alerts::build(config, &runtime, &entitlements);
        let scripts = scripts::build(config, &runtime, &identity, &entitlements, &alert_store)?;
        let backups = backups::build(
            config,
            &runtime,
            &identity,
            agent_setup_context.signer.clone(),
            secret_protector.key_id(),
            &git_execution,
            &entitlements,
        )?;
        let copy_hub = realtime_hub.clone();
        let copies = Arc::new(citadel_resource_copies::CopyService::new(
            Arc::new(citadel_adapters::persistence::postgres::resource_copies::PostgresCopyRepository::new(pool.clone())),
            Arc::new(citadel_adapters::connectors::routing::resource_copies::CopyStorageRuntime { image: config.execution.restic_image.clone(), runtime: Arc::new(runtime.container_runtime.runtime_router()) }),
            backups.clone(),
            Arc::new(move |kind,id| { if let Some(hub)=&copy_hub { hub.publish_resource_change(kind.as_str(),id,"created"); } }),
        ));
        let builds = builds::build(
            config,
            &runtime,
            &git_execution,
            &entitlements,
            &alert_store,
        )?;
        let workloads::WorkloadComponents {
            swarm_store,
            stack_store,
            deployment_store,
            deployments,
            swarm_services,
            stacks,
            image_scanner,
        } = workloads::build(
            config,
            &runtime,
            &secret_protector,
            &git_execution,
            &entitlements,
            &alert_store,
        )?;
        let platforms::PlatformComponents {
            mut platform_state,
            platform_reads,
            volume_content,
        } = platforms::build(config, &runtime, &identity, &registries, schedule_access);
        let backup_coverage = Arc::new(
            citadel_server::api::resources::backups::coverage::BackupCoverageService {
                backups: backups.clone(),
                identity: identity.clone(),
                volume_coverage: platform_state.volume_coverage.clone(),
            },
        );
        platform_state.backup_coverage = Some(backup_coverage.clone());
        let workflow_store = Arc::new(
            citadel_adapters::persistence::postgres::workflows::PostgresWorkflows(pool.clone()),
        );
        let realtime = config.realtime.as_ref().map(|realtime_config| {
            RealtimeService::with_hub(
                realtime_config,
                Arc::new(IdentityRealtimeReader::new(
                    Arc::clone(&identity),
                    Arc::clone(&platform_reads),
                )),
                Arc::clone(&metrics),
                cancellation.clone(),
                realtime_hub
                    .clone()
                    .expect("configured realtime has a bounded hub"),
            )
            .with_groups(Arc::new(
                citadel_server::realtime_groups::ApplicationGroupReader {
                    snapshot_limit: realtime_config.snapshot_limit,
                    snapshot_timeout: realtime_config.subscribe_timeout,
                    instance: Some(instance.clone()),
                    admission: admission.clone(),
                    image_store: platform_state.image_store.clone(),
                    image_updates: platform_state.image_updates.clone(),
                    credentials: credentials.clone(),
                    bindings: secrets.store().clone(),
                    registries: platform_state.registries.clone(),
                    copy_eligibility: Some(copies.clone()),
                    backup_coverage: Some(backup_coverage.clone()),
                    git_repositories: git_repositories.clone(),
                    identity: Arc::clone(&identity),
                    platforms: Arc::clone(&platform_reads),
                    deployments: deployment_store.clone(),
                    stacks: stack_store.clone(),
                    services: swarm_store.clone(),
                    scripts: Arc::clone(scripts.store()),
                    workflows: workflow_store.clone(),
                    builds: Arc::clone(builds.store()),
                    backups: Arc::clone(backups.store()),
                    dashboards: dashboards.clone(),
                    activities: Arc::clone(&activities),
                    alerts: alert_store.clone(),
                    runtime: platform_state.runtime.clone(),
                    statistics: platform_state.statistics.clone(),
                    realtime: platform_state.realtime.clone(),
                },
            ))
        });
        let license_realtime_service = realtime.is_none().then(|| {
            license_realtime::LicenseRealtimeService::new(
                Arc::clone(&identity),
                license_realtime_hub.clone(),
                cancellation.clone(),
            )
        });

        #[cfg(target_os = "linux")]
        let installation = updates::build_installation(
            config,
            &pool,
            realtime_hub.clone(),
            admission.clone(),
            dynamic_tasks.clone(),
        )?;
        #[cfg(not(target_os = "linux"))]
        let installation: Option<(
            citadel_updates::UpdateInstallService,
            tokio::sync::mpsc::Receiver<citadel_updates::UpdateInstallCommand>,
        )> = None;
        let update_installation = installation.as_ref().map(|(service, _)| service.clone());
        let agent_updates =
            updates::build_agents(config, &runtime, &platform_state, entitlements.clone())?;
        let checker = updates::build(&pool, realtime_hub.clone())?;
        let agent_updates = agent_updates.with_core(checker.clone(), update_installation.clone());
        let checker = checker.with_agents(agent_updates.clone());
        let workflows = Arc::new(citadel_workflows::WorkflowService {
            containers: platform_state.containers.clone(),
            git: git_execution.clone(),
            builds: builds.clone(),
            notifier: Arc::new(
                citadel_server::realtime::notifiers::WorkflowsRealtimeNotifier::new(
                    realtime_hub.clone(),
                ),
            ),
            entitlements: entitlements.clone(),
            scripts: scripts.clone(),
            deployments: deployments.clone(),
            store: workflow_store,
            identity: identity.clone(),
            backups: backups.clone(),
            stacks: stacks.clone(),
            alerts: alert_store.clone(),
        });
        let background_services = background::BackgroundServices {
            docker: docker.clone(),
            agent,
            volume_content,
            runtime_targets,
            build_pool_targets,
            image_scanner,
            alert_deliveries,
            last_used_worker,
            update_installation: installation,
            license_transition_monitor,
            license_realtime_hub,
        };
        Ok((
            Self {
                workflows,
                admission,
                database_health,
                git_repositories,
                backup_coverage,
                edge_service,
                instance,
                jobs,
                restart,
                updates: checker,
                agent_updates,
                update_installation,
                docker,
                pool,
                cancellation,
                dynamic_tasks,
                readiness,
                metrics,
                realtime_hub,
                identity,
                licenses,
                entitlements,
                mfa,
                oidc,
                service_accounts,
                profiles,
                activities,
                secrets,
                dashboards,
                tags,
                registries,
                registry_connections,
                credentials,
                git_execution,
                agent_setup,
                agent_setup_context,
                edge_context,
                edge_registry,
                alert_store,
                alert_delivery,
                scripts,
                backups,
                copies,
                users,
                user_mutations,
                teams,
                team_mutations,
                roles,
                role_mutations,
                builds,
                deployments,
                swarm_services,
                stacks,
                platform_state,
                realtime,
                license_realtime_service,
                search,
                actors,
                lookup,
                audit,
            },
            background_services,
        ))
    }
}

pub async fn connect_database(config: &Config) -> Result<PgPool, sqlx::Error> {
    postgres_runtime::connect_pool(
        &config.database_url,
        config.database_max_connections,
        config.docker_request_timeout,
    )
    .await
}
