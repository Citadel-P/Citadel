//! Registry identity separates logins. Private endpoints can additionally
//! resolve to a different registry on every Docker host.
use chrono::{DateTime, Utc};
use citadel_primitives::auto_update::{
    ImageDigestObservation as ImageDigestEntry, ImageUpdateScopes,
};
use std::{collections::BTreeMap, sync::Mutex};
use uuid::Uuid;

const TTL: chrono::Duration = ImageDigestEntry::TTL;
const MAX_ENTRIES: usize = 4096;
const LOW_WATER_MARK: usize = 3584;
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RegistryIdentity {
    registry: Uuid,
    platform: Option<Uuid>,
}

impl RegistryIdentity {
    pub(super) fn public_endpoint(&self) -> bool {
        self.platform.is_none()
    }
}

pub(crate) fn identity(platform: Uuid, registry: Uuid, reference: &str) -> RegistryIdentity {
    let platform = match citadel_platforms::image_reference::reference_host(reference).as_str() {
        "docker.io"
        | "ghcr.io"
        | "quay.io"
        | "registry.k8s.io"
        | "mcr.microsoft.com"
        | "public.ecr.aws"
        | "registry.gitlab.com" => None,
        _ => Some(platform),
    };
    RegistryIdentity { registry, platform }
}
type DigestKey = (RegistryIdentity, String, String);
type MetadataSlot = std::sync::Arc<tokio::sync::Mutex<super::image_updates::MetadataAttempt>>;
#[derive(Default)]
pub struct ImageDigestCache {
    pub(super) releases: super::image_releases::ReleaseCache,
    metadata: Mutex<BTreeMap<super::image_updates::MetadataKey, MetadataSlot>>,
    ready: std::sync::atomic::AtomicBool,
    completed: tokio::sync::Notify,
    entries: Mutex<BTreeMap<DigestKey, ImageDigestEntry>>,
}
impl ImageDigestCache {
    // Optional lookups must not evict other observations to recreate a missing slot.
    pub(super) fn cached_metadata(
        &self,
        key: &super::image_updates::MetadataKey,
    ) -> Option<MetadataSlot> {
        self.metadata
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned()
    }

    pub(crate) fn metadata_slot(
        &self,
        key: super::image_updates::MetadataKey,
    ) -> Result<MetadataSlot, citadel_platforms::RuntimeCapabilityError> {
        let mut slots = self.metadata.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = slots.get(&key) {
            return Ok(slot.clone());
        }
        if slots.len() >= MAX_ENTRIES {
            if let Some(old) = slots
                .iter()
                .find(|(_, v)| std::sync::Arc::strong_count(v) == 1)
                .map(|(k, _)| k.clone())
            {
                slots.remove(&old);
            } else {
                return Err(citadel_platforms::RuntimeCapabilityError::new(
                    citadel_platforms::RuntimeErrorKind::Unavailable,
                    "Registry metadata checks are busy.",
                    false,
                ));
            }
        }
        let slot = std::sync::Arc::new(tokio::sync::Mutex::new(
            super::image_updates::MetadataAttempt::default(),
        ));
        slots.insert(key, slot.clone());
        Ok(slot)
    }

    pub(crate) fn mark_ready(&self) {
        self.ready.store(true, std::sync::atomic::Ordering::Release);
        self.completed.notify_waiters();
    }
    pub(crate) async fn wait_ready(&self, cancel: &tokio_util::sync::CancellationToken) -> bool {
        loop {
            let completed = self.completed.notified();
            tokio::pin!(completed);
            completed.as_mut().enable();
            if self.ready.load(std::sync::atomic::Ordering::Acquire) {
                return true;
            }
            tokio::select! {()=cancel.cancelled()=>return false, _=completed=>{}}
        }
    }
    pub(crate) async fn current(
        &self,
        pool: &sqlx::PgPool,
        scopes: &mut ImageUpdateScopes,
        platform: Uuid,
        registry: Uuid,
        reference: &str,
    ) -> Option<ImageDigestEntry> {
        if registry.is_nil() {
            return self.get_revision(platform, registry, reference, "anonymous");
        }
        let scope = match scopes.entry(registry) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let scope =
                    crate::persistence::postgres::registries::pull_configuration::load_scope(
                        pool, registry,
                    )
                    .await
                    .ok()??;
                entry.insert(scope)
            }
        };
        let canonical = super::credentials::scan_reference(scope, reference).ok()?;
        self.get_revision(platform, registry, &canonical, &scope.revision)
    }
    pub(crate) fn get_revision(
        &self,
        platform: Uuid,
        registry: Uuid,
        reference: &str,
        revision: &str,
    ) -> Option<ImageDigestEntry> {
        self.get(platform, registry, reference)
            .filter(|entry| entry.revision == revision)
    }

    // A failed refresh must not authorize auto-apply from an older observation.
    pub(crate) fn failed(
        &self,
        platform: Uuid,
        registry: Uuid,
        reference: &str,
        revision: &str,
        started: DateTime<Utc>,
    ) {
        if let Some(key) = key(platform, registry, reference) {
            let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if entries
                .get(&key)
                .is_some_and(|entry| entry.revision == revision && entry.checked_at <= started)
            {
                entries.remove(&key);
            }
        }
    }
    pub fn get(&self, platform: Uuid, registry: Uuid, reference: &str) -> Option<ImageDigestEntry> {
        self.get_at(platform, registry, reference, Utc::now())
    }
    fn get_at(
        &self,
        platform: Uuid,
        registry: Uuid,
        reference: &str,
        now: DateTime<Utc>,
    ) -> Option<ImageDigestEntry> {
        let key = key(platform, registry, reference)?;
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if entries.get(&key).is_some_and(|entry| !entry.is_fresh(now)) {
            entries.remove(&key);
        }
        entries.get(&key).cloned()
    }
    #[cfg(test)]
    fn set(
        &self,
        platform: Uuid,
        registry: Uuid,
        reference: &str,
        digest: String,
        checked_at: DateTime<Utc>,
    ) {
        self.set_revision(
            platform,
            registry,
            String::new(),
            reference,
            digest,
            checked_at,
        )
    }
    pub(crate) fn set_revision(
        &self,
        platform: Uuid,
        registry: Uuid,
        revision: String,
        reference: &str,
        digest: String,
        checked_at: DateTime<Utc>,
    ) {
        let Some(key) = key(platform, registry, reference) else {
            return;
        };
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if entries
            .get(&key)
            .is_some_and(|entry| entry.checked_at > checked_at)
        {
            return;
        }
        entries.insert(
            key,
            ImageDigestEntry {
                digest,
                checked_at,
                revision,
            },
        );
        if entries.len() > MAX_ENTRIES {
            entries.retain(|_, entry| checked_at - entry.checked_at <= TTL);
            if entries.len() > MAX_ENTRIES {
                let mut oldest: Vec<_> = entries
                    .iter()
                    .map(|(key, entry)| (entry.checked_at, key.clone()))
                    .collect();
                oldest.sort();
                for (_, key) in oldest.into_iter().take(entries.len() - LOW_WATER_MARK) {
                    entries.remove(&key);
                }
            }
        }
    }
}
pub(crate) fn key(platform: Uuid, registry: Uuid, reference: &str) -> Option<DigestKey> {
    let reference = reference.trim();
    if reference.is_empty() || reference.contains('@') {
        return None;
    }
    let (repository, tag) = reference
        .rsplit_once(':')
        .filter(|(_, tag)| !tag.contains('/'))
        .unwrap_or((reference, "latest"));
    if repository.is_empty() || tag.is_empty() {
        return None;
    }
    Some((
        identity(platform, registry, reference),
        repository.into(),
        tag.into(),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn initial_scan_barrier_wakes_all_consumers_and_honors_cancellation() {
        let cache = ImageDigestCache::default();
        let cancel = tokio_util::sync::CancellationToken::new();
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(10),
                cache.wait_ready(&cancel)
            )
            .await
            .is_err()
        );
        cancel.cancel();
        assert!(!cache.wait_ready(&cancel).await);
        let cancel = tokio_util::sync::CancellationToken::new();
        let (a, b, ()) = tokio::join!(
            cache.wait_ready(&cancel),
            cache.wait_ready(&cancel),
            async {
                tokio::task::yield_now().await;
                cache.mark_ready();
            }
        );
        assert!(a && b);
    }
    #[test]
    fn cache_expires_after_one_day_and_preserves_newer_observations() {
        let cache = ImageDigestCache::default();
        let registry = Uuid::now_v7();
        let now = Utc::now();
        cache.set(Uuid::nil(), registry, "nginx", "new".into(), now);
        cache.set(
            Uuid::nil(),
            registry,
            "nginx:latest",
            "old".into(),
            now - chrono::Duration::seconds(1),
        );
        assert_eq!(
            cache
                .get_at(Uuid::nil(), registry, "nginx:latest", now)
                .unwrap()
                .digest,
            "new"
        );
        assert!(
            cache
                .get_at(
                    Uuid::nil(),
                    registry,
                    "nginx",
                    now + TTL + chrono::Duration::seconds(1)
                )
                .is_none()
        );
        assert!(
            cache
                .get(Uuid::nil(), registry, "nginx@sha256:123")
                .is_none()
        );
    }
    #[test]
    fn delayed_pre_rotation_result_cannot_displace_a_new_revision() {
        let cache = ImageDigestCache::default();
        let registry = Uuid::now_v7();
        let first = Utc::now();
        let second = first + chrono::Duration::seconds(1);
        cache.set_revision(
            Uuid::nil(),
            registry,
            "1:2".into(),
            "team/app",
            "new".into(),
            second,
        );
        cache.set_revision(
            Uuid::nil(),
            registry,
            "1:1".into(),
            "team/app:latest",
            "old".into(),
            first,
        );
        let entry = cache
            .get_at(Uuid::nil(), registry, "team/app", second)
            .unwrap();
        assert_eq!(
            (entry.revision.as_str(), entry.digest.as_str()),
            ("1:2", "new")
        );
    }
    #[test]
    fn compaction_is_bounded_and_keeps_recent_entries() {
        let cache = ImageDigestCache::default();
        let registry = Uuid::now_v7();
        let now = Utc::now();
        for i in 0..=MAX_ENTRIES {
            cache.set(
                Uuid::nil(),
                registry,
                &format!("image-{i}"),
                "digest".into(),
                now + chrono::Duration::seconds(i as i64),
            );
        }
        assert_eq!(cache.entries.lock().unwrap().len(), LOW_WATER_MARK);
        assert!(cache.get(Uuid::nil(), registry, "image-0").is_none());
        assert!(
            cache
                .get(Uuid::nil(), registry, &format!("image-{MAX_ENTRIES}"))
                .is_some()
        );
    }
}
