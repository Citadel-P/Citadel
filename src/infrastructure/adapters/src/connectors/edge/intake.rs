use std::{pin::Pin, sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use citadel_contracts::citadel::edge::v1::{
    AgentEnvelope, AuthChallenge, CoreEnvelope, SessionAccepted, SessionRejected, agent_envelope,
    core_envelope, edge_agent_service_server::EdgeAgentService,
};
use futures_util::{Stream, future::Either};
use prost::Message;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

use super::{EdgeRegistry, EdgeSession};
use crate::persistence::postgres::platforms::edge::store::EdgeBinding;
use crate::persistence::postgres::platforms::edge::store::EdgeStoreError;
use crate::persistence::postgres::platforms::edge::store::PostgresEdgeStore;

#[derive(Clone)]
pub struct EdgeIntake {
    store: PostgresEdgeStore,
    registry: EdgeRegistry,
    connections: Arc<Semaphore>,
}
impl EdgeIntake {
    pub fn new(store: PostgresEdgeStore, registry: EdgeRegistry) -> Self {
        Self {
            store,
            registry,
            connections: Arc::new(Semaphore::new(512)),
        }
    }
}

#[tonic::async_trait]
impl EdgeAgentService for EdgeIntake {
    type ConnectStream = Pin<Box<dyn Stream<Item = Result<CoreEnvelope, Status>> + Send>>;
    async fn connect(
        &self,
        request: Request<Streaming<AgentEnvelope>>,
    ) -> Result<Response<Self::ConnectStream>, Status> {
        let permit = self
            .connections
            .clone()
            .try_acquire_owned()
            .map_err(|_| Status::resource_exhausted("Edge connection limit reached."))?;
        let transport = request
            .extensions()
            .get::<citadel_platforms::edge_management::IngressTransport>()
            .cloned();
        let mut inbound = request.into_inner();
        let store = self.store.clone();
        let registry = self.registry.clone();
        let stream = async_stream::try_stream! {
            let _permit = permit;
            let first = read_handshake(&mut inbound).await?;
            let protocol = match &first.body {
                Some(agent_envelope::Body::EnrollmentRequest(request)) => request.protocol_version,
                Some(agent_envelope::Body::Hello(hello)) => hello.protocol_version,
                _ => Err(Status::unauthenticated("Expected an Edge opening message."))?,
            };
            if protocol != citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION {
                yield envelope(core_envelope::Body::SessionRejected(SessionRejected { reason: "Incompatible Edge Agent protocol.".into(), ..Default::default() }));
                return;
            }
            let mut nonce = [0u8; 32];
            getrandom::fill(&mut nonce).map_err(|_| Status::internal("Challenge generation failed."))?;
            let timestamp = Utc::now().timestamp();
            yield envelope(core_envelope::Body::AuthChallenge(AuthChallenge { nonce: nonce.to_vec(), timestamp_unix_seconds: timestamp }));
            let response = read_handshake(&mut inbound).await?;
            let authentication = match response.body {
                Some(agent_envelope::Body::AuthChallengeResponse(proof))
                    if proof.nonce == nonce && proof.timestamp_unix_seconds == timestamp => {
                        tokio::time::timeout(Duration::from_secs(15), authenticate(&store, &first, timestamp, &nonce, &proof.signature)).await
                            .map_err(|_| Status::deadline_exceeded("Edge authentication timed out."))?
                    }
                _ => Err(EdgeStoreError::Unauthorized),
            };
            drop(first);
            let binding = match authentication {
                Ok(Authentication::Session(binding)) => binding,
                Ok(Authentication::Repair(hash)) => {
                    yield envelope(core_envelope::Body::SessionRejected(SessionRejected {
                        reason: "Swarm node replacement authorized.".into(), repair_bootstrap_sha256: hash,
                    }));
                    return;
                }
                Err(EdgeStoreError::Storage(source)) => {
                    tracing::warn!(%source, "Edge authentication persistence failed");
                    // A retryable storage failure must not tell Agents to discard
                    // their enrolled identity and consume another enrollment token.
                    Err(Status::unavailable("Edge authentication is temporarily unavailable."))?
                }
                Err(_) => {
                    yield envelope(core_envelope::Body::SessionRejected(SessionRejected { reason: "Edge Agent authentication or enrollment was rejected.".into(), ..Default::default() }));
                    return;
                }
            };
            let (session, mut outbound) = registry.prepare(binding.target.clone(), binding.agent_id).map_err(|error| Status::already_exists(error.to_string()))?;
            let at = session.connected_at;
            let _lease = SessionLease { registry: registry.clone(), session: session.clone(), store: store.clone(), at };
            // Pending sessions are visible to revocation, never to command routing.
            // Keep the previous session live until acceptance commits.
            tokio::select! {
                () = session.closed() => return,
                result = tokio::time::timeout(Duration::from_secs(10), store.connected(&binding, at)) => result,
            }.map_err(|_| Status::deadline_exceeded("Edge acceptance timed out."))?
              .map_err(|error| match error {
                EdgeStoreError::Storage(_) => Status::unavailable("Could not persist Edge session."),
                _ => Status::unauthenticated("Edge binding is no longer active."),
              })?;
            if let Some(transport) = transport {
                session.transport.get_or_init(|| transport);
            }
            registry.activate(&session).map_err(|error| error.status())?;
            yield CoreEnvelope {
                envelope_id: Uuid::now_v7().to_string(), session_id: session.id.to_string(), command_id: String::new(),
                body: Some(core_envelope::Body::SessionAccepted(SessionAccepted {
                    platform_id: binding.target.platform_id.to_string(), agent_id: binding.agent_id.to_string(), session_id: session.id.to_string(),
                    resource_type: binding.target.resource_type, resource_id: binding.target.resource_id.to_string(), node_id: binding.target.node_id.clone().unwrap_or_default(),
                })),
            };
            let mut heartbeat_deadline = tokio::time::Instant::now() + Duration::from_secs(90);
            loop {
                let event = tokio::select! {
                    biased;
                    () = session.closed() => break,
                    () = tokio::time::sleep_until(heartbeat_deadline) => break,
                    incoming = inbound.message() => Either::Left(incoming),
                    outgoing = outbound.recv() => Either::Right(outgoing),
                };
                match event {
                    Either::Left(incoming) => {
                        let Some(incoming) = incoming? else { break; };
                        if incoming.session_id != session.id.to_string() { Err(Status::permission_denied("Edge session identity mismatch."))?; }
                        match incoming.body {
                            Some(agent_envelope::Body::Heartbeat(heartbeat)) => {
                                if !heartbeat_identity_matches(&binding, &heartbeat) { Err(Status::permission_denied("Edge Docker identity changed."))?; }
                                store.heartbeat(binding.agent_id, at, &heartbeat.agent_version).await
                                    .map_err(|error| match error {
                                        EdgeStoreError::Storage(_) => Status::unavailable("Could not persist Edge heartbeat."),
                                        _ => Status::unauthenticated("Edge binding is no longer active."),
                                    })?;
                                heartbeat_deadline = tokio::time::Instant::now() + Duration::from_secs(90);
                            }
                            Some(agent_envelope::Body::CommandOutput(output)) => {
                                if let Ok(id) = Uuid::parse_str(&incoming.command_id) { session.output(id, output.payload); }
                            }
                            Some(agent_envelope::Body::CommandCompleted(completed)) => {
                                if let Ok(id) = Uuid::parse_str(&incoming.command_id) { session.complete(id, completed.status_code == 0); }
                            }
                            Some(agent_envelope::Body::CommandFailed(failure)) => {
                                if let Ok(id) = Uuid::parse_str(&incoming.command_id) { session.fail(id, &failure.code); }
                            }
                            _ => Err(Status::invalid_argument("Unexpected Edge message after authentication."))?,
                        }
                    }
                    Either::Right(outgoing) => { match outgoing {
                        Some(value) => {
                            yield value;
                            // The encoder consumed this frame. Release transfer
                            // ownership before servicing more incoming output.
                            outbound.encoding_finished();
                        },
                        None => break
                    } }
                }
            }
        };
        Ok(Response::new(Box::pin(stream)))
    }
}

fn envelope(body: core_envelope::Body) -> CoreEnvelope {
    CoreEnvelope {
        envelope_id: Uuid::now_v7().to_string(),
        body: Some(body),
        ..Default::default()
    }
}
async fn read_handshake(stream: &mut Streaming<AgentEnvelope>) -> Result<AgentEnvelope, Status> {
    let message = tokio::time::timeout(Duration::from_secs(15), stream.message())
        .await
        .map_err(|_| Status::deadline_exceeded("Edge authentication timed out."))??
        .ok_or_else(|| Status::unauthenticated("Edge authentication ended early."))?;
    // The opening is retained until the proof arrives. Keep the much larger
    // command payload allowance out of the unauthenticated handshake.
    if message.encoded_len() > 64 * 1024 {
        return Err(Status::resource_exhausted(
            "Edge handshake message exceeds 64 KiB.",
        ));
    }
    Ok(message)
}

enum Authentication {
    Session(Box<EdgeBinding>),
    Repair(Vec<u8>),
}

async fn authenticate(
    store: &PostgresEdgeStore,
    first: &AgentEnvelope,
    timestamp: i64,
    nonce: &[u8; 32],
    signature: &[u8],
) -> Result<Authentication, EdgeStoreError> {
    // Hello and EnrollmentRequest contain no maps. Both peers hash the same
    // prost encoding, including the opening kind and the claimed Docker identity.
    let hash = Sha256::digest(zeroize::Zeroizing::new(first.encode_to_vec()));
    let payload = citadel_agent_auth::edge_challenge(timestamp, nonce, hash.as_ref());
    let verify = |key: &citadel_agent_auth::VerifyingKey| {
        key.verify(&payload, signature)
            .map_err(|_| EdgeStoreError::Unauthorized)
    };
    match &first.body {
        Some(agent_envelope::Body::EnrollmentRequest(request)) => {
            let key = citadel_agent_auth::VerifyingKey::from_bytes(&request.public_key)
                .map_err(|_| EdgeStoreError::Unauthorized)?;
            // Prove possession before consuming the token or changing a node binding.
            verify(&key)?;
            store
                .enroll_proven(request, key)
                .await
                .map(Box::new)
                .map(Authentication::Session)
        }
        Some(agent_envelope::Body::Hello(hello)) => match store.reconnect(hello).await {
            Ok(binding) => {
                verify(&binding.public_key)?;
                Ok(Authentication::Session(Box::new(binding)))
            }
            Err(EdgeStoreError::Unauthorized) if !hello.repair_bootstrap_sha256.is_empty() => {
                let key = store.repair_key(hello).await?;
                verify(&key)?;
                Ok(Authentication::Repair(
                    hello.repair_bootstrap_sha256.clone(),
                ))
            }
            Err(error) => Err(error),
        },
        _ => Err(EdgeStoreError::Unauthorized),
    }
}

fn heartbeat_identity_matches(
    binding: &EdgeBinding,
    heartbeat: &citadel_contracts::citadel::edge::v1::AgentHeartbeat,
) -> bool {
    heartbeat.daemon_id == binding.daemon_id
        && (binding.target.node_id.is_none()
            || (Some(heartbeat.node_id.as_str()) == binding.target.node_id.as_deref()
                && Some(heartbeat.cluster_id.as_str()) == binding.cluster_id.as_deref()))
}

struct SessionLease {
    registry: EdgeRegistry,
    session: Arc<EdgeSession>,
    store: PostgresEdgeStore,
    at: DateTime<Utc>,
}
impl Drop for SessionLease {
    fn drop(&mut self) {
        if self.registry.remove(&self.session) {
            let store = self.store.clone();
            let id = self.session.agent_id;
            let at = self.at;
            tokio::spawn(async move {
                let _ =
                    tokio::time::timeout(Duration::from_secs(3), store.disconnected(id, at)).await;
            });
        }
    }
}
