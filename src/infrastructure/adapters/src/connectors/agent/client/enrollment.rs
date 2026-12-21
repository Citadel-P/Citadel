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
    file_epoch: u64,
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

struct FileUpdate {
    epoch: u64,
    changes: DirectPolicies,
    parsed: DirectResult<()>,
}

impl State {
    fn restrict(&mut self, target: DirectTarget) -> &Pin {
        if let Some(token) = self.signed.remove(&target).and_then(|v| v.upgrade()) {
            token.cancel()
        }
        self.pins.entry(target).or_insert_with(|| Pin {
            key: tokio::sync::watch::channel((None, CancellationToken::new())).0,
            evidence: Default::default(),
            retired: CancellationToken::new(),
        })
    }
    fn publish(&mut self, target: DirectTarget, policy: DirectPolicy) -> DirectResult<()> {
        let key = validate(&policy)?;
        if policy.mode() == "Signed" {
            if let Some(old) = self.pins.remove(&target) {
                old.retired.cancel();
                old.key.borrow().1.cancel();
            }
        } else {
            let pin = self.restrict(target);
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
        self.policies.insert(target, policy);

        Ok(())
    }
}

fn file_revocation() -> DirectPolicy {
    DirectPolicy {
        file: true,
        revoked: true,
        ..Default::default()
    }
}

impl Registry {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
        if current.revision != policy.revision || current.file != policy.file {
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
        self.state().publish(target, policy)?;
        self.changes.send_replace(());
        Ok(())
    }
    // Restrict access immediately, even when another writer owns the database
    // transaction. A revision-zero tombstone also fences the first Signed lease.
    fn stage_file(&self, text: Option<&str>) -> FileUpdate {
        let (mut changes, mut parsed) = match text.map(pins).transpose() {
            Ok(policies) => (policies.unwrap_or_default(), Ok(())),
            Err(error) => (DirectPolicies::new(), Err(error)),
        };
        let mut state = self.state();
        state.file_epoch = state.file_epoch.wrapping_add(1);
        for (target, current) in &state.policies {
            if !current.file {
                if changes.remove(target).is_some() {
                    parsed = Err(RuntimeCapabilityError::new(
                        RuntimeErrorKind::Conflict,
                        "Direct policy is managed through Agent Setup.",
                        false,
                    ));
                }
                continue;
            }
            let entry = changes.entry(*target).or_insert_with(file_revocation);
            if current.public_key == entry.public_key
                && current.revoked == entry.revoked
                && !state
                    .pins
                    .get(target)
                    .is_some_and(|pin| pin.key.borrow().1.is_cancelled())
            {
                changes.remove(target);
            }
        }
        for &target in changes.keys() {
            state.policies.entry(target).or_insert_with(file_revocation);
            state.restrict(target).key.borrow().1.cancel();
        }
        FileUpdate {
            epoch: state.file_epoch,
            changes,
            parsed,
        }
    }

    async fn persist_file(&self, update: FileUpdate) -> DirectResult<()> {
        let FileUpdate {
            epoch,
            mut changes,
            mut parsed,
        } = update;
        let _guard = self.writes.lock().await;
        {
            let state = self.state();
            if state.file_epoch != epoch {
                return Ok(());
            }
            // A preceding transaction may have advanced the revision or
            // committed the first explicit UI policy while this batch waited.
            changes.retain(|target, policy| {
                let current = &state.policies[target];
                if !current.file {
                    parsed = Err(RuntimeCapabilityError::new(
                        RuntimeErrorKind::Conflict,
                        "Direct policy is managed through Agent Setup.",
                        false,
                    ));
                    return false;
                }
                policy.revision = current.revision;
                true
            });
        }
        if changes.is_empty() {
            return parsed;
        }
        if let Some(store) = &self.store {
            changes = store.save_batch(changes).await?;
        } else {
            for policy in changes.values_mut() {
                policy.revision += 1;
            }
        }
        let mut state = self.state();
        if state.file_epoch != epoch {
            // Keep the committed revisions for the next compare-and-swap.
            // A later file has already fenced these pins. Never reactivate them.
            state.policies.extend(changes);
            return Ok(());
        }
        for (target, policy) in changes {
            state.publish(target, policy)?;
        }
        drop(state);
        self.changes.send_replace(());
        parsed
    }

    async fn sync_file(&self, text: Option<&str>) -> DirectResult<()> {
        self.persist_file(self.stage_file(text)).await
    }
}
impl AgentRequestSigner {
    pub fn with_enrollments(mut self, text: &str) -> DirectResult<Self> {
        self.pins = Default::default();
        for (target, policy) in pins(text)? {
            self.pins.state().publish(target, policy)?;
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
            self.pins.state().publish(target, policy)?;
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
        let FileUpdate {
            changes,
            parsed,
            epoch,
        } = self.signer.pins.stage_file(Some(text));
        if !changes.is_empty() {
            let mut state = self.signer.pins.state();
            if state.file_epoch != epoch {
                return Ok(());
            }
            for (target, policy) in changes {
                state.publish(target, policy)?;
            }
            drop(state);
            self.signer.pins.changes.send_replace(());
        }
        parsed
    }
    pub async fn monitor_direct_enrollments(
        self,
        path: std::path::PathBuf,
        stop: CancellationToken,
    ) -> std::io::Result<()> {
        let registry = &self.signer.pins;
        let mut last = None;
        let mut poll = tokio::time::interval(std::time::Duration::from_secs(1));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Keep polling during slow storage. At most one transaction and the
        // latest replacement are retained, even through repeated file changes.
        let mut writing = None;
        let mut next = None;
        loop {
            if writing.is_none() {
                writing = next
                    .take()
                    .map(|update| Box::pin(registry.persist_file(update)));
            }
            tokio::select! {
                () = stop.cancelled() => break,
                result = async { writing.as_mut().unwrap().await }, if writing.is_some() => {
                    writing = None;
                    if let Err(error) = result {
                        if next.is_none() {
                            last = None;
                        }
                        tracing::error!(%error,"Direct Agent enrollment reload failed");
                    }
                }
                _ = poll.tick() => {
                    let text = tokio::select! {
                        () = stop.cancelled() => break,
                        result = tokio::fs::read_to_string(&path) => result.unwrap_or_default(),
                    };
                    if last.as_ref() != Some(&text) {
                        next = Some(registry.stage_file(Some(&text)));
                        last = Some(text);
                    }
                }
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
