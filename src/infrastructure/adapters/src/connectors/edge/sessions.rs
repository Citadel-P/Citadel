use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use citadel_contracts::citadel::edge::v1::{
    CancelCommand, CoreEnvelope, EdgeCommand, EdgeCommandKind, core_envelope,
};
use citadel_platforms::edge_management::{EdgeConnection, IngressTransport};
use citadel_runtime::runtime_metrics::{BufferedBytes, RuntimeWork};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;
use tonic::{Code, Status};
use uuid::Uuid;

pub const MAX_PAYLOAD: usize = 16 * 1024 * 1024;
const MAX_COMMANDS: usize = 16;
const MAX_STREAMS: usize = 8;
const CONTROL_COMMANDS: usize = 2;
const MAX_CONTROL_PAYLOAD: usize = 64 * 1024;

fn is_control(kind: EdgeCommandKind) -> bool {
    matches!(
        kind,
        EdgeCommandKind::PlatformCheckHealth
            | EdgeCommandKind::ImageCheckBuildHost
            | EdgeCommandKind::ImageReconcileBuild
            | EdgeCommandKind::ImageReserveData
            | EdgeCommandKind::ImageReconcileData
            | EdgeCommandKind::ContainerInspect
    )
}
const OUTBOUND_CAPACITY: usize = 32;
// Account for queue nodes and permits even when a frame has an empty payload.
const OUTPUT_FRAME_OVERHEAD: usize = 256;

#[derive(Clone, Debug, thiserror::Error)]
#[error("{message}")]
pub struct EdgeError {
    code: Code,
    message: &'static str,
    retryable: Option<bool>,
    capacity_busy_not_submitted: bool,
}

impl EdgeError {
    fn new(code: Code, message: &'static str) -> Self {
        Self {
            code,
            message,
            retryable: None,
            capacity_busy_not_submitted: false,
        }
    }

    fn capacity_busy(message: &'static str) -> Self {
        Self {
            code: Code::ResourceExhausted,
            message,
            retryable: None,
            capacity_busy_not_submitted: true,
        }
    }

    /// Local admission refused before enqueueing. Remote errors never carry this evidence.
    pub(crate) fn capacity_busy_not_submitted(&self) -> bool {
        self.capacity_busy_not_submitted
    }

    fn remote(code: &str) -> Self {
        // Preserve error types without exposing remote messages that may contain
        // resolved credentials or other sensitive command input.
        let retryable = match code {
            "docker_timeout" => Some(true),
            "permanent_unavailable" => Some(false),
            _ => None,
        };
        let (code, message) = match code {
            "cancelled" => (Code::Cancelled, "Edge command canceled."),
            "docker_timeout" | "deadline_exceeded" => {
                (Code::DeadlineExceeded, "Edge command timed out.")
            }
            "resource_exhausted" => (
                Code::ResourceExhausted,
                "Edge command resource limit exceeded.",
            ),
            "invalid_argument" => (Code::InvalidArgument, "Invalid Edge command request."),
            "permission_denied" => (Code::PermissionDenied, "Edge command permission denied."),
            "unauthenticated" => (Code::Unauthenticated, "Edge command authentication failed."),
            "not_found" => (Code::NotFound, "The requested Edge resource was not found."),
            "already_exists" => (Code::AlreadyExists, "The Edge resource already exists."),
            "aborted" => (
                Code::Aborted,
                "Edge command conflicted with another operation.",
            ),
            "failed_precondition" => (
                Code::FailedPrecondition,
                "Edge command precondition failed.",
            ),
            "out_of_range" => (Code::OutOfRange, "Edge command argument is out of range."),
            "permanent_unavailable" | "unavailable" => {
                (Code::Unavailable, "Edge runtime is unavailable.")
            }
            "unimplemented" => (Code::Unimplemented, "Edge command is not supported."),
            "data_loss" => (Code::DataLoss, "Edge command returned invalid data."),
            _ => (Code::Unknown, "Edge command failed."),
        };
        Self {
            retryable,
            ..Self::new(code, message)
        }
    }

    pub(crate) fn status(&self) -> Status {
        let mut status = Status::new(self.code, self.message);
        if let Some(retry) = self.retryable {
            status.metadata_mut().insert(
                citadel_contracts::RUNTIME_RETRYABLE,
                if retry { "true" } else { "false" }.parse().unwrap(),
            );
        }
        status
    }

    pub(crate) fn runtime(self) -> citadel_platforms::RuntimeCapabilityError {
        if self.code == Code::Cancelled {
            return citadel_platforms::RuntimeCapabilityError::new(
                citadel_platforms::RuntimeErrorKind::Cancelled,
                self.message,
                false,
            );
        }
        crate::connectors::agent::client::normalize_status(self.status())
    }
}

pub use citadel_platforms::edge_management::EdgeTarget;

#[derive(Default)]
struct Sessions {
    active: HashMap<EdgeTarget, Arc<EdgeSession>>,
    accepting: HashMap<EdgeTarget, Arc<EdgeSession>>,
}

#[derive(Clone)]
pub struct EdgeRegistry {
    sessions: Arc<Mutex<Sessions>>,
    // Across all sessions, not a per-node multiplier. Slow consumers fail
    // explicitly instead of retaining an unbounded log/backup output backlog.
    output_budget: Arc<Semaphore>,
    transfer_budget: Arc<Semaphore>,
    control_budget: Arc<Semaphore>,
}
impl Default for EdgeRegistry {
    fn default() -> Self {
        Self {
            sessions: Arc::default(),
            output_budget: Arc::new(Semaphore::new(32 * 1024 * 1024)),
            transfer_budget: Arc::new(Semaphore::new(32 * 1024 * 1024)),
            control_budget: Arc::new(Semaphore::new(1024 * 1024)),
        }
    }
}
impl EdgeRegistry {
    pub fn disconnect_platform(&self, id: Uuid) {
        let mut sessions = self.sessions.lock().expect("Edge registry lock poisoned");
        let keep = |target: &EdgeTarget, session: &mut Arc<EdgeSession>| {
            if target.resource_type == 0 && target.platform_id == id {
                session.close();
                false
            } else {
                true
            }
        };
        sessions.accepting.retain(keep);
        sessions.active.retain(keep);
    }

    pub fn current_sessions(&self) -> Vec<Arc<EdgeSession>> {
        self.sessions
            .lock()
            .expect("Edge registry lock poisoned")
            .active
            .values()
            .filter(|session| !session.is_closed())
            .cloned()
            .collect()
    }
    pub fn register(
        &self,
        target: EdgeTarget,
        agent_id: Uuid,
    ) -> Result<(Arc<EdgeSession>, EdgeOutbound), EdgeError> {
        let (session, outbound) = self.prepare(target, agent_id, None)?;
        self.activate(&session)?;
        Ok((session, outbound))
    }

    pub(super) fn prepare(
        &self,
        target: EdgeTarget,
        agent_id: Uuid,
        authenticated: Option<(i32, IngressTransport)>,
    ) -> Result<(Arc<EdgeSession>, EdgeOutbound), EdgeError> {
        let mut sessions = self.sessions.lock().expect("Edge registry lock poisoned");
        if sessions.accepting.contains_key(&target) {
            return Err(EdgeError::new(
                Code::AlreadyExists,
                "Edge session acceptance in progress.",
            ));
        }
        if let Some(previous) = sessions.active.get(&target)
            && target.node_id.is_some()
            && previous.agent_id != agent_id
            && !previous.is_closed()
        {
            return Err(EdgeError::new(
                Code::AlreadyExists,
                "Node already has an authenticated Agent session.",
            ));
        }
        let (outbound, receiver) = mpsc::channel(OUTBOUND_CAPACITY);
        let connected_micros = sessions.active.get(&target).map_or_else(
            || chrono::Utc::now().timestamp_micros(),
            |previous| {
                chrono::Utc::now()
                    .timestamp_micros()
                    .max(previous.connected_at.timestamp_micros() + 1)
            },
        );
        let connected_at = chrono::DateTime::from_timestamp_micros(connected_micros)
            .expect("current UTC timestamp");
        let session = Arc::new(EdgeSession {
            target: target.clone(),
            connection: authenticated.map(|(protocol_version, transport)| EdgeConnection {
                connected_at,
                protocol_version,
                transport,
            }),
            agent_id,
            id: Uuid::now_v7(),
            connected_at,
            outbound,
            closed: CancellationToken::new(),
            pending: Mutex::new(HashMap::new()),
            output_budget: self.output_budget.clone(),
            transfer_budget: self.transfer_budget.clone(),
            control_budget: self.control_budget.clone(),
        });
        sessions.accepting.insert(target, session.clone());
        Ok((
            session,
            EdgeOutbound {
                receiver,
                in_transfer: None,
                preparation: None,
            },
        ))
    }
    pub(super) fn activate(&self, session: &Arc<EdgeSession>) -> Result<(), EdgeError> {
        let mut sessions = self.sessions.lock().expect("Edge registry lock poisoned");
        if !sessions
            .accepting
            .get(&session.target)
            .is_some_and(|s| Arc::ptr_eq(s, session))
        {
            return Err(EdgeError::new(
                Code::Unauthenticated,
                "Edge session was revoked.",
            ));
        }
        sessions.accepting.remove(&session.target);
        if let Some(previous) = sessions
            .active
            .insert(session.target.clone(), session.clone())
        {
            previous.close();
        }
        Ok(())
    }

    pub fn get(&self, target: &EdgeTarget) -> Result<Arc<EdgeSession>, EdgeError> {
        self.sessions
            .lock()
            .expect("Edge registry lock poisoned")
            .active
            .get(target)
            .filter(|session| !session.is_closed())
            .cloned()
            .ok_or(EdgeError::new(
                Code::Unavailable,
                "The selected Edge Agent is disconnected or unavailable.",
            ))
    }
    pub fn remove(&self, session: &Arc<EdgeSession>) -> bool {
        let mut sessions = self.sessions.lock().expect("Edge registry lock poisoned");
        let matches = |s: &Arc<EdgeSession>| Arc::ptr_eq(s, session);
        if sessions.accepting.get(&session.target).is_some_and(matches) {
            sessions.accepting.remove(&session.target);
        } else if sessions.active.get(&session.target).is_some_and(matches) {
            sessions.active.remove(&session.target);
        } else {
            return false;
        }
        session.close();
        true
    }
    pub fn disconnect(&self, target: &EdgeTarget) {
        let mut sessions = self.sessions.lock().expect("Edge registry lock poisoned");
        if let Some(session) = sessions.accepting.remove(target) {
            session.close();
        }
        if let Some(session) = sessions.active.remove(target) {
            session.close();
        }
    }
}

/// The queue owns payload permits independently of command metadata. Cancelling
/// a pending command cannot free bytes that are still queued for the transport.
struct QueuedRequest {
    envelope: CoreEnvelope,
    _budget: Option<(OwnedSemaphorePermit, BufferedBytes)>,
    preparation: Option<OwnedSemaphorePermit>,
}
impl QueuedRequest {
    fn control(envelope: CoreEnvelope) -> Self {
        Self {
            envelope,
            _budget: None,
            preparation: None,
        }
    }
}

/// Single-consumer transport boundary. The previous frame remains charged until
/// the encoder asks for the next frame. The reservation covers both the raw
/// payload and its encoded copy; HTTP/2's own flow-control buffer is separate.
/// Consumers must finish with a frame before requesting the next one.
pub struct EdgeOutbound {
    receiver: mpsc::Receiver<QueuedRequest>,
    in_transfer: Option<(OwnedSemaphorePermit, BufferedBytes)>,
    preparation: Option<OwnedSemaphorePermit>,
}
impl EdgeOutbound {
    pub(crate) fn encoding_finished(&mut self) {
        self.in_transfer.take();
        self.preparation.take();
    }

    pub async fn recv(&mut self) -> Option<CoreEnvelope> {
        self.encoding_finished();
        let queued = self.receiver.recv().await?;
        self.in_transfer = queued._budget;
        self.preparation = queued.preparation;
        Some(queued.envelope)
    }

    pub fn try_recv(&mut self) -> Result<CoreEnvelope, mpsc::error::TryRecvError> {
        self.encoding_finished();
        let queued = self.receiver.try_recv()?;
        self.in_transfer = queued._budget;
        self.preparation = queued.preparation;
        Ok(queued.envelope)
    }
}

struct QueuedOutput {
    payload: Vec<u8>,
    _permit: (OwnedSemaphorePermit, BufferedBytes),
}
struct Pending {
    output: mpsc::UnboundedSender<QueuedOutput>,
    failed: CancellationToken,
    failure: Arc<Mutex<Option<EdgeError>>>,
    streaming: bool,
    interactive: bool,
}

pub struct EdgeSession {
    pub(crate) connection: Option<EdgeConnection>,
    pub target: EdgeTarget,
    pub agent_id: Uuid,
    pub id: Uuid,
    pub connected_at: chrono::DateTime<chrono::Utc>,
    outbound: mpsc::Sender<QueuedRequest>,
    closed: CancellationToken,
    pending: Mutex<HashMap<Uuid, Pending>>,
    output_budget: Arc<Semaphore>,
    transfer_budget: Arc<Semaphore>,
    control_budget: Arc<Semaphore>,
}
impl EdgeSession {
    /// Buffered observations must not outlive the authenticated session.
    pub fn observation_token(&self) -> CancellationToken {
        self.closed.clone()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.is_cancelled()
    }
    pub async fn closed(&self) {
        self.closed.cancelled().await;
    }
    pub fn close(&self) {
        self.closed.cancel();
        for (_, pending) in self
            .pending
            .lock()
            .expect("Edge pending lock poisoned")
            .drain()
        {
            pending.failed.cancel();
        }
    }
    pub fn pending_count(&self) -> usize {
        self.pending
            .lock()
            .expect("Edge pending lock poisoned")
            .len()
    }

    pub fn command(
        self: &Arc<Self>,
        kind: EdgeCommandKind,
        payload: Vec<u8>,
        timeout: Duration,
        streaming: bool,
    ) -> Result<EdgeCommandStream, EdgeError> {
        self.command_with_preparation(kind, payload, timeout, streaming, None)
    }

    pub(crate) fn command_with_preparation(
        self: &Arc<Self>,
        kind: EdgeCommandKind,
        payload: Vec<u8>,
        timeout: Duration,
        streaming: bool,
        preparation: Option<OwnedSemaphorePermit>,
    ) -> Result<EdgeCommandStream, EdgeError> {
        let control = is_control(kind);
        if payload.len() > MAX_PAYLOAD || (control && payload.len() > MAX_CONTROL_PAYLOAD) {
            return Err(EdgeError::new(
                Code::ResourceExhausted,
                "Edge command exceeds maximum payload size.",
            ));
        }
        if timeout.is_zero() || timeout > Duration::from_secs(24 * 60 * 60) {
            return Err(EdgeError::new(
                Code::InvalidArgument,
                "Edge command timeout is invalid.",
            ));
        }
        if self.target.node_id.is_some() && !node_command_allowed(kind) {
            return Err(EdgeError::new(
                Code::PermissionDenied,
                "Command is not allowed for a Swarm Node Agent.",
            ));
        }
        let mut pending = self.pending.lock().expect("Edge pending lock poisoned");
        if self.is_closed() {
            return Err(EdgeError::new(
                Code::Unavailable,
                "Edge session disconnected.",
            ));
        }
        if pending.len()
            >= if control {
                MAX_COMMANDS
            } else {
                MAX_COMMANDS - CONTROL_COMMANDS
            }
            || (streaming && pending.values().filter(|p| p.streaming).count() >= MAX_STREAMS)
        {
            return Err(EdgeError::capacity_busy(
                "Edge session concurrent command limit reached.",
            ));
        }
        let id = Uuid::now_v7();
        let request_budget = if control {
            &self.control_budget
        } else {
            &self.transfer_budget
        }
        .clone()
        .try_acquire_many_owned((2 * payload.len().max(1)) as u32)
        .map_err(|_| EdgeError::capacity_busy("Edge queued payload byte budget is exhausted."))?;
        let request_budget = (
            request_budget,
            if control {
                RuntimeWork::EdgeControlBytes
            } else {
                RuntimeWork::EdgeTransferBytes
            }
            .retain_bytes(2 * payload.len().max(1)),
        );
        // The shared byte budget bounds this queue. A frame-count limit rejects
        // normal log history bursts regardless of how little memory they use.
        let (output, receiver) = mpsc::unbounded_channel();
        let failed = CancellationToken::new();
        let failure = Arc::new(Mutex::new(None));
        let envelope = self.envelope(
            id,
            core_envelope::Body::Command(EdgeCommand {
                command_id: id.to_string(),
                platform_id: self.target.platform_id.to_string(),
                kind: kind as i32,
                payload,
                payload_schema_version: 1,
                timeout_ms: timeout.as_millis().min(i32::MAX as u128) as i32,
                correlation_id: id.to_string(),
                expects_stream: streaming,
                resource_type: self.target.resource_type,
                resource_id: self.target.resource_id.to_string(),
                node_id: self.target.node_id.clone().unwrap_or_default(),
            }),
        );
        pending.insert(
            id,
            Pending {
                output,
                failed: failed.clone(),
                failure: failure.clone(),
                streaming,
                interactive: kind == EdgeCommandKind::ContainerExec,
            },
        );
        if self
            .outbound
            .try_send(QueuedRequest {
                envelope,
                _budget: Some(request_budget),
                preparation,
            })
            .is_err()
        {
            pending.remove(&id);
            return Err(EdgeError::new(
                Code::Unavailable,
                "Edge outbound queue is unavailable.",
            ));
        }
        Ok(EdgeCommandStream {
            session: self.clone(),
            id,
            receiver,
            discarded_output: false,
            failed,
            failure,
            deadline: tokio::time::Instant::now() + timeout,
            finished: false,
        })
    }
    fn envelope(&self, id: Uuid, body: core_envelope::Body) -> CoreEnvelope {
        CoreEnvelope {
            envelope_id: Uuid::now_v7().to_string(),
            session_id: self.id.to_string(),
            command_id: id.to_string(),
            body: Some(body),
        }
    }
    fn cancel(&self, id: Uuid) {
        let removed = self
            .pending
            .lock()
            .expect("Edge pending lock poisoned")
            .remove(&id);
        if let Some(pending) = removed {
            pending.failed.cancel();
            if self
                .outbound
                .try_send(QueuedRequest::control(self.envelope(
                    id,
                    core_envelope::Body::CancelCommand(CancelCommand {
                        reason: "Core stopped waiting for this command.".into(),
                    }),
                )))
                .is_err()
            {
                // A dropped cancel must not leave remote mutations running while
                // their local concurrency slots are reused.
                self.close();
            }
        }
    }
    pub fn output(&self, id: Uuid, payload: Vec<u8>) {
        let delivered = {
            let pending = self.pending.lock().expect("Edge pending lock poisoned");
            let Some(command) = pending.get(&id) else {
                return;
            };
            payload.len() <= MAX_PAYLOAD
                && self
                    .output_budget
                    .clone()
                    .try_acquire_many_owned((payload.len() + OUTPUT_FRAME_OVERHEAD) as u32)
                    .is_ok_and(|permit| {
                        let bytes = RuntimeWork::EdgeOutputBytes
                            .retain_bytes(payload.len() + OUTPUT_FRAME_OVERHEAD);
                        command
                            .output
                            .send(QueuedOutput {
                                payload,
                                _permit: (permit, bytes),
                            })
                            .is_ok()
                    })
        };
        if !delivered {
            self.cancel(id);
        }
    }
    pub fn complete(&self, id: Uuid, succeeded: bool) {
        self.finish(
            id,
            (!succeeded).then(|| EdgeError::remote("command_failed")),
        );
    }
    pub fn fail(&self, id: Uuid, code: &str) {
        self.finish(id, Some(EdgeError::remote(code)));
    }
    fn finish(&self, id: Uuid, error: Option<EdgeError>) {
        if let Some(pending) = self
            .pending
            .lock()
            .expect("Edge pending lock poisoned")
            .remove(&id)
            && let Some(error) = error
        {
            *pending.failure.lock().expect("Edge failure lock poisoned") = Some(error);
            pending.failed.cancel();
        }
    }
}

pub struct EdgeCommandStream {
    session: Arc<EdgeSession>,
    id: Uuid,
    receiver: mpsc::UnboundedReceiver<QueuedOutput>,
    pub(crate) discarded_output: bool,
    failed: CancellationToken,
    failure: Arc<Mutex<Option<EdgeError>>>,
    deadline: tokio::time::Instant,
    finished: bool,
}
impl EdgeCommandStream {
    pub(crate) fn send_input(&self, payload: Vec<u8>) -> Result<(), EdgeError> {
        // Bound protobuf overhead as well as stdin. No user-supplied command/session IDs.
        if payload.len() > citadel_platforms::terminal::MAX_TERMINAL_INPUT + 32 {
            return Err(EdgeError::new(
                Code::ResourceExhausted,
                "Terminal input exceeds the limit.",
            ));
        }
        let pending = self
            .session
            .pending
            .lock()
            .expect("Edge pending lock poisoned");
        if self.finished
            || self.failed.is_cancelled()
            || self.session.is_closed()
            || tokio::time::Instant::now() >= self.deadline
            || !pending.get(&self.id).is_some_and(|p| p.interactive)
        {
            return Err(EdgeError::new(
                Code::Unavailable,
                "Interactive command is no longer active.",
            ));
        }
        self.session
            .outbound
            .try_send(QueuedRequest::control(self.session.envelope(
                self.id,
                core_envelope::Body::StreamInput(
                    citadel_contracts::citadel::edge::v1::StreamInput { payload },
                ),
            )))
            .map_err(|_| {
                EdgeError::new(
                    Code::Unavailable,
                    "Edge terminal input queue is full or disconnected.",
                )
            })
    }
    pub fn id(&self) -> Uuid {
        self.id
    }
    pub async fn next(
        &mut self,
        cancellation: &CancellationToken,
    ) -> Result<Option<Vec<u8>>, EdgeError> {
        if self.finished {
            return Ok(None);
        }
        let result = tokio::select! {
            biased;
            () = cancellation.cancelled() => Err(EdgeError::new(Code::Cancelled, "Edge command canceled.")),
            () = self.session.closed() => Err(EdgeError::new(Code::Unavailable, "Edge session disconnected.")),
            () = self.failed.cancelled() => Err(self.failure.lock().expect("Edge failure lock poisoned").clone()
                .unwrap_or_else(|| EdgeError::new(Code::ResourceExhausted, "Edge command output limit was exceeded."))),
            () = tokio::time::sleep_until(self.deadline) => Err(EdgeError::new(Code::DeadlineExceeded, "Edge command timed out.")),
            item = self.receiver.recv() => Ok(item.map(|output| output.payload)),
        };
        if !matches!(result, Ok(Some(_))) {
            self.finished = true;
            self.session.cancel(self.id);
            self.receiver.close();
            while self.receiver.try_recv().is_ok() {
                self.discarded_output = true;
            }
        }
        result
    }
}
impl Drop for EdgeCommandStream {
    fn drop(&mut self) {
        if !self.finished {
            self.session.cancel(self.id);
        }
    }
}

fn node_command_allowed(kind: EdgeCommandKind) -> bool {
    use EdgeCommandKind::*;
    matches!(
        kind,
        PlatformCheckHealth
            | PlatformAgentUpdateInfo
            | PlatformAgentUpdateDrain
            | PlatformRefreshHostUpdates
            | PlatformGetInfo
            | PlatformStatsStream
            | PlatformDaemonEventsStream
            | ContainerList
            | ContainerLogsStream
            | ContainerInspect
            | ContainerObservePolicy
            | ContainerCheckAdmission
            | ContainerProcesses
            | ContainerCreate
            | ContainerStart
            | ContainerStop
            | ContainerPause
            | ContainerUnpause
            | ContainerRestart
            | ContainerDelete
            | ContainerStatsStream
            | ContainersStatsStream
            | ContainerExec
            | ContainerExecBinary
            | ImageGet
            | ImageList
            | ImageInspect
            | ImageExposedPorts
            | ImageCheckBuildHost
            | ImageReserveData
            | ImageReconcileData
            | VolumeList
            | VolumeInspect
            | VolumeCreate
            | VolumeDelete
            | NetworkList
            | NetworkInspect
    )
}

impl citadel_platforms::edge_management::EdgeSessionControl for EdgeRegistry {
    fn disconnect(&self, target: &EdgeTarget) {
        self.disconnect(target);
    }
    fn disconnect_platform(&self, id: Uuid) {
        self.disconnect_platform(id);
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn only_the_current_authenticated_target_supplies_transport_evidence() {
        let registry = EdgeRegistry::default();
        let target = EdgeTarget::platform(Uuid::now_v7());
        let agent = Uuid::now_v7();
        let protocol_version = citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION;
        let transport = IngressTransport::ReverseProxy {
            https_reported: true,
        };
        let (first, _outbound) = registry
            .prepare(
                target.clone(),
                agent,
                Some((protocol_version, transport.clone())),
            )
            .unwrap();
        assert!(registry.get(&target).is_err());
        registry.activate(&first).unwrap();
        assert_eq!(
            registry.get(&target).unwrap().connection,
            Some(EdgeConnection {
                connected_at: first.connected_at,
                protocol_version,
                transport
            })
        );
        assert!(
            registry
                .get(&EdgeTarget::node(target.platform_id, "worker".into()))
                .is_err()
        );
        let (second, _outbound) = registry.prepare(target.clone(), agent, None).unwrap();
        assert_eq!(registry.get(&target).unwrap().id, first.id);
        registry.activate(&second).unwrap();
        assert!(first.is_closed());
        assert!(!registry.remove(&first));
        assert!(registry.get(&target).unwrap().connection.is_none());
        second.close();
        assert!(registry.get(&target).is_err());
    }
}

#[cfg(test)]
mod preparation_ownership_tests {
    use super::*;
    #[tokio::test]
    async fn preparation_follows_encoded_payload_not_remote_stream() {
        let registry = EdgeRegistry::default();
        let (session, mut outbound) = registry
            .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
            .unwrap();
        let slots = Arc::new(Semaphore::new(2));
        let permit = slots.clone().acquire_owned().await.unwrap();
        let _command = session
            .command_with_preparation(
                EdgeCommandKind::ImageBuildStream,
                vec![0; 12 * 1024 * 1024],
                Duration::from_secs(30),
                true,
                Some(permit),
            )
            .unwrap();
        assert_eq!(slots.available_permits(), 1);
        let payload = outbound.recv().await.unwrap();
        assert_eq!(
            slots.available_permits(),
            1,
            "encoder still owns the payload"
        );
        drop(payload);
        outbound.encoding_finished();
        assert_eq!(slots.available_permits(), 2);
        assert_eq!(session.pending_count(), 1, "remote build still executing");
    }
}

#[cfg(test)]
mod error_tests {
    use super::EdgeError;
    use citadel_platforms::RuntimeErrorKind::*;
    #[test]
    fn command_failures_preserve_retry_and_cancellation() {
        for (wire, kind, retry) in [
            ("aborted", Conflict, false),
            ("failed_precondition", InvalidRequest, false),
            ("unavailable", Unavailable, true),
            ("permanent_unavailable", Unavailable, false),
            ("docker_timeout", Timeout, true),
            ("deadline_exceeded", Timeout, false),
            ("data_loss", Remote, false),
            ("cancelled", Cancelled, false),
        ] {
            let error = EdgeError::remote(wire).runtime();
            assert_eq!((error.kind, error.retryable), (kind, retry));
        }
    }
}
