//! Builds service construction.
use super::RuntimeContext;
use citadel_adapters::{
    external::builds::executor::{
        AgentDockerBuildExecutor, LocalDockerBuildExecutor, PlatformBuildExecutor,
    },
    persistence::postgres::{
        alerts::PostgresAlertRepository,
        builds::{
            PostgresBuildRepository,
            credentials::{PostgresBuildRegistryCredentialResolver, PostgresBuildSecretResolver},
        },
        licensing::store::PostgresLicenseEntitlementService,
    },
};
use citadel_builds::BuildService;
use citadel_git::GitRepositoryExecutionService;
use citadel_server::config::Config;
use std::sync::Arc;

pub(super) fn build(
    config: &Config,
    runtime: &RuntimeContext,
    git_execution: &Arc<GitRepositoryExecutionService>,
    entitlements: &Arc<PostgresLicenseEntitlementService>,
    alert_store: &Arc<PostgresAlertRepository>,
) -> Result<Arc<BuildService>, Box<dyn std::error::Error>> {
    let RuntimeContext {
        pool,
        agent,
        edge_registry,
        cancellation,
        dynamic_tasks,
        realtime_hub,
        ..
    } = runtime;
    let data_root = &config.execution.paths.data_root;
    let build_secrets = Arc::new(PostgresBuildSecretResolver::with_resolver(
        runtime.secret_values.clone(),
    ));
    let build_registries = Arc::new(
        PostgresBuildRegistryCredentialResolver::new(pool.clone())
            .with_credentials(runtime.credentials.clone()),
    );
    let build_store = Arc::new(
        PostgresBuildRepository::new(pool.clone()).with_protector(runtime.secret_protector.clone()),
    );
    let local_builds = Arc::new(
        LocalDockerBuildExecutor::new(
            git_execution.clone(),
            runtime.docker.endpoint().clone(),
            config.execution.tools.docker.clone(),
            build_secrets.clone(),
            build_registries.clone(),
            4 * 1024 * 1024,
            pool.clone(),
        )
        .with_local_budget(runtime.local_heavy_work.clone())
        .with_local_authority(runtime.local_execution_authority),
    );
    let agent_builds = agent.clone().map(|client| {
        AgentDockerBuildExecutor::new(
            data_root.join("git-repositories"),
            client,
            build_secrets.clone(),
            build_registries.clone(),
            4 * 1024 * 1024,
            build_store.clone(),
        )
    });
    let builds = Arc::new(
        BuildService::new(
            Arc::new(citadel_server::tasks::builds::TrackedBuildTasks::new(
                dynamic_tasks.clone(),
            )),
            cancellation.clone(),
            build_store.clone(),
            Arc::new(
                PlatformBuildExecutor::new(
                    pool.clone(),
                    local_builds,
                    agent_builds,
                    runtime.platform_targets.clone(),
                    runtime.build_pool_targets.clone(),
                )
                .with_git_source(git_execution.clone())
                .with_edge(AgentDockerBuildExecutor::new_edge(
                    data_root.join("git-repositories"),
                    edge_registry.clone(),
                    build_secrets,
                    build_registries,
                    4 * 1024 * 1024,
                    build_store.clone(),
                )),
            ),
            chrono::Duration::minutes(10),
        )
        .with_preparation_slots(config.build_preparation_slots)
        .with_cleanup(
            build_store.clone(),
            Arc::new(
                citadel_adapters::connectors::agent::build_cleanup::AgentBuildCleanupChecker {
                    local: Some((runtime.docker.clone(), runtime.local_execution_authority)),
                    pool: pool.clone(),
                    platforms: runtime.platform_targets.clone(),
                    pools: runtime.build_pool_targets.clone(),
                    edge: edge_registry.clone(),
                },
            ),
        )
        .with_alerts(alert_store.clone())
        .with_change_notifier(citadel_server::realtime::build_change_callback(
            realtime_hub.clone(),
        ))
        .with_entitlements(entitlements.clone())
        .with_pool_change_notifier(citadel_server::realtime::owner_change_callback(
            realtime_hub.clone(),
            "BuildAgentPool",
        ))
        .with_pool_checker(Arc::new(
            citadel_adapters::connectors::agent::build_pool_checker::AgentBuildPoolChecker {
                admission: build_store.clone(),
                direct: runtime.build_pool_targets.clone(),
                edge: edge_registry.clone(),
            },
        ))
        .with_log_notifier(citadel_server::realtime::build_log_callback(
            realtime_hub.clone(),
        )),
    );
    Ok(builds)
}
