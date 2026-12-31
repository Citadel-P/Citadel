//! Catalog service construction.
use citadel_activities::ActivityService;
use citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore;
use citadel_adapters::persistence::postgres::bindings::PostgresBindingRepository;
use citadel_adapters::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;
use citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository;
use citadel_adapters::persistence::postgres::git::repositories::PostgresGitRepositoryExecutionPersistence;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_bindings::SecretService;
use citadel_git::{GitCli, GitRepositoryExecutionService};
use citadel_server::config::Config;
use citadel_server::realtime::RealtimeHub;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
pub(super) struct CatalogComponents {
    pub activities: Arc<ActivityService>,
    pub dashboards: Arc<dyn citadel_dashboards::DashboardRepository>,
    pub tags: Arc<dyn citadel_tags::TagRepository>,
    pub registries: Arc<dyn citadel_registries::RegistryRepository>,
    pub registry_connections: Arc<citadel_adapters::connectors::registries::browser::RegistryBrowser>,
    pub secrets: Arc<SecretService>,
    pub secret_values: PostgresSecretValueResolver,
    pub credentials: Arc<citadel_credentials::CredentialService>,
    pub git_execution: Arc<GitRepositoryExecutionService>,
    pub search: Arc<citadel_adapters::persistence::postgres::discovery::search::PostgresGlobalSearchStore>,
    pub actors: Arc<citadel_adapters::persistence::postgres::identity::actors::repository::PostgresActorRepository>,
    pub lookup: Arc<citadel_adapters::persistence::postgres::discovery::lookup::PostgresLookupStore>,
    pub audit: Arc<PostgresActivityStore>,
}

pub(super) fn build(
    config: &Config,
    pool: &PgPool,
    secret_protector: &Arc<AesGcmSecretProtector>,
    realtime_hub: &Option<RealtimeHub>,
    tasks: &citadel_runtime::DynamicTasks,
    schedules: citadel_adapters::persistence::postgres::backups::scheduling::BackupScheduleAccess,
) -> Result<CatalogComponents, Box<dyn std::error::Error>> {
    let activities = Arc::new(ActivityService::new(Arc::new(PostgresActivityStore::new(
        pool.clone(),
    ))));
    let tags: Arc<dyn citadel_tags::TagRepository> = Arc::new(
        citadel_adapters::persistence::postgres::tags::PostgresTagRepository::new(pool.clone()),
    );
    let registries: Arc<dyn citadel_registries::RegistryRepository> = Arc::new(
        citadel_adapters::persistence::postgres::registries::PostgresRegistryRepository::new(
            pool.clone(),
        ),
    );
    let binding_store = Arc::new(PostgresBindingRepository::new(pool.clone()));
    let secret_values = PostgresSecretValueResolver::with_readers(
        pool.clone(),
        secret_protector.clone(),
        citadel_adapters::connectors::secret_readers()?,
    );
    let secrets = Arc::new(
        SecretService::new(binding_store, secret_protector.clone())
            .with_secret_provider_tester(Arc::new(secret_values.clone())),
    );
    let credentials = Arc::new(citadel_credentials::CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        secret_protector.clone(),
    ));
    let data_root = &config.execution.paths.data_root;
    let git_execution = Arc::new(
        GitRepositoryExecutionService::new(
            Arc::new(
                PostgresGitRepositoryExecutionPersistence::new(pool.clone())
                    .with_protector(secret_protector.clone()),
            ),
            Arc::clone(&credentials),
            Arc::new(
                GitCli::new(
                    std::sync::Arc::new(citadel_processes::SystemProcess),
                    std::sync::Arc::new(
                        citadel_adapters::filesystem::git_workspace::LocalGitWorkspace::new(
                            tasks.clone(),
                        ),
                    ),
                    Duration::from_secs(120),
                )
                .with_known_hosts(config.execution.git_known_hosts.clone()),
            ),
            data_root.join("git-repositories"),
            Duration::from_secs(10 * 60),
        )
        .with_change_notifier(citadel_server::realtime::owner_change_callback(
            realtime_hub.clone(),
            "GitRepository",
        )),
    );
    let search = Arc::new(
        citadel_adapters::persistence::postgres::discovery::search::PostgresGlobalSearchStore::new(
            pool.clone(),
        ),
    );
    let actors = Arc::new(citadel_adapters::persistence::postgres::identity::actors::repository::PostgresActorRepository::new(
        pool.clone(),
    ));
    let lookup = Arc::new(
        citadel_adapters::persistence::postgres::discovery::lookup::PostgresLookupStore::new(
            pool.clone(),
        ),
    );
    let audit = Arc::new(PostgresActivityStore::new(pool.clone()));
    Ok(CatalogComponents {
        activities,
        dashboards: Arc::new(
            citadel_adapters::persistence::postgres::dashboards::PostgresDashboardRepository::new(
                pool.clone(),
            )
            .with_schedule_access(schedules),
        ),
        tags,
        registries,
        registry_connections: Arc::new(
            citadel_adapters::connectors::registries::browser::RegistryBrowser::new()?
                .with_credentials(credentials.clone()),
        ),
        secrets,
        secret_values,
        credentials,
        git_execution,
        search,
        actors,
        lookup,
        audit,
    })
}

pub(super) fn operation_logs(
    pool: &PgPool,
    hub: &Option<RealtimeHub>,
) -> citadel_activities::operation_logs::OperationLogs {
    let realtime = hub.clone();
    citadel_activities::operation_logs::OperationLogs::new(
        Arc::new(PostgresActivityStore::new(pool.clone())),
        move |id| {
            if let Some(hub) = &realtime {
                hub.publish_operation_logs(id);
            }
        },
    )
}
