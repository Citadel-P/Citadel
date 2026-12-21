//! Durable policy is separate from connection credentials. Signed clients hold
//! weakly indexed leases so first enrollment can fence existing callers.
use super::{AgentClient, AgentRequestSigner, RuntimeCapabilityError, invalid_address};
use base64::{Engine, engine::general_purpose::STANDARD};
use citadel_agent_auth::VerifyingKey;
use citadel_platforms::{
    RuntimeErrorKind,
    management::{
        DirectPolicies, DirectPolicy, DirectPolicyStore, DirectResult, DirectStatus, DirectTarget,
    },
};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(super) struct Evidence {
    pub proofs: AtomicU64,
    pub failures: AtomicU64,
    active: Mutex<Vec<Weak<Observation>>>,
}

pub(super) struct Observation {
    at: i64,
    generation: super::session::Generation,
    retired: [CancellationToken; 3],
}

impl Evidence {
    // Registration and setup reads are rare. Avoid tracking work on the RPC
    // path, and never let a status query keep a connection alive.
    pub fn connected(
        &self,
        generation: super::session::Generation,
        retired: [CancellationToken; 3],
    ) -> Arc<Observation> {
        let session = Arc::new(Observation {
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64,
            generation,
            retired,
        });
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        active.retain(|entry| entry.strong_count() > 0);
        active.push(Arc::downgrade(&session));
        self.proofs.fetch_add(1, Ordering::Relaxed);
        session
    }
    fn latest(&self) -> Option<i64> {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|s| {
                !s.generation.stale() && !s.retired.iter().any(CancellationToken::is_cancelled)
            })
            .map(|s| s.at)
            .max()
    }
}
#[derive(Clone)]
pub(super) struct Pin {
    pub key: tokio::sync::watch::Sender<(Option<VerifyingKey>, CancellationToken)>,
    pub retired: CancellationToken,
    pub evidence: Arc<Evidence>,
}
#[derive(Default)]
struct State {
    policies: DirectPolicies,
    pins: HashMap<DirectTarget, Pin>,
    signed: HashMap<DirectTarget, Weak<CancellationToken>>,
}
#[derive(Default)]
pub(super) struct Registry {
    state: Mutex<State>,
    store: Option<Arc<dyn DirectPolicyStore>>,
    writes: tokio::sync::Mutex<()>,
    pub changes: tokio::sync::watch::Sender<()>,
}
fn validate(policy: &DirectPolicy) -> DirectResult<Option<VerifyingKey>> {
    policy
        .public_key
        .as_ref()
        .map(|encoded| {
            let invalid = || invalid_address("Expected a complete Base64 Direct Agent public key");
            if encoded.len() != citadel_agent_auth::PUBLIC_KEY_LEN.div_ceil(3) * 4 {
                return Err(invalid());
            }
            let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
            VerifyingKey::from_bytes(&bytes).map_err(|_| invalid())
        })
        .transpose()
}
fn pins(text: &str) -> DirectResult<DirectPolicies> {
    let mut result = DirectPolicies::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        let invalid = || invalid_address("Invalid or duplicate Direct Agent enrollment");
        let (target, value) = line.split_once('=').ok_or_else(invalid)?;
        let pool = target.starts_with("BuildAgentPool/");
        let id = target
            .strip_prefix("BuildAgentPool/")
            .unwrap_or(target)
            .parse::<uuid::Uuid>()
            .ok()
            .filter(|v| !v.is_nil())
            .ok_or_else(invalid)?;
        let revoked = value == "revoked";
        let policy = DirectPolicy {
            file: true,
            public_key: (!revoked).then(|| value.to_owned()),
            revoked,
            revision: 0,
        };
        validate(&policy)?;
        if result.insert(DirectTarget { id, pool }, policy).is_some() {
            return Err(invalid());
        }
    }
    if result.is_empty() {
        return Err(invalid_address("Empty Direct Agent enrollment file"));
    }
    Ok(result)
}

impl Registry {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn publish(&self, target: DirectTarget, policy: DirectPolicy) -> DirectResult<()> {
        let key = validate(&policy)?;
        let mut state = self.state();
        if policy.mode() == "Signed" {
            if let Some(old) = state.pins.remove(&target) {
                old.retired.cancel();
                old.key.borrow().1.cancel();
            }
        } else {
            if let Some(token) = state.signed.remove(&target).and_then(|v| v.upgrade()) {
                token.cancel()
            }
            let pin = state.pins.entry(target).or_insert_with(|| Pin {
                key: tokio::sync::watch::channel((None, CancellationToken::new())).0,
                evidence: Default::default(),
                retired: CancellationToken::new(),
            });
            pin.key.send_if_modified(|(old, stop)| {
                if !stop.is_cancelled()
                    && old.as_ref().map(VerifyingKey::as_bytes)
                        == key.as_ref().map(VerifyingKey::as_bytes)
                {
                    return false;
                }
                stop.cancel();
                *stop = CancellationToken::new();
                *old = key;
                true
            });
        }
        state.policies.insert(target, policy);

        Ok(())
    }
    fn status(&self, target: DirectTarget) -> DirectStatus {
        let state = self.state();
        let policy = state.policies.get(&target).cloned().unwrap_or_default();
        let mut status = DirectStatus {
            policy,
            ..Default::default()
        };
        if let Some(pin) = state.pins.get(&target) {
            let evidence = &pin.evidence;
            status.authenticated_at = evidence.latest();
            status.active = status.authenticated_at.is_some();
            status.proofs = evidence.proofs.load(Ordering::Relaxed);
            status.failures = evidence.failures.load(Ordering::Relaxed);
        }
        status
    }
    async fn save(&self, target: DirectTarget, mut policy: DirectPolicy) -> DirectResult<()> {
        let _guard = self.writes.lock().await;
        validate(&policy)?;
        let current = self.status(target).policy;
        if current.revision != policy.revision
            || (current.revision != 0 && current.file != policy.file)
        {
            return Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::Conflict,
                "Policy is externally managed or changed. Refresh Agent Setup.",
                false,
            ));
        }
        if let Some(store) = &self.store {
            policy.revision = store.save(target, policy.clone()).await?;
        } else {
            policy.revision += 1
        }
        self.publish(target, policy)?;
        self.changes.send_replace(());
        Ok(())
    }
    fn file_updates(&self, text: Option<&str>) -> (DirectPolicies, DirectResult<()>) {
        let parse = text.map(pins).transpose().map(Option::unwrap_or_default);
        let mut next = parse.as_ref().cloned().unwrap_or_default();
        let state = self.state();
        for (target, current) in &state.policies {
            if !current.file {
                continue;
            }
            let entry = next.entry(*target).or_insert_with(|| DirectPolicy {
                revoked: true,
                file: true,
                ..Default::default()
            });
            if current.public_key == entry.public_key
                && current.revoked == entry.revoked
                && !state
                    .pins
                    .get(target)
                    .is_some_and(|pin| pin.key.borrow().1.is_cancelled())
            {
                next.remove(target);
            } else {
                entry.revision = current.revision;
            }
        }
        (next, parse.map(|_| ()))
    }
    async fn sync_file(&self, text: Option<&str>) -> DirectResult<()> {
        let _guard = self.writes.lock().await;
        let (mut changes, mut result) = self.file_updates(text);
        // Fence the entire old generation before any I/O. Failed writes leave
        // these tokens cancelled and file_updates will retry even a restored key.
        {
            let state = self.state();
            changes.retain(|target, _| {
                if state.policies.get(target).is_some_and(|p| !p.file) {
                    result = Err(RuntimeCapabilityError::new(
                        RuntimeErrorKind::Conflict,
                        "Direct policy is managed through Agent Setup.",
                        false,
                    ));
                    return false;
                }
                if let Some(pin) = state.pins.get(target) {
                    pin.key.borrow().1.cancel();
                }
                true
            });
        }
        if changes.is_empty() {
            return result;
        }
        if let Some(store) = &self.store {
            changes = store.save_batch(changes).await?;
        } else {
            for policy in changes.values_mut() {
                policy.revision += 1;
            }
        }
        for (target, policy) in changes {
            self.publish(target, policy)?;
        }
        self.changes.send_replace(());
        result
    }
}
impl AgentRequestSigner {
    pub fn with_enrollments(mut self, text: &str) -> DirectResult<Self> {
        self.pins = Default::default();
        for (target, policy) in pins(text)? {
            self.pins.publish(target, policy)?;
        }
        Ok(self)
    }
    pub async fn with_policy_store(
        mut self,
        store: Arc<dyn DirectPolicyStore>,
        enrollments_file: Option<&std::path::Path>,
    ) -> DirectResult<Self> {
        let policies = store.load().await?;
        self.pins = Arc::new(Registry {
            store: Some(store),
            ..Default::default()
        });
        for (target, policy) in policies {
            self.pins.publish(target, policy)?;
        }
        let text = if let Some(path) = enrollments_file {
            Some(
                tokio::fs::read_to_string(path)
                    .await
                    .map_err(|_| invalid_address("Cannot read Direct enrollments file"))?,
            )
        } else {
            None
        };
        self.pins.sync_file(text.as_deref()).await?;
        Ok(self)
    }
    pub(crate) fn status(&self, target: DirectTarget) -> DirectStatus {
        self.pins.status(target)
    }
    pub(crate) async fn change(
        &self,
        target: DirectTarget,
        policy: DirectPolicy,
    ) -> DirectResult<()> {
        if policy.file || target.id.is_nil() || policy.revoked && policy.public_key.is_some() {
            return Err(invalid_address("Invalid Direct policy"));
        }
        self.pins.save(target, policy).await
    }
    pub(super) fn is_bound(&self) -> bool {
        self.pins.state().pins.contains_key(&self.target)
    }
    pub(super) fn pin(&self) -> Option<Pin> {
        self.pins.state().pins.get(&self.target).cloned()
    }
    pub(super) fn lease(&self) -> Result<Arc<CancellationToken>, Pin> {
        let mut state = self.pins.state();
        if let Some(pin) = state.pins.get(&self.target) {
            return Err(pin.clone());
        }
        if let Some(token) = state.signed.get(&self.target).and_then(Weak::upgrade) {
            return Ok(token);
        }
        if state.signed.len() >= 1024 {
            state.signed.retain(|_, v| v.strong_count() > 0);
        }
        let token = Arc::new(CancellationToken::new());
        state.signed.insert(self.target, Arc::downgrade(&token));
        Ok(token)
    }
}
impl AgentClient {
    pub(crate) fn policy_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.signer.pins.changes.subscribe()
    }
    pub(crate) fn retired(&self) -> bool {
        self.channel.retired()
    }
    pub fn reload_direct_enrollments(&self, text: &str) -> DirectResult<()> {
        if self.signer.pins.store.is_some() {
            return Err(invalid_address("Use persisted Direct policies"));
        }
        let (changes, parsed) = self.signer.pins.file_updates(Some(text));
        if !changes.is_empty() {
            for (target, policy) in changes {
                self.signer.pins.publish(target, policy)?;
            }
            self.signer.pins.changes.send_replace(());
        }
        parsed
    }
    pub async fn monitor_direct_enrollments(
        self,
        path: std::path::PathBuf,
        stop: CancellationToken,
    ) -> std::io::Result<()> {
        let mut last = None;
        loop {
            let read = tokio::select! {
                () = stop.cancelled() => break,
                result = tokio::fs::read_to_string(&path) => result,
            };
            let text = read.unwrap_or_default();
            if last.as_ref() != Some(&text) {
                match self.signer.pins.sync_file(Some(&text)).await {
                    Ok(()) => last = Some(text),
                    Err(error) => {
                        last = None;
                        tracing::error!(%error,"Direct Agent enrollment reload failed")
                    }
                }
            }
            tokio::select! {
                () = stop.cancelled() => break,
                () = tokio::time::sleep(std::time::Duration::from_secs(1)) => {},
            }
        }
        for pin in self.signer.pins.state().pins.values() {
            pin.key.borrow().1.cancel()
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::agent::client::AgentRequestSigner;
    use std::time::Duration;

    #[tokio::test]
    async fn new_policies_fence_stale_clones_without_crossing_target_kinds() {
        citadel_tls::ensure_provider().unwrap();
        let id = uuid::Uuid::now_v7();
        let target = DirectTarget { id, pool: false };
        let pool = DirectTarget { id, pool: true };
        let signer = AgentRequestSigner::from_bytes(&[3; 32]).unwrap();
        let key = AgentRequestSigner::from_bytes(&[4; 32])
            .unwrap()
            .public_key_base64();
        let base = AgentClient::lazy(
            "https://localhost",
            signer.clone(),
            Duration::from_secs(3),
            false,
        )
        .unwrap();
        let platform = base.at_address("https://localhost", id).unwrap();
        let builder = platform.at_target("https://localhost", pool).unwrap();
        signer
            .change(
                pool,
                DirectPolicy {
                    public_key: Some(key.clone()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(!platform.retired());
        assert!(builder.retired());
        assert!(!Arc::ptr_eq(&platform.health, &builder.health));
        let next = platform.at_target("https://localhost", pool).unwrap();
        assert_ne!(
            next.signer.session_audience,
            platform.signer.session_audience
        );
        assert!(
            signer
                .pins
                .sync_file(Some(&format!("BuildAgentPool/{id}=revoked")))
                .await
                .is_err()
        );
        assert!(!next.signer.pin().unwrap().key.borrow().1.is_cancelled());
        signer
            .change(
                pool,
                DirectPolicy {
                    revision: 1,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(next.retired());
        signer
            .change(
                pool,
                DirectPolicy {
                    revoked: true,
                    revision: 2,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            platform.for_target("https://localhost", pool, &CancellationToken::new()).await,
            Err(error) if error.kind == RuntimeErrorKind::Authentication
        ));
        assert_eq!(signer.status(target).policy.revision, 0);
        signer
            .pins
            .sync_file(Some(&format!("{id}={key}")))
            .await
            .unwrap();
        assert!(platform.retired());
        let latest = base.at_address("https://localhost", id).unwrap();
        assert!(!latest.retired());
        let old = latest.clone();
        let changed = latest.with_ca_certificate(Some(Arc::from(&b"invalid"[..])));
        assert!(changed.is_err());
        assert!(!old.retired());
    }

    #[tokio::test]
    async fn reload_fences_only_changed_identities_and_never_relaxes_policy() {
        citadel_tls::ensure_provider().unwrap();
        let first = uuid::Uuid::now_v7();
        let second = uuid::Uuid::now_v7();
        let key = |n| {
            AgentRequestSigner::from_bytes(&[n; 32])
                .unwrap()
                .public_key_base64()
        };
        let a = key(1);
        let b = key(2);
        let text = format!("{first}={a}\n{second}={b}");
        assert!(pins(&format!("{text}\n{first}=revoked")).is_err());
        assert!(pins(&format!("{first}=AAAA")).is_err());
        let signer = AgentRequestSigner::from_bytes(&[3; 32])
            .unwrap()
            .with_enrollments(&text)
            .unwrap();
        let client =
            AgentClient::lazy("https://localhost", signer, Duration::from_secs(3), true).unwrap();
        let generation = |id| {
            let signer = client.signer.as_ref().clone().for_agent(id);
            signer.pin().unwrap().key.borrow().1.clone()
        };
        let old = generation(first);
        let unchanged = generation(second);
        let target = client.at_address("https://localhost", first).unwrap();
        let stale = target.clone();
        target.retire_direct_session();
        assert!(stale.channel.retired());
        assert!(
            !client
                .at_address("https://localhost", first)
                .unwrap()
                .channel
                .retired()
        );
        client.reload_direct_enrollments(&text).unwrap();
        assert!(!old.is_cancelled());
        client
            .reload_direct_enrollments(&format!("{first}={}\n{second}={b}", key(4)))
            .unwrap();
        assert!(old.is_cancelled());
        let rotated = generation(first);
        assert!(!rotated.is_cancelled());
        client
            .reload_direct_enrollments(&format!("{second}={b}"))
            .unwrap();
        assert!(rotated.is_cancelled());
        assert!(!unchanged.is_cancelled());
        assert!(client.at_address("http://localhost", first).is_err());
        assert!(client.reload_direct_enrollments("").is_err());
        assert!(unchanged.is_cancelled());
    }
}
