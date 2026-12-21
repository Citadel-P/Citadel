//! Connectors service construction.
use citadel_adapters::connectors::agent::client::AgentClient;
use citadel_adapters::connectors::agent::client::AgentRequestSigner;
use citadel_docker::client::DockerClient;
use citadel_server::{api::routes::platforms as platforms_http, config::Config};
use sqlx::PgPool;
use std::sync::Arc;
pub(super) struct ConnectorComponents {
    pub edge_service:
        citadel_contracts::citadel::edge::v1::edge_agent_service_server::EdgeAgentServiceServer<
            citadel_adapters::connectors::edge::EdgeIntake,
        >,
    pub agent: Option<AgentClient>,
    pub build_pool_targets:
        Arc<citadel_adapters::connectors::routing::build_pools::BuildPoolRuntimeRegistry>,
    pub agent_setup: Arc<citadel_server::api::resources::platforms::views::AgentSetupView>,
    pub agent_setup_context: platforms_http::AgentSetupContext,
    pub edge_context: citadel_server::api::resources::platforms::edge::EdgeHttpContext,
    pub edge_registry: citadel_adapters::connectors::edge::EdgeRegistry,
    pub runtime_targets:
        Arc<citadel_adapters::connectors::routing::platforms::registry::PlatformRuntimeRegistry>,
    pub container_runtime:
        citadel_adapters::connectors::routing::containers::ContainerRuntimeRouter,
}

pub(super) async fn build(
    config: &Config,
    pool: &PgPool,
    docker: &DockerClient,
) -> Result<ConnectorComponents, Box<dyn std::error::Error>> {
    let data_root = &config.execution.paths.data_root;
    let agent_signer = if let Some(agent) = &config.agent {
        AgentRequestSigner::from_file(&agent.private_key_path)?
    } else {
        AgentRequestSigner::load_or_create(&data_root.join("agent/signing-key"))?
    };
    let agent_signer = agent_signer
        .with_policy_store(
            Arc::new(
                citadel_adapters::persistence::postgres::platforms::direct::PostgresDirectPolicies(
                    pool.clone(),
                ),
            ),
            config.direct_enrollments_file.as_deref(),
        )
        .await?;
    let agent_image = config.execution.edge_agent.image.clone();
    let agent_setup = Arc::new(
        citadel_server::api::resources::platforms::views::AgentSetupView::new(
            agent_signer.public_key_base64(),
            agent_image.clone(),
            !config.execution.edge_agent.allow_insecure,
        ),
    );
    let agent_address = config.agent.as_ref().map(|a| a.address.as_str()).unwrap_or(
        if config.execution.edge_agent.allow_insecure {
            "http://localhost"
        } else {
            "https://localhost"
        },
    );
    let agent = Some(
        AgentClient::lazy(
            agent_address,
            agent_signer.clone(),
            config
                .agent
                .as_ref()
                .map_or(config.docker_request_timeout, |a| a.operation_timeout),
            config.execution.edge_agent.allow_insecure,
        )?
        .with_ca_certificate(config.execution.edge_agent.ca_certificate.clone())?,
    );
    let runtime_targets =
        citadel_adapters::connectors::routing::platforms::registry::PlatformRuntimeRegistry::new(
            pool.clone(),
            agent.clone(),
        );
    let build_pool_targets =
        citadel_adapters::connectors::routing::build_pools::BuildPoolRuntimeRegistry::new(
            pool.clone(),
            agent.clone(),
        );
    let edge_registry = citadel_adapters::connectors::edge::EdgeRegistry::default();
    let edge_service = citadel_contracts::citadel::edge::v1::edge_agent_service_server::EdgeAgentServiceServer::new(
        citadel_adapters::connectors::edge::EdgeIntake::new(
            citadel_adapters::persistence::postgres::platforms::edge::store::PostgresEdgeStore::new(pool.clone()),
            edge_registry.clone(),
        ),
    ).max_decoding_message_size(citadel_adapters::connectors::edge::MAX_PAYLOAD + 4096)
        .max_encoding_message_size(citadel_adapters::connectors::edge::MAX_PAYLOAD + 4096);
    let container_runtime =
        citadel_adapters::connectors::routing::containers::ContainerRuntimeRouter::new(
            pool.clone(),
            docker.clone(),
            agent.clone(),
            edge_registry.clone(),
        )
        .with_agent_resolver(runtime_targets.clone());
    let agent_setup_context = platforms_http::AgentSetupContext {
        signer: Arc::new(agent_signer),
        image: agent_image.clone(),
        requires_tls: !config.execution.edge_agent.allow_insecure,
    };
    let edge_context = citadel_server::api::resources::platforms::edge::EdgeHttpContext {
        node_agent_policy: config.execution.edge_agent.setup_policy.clone(),
        node_agent_ca_bundle: config.execution.edge_agent.node_agent_ca_bundle.clone(),
        store: std::sync::Arc::new(
            citadel_adapters::persistence::postgres::platforms::edge::store::PostgresEdgeStore::new(
                pool.clone(),
            ),
        ),
        registry: std::sync::Arc::new(edge_registry.clone()),
        core_url: config
            .transport
            .edge_agent_public_url
            .to_string()
            .trim_end_matches('/')
            .to_owned(),
        agent_image,
    };
    Ok(ConnectorComponents {
        edge_service,
        agent,
        agent_setup,
        agent_setup_context,
        edge_context,
        edge_registry,
        runtime_targets,
        build_pool_targets,
        container_runtime,
    })
}
