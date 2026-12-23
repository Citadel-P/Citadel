//! Backups service construction.
use super::RuntimeContext;
use citadel_adapters::external::backups::restic::DockerResticBackupExecutor;
use citadel_adapters::external::backups::system_recovery::{
    PgDumpSystemBackupBuilder, RecoveryAssets,
};
use citadel_adapters::persistence::postgres::backups::PostgresBackupPersistence;
use citadel_adapters::persistence::postgres::backups::secrets::PostgresBackupSecretResolver;
use citadel_adapters::persistence::postgres::backups::source_planner::PostgresBackupSourcePlanner;
use citadel_adapters::persistence::postgres::licensing::store::PostgresLicenseEntitlementService;
use citadel_adapters::security::identity::backup_authorization::IdentityBackupRunAuthorizer;
use citadel_backups::BackupService;
use citadel_git::GitRepositoryExecutionService;
use citadel_identity::IdentityService;
use citadel_server::config::Config;
use std::sync::Arc;

pub(super) fn build(
    config: &Config,
    runtime: &RuntimeContext,
    identity: &Arc<IdentityService>,
    agent_signer: Arc<dyn citadel_platforms::management::AgentSigningPort>,
    field_key_id: &str,
    git_execution: &Arc<GitRepositoryExecutionService>,
    entitlements: &Arc<PostgresLicenseEntitlementService>,
) -> Result<Arc<BackupService>, Box<dyn std::error::Error>> {
    let RuntimeContext {
        pool,
        platform_targets,
        edge_registry,
        realtime_hub,
        container_runtime,
        ..
    } = runtime;
    let options = &config.execution.backups;
    let backups = Arc::new(
        BackupService::new(
            Arc::new(
                PostgresBackupPersistence::new(pool.clone()).with_schedule_access(citadel_adapters::persistence::postgres::backups::scheduling::BackupScheduleAccess::new(entitlements.clone()))
                    .with_protector(runtime.secret_protector.clone())
                    .with_lease_options(
                        options.repository_lease_seconds,
                        options.source_lease_seconds,
                    ),
            ),
            Arc::new(
                DockerResticBackupExecutor::new(
                    runtime.dynamic_tasks.clone(),
                    config.execution.tools.docker.clone(),
                    config.execution.restic_image.clone(),
                    Arc::new(PostgresBackupSecretResolver::with_resolver(
                        runtime.secret_values.clone(),
                    )),
                    options.maximum_log_bytes,
                    pool.clone(),
                )
                .with_local_budget(runtime.local_heavy_work.clone())
                .with_local_authority(runtime.local_execution_authority)
                .with_restic(config.execution.tools.restic.clone())
                .with_settings(options.settings.clone())
                .with_agent_resolver(platform_targets.clone())
                .with_edge(edge_registry.clone()),
            ),
            Arc::new(
                PostgresBackupSourcePlanner::new(pool.clone())
                    .with_runtime(container_runtime.clone())
                    .with_git_execution(Arc::clone(git_execution))
                    .with_system_builder(Arc::new(
                        PgDumpSystemBackupBuilder::new(
                            pool.clone(),
                            config.database_url.clone(),
                            config.execution.tools.pg_dump.clone(),
                            config.execution.tools.pg_restore.clone(),
                            options.settings.working_directory.join("citadel-system"),
                            options.maximum_log_bytes,
                            env!("CITADEL_BUILD_VERSION").to_owned(),
                        )
                        .with_local_budget(runtime.local_heavy_work.clone())
                        .with_recovery_assets(RecoveryAssets::for_core(
                            field_key_id,
                            options.core_data_path.clone(),
                            (!config.identity.jwt_key_is_external)
                                .then(|| config.identity.jwt_key.expose()),
                            (!config.identity.encryption_key_is_external)
                                .then(|| config.identity.secret_encryption_key.expose()),
                            config.agent.is_none().then_some(agent_signer),
                        )),
                    )),
            ),
            chrono::Duration::minutes(10),
            Arc::new(IdentityBackupRunAuthorizer::new(Arc::clone(identity))),
        )
        .with_tracking_slots(config.backup_workers.tracking_slots)
        .with_repository_operation_lease(chrono::Duration::seconds(
            options.settings.default_timeout.as_secs() as i64 * 2
                + i64::from(options.repository_lease_seconds),
        ))
        .with_entitlements(entitlements.clone())
        .with_scheduling_enabled(config.backup_workers.enabled)
        .with_repository_change_notifier(citadel_server::realtime::backup_repository_callback(
            realtime_hub.clone(),
        ))
        .with_change_notifier(citadel_server::realtime::backup_change_callback(
            realtime_hub.clone(),
        )),
    );
    Ok(backups)
}
