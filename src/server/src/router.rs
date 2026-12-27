//! Compose feature routes and middleware for the HTTP and edge gRPC listeners.
use crate::composition::ServerComponents;
use axum::{Router, middleware};
use citadel_server::{
    api::routes::{
        activities as activities_http, alerts, authentication as identity_http, bindings,
        deployments, git_repositories as git_catalog, licensing as license_http, oidc as oidc_http,
        platforms as platforms_http, profile as profile_http, registries, roles as roles_http,
        scripts, service_accounts as service_accounts_http, stacks as stacks_http,
        swarm_services as swarm_services_http, tags, teams as teams_http, users as users_http,
        webhooks as webhooks_http,
    },
    application_info_http,
    config::Config,
    transport,
};
use std::sync::Arc;
#[cfg(panic = "unwind")]
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::trace::TraceLayer;

pub struct Routers {
    pub http: Router,
    pub edge: Router,
}

/// Preserve host/proxy validation, TLS policy, request limits and headers while
/// exposing no application services or static frontend during blocked startup.
pub fn maintenance_router(config: &Config) -> Result<Routers, Box<dyn std::error::Error>> {
    let readiness = Arc::new(citadel_server::Readiness::default());
    let mut transport_config = config.transport.clone();
    transport_config.static_root = None;
    Ok(Routers {
        http: transport::secure_router(
            citadel_server::diagnostics_http::maintenance_router(),
            &transport_config,
            readiness.clone(),
        )?,
        edge: transport::secure_router_with_grpc(
            Router::new(),
            &transport_config,
            readiness,
            None,
        )?,
    })
}

pub fn router(
    state: ServerComponents,
    config: &Config,
) -> Result<Routers, Box<dyn std::error::Error>> {
    let ServerComponents {
        admission,
        docker,
        updates,
        update_installation,
        agent_updates,
        database_health,
        git_repositories,
        backup_coverage,
        edge_service,
        cancellation,
        readiness,
        metrics,
        realtime_hub,
        identity,
        instance,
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
        ..
    } = state;
    let docker_loopback = transport::DockerLoopback::new(config, docker.clone());
    let app = citadel_server::diagnostics_http::router(
        citadel_server::diagnostics_http::DiagnosticsHttpState {
            readiness: Arc::clone(&readiness),
            metrics,
            database: database_health,
            docker,
        },
    )
    .merge(identity_http::router(identity_http::IdentityHttpState {
        identity: Arc::clone(&identity),
        mfa,
        readiness: Arc::clone(&readiness),
        secure_cookies: config.transport.mode != citadel_server::config::TransportMode::Disabled,
    }))
    .merge(oidc_http::router(oidc_http::OidcHttpState {
        oidc,
        public_url: config.transport.public_url.clone(),
        allowed_return_origins: config.transport.cors_origins.clone(),
        secure_cookies: config.transport.mode != citadel_server::config::TransportMode::Disabled,
    }))
    .merge(citadel_server::api::routes::updates::router(
        citadel_server::api::routes::updates::UpdateHttpState {
            instance: instance.clone(),
            licenses: licenses.clone(),
            checker: updates.clone(),
            installer: update_installation.clone(),
            registration_deferred: config.update_state_directory.is_none()
                && !config
                    .update_registration_ready
                    .load(std::sync::atomic::Ordering::Acquire),
            agents: Some(agent_updates),
        },
    ))
    .merge(citadel_server::api::routes::instance::router(
        citadel_server::api::routes::instance::InstanceHttpState {
            instance,
            security: citadel_server::api::resources::instance::views::InstanceSecurityConfig {
                api_https: config.transport.public_url.scheme() == "https",
                edge_https: config.transport.edge_agent_public_url.scheme() == "https",
                external_encryption_key: config.identity.encryption_key_is_external,
                external_signing_key: config.identity.jwt_key_is_external,
                custom_agent_signing_key: config.agent.is_some(),
            },
        },
    ))
    .merge(application_info_http::router(
        updates,
        update_installation,
        scripts.options(),
    ))
    .merge(citadel_server::api::routes::search::router(search))
    .merge(citadel_server::api::routes::actors::router(actors))
    .merge(license_http::router(license_http::LicenseHttpState {
        identity: Arc::clone(&identity),
        licenses,
    }))
    .merge(activities_http::router(
        activities_http::ActivitiesHttpState { activities },
    ))
    .merge(users_http::router(users_http::UsersHttpState {
        identity: Arc::clone(&identity),
        users,
        mutations: user_mutations,
    }))
    .merge(teams_http::router(teams_http::TeamsHttpState {
        identity: Arc::clone(&identity),
        teams,
        mutations: team_mutations,
    }))
    .merge(roles_http::router(roles_http::RolesHttpState {
        identity: Arc::clone(&identity),
        roles,
        mutations: role_mutations,
    }))
    .merge(service_accounts_http::router(
        service_accounts_http::ServiceAccountHttpState {
            identity: Arc::clone(&identity),
            service_accounts,
        },
    ))
    .merge(citadel_server::api::routes::credentials::router(
        citadel_server::api::routes::credentials::CredentialsHttpState {
            git: git_execution.clone(),
            registries: registries.clone(),
            checker: registry_connections.clone(),
            cancellation: cancellation.clone(),
            identity: Arc::clone(&identity),
            credentials,
            realtime: realtime_hub.clone(),
        },
    ))
    .merge(citadel_server::api::routes::git_repositories::router(
        citadel_server::api::routes::git_repositories::GitRepositoriesHttpState {
            identity: Arc::clone(&identity),
            repository: git_repositories.clone(),
            execution: Arc::clone(&git_execution),
            cancellation: cancellation.clone(),
        },
    ))
    .merge(webhooks_http::router(webhooks_http::WebhooksHttpState {
        git: Arc::clone(&git_execution),
        scripts: Arc::clone(&scripts),
        backups: Some(backups.clone()),
        builds: Some(builds.clone()),
        stacks: Some(stacks.clone()),
        services: Some(swarm_services.clone()),
        audit: Some(audit),
        alerts: Some(alert_store.clone()),
    }))
    .merge(scripts::router(scripts::ScriptHttpState {
        identity: Arc::clone(&identity),
        scripts,
    }))
    .merge(citadel_server::api::routes::builds::router(
        citadel_server::api::routes::builds::BuildsHttpState {
            identity: Arc::clone(&identity),
            builds,
        },
    ))
    .merge(citadel_server::api::routes::backups::router(
        citadel_server::api::routes::backups::BackupsHttpState {
            identity: Arc::clone(&identity),
            backups,
            cancellation: cancellation.clone(),
        },
    ))
    .merge(citadel_server::api::routes::resource_copies::router(
        citadel_server::api::routes::resource_copies::ResourceCopiesHttpState {
            copies: copies.clone(),
        },
    ))
    .merge(alerts::router(alerts::AlertsHttpState {
        identity: Arc::clone(&identity),
        store: alert_store,
        delivery: alert_delivery,
    }))
    .merge(deployments::router(deployments::DeploymentsHttpState {
        copy_eligibility: Some(copies.clone()),
        backup_coverage: Some(backup_coverage.clone()),
        identity: Arc::clone(&identity),
        deployments: Arc::clone(&deployments),
    }))
    .merge(swarm_services_http::router(
        swarm_services_http::SwarmServicesHttpState {
            copy_eligibility: Some(copies.clone()),
            backup_coverage: Some(backup_coverage.clone()),
            identity: Arc::clone(&identity),
            services: Arc::clone(&swarm_services),
        },
    ))
    .merge({
        let routes = stacks_http::router(stacks_http::StacksHttpState {
            copy_eligibility: Some(copies.clone()),
            backup_coverage: Some(backup_coverage.clone()),
            platforms: Arc::clone(&platform_state.platforms),
            identity: Arc::clone(&identity),
            stacks,
        });
        if let Some(local) = docker_loopback {
            routes.layer(axum::Extension(Arc::new(local)))
        } else {
            routes
        }
    })
    .merge(citadel_server::api::routes::dashboards::router(
        citadel_server::api::routes::dashboards::DashboardsHttpState {
            dashboards,
            entitlements: entitlements.clone(),
            identity: Arc::clone(&identity),
        },
    ))
    .merge(tags::router(tags::TagsHttpState {
        identity: Arc::clone(&identity),
        tags,
        realtime: realtime_hub.clone(),
    }))
    .merge(registries::router(registries::RegistriesHttpState {
        identity: Arc::clone(&identity),
        registries,
        registry_connections,
        realtime: realtime_hub.clone(),
    }))
    .merge(bindings::router(bindings::BindingsHttpState {
        identity: Arc::clone(&identity),
        secrets,
        realtime: realtime_hub.clone(),
    }))
    .merge(git_catalog::catalog_router(
        git_catalog::GitCatalogHttpState {
            identity: Arc::clone(&identity),
            git_repositories,
            realtime: realtime_hub.clone(),
        },
    ))
    .merge({
        platforms_http::router(platform_state.clone())
            .layer(axum::Extension(agent_setup))
            .layer(axum::Extension(agent_setup_context))
            .merge(citadel_server::api::routes::lookup::router(
                citadel_server::api::routes::lookup::LookupHttpState {
                    store: lookup,
                    entitlements: entitlements.clone(),
                    platforms: platform_state,
                },
            ))
    })
    .merge(profile_http::router(profile_http::ProfileHttpState {
        profiles,
    }));
    let mut app = if let Some(realtime) = realtime {
        app.merge(realtime.router())
    } else if let Some(license_realtime) = license_realtime_service {
        app.merge(license_realtime.router())
    } else {
        app
    };
    if let Some(hub) = realtime_hub.clone() {
        app = app.layer(axum::Extension(hub));
    }
    if config.transport.openapi_enabled {
        app = app.merge(citadel_server::openapi::serving::router(
            if config.transport.mode == citadel_server::config::TransportMode::Direct {
                "https"
            } else {
                "http"
            },
        ));
    }
    let edge_routes = tonic::service::Routes::new(edge_service)
        .into_axum_router()
        .layer(middleware::map_request(transport::edge_handshake::limit));
    app = app.layer(axum::Extension(edge_context));
    let mut edge_transport = config.transport.clone();
    edge_transport.static_root = None;
    let edge_app = transport::secure_router_with_grpc(
        Router::new(),
        &edge_transport,
        Arc::clone(&readiness),
        Some(edge_routes),
    )?;
    let app = app.layer(middleware::from_fn_with_state(
        identity,
        identity_http::authentication_middleware,
    ));
    let app = app.layer(middleware::from_fn_with_state(
        admission,
        citadel_server::api::admission::admit,
    ));
    // Release uses panic=abort. Only unwind-capable builds can render a panic;
    // production recovery relies on returned errors and supervised shutdown.
    #[cfg(panic = "unwind")]
    let app = app.layer(CatchPanicLayer::custom(transport::panic_response));
    let app = transport::secure_router(
        app.layer(
            TraceLayer::new_for_http().make_span_with(citadel_server::http_trace::request_span),
        ),
        &config.transport,
        Arc::clone(&readiness),
    )?;
    Ok(Routers {
        http: app,
        edge: edge_app,
    })
}
