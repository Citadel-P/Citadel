//! Agent hosting: validated composition, health listener and bounded shutdown.
use std::future::Future;
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::pin::Pin;
use std::time::Duration;

use axum::{Json, Router, routing::get};
use axum_server::{
    Handle,
    accept::NoDelayAcceptor,
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

use crate::composition::{self, Components};
use crate::config::{AgentConfig, AgentMode, EdgeProfile};

pub type AgentError = Box<dyn std::error::Error + Send + Sync>;
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

// Small gRPC responses and their trailing status can land in separate TLS
// records. Send both immediately, even when the first is still unacknowledged.
pub(crate) fn tls_acceptor(config: RustlsConfig) -> RustlsAcceptor<NoDelayAcceptor> {
    RustlsAcceptor::new(config).acceptor(NoDelayAcceptor)
}

pub struct Agent {
    config: AgentConfig,
    components: Components,
    listener: TcpListener,
}

impl Agent {
    pub async fn bind(config: AgentConfig) -> Result<Self, AgentError> {
        let components = composition::build(&config).await?;
        // Tokio enables SO_REUSEADDR on Unix so recently closed connections
        // do not prevent a restart. It retains exclusive binding on Windows.
        let listener = tokio::net::TcpListener::bind(config.listen_address())
            .await?
            .into_std()?;
        Ok(Self {
            config,
            components,
            listener,
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub async fn serve(self, cancellation: CancellationToken) -> io::Result<()> {
        let cancellation = cancellation.child_token();
        let _guard = cancellation.clone().drop_guard();
        let terminal_tasks = self.components.terminal_tasks;
        if let Some(address) = self.components.docker.packagekit_address() {
            let docker = self.components.docker.clone();
            let stop = cancellation.child_token();
            terminal_tasks.spawn("host-package-updates", async move {
                docker.monitor_host_updates(address, stop).await;
                Ok::<(), std::convert::Infallible>(())
            });
        }
        let terminal_stop = self.components.terminal_shutdown;
        let _terminal_guard = terminal_stop.clone().drop_guard();
        let edge_stop = cancellation.clone();
        let mut edge = Box::pin(async move {
            if let Some(edge) = self.components.edge {
                edge.run(edge_stop).await
            } else {
                edge_stop.cancelled().await;
                Ok(())
            }
        });
        let mode = match &self.config.mode {
            AgentMode::Direct(_) => "direct",
            AgentMode::Edge(edge) => match &edge.profile {
                EdgeProfile::Ordinary => "edge-agent",
                EdgeProfile::BuildPool => "edge-build-agent",
                EdgeProfile::SwarmNode(_) => "swarm-node",
            },
        };
        tracing::info!(address = %self.listener.local_addr()?, mode, tls = self.components.tls.is_some(), "Agent listener started");
        let bound = matches!(&self.config.mode,AgentMode::Direct(d) if d.session_key.is_some());
        let router = match self.config.mode {
            AgentMode::Direct(direct) => {
                let mut runtime = crate::direct::Runtime::new(
                    self.components.docker,
                    cancellation.clone(),
                    self.config.runtime_container,
                )
                .with_execution_capacity(
                    self.config.build_slots,
                    self.config.data_slots,
                    self.config.heavy_slots,
                )
                .with_scripts(self.config.script_slots, terminal_tasks.clone());
                if self.components.tls.is_some()
                    && direct.session_key.is_some()
                    && let Ok(platform) = direct.audience.parse::<uuid::Uuid>()
                {
                    runtime = runtime.with_host_session(platform, String::new());
                }
                let router =
                    crate::direct::router(runtime, direct.hub_public_key.clone(), &direct.audience);
                let router = match direct.session_key {
                    Some(agent) => crate::direct::session::routes(
                        router,
                        &direct.audience,
                        direct.hub_public_key,
                        agent,
                    ),
                    None => router,
                };
                health_router().merge(router)
            }
            AgentMode::Edge(_) => health_router(),
        };
        let handle = Handle::new();
        let service = router.into_make_service();
        let server: Pin<Box<dyn Future<Output = io::Result<()>> + Send>> = match self.components.tls
        {
            Some(tls) if bound => Box::pin(
                axum_server::from_tcp(self.listener)?
                    .acceptor(crate::direct::session::Listener::new(tls))
                    .handle(handle.clone())
                    .serve(service),
            ),
            Some(tls) => Box::pin(
                axum_server::from_tcp(self.listener)?
                    .acceptor(tls_acceptor(tls))
                    .handle(handle.clone())
                    .serve(service),
            ),
            None => Box::pin(
                axum_server::from_tcp(self.listener)?
                    .handle(handle.clone())
                    .serve(service),
            ),
        };
        tokio::pin!(server);
        let edge_result = tokio::select! {
            result = &mut server => {
                cancellation.cancel();
                terminal_stop.cancel();
                let (edge_result, cleanup_result) = tokio::join!(tokio::time::timeout(SHUTDOWN_TIMEOUT, edge), terminal_tasks.drain(SHUTDOWN_TIMEOUT));
                cleanup_result.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Terminal cleanup timed out"))?;
                edge_result.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Agent shutdown timed out"))??;
                return result;
            },
            result = &mut edge => result,
            () = cancellation.cancelled() => Ok(()),
        };
        cancellation.cancel();
        drop(edge);
        terminal_stop.cancel();
        tracing::info!("Agent shutting down");
        handle.graceful_shutdown(Some(SHUTDOWN_TIMEOUT));
        let (server_result, cleanup_result) = tokio::join!(
            tokio::time::timeout(SHUTDOWN_TIMEOUT + Duration::from_secs(1), server),
            terminal_tasks.drain(SHUTDOWN_TIMEOUT),
        );
        cleanup_result
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Terminal cleanup timed out"))?;
        edge_result?;
        server_result
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Agent shutdown timed out"))?
    }
}

fn health_router() -> Router {
    Router::new().route(
        "/health",
        get(|| async {
            // Process liveness; Docker reachability belongs to Platform.CheckHealth.
            Json(serde_json::json!({"Status":"Healthy", "Duration":"00:00:00", "Entries":[]}))
        }),
    )
}

pub async fn run() -> Result<(), AgentError> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("citadel_agent=info")),
        )
        .with_ansi(false)
        .try_init()?;
    let config = AgentConfig::from_environment()?;
    let agent = Agent::bind(config).await?;
    let cancellation = CancellationToken::new();
    let serving = agent.serve(cancellation.clone());
    tokio::pin!(serving);
    tokio::select! {
        result = &mut serving => result?,
        signal = shutdown_signal() => {
            cancellation.cancel();
            serving.await?;
            signal?;
        }
    }
    Ok(())
}

async fn shutdown_signal() -> io::Result<()> {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}
