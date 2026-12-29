//! Registry authorization and transport adapters for image metadata checks.
use super::digest_cache::ImageDigestCache;
use crate::connectors::routing::platforms::runtime::Runtime;
use citadel_contracts::citadel::images::v1 as wire;
use citadel_platforms::{RuntimeCapabilityError, RuntimeErrorKind, image_updates::*};
use citadel_primitives::ActorId;
use citadel_registries::{RegistryListFilter, RegistryRepository, RegistryStatus};
use futures_util::future::BoxFuture;
use tokio::{sync::OnceCell, time::Instant};

use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub struct ImageUpdateAdapter {
    pub credentials: Option<std::sync::Arc<citadel_credentials::CredentialService>>,
    pub pool: sqlx::PgPool,
    pub runtime: crate::connectors::routing::platforms::runtime::PlatformRuntimeRouter,
    pub cache: Arc<ImageDigestCache>,
}
pub(crate) type MetadataKey = (
    super::digest_cache::RegistryIdentity,
    String,
    String,
    ImagePlatform,
);
fn metadata_key(
    platform: Uuid,
    registry: &ImageUpdateRegistry,
    reference: &str,
    target: &ImagePlatform,
) -> MetadataKey {
    (
        super::digest_cache::identity(platform, registry.id, reference),
        reference.to_owned(),
        registry.revision.clone(),
        target.clone(),
    )
}
#[derive(Default)]
pub struct MetadataAttempt {
    // Optional config reads must never hold the digest check lock during I/O.
    config: Arc<OnceCell<Result<ImageMetadata, Instant>>>,
    anonymous: bool,
    pub completed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub result: Option<Result<RegistryImageObservation, (RuntimeErrorKind, String)>>,
}
impl MetadataAttempt {
    // Waiters share a completed attempt. Only successes live as long as
    // the immutable observation. No provider error text is retained.
    fn config_for(&mut self, started: Instant) -> Arc<OnceCell<Result<ImageMetadata, Instant>>> {
        if matches!(self.config.get(), Some(Err(at)) if *at < started) {
            self.config = Default::default();
        }
        self.config.clone()
    }

    fn reusable(&self, reference: &str, requested: chrono::DateTime<chrono::Utc>) -> bool {
        self.completed_at.is_some_and(|at| {
            at >= requested
                || (reference.contains('@')
                    && requested - at < chrono::Duration::days(1)
                    && self.result.as_ref().is_some_and(Result::is_ok))
        })
    }
}
impl ImageUpdateAdapter {
    pub(super) async fn check_revision(
        &self,
        registry: &ImageUpdateRegistry,
    ) -> Result<(), RuntimeCapabilityError> {
        if !registry.id.is_nil()
            && crate::persistence::postgres::registries::pull_configuration::current_revision(
                &self.pool,
                registry.id,
            )
            .await
            .map_err(|_| failure("Registry configuration is unavailable."))?
            .as_ref()
                != Some(&registry.revision)
        {
            return Err(failure("Registry changed during inspection."));
        }
        Ok(())
    }

    pub(crate) async fn load_registry(
        &self,
        id: Uuid,
    ) -> Result<ImageUpdateRegistry, RuntimeCapabilityError> {
        crate::persistence::postgres::registries::pull_configuration::load_scope(&self.pool, id)
            .await
            .map_err(|_| failure("Registry configuration is unavailable."))?
            .ok_or_else(|| failure("Registry configuration is unavailable."))
    }
}
impl ImageUpdateAdapter {
    async fn auth(
        &self,
        registry: &ImageUpdateRegistry,
        reference: &str,
    ) -> Result<Option<zeroize::Zeroizing<String>>, RuntimeCapabilityError> {
        Ok(if registry.id.is_nil() {
            None
        } else {
            let configuration = crate::persistence::postgres::registries::pull_configuration::load(
                &self.pool,
                registry.id,
            )
            .await
            .map_err(|_| failure("Registry configuration is unavailable."))?
            .ok_or_else(|| failure("Registry configuration is unavailable."))?;
            if configuration.status == "Disabled" || configuration.revision() != registry.revision {
                return Err(failure("Registry configuration changed. Check again."));
            }
            crate::connectors::registries::credentials::registry_auth(
                &configuration,
                self.credentials.as_deref(),
                reference,
            )
            .await
            .map_err(|_| failure("Registry credentials are unavailable."))?
        })
    }

    /// The optional pass can only inspect a manifest already bound to this
    /// immutable image and platform by the mandatory comparison.
    pub(super) async fn fill_metadata(
        &self,
        platform: Uuid,
        registry: &ImageUpdateRegistry,
        reference: &str,
        target: &ImagePlatform,
        observed: &mut RegistryImageObservation,
        cancel: &CancellationToken,
    ) -> bool {
        let started = Instant::now();
        let Some(slot) = self
            .cache
            .cached_metadata(&metadata_key(platform, registry, reference, target))
        else {
            return false;
        };
        let (anonymous, config) = {
            let mut entry = slot.lock().await;
            let Some(Ok(saved)) = &entry.result else {
                return false;
            };
            if saved.index_digest != observed.index_digest
                || saved.manifest_digest != observed.manifest_digest
                || saved.config_digest != observed.config_digest
            {
                return false;
            }
            (entry.anonymous, entry.config_for(started))
        };
        drop(slot);
        if observed.index_digest != observed.manifest_digest
            && super::image_versions::needs_config(&observed.metadata)
        {
            let selected = citadel_platforms::image_reference::pin_to_digest(
                reference,
                Some(&observed.manifest_digest),
            );
            let read = async {
                let auth = self.auth(registry, &selected).await?;
                let result = self
                    .inspect(
                        platform,
                        None,
                        &selected,
                        target,
                        auth.as_deref().map(String::as_str),
                        Some(observed),
                        cancel,
                    )
                    .await?;
                if result.manifest_digest != observed.manifest_digest
                    || result.config_digest != observed.config_digest
                {
                    return Err(failure("The selected platform image changed."));
                }
                Ok(result.metadata)
            };
            let extra = config
                .get_or_init(|| async { read.await.map_err(|_| Instant::now()) })
                .await;
            if let Ok(extra) = extra {
                observed.metadata.labels.clone_from(&extra.labels);
                observed
                    .metadata
                    .rootfs_digest
                    .clone_from(&extra.rootfs_digest);
            }
        }
        anonymous
            && super::digest_cache::identity(platform, registry.id, reference).public_endpoint()
    }

    #[allow(clippy::too_many_arguments)]
    async fn inspect(
        &self,
        platform: Uuid,
        node: Option<&str>,
        reference: &str,
        target: &ImagePlatform,
        auth: Option<&str>,
        verified: Option<&RegistryImageObservation>,
        cancel: &CancellationToken,
    ) -> Result<RegistryImageObservation, RuntimeCapabilityError> {
        let runtime = self.runtime.resolve(platform, node, true, cancel).await?;
        let request = || wire::DistributionInspectRequest {
            image_name: reference.into(),
            auth: auth.map(str::to_owned),
            target_platform: Some(wire::OciPlatformResponse {
                os: target.os.clone(),
                architecture: target.architecture.clone(),
                variant: target.variant.clone(),
                ..Default::default()
            }),
        };
        let response: wire::DistributionInspectResponse = match runtime {
            Runtime::Local(docker) => {
                return docker
                    .inspect_image_metadata(reference, auth, target, verified, cancel)
                    .await;
            }
            Runtime::Agent(agent) => agent
                .node_agent_distribution(request(), cancel)
                .await
                .map_err(metadata_transport_error)?,
            Runtime::Edge(edge) => crate::connectors::agent::execution::unary(
                &edge.session,
                citadel_contracts::citadel::edge::v1::EdgeCommandKind::ImageDistributionInspect,
                request(),
                cancel,
            )
            .await
            .map_err(metadata_transport_error)?,
        };
        if !valid_digest(&response.config_digest) || !valid_digest(&response.manifest_digest) {
            return Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::Unavailable,
                "The Agent did not provide comparable manifest metadata. Update the Agent and check again.",
                false,
            ));
        }
        if let Some((_, expected)) = reference.split_once('@')
            && response
                .descriptor
                .as_ref()
                .is_none_or(|descriptor| descriptor.digest != expected)
        {
            return Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::Unavailable,
                "The Agent did not confirm the requested immutable image.",
                false,
            ));
        }
        Ok(RegistryImageObservation {
            config_digest: response.config_digest,
            manifest_digest: response.manifest_digest,
            index_digest: response.descriptor.map(|d| d.digest).unwrap_or_default(),
            observed_at: chrono::Utc::now(),
            metadata: response.metadata.map(decode_metadata).unwrap_or_default(),
        })
    }
}

fn decode_metadata(value: wire::ImageMetadata) -> ImageMetadata {
    let record = |r: wire::ImageMetadataRecord| {
        ImageMetadataRecord::bounded(&r.version, &r.source, &r.revision)
    };
    ImageMetadata {
        labels: value.labels.and_then(record),
        manifest: value.manifest.and_then(record),
        descriptor: value.descriptor.and_then(record),
        rootfs_digest: value.rootfs_digest.filter(|d| valid_digest(d)),
    }
}

impl ImageUpdateResolver for ImageUpdateAdapter {
    fn registries(
        &self,
        actor: ActorId,
        administrator: bool,
        selected_id: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<ImageUpdateRegistry>, RuntimeCapabilityError>> {
        Box::pin(async move {
            let repository =
                crate::persistence::postgres::registries::PostgresRegistryRepository::new(
                    self.pool.clone(),
                );
            let filter = match selected_id.as_ref() {
                Some(id) => RegistryListFilter::Ids(std::slice::from_ref(id)),
                None => RegistryListFilter::NON_DISABLED,
            };
            let registries = repository
                .list_registries(actor, administrator, filter)
                .await
                .map_err(|_| failure("Registry access could not be verified."))?;
            Ok(registries
                .into_iter()
                .filter(|r| r.status != RegistryStatus::Disabled)
                .map(|r| ImageUpdateRegistry {
                    id: r.id,
                    namespace: r.configuration["nameSpace"].as_str().map(str::to_owned),
                    host: r.registry_host.clone(),
                    revision: format!("{}:{}", r.association_version, r.material_revision),
                })
                .collect())
        })
    }
    fn observe<'a>(
        &'a self,
        platform: Uuid,
        node: Option<&'a str>,
        registry: &'a ImageUpdateRegistry,
        reference: &'a str,
        target: &'a ImagePlatform,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RegistryImageObservation, RuntimeCapabilityError>> {
        Box::pin(async move {
            let requested = chrono::Utc::now();
            let key = metadata_key(platform, registry, reference, target);
            let slot = self.cache.metadata_slot(key)?;
            let mut entry = tokio::select! {()=cancel.cancelled()=>return Err(failure("Image check cancelled.")),entry=slot.lock()=>entry};
            // Pinned documents are immutable. Share successful platform-specific
            // observations across workload checks without reusing mutable tags.
            if entry.reusable(reference, requested)
                && let Some(result) = &entry.result
            {
                let result = result.clone();
                drop(entry);
                self.check_revision(registry).await?;
                return result
                    .map_err(|(kind, message)| RuntimeCapabilityError::new(kind, message, false));
            }
            let auth = self.auth(registry, reference).await?;
            let result = self
                .inspect(
                    platform,
                    node,
                    reference,
                    target,
                    auth.as_deref().map(String::as_str),
                    None,
                    cancel,
                )
                .await;
            entry.anonymous = auth.is_none();
            entry.config = Default::default();
            self.check_revision(registry).await?;
            if let Ok(observed) = &result {
                self.cache.set_revision(
                    platform,
                    registry.id,
                    registry.revision.clone(),
                    reference,
                    observed.index_digest.clone(),
                    // A slower, older probe must not replace a later scan.
                    requested,
                );
            }
            entry.completed_at = Some(chrono::Utc::now());
            entry.result = Some(
                result
                    .as_ref()
                    .cloned()
                    .map_err(|e| (e.kind, e.message.clone())),
            );
            result
        })
    }
}
fn valid_digest(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn failure(message: &str) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(RuntimeErrorKind::Remote, message, false)
}

// Preserve the error category across Direct and Edge without returning transport text.
fn metadata_transport_error(error: RuntimeCapabilityError) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        error.kind,
        "Agent registry metadata check failed. Verify connectivity and Registry access.",
        error.retryable,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_config_reads_share_failure_without_poisoning_the_next_check() {
        let mut attempt = MetadataAttempt::default();
        let started = Instant::now();
        let config = attempt.config_for(started);
        config.set(Err(started)).unwrap();
        assert!(Arc::ptr_eq(&config, &attempt.config_for(started)));
        let retry = attempt.config_for(started + std::time::Duration::from_secs(1));
        assert!(retry.get().is_none());
        retry.set(Ok(Default::default())).unwrap();
        assert!(Arc::ptr_eq(
            &retry,
            &attempt.config_for(started + std::time::Duration::from_secs(2))
        ));
    }

    #[tokio::test]
    async fn optional_work_has_a_shared_deadline_and_cannot_change_a_pinned_result() {
        use super::super::workload_updates::WorkloadImageCheck;
        use crate::connectors::routing::platforms::runtime::PlatformRuntimeRouter;
        use citadel_docker::client::DockerClient;
        use tokio::time::{Duration, Instant, timeout};

        let pool = sqlx::PgPool::connect_lazy("postgres://unused@127.0.0.1:1/unused").unwrap();
        let docker = DockerClient::new("/no-daemon.sock", Duration::from_secs(1)).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cache = ImageDigestCache::default();
        cache.releases.endpoint = Some(format!("http://{}/repos", listener.local_addr().unwrap()));
        let adapter = ImageUpdateAdapter {
            credentials: None,
            runtime: PlatformRuntimeRouter::new(pool.clone(), docker, None, Default::default()),
            pool,
            cache: Arc::new(cache),
        };
        let check = WorkloadImageCheck {
            platform: Uuid::now_v7(),
            registry: Uuid::nil(),
            reference: "ghcr.io/acme/app:latest",
            current: &format!("sha256:{}", "a".repeat(64)),
            remote: &format!("sha256:{}", "b".repeat(64)),
            revision: "anonymous",
        };
        let targets = [ImagePlatform {
            os: "linux".into(),
            architecture: "amd64".into(),
            variant: String::new(),
        }];
        let registry = ImageUpdateRegistry {
            id: Uuid::nil(),
            host: "ghcr.io".into(),
            namespace: None,
            revision: "anonymous".into(),
        };
        let slot = |digest: &str| {
            adapter
                .cache
                .metadata_slot(metadata_key(
                    check.platform,
                    &registry,
                    &format!("ghcr.io/acme/app@{digest}"),
                    &targets[0],
                ))
                .unwrap()
        };
        for (digest, version) in [(check.current, "1.2"), (check.remote, "1.3")] {
            let now = chrono::Utc::now();
            *slot(digest).lock().await = MetadataAttempt {
                completed_at: Some(now),
                result: Some(Ok(RegistryImageObservation {
                    index_digest: digest.into(),
                    manifest_digest: digest.into(),
                    config_digest: digest.into(),
                    metadata: ImageMetadata {
                        labels: ImageMetadataRecord::bounded(
                            version,
                            "https://github.com/acme/app",
                            "",
                        ),
                        ..Default::default()
                    },
                    observed_at: now,
                })),
                ..Default::default()
            };
        }
        let cancel = CancellationToken::new();
        let compare = |budget| {
            adapter.compare_and_describe(
                &check,
                &targets,
                chrono::Utc::now(),
                Instant::now() + budget,
                &cancel,
            )
        };
        // The same public hostname with authenticated evidence must stay local.
        let private = compare(Duration::from_secs(30)).await.unwrap();
        slot(check.remote).lock().await.anonymous = true;
        let skipped = compare(Duration::from_secs(1)).await.unwrap();
        let expiring = adapter
            .compare_and_describe(
                &check,
                &targets,
                chrono::Utc::now() - citadel_primitives::auto_update::ImageDigestObservation::TTL
                    + chrono::Duration::seconds(1),
                Instant::now() + Duration::from_secs(30),
                &cancel,
            )
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(20), listener.accept())
                .await
                .is_err()
        );
        // The provider accepts the request but never answers. Leave two seconds
        // for the original check to finish, regardless of provider availability.
        let timed = compare(Duration::from_millis(2350)).await.unwrap();
        let _held = timeout(Duration::from_secs(1), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let (cancelled, _held) = tokio::join!(compare(Duration::from_secs(30)), async {
            let connection = timeout(Duration::from_secs(1), listener.accept())
                .await
                .unwrap()
                .unwrap();
            cancel.cancel();
            connection
        });
        for result in [private, skipped, expiring, timed, cancelled.unwrap()] {
            assert!(result.changed);
            let detail = &result.image_details[0];
            assert_eq!(detail.current_version.as_deref(), Some("1.2"));
            assert_eq!(detail.available_version.as_deref(), Some("1.3"));
            assert!(detail.release.is_none());
        }
    }

    #[test]
    fn metadata_only_shares_known_public_endpoints_across_platforms() {
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        let target = ImagePlatform {
            os: "linux".into(),
            architecture: "amd64".into(),
            variant: String::new(),
        };
        for (host, shared) in [
            ("localhost:5000", false),
            ("registry.internal", false),
            ("ghcr.io:5000", false),
            ("ghcr.io", true),
            ("docker.io", true),
        ] {
            for id in [Uuid::nil(), Uuid::now_v7()] {
                let registry = ImageUpdateRegistry {
                    id,
                    namespace: None,
                    host: host.into(),
                    revision: if id.is_nil() { "anonymous" } else { "1:0" }.into(),
                };
                let reference = format!("{host}/team/app@sha256:{}", "a".repeat(64));
                assert_eq!(
                    metadata_key(a, &registry, &reference, &target)
                        == metadata_key(b, &registry, &reference, &target),
                    shared,
                    "{host} with registry {id}"
                );
            }
        }
    }

    #[test]
    fn only_successful_immutable_observations_outlive_overlapping_checks() {
        let now = chrono::Utc::now();
        let mut entry = MetadataAttempt {
            anonymous: false,
            config: Default::default(),
            completed_at: Some(now - chrono::Duration::seconds(1)),
            result: Some(Ok(RegistryImageObservation {
                metadata: Default::default(),
                index_digest: format!("sha256:{}", "a".repeat(64)),
                manifest_digest: format!("sha256:{}", "b".repeat(64)),
                config_digest: format!("sha256:{}", "c".repeat(64)),
                observed_at: now,
            })),
        };
        let pinned = format!("app@sha256:{}", "a".repeat(64));
        assert!(entry.reusable(&pinned, now));
        assert!(!entry.reusable("app:latest", now));
        assert!(!entry.reusable(&pinned, now + chrono::Duration::days(1)));
        entry.result = Some(Err((RuntimeErrorKind::Unavailable, "unavailable".into())));
        assert!(!entry.reusable(&pinned, now));
        assert!(entry.reusable("app:latest", now - chrono::Duration::seconds(2)));
    }
    #[test]
    fn agent_metadata_failures_keep_their_category_but_drop_transport_text() {
        for kind in [
            RuntimeErrorKind::Authentication,
            RuntimeErrorKind::NotFound,
            RuntimeErrorKind::ResourceExhausted,
            RuntimeErrorKind::Unavailable,
            RuntimeErrorKind::Cancelled,
        ] {
            let error = metadata_transport_error(RuntimeCapabilityError::new(
                kind,
                "private-transport-secret",
                false,
            ));
            assert_eq!(error.kind, kind);
            assert!(!error.message.contains("secret"));
        }
    }
}
