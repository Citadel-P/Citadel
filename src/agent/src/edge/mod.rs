//! Outbound Edge connection, durable identity and session-owned command execution.
mod commands;
mod dispatch;
mod identity;
mod observation;
mod outgoing;
mod swarm_guard;
mod swarm_policy;
#[cfg(test)]
mod tests;
mod transport;

use crate::config::{EdgeConfig, EdgeProfile};
use citadel_contracts::citadel::edge::v1::{
    agent_envelope::Body as AgentBody, core_envelope::Body as CoreBody,
    edge_agent_service_client::EdgeAgentServiceClient, *,
};
use citadel_docker::client::DockerClient;
use commands::Commands;
use identity::{State, invalid};
use observation::Observation;
use outgoing::Outgoing;
use prost::Message;
use sha2::{Digest, Sha256};
use std::{error::Error as _, io, time::Duration};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tonic::transport::Endpoint;
use uuid::Uuid;

const MAX_ENVELOPE: usize = 16 * 1024 * 1024;
const OUTGOING_CAPACITY: usize = 512;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) struct EdgeAgent {
    config: EdgeConfig,
    state: State,
    endpoint: Endpoint,
    docker: DockerClient,
    heartbeat_interval: Duration,
    runtime: crate::direct::Runtime,
}
impl EdgeAgent {
    pub async fn new(config: EdgeConfig, docker: DockerClient) -> io::Result<Self> {
        let endpoint = transport::endpoint(&config).await?;
        let state = State::load(&config)?;
        let shutdown = CancellationToken::new();
        let runtime = crate::direct::Runtime::new(docker.clone(), shutdown.clone(), None)
            .with_scripts(
                if config.core_url.scheme() == "https" {
                    4
                } else {
                    0
                },
                citadel_runtime::DynamicTasks::new(shutdown),
            );
        Ok(Self {
            config,
            state,
            endpoint,
            runtime,
            docker,
            heartbeat_interval: HEARTBEAT_INTERVAL,
        })
    }

    pub fn with_scripts(mut self, slots: usize, tasks: citadel_runtime::DynamicTasks) -> Self {
        // Never advertise credential-bearing script execution over plaintext Edge.
        let slots = if self.config.core_url.scheme() == "https" {
            slots
        } else {
            0
        };
        self.runtime = self.runtime.with_scripts(slots, tasks);
        self
    }
    pub fn with_execution_capacity(mut self, build: usize, data: usize, heavy: usize) -> Self {
        self.runtime = self.runtime.with_execution_capacity(build, data, heavy);
        self
    }

    pub fn with_runtime_container(mut self, runtime_container: Option<String>) -> Self {
        self.runtime = self.runtime.with_runtime_container(runtime_container);
        self
    }

    pub async fn run(mut self, stop: CancellationToken) -> io::Result<()> {
        if self.config.core_url.scheme() == "http" {
            tracing::warn!("Edge Core connection uses HTTP without TLS");
        }
        let mut backoff = Duration::from_secs(1);
        loop {
            let mut accepted = false;
            let result = tokio::select! {
                biased;
                ()=stop.cancelled()=>return Ok(()),
                result=self.connection(&mut accepted)=>result,
            };
            if accepted {
                backoff = Duration::from_secs(1);
            }
            let delay = jitter(backoff);
            match result {
                // Durable-state and protocol errors need intervention; retrying cannot repair them.
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::InvalidData | io::ErrorKind::PermissionDenied
                    ) =>
                {
                    return Err(error);
                }
                Err(error) => tracing::warn!(
                    core_url = %self.config.core_url,
                    retry_delay_ms = delay.as_millis() as u64,
                    %error,
                    "Edge connection ended; reconnecting"
                ),
                Ok(()) => tracing::info!("Edge session disconnected; reconnecting"),
            }
            tokio::select! { ()=stop.cancelled()=>return Ok(()), ()=tokio::time::sleep(delay)=>{} }
            backoff = (backoff * 2).min(Duration::from_secs(60));
        }
    }

    async fn connection(&mut self, was_accepted: &mut bool) -> io::Result<()> {
        // Refresh negotiation and identity on every new connection, never reuse a replaced daemon.
        self.docker.invalidate_daemon().await;
        let initial = Observation::read(&self.docker, &self.config).await?;
        let first = self.opening(&initial)?;
        let channel = self.endpoint.connect().await.map_err(core_connect_error)?;
        let mut client = EdgeAgentServiceClient::new(channel)
            .max_decoding_message_size(MAX_ENVELOPE)
            .max_encoding_message_size(MAX_ENVELOPE);
        let (outgoing, receiver) = Outgoing::channel();
        let opening_hash = Sha256::digest(zeroize::Zeroizing::new(first.encode_to_vec()));
        let proposed_repair = match &first.body {
            Some(AgentBody::Hello(hello)) => hello.repair_bootstrap_sha256.clone(),
            _ => Vec::new(),
        };
        outgoing.send(first).await?;
        let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|value| (value.message, receiver))
        });
        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        let mut incoming = tokio::time::timeout_at(deadline, client.connect(stream))
            .await
            .map_err(|_| io::Error::other("Edge handshake timed out"))?
            .map_err(|_| io::Error::other("Core rejected the Edge connection"))?
            .into_inner();
        let mut session = String::new();
        let mut challenged = false;
        let mut commands: Option<Commands> = None;
        let mut heartbeat = tokio::time::interval(self.heartbeat_interval);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // A single owned heartbeat future keeps Docker I/O from blocking Core input.
        let mut probing = false;
        let probe = Observation::read(&self.docker, &self.config);
        tokio::pin!(probe);
        loop {
            enum Event {
                Message(Option<CoreEnvelope>),
                Tick,
                CommandFinished(io::Result<()>),
                Probe(io::Result<Observation>),
            }
            let event = tokio::select! {
                ()=tokio::time::sleep_until(deadline), if session.is_empty()=>return Err(io::Error::other("Edge handshake timed out")),
                value=async { commands.as_mut().expect("accepted session").next().await }, if commands.as_ref().is_some_and(Commands::running)=>Event::CommandFinished(value),
                value=incoming.message()=>Event::Message(value.map_err(|_|io::Error::other("Edge stream failed"))?),
                _=heartbeat.tick(), if !session.is_empty() && !probing=>Event::Tick,
                value=&mut probe, if probing=>Event::Probe(value),
            };
            match event {
                Event::CommandFinished(result) => result?,
                Event::Tick => {
                    probe.set(Observation::read(&self.docker, &self.config));
                    probing = true;
                }
                Event::Probe(value) => {
                    probing = false;
                    let observed = match value {
                        Ok(value)
                            if value.daemon_id != initial.daemon_id
                                || value.node_id != initial.node_id
                                || value.cluster_id != initial.cluster_id =>
                        {
                            return Err(io::Error::other(
                                "Docker identity changed during the Edge session",
                            ));
                        }
                        Ok(value) => value.heartbeat(&self.config, true),
                        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                            return Err(error);
                        }
                        Err(_) => initial.heartbeat(&self.config, false),
                    };
                    send(
                        &outgoing,
                        envelope(&session, "", AgentBody::Heartbeat(observed)),
                    )
                    .await?;
                }
                Event::Message(None) => return Ok(()),
                Event::Message(Some(message)) => {
                    if !session.is_empty() && message.session_id != session {
                        return Err(invalid("Core message belongs to a different Edge session"));
                    }
                    match message.body {
                        Some(CoreBody::AuthChallenge(challenge))
                            if session.is_empty() && !challenged =>
                        {
                            let nonce =
                                challenge.nonce.as_slice().try_into().map_err(|_| {
                                    invalid("Invalid Edge authentication challenge")
                                })?;
                            challenged = true;
                            let payload = citadel_agent_auth::edge_challenge(
                                challenge.timestamp_unix_seconds,
                                nonce,
                                opening_hash.as_ref(),
                            );
                            let signature =
                                self.state.key.sign(&payload).map_err(io::Error::other)?;
                            send(
                                &outgoing,
                                envelope(
                                    "",
                                    "",
                                    AgentBody::AuthChallengeResponse(AuthChallengeResponse {
                                        nonce: challenge.nonce,
                                        timestamp_unix_seconds: challenge.timestamp_unix_seconds,
                                        signature,
                                    }),
                                ),
                            )
                            .await?;
                        }
                        Some(CoreBody::SessionAccepted(accepted)) if session.is_empty() => {
                            if !challenged {
                                return Err(invalid(
                                    "Core accepted an Edge session without an authentication challenge",
                                ));
                            }
                            if message.session_id != accepted.session_id {
                                return Err(invalid(
                                    "Core accepted conflicting Edge session identifiers",
                                ));
                            }
                            self.state
                                .accept(&self.config, &accepted)
                                .map_err(|error| {
                                    io::Error::new(
                                        io::ErrorKind::InvalidData,
                                        format!(
                                            "Could not validate or persist Edge identity: {error}"
                                        ),
                                    )
                                })?;
                            session = accepted.session_id;
                            let mut runtime = self.runtime.clone();
                            if self.config.core_url.scheme() == "https"
                                && matches!(
                                    self.config.profile,
                                    crate::config::EdgeProfile::Ordinary
                                )
                                && let Some(identity) = &self.state.identity
                            {
                                runtime = runtime
                                    .with_host_session(identity.platform_id, session.clone());
                            }
                            commands = Some(Commands::new(
                                runtime,
                                self.state.identity.clone().expect("accepted identity"),
                                self.config.profile.clone(),
                                session.clone(),
                                outgoing.clone(),
                            ));
                            *was_accepted = true;
                            tracing::info!(%session, "Edge session accepted");
                        }
                        Some(CoreBody::SessionRejected(rejected)) if session.is_empty() => {
                            if !challenged || rejected.repair_bootstrap_sha256 != proposed_repair {
                                return Ok(());
                            }
                            self.state
                                .rejected(&self.config, &rejected.repair_bootstrap_sha256)
                                .map_err(|error| {
                                    io::Error::new(
                                        io::ErrorKind::InvalidData,
                                        format!("Could not reset rejected Edge identity: {error}"),
                                    )
                                })?;
                            return Ok(());
                        }
                        Some(CoreBody::Disconnect(_)) => return Ok(()),
                        Some(CoreBody::Command(command)) if !session.is_empty() => {
                            commands
                                .as_mut()
                                .expect("accepted session")
                                .start(&message.command_id, command)
                                .await?;
                        }
                        Some(CoreBody::StreamInput(input)) if !session.is_empty() => {
                            commands
                                .as_mut()
                                .expect("accepted session")
                                .input(&message.command_id, input);
                        }
                        Some(CoreBody::CancelCommand(_)) if !session.is_empty() => {
                            commands
                                .as_mut()
                                .expect("accepted session")
                                .cancel(&message.command_id);
                        }
                        _ => return Err(invalid("Unexpected Edge handshake or session message")),
                    }
                }
            }
        }
    }

    fn opening(&mut self, observed: &Observation) -> io::Result<AgentEnvelope> {
        let h = observed.heartbeat(&self.config, true);
        let profile = i32::from(matches!(self.config.profile, EdgeProfile::SwarmNode(_)));
        let body = if let Some(identity) = &self.state.identity {
            AgentBody::Hello(AgentHello {
                repair_bootstrap_sha256: self.state.repair_bootstrap(&self.config)?,
                platform_id: identity.platform_id.to_string(),
                resource_type: i32::from(identity.resource_type == "BuildAgentPool"),
                resource_id: identity::target_id(identity).to_string(),
                agent_id: identity.agent_id.to_string(),
                // State::load verifies this pin and repair discards it with the key.
                agent_fingerprint: identity.agent_fingerprint.clone(),
                hostname: h.hostname,
                agent_version: h.agent_version,
                protocol_version: citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION,
                capabilities_json: h.capabilities_json,
                daemon_id: h.daemon_id,
                profile,
                cluster_id: h.cluster_id,
                node_id: h.node_id,
                docker_hostname: h.docker_hostname,
                swarm_role: h.swarm_role,
                service_id: h.service_id,
                task_id: h.task_id,
            })
        } else {
            let token = identity::credential(&self.config)?
                .ok_or_else(|| invalid("Edge enrollment credential is missing"))?;
            self.state.token_fingerprint = Some(identity::fingerprint(token.as_bytes()));
            AgentBody::EnrollmentRequest(EnrollmentRequest {
                enrollment_token: token.to_string(),
                public_key: self.state.key.verifying_key().as_bytes().to_vec(),
                hostname: h.hostname,
                agent_version: h.agent_version,
                protocol_version: citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION,
                capabilities_json: h.capabilities_json,
                daemon_id: h.daemon_id,
                profile,
                cluster_id: h.cluster_id,
                node_id: h.node_id,
                docker_hostname: h.docker_hostname,
                swarm_role: h.swarm_role,
                service_id: h.service_id,
                task_id: h.task_id,
            })
        };
        Ok(envelope("", "", body))
    }
}
fn core_connect_error(error: tonic::transport::Error) -> io::Error {
    // Connection setup runs before credentials are sent. Keep its source chain:
    // tonic's top-level message alone omits DNS, socket and TLS failures.
    let mut message = format!("Could not connect to Core: {error}");
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    io::Error::other(message)
}

fn envelope(session: &str, command: &str, body: AgentBody) -> AgentEnvelope {
    AgentEnvelope {
        envelope_id: Uuid::now_v7().to_string(),
        session_id: session.into(),
        command_id: command.into(),
        body: Some(body),
    }
}
async fn send(sender: &Outgoing, message: AgentEnvelope) -> io::Result<()> {
    sender.send(message).await
}

fn jitter(delay: Duration) -> Duration {
    let mut bytes = [0; 8];
    let factor = if getrandom::fill(&mut bytes).is_ok() {
        0.8 + 0.4 * (u64::from_le_bytes(bytes) as f64 / u64::MAX as f64)
    } else {
        1.0
    };
    delay.mul_f64(factor)
}
fn version() -> String {
    crate::VERSION.to_owned()
}
