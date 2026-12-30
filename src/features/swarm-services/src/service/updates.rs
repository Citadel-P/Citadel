//! Bounded image checks. The persistent lease is separate from the last Docker
//! operation, so cancellation/restart cannot turn a check into a deletion claim.
use citadel_primitives::AuthorizedResource;
use citadel_primitives::auto_update::{ApplyVersion, ImageDigestObservation, ImageUpdateScopes};
use std::sync::Arc;
use std::time::Duration;

use crate::SwarmServiceError;
use crate::SwarmServiceImageInfo;
use crate::SwarmServiceService;
use chrono::Utc;
use citadel_primitives::ActorId;
use citadel_primitives::{AutoUpdateState, AutoUpdateStatus};
use futures_util::future::BoxFuture;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub trait ServiceAutomationEntitlements: Send + Sync {
    fn enabled(
        &self,
        capability: citadel_licensing::LicenseCapability,
    ) -> BoxFuture<'_, Result<bool, SwarmServiceError>>;
}

pub enum ServiceUpdateOutcome {
    UpdateAvailable,
    ApplyStarted,
    Noop(&'static str),
}

pub struct ServiceUpdateCheck {
    pub lease_id: Uuid,
    pub observation: Option<ImageDigestObservation>,
    pub service: crate::SwarmService,
}

pub trait ServiceImageDigestPort: Send + Sync {
    fn compare_image_content<'a>(
        &'a self,
        service: &'a crate::SwarmService,
        remote: &'a ImageDigestObservation,
        _deadline: tokio::time::Instant,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<citadel_primitives::auto_update::ImageContentComparison, SwarmServiceError>,
    > {
        let _ = (service, remote, cancellation);
        Box::pin(async {
            Err(SwarmServiceError::Runtime(
                "Image content comparison is unavailable.".into(),
            ))
        })
    }
    fn cached_digest<'a>(
        &'a self,
        scopes: &'a mut ImageUpdateScopes,
        platform: Uuid,
        registry: Uuid,
        reference: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<ImageDigestObservation>, SwarmServiceError>> {
        let _ = scopes;
        Box::pin(async move {
            self.digest(platform, registry, reference, cancellation)
                .await
                .map(Some)
        })
    }
    fn digest<'a>(
        &'a self,
        platform: Uuid,
        registry: Uuid,
        reference: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ImageDigestObservation, SwarmServiceError>>;
}

/// Only the configured external tag may be checked. A saved desired image is
/// not an applied baseline, and a digest-pinned image cannot have tag updates.
pub fn checkable_image(service: &crate::SwarmService) -> Result<(Uuid, &str), SwarmServiceError> {
    if service.control_state == citadel_primitives::ResourceControlState::Processing {
        return Err(SwarmServiceError::Conflict(
            "The Service is currently processing another operation.".into(),
        ));
    }
    let SwarmServiceImageInfo::External {
        registry_id,
        image_tag,
        ..
    } = &service.spec.image
    else {
        return Err(SwarmServiceError::Validation(
            "Only external tagged images support update checks.".into(),
        ));
    };
    if registry_id.is_nil() || image_tag.contains('@') || image_tag.trim().is_empty() {
        return Err(SwarmServiceError::Validation(
            "Only external tagged images support update checks.".into(),
        ));
    }
    if service
        .applied_image_digest
        .as_deref()
        .is_none_or(|value| value.trim().is_empty())
    {
        return Err(SwarmServiceError::Conflict(
            "The Service has no verified image digest for this tag.".into(),
        ));
    }
    Ok((*registry_id, image_tag))
}

impl SwarmServiceService {
    pub fn with_entitlements(
        mut self,
        entitlements: Arc<dyn ServiceAutomationEntitlements>,
    ) -> Self {
        self.entitlements = Some(entitlements);
        self
    }

    /// Shared by authenticated webhooks and periodic producers. The supplied
    /// snapshot must be the configuration used to authorize the trigger.
    pub async fn check_automated_updates(
        &self,
        snapshot: AuthorizedResource<crate::SwarmService>,
        cancellation: &CancellationToken,
    ) -> Result<ServiceUpdateOutcome, SwarmServiceError> {
        self.check_automated_updates_mode(snapshot, None, cancellation)
            .await
    }
    pub(crate) async fn check_automated_updates_mode(
        &self,
        snapshot: AuthorizedResource<crate::SwarmService>,
        scopes: Option<&mut ImageUpdateScopes>,
        cancellation: &CancellationToken,
    ) -> Result<ServiceUpdateOutcome, SwarmServiceError> {
        use crate::{ServiceOperationKind, ServiceOperationRequest, UpdateBehavior};
        use citadel_licensing::LicenseCapability;
        if snapshot.spec.update_behavior == UpdateBehavior::Disabled {
            return Ok(ServiceUpdateOutcome::Noop(
                "Service image updates are disabled.",
            ));
        }
        // Webhook-triggered checks require automation entitlement before registry
        // I/O. Scheduled Notify checks consume the shared cache in Community too.
        if scopes.is_none() {
            let Some(entitlements) = &self.entitlements else {
                return Ok(ServiceUpdateOutcome::Noop(
                    "Automated operations require an active license entitlement.",
                ));
            };
            if !entitlements
                .enabled(LicenseCapability::AutomatedOperations)
                .await?
            {
                return Ok(ServiceUpdateOutcome::Noop(
                    "Automated operations require an active license entitlement.",
                ));
            }
        }
        let actor = ActorId::new(Uuid::from_u128(1));
        let cached = if let Some(scopes) = scopes {
            let (registry, reference) = checkable_image(&snapshot)?;
            let Some(digests) = &self.image_digests else {
                return Ok(ServiceUpdateOutcome::Noop("Image scanner is unavailable."));
            };
            let Some(digest) = digests
                .cached_digest(
                    scopes,
                    snapshot.platform_id,
                    registry,
                    reference,
                    cancellation,
                )
                .await?
            else {
                return Ok(ServiceUpdateOutcome::Noop(
                    "No recent registry observation is available.",
                ));
            };
            Some(digest)
        } else {
            None
        };
        let (checked, observation) = self
            .check_updates_snapshot(actor, true, snapshot.clone(), cached, cancellation)
            .await?;
        if checked.spec != snapshot.spec
            || checked.platform_id != snapshot.platform_id
            || checked.applied_image_digest != snapshot.applied_image_digest
        {
            return Err(SwarmServiceError::Conflict(
                "The Service configuration changed during the update check.".into(),
            ));
        }
        if checked.auto_update_state.status != AutoUpdateStatus::UpdateAvailable {
            return Ok(ServiceUpdateOutcome::Noop("Service image is up to date."));
        }
        // A Docker observation can support notifications, never an automatic
        // first Apply. This also covers queued and webhook-triggered checks.
        if checked.is_adopted
            || checked.spec.needs_sops_credential()
            || checked.spec.update_behavior == UpdateBehavior::Notify
        {
            return Ok(ServiceUpdateOutcome::UpdateAvailable);
        }
        let Some(entitlements) = &self.entitlements else {
            return Ok(ServiceUpdateOutcome::Noop(
                "Automated operations require an active license entitlement.",
            ));
        };
        if !entitlements
            .enabled(LicenseCapability::AutomatedOperations)
            .await?
        {
            return Ok(ServiceUpdateOutcome::Noop(
                "Automated operations require an active license entitlement.",
            ));
        }
        // Re-evaluate before mutation; a license can change while registry I/O runs.
        if !entitlements
            .enabled(LicenseCapability::AutomatedOperations)
            .await?
            || !entitlements
                .enabled(LicenseCapability::OperationalGuardrails)
                .await?
        {
            return Ok(ServiceUpdateOutcome::Noop(
                "Automatic Apply is paused by license.",
            ));
        }
        let mut progress = self.run_requested_operation(
            actor,
            true,
            ServiceOperationRequest {
                id: checked.id,
                kind: ServiceOperationKind::Apply,
                replicas: None,
                expected_version: Some(ApplyVersion {
                    row_version: checked.row_version,
                    observation: Some(observation),
                }),
            },
        );
        // Prepared is emitted only after the operation is durably claimed. The
        // existing recovery worker owns interrupted operations after acceptance.
        match progress.recv().await {
            Some(item) if item.stage == "Prepared" => Ok(ServiceUpdateOutcome::ApplyStarted),
            _ => Err(SwarmServiceError::Conflict(
                "Automatic Apply could not start; the Service is busy or changed.".into(),
            )),
        }
    }

    pub fn with_image_digests(mut self, digests: Arc<dyn ServiceImageDigestPort>) -> Self {
        self.image_digests = Some(digests);
        self
    }

    pub async fn check_updates(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        cancellation: &CancellationToken,
    ) -> Result<AuthorizedResource<crate::SwarmService>, SwarmServiceError> {
        let snapshot = self.store.get_authorized(actor, administrator, id).await?;
        self.check_updates_snapshot(actor, administrator, snapshot, None, cancellation)
            .await
            .map(|(resource, _)| resource)
    }

    async fn check_updates_snapshot(
        &self,
        actor: ActorId,
        administrator: bool,
        snapshot: AuthorizedResource<crate::SwarmService>,
        cached_digest: Option<ImageDigestObservation>,
        cancellation: &CancellationToken,
    ) -> Result<
        (
            AuthorizedResource<crate::SwarmService>,
            ImageDigestObservation,
        ),
        SwarmServiceError,
    > {
        let id = snapshot.id;
        let digests = self.image_digests.as_ref().ok_or_else(|| {
            SwarmServiceError::Runtime("Image update checking is unavailable.".into())
        })?;
        let permit = Arc::clone(&self.slots).try_acquire_owned().map_err(|_| {
            SwarmServiceError::Conflict("Service operations are busy. Try again shortly.".into())
        })?;
        let (registry, reference) = checkable_image(&snapshot)?;
        let reference = reference.to_owned();
        // Claim and execution are owned by this bounded task, not the HTTP
        // future. Dropping a client must still release its database lease.
        let service = self.clone();
        let cancel = cancellation.clone();
        let digests = Arc::clone(digests);
        let task = self.spawn_result("swarm_service.update_check", async move {
            let _permit = permit;
            let mut claim = service
                .store
                .begin_update_check(actor, administrator, &snapshot)
                .await?;
            service.notifier.changed(id, "update");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
            let mut scan = tokio::select! {
                biased;
                () = cancel.cancelled() => Err(SwarmServiceError::Cancelled),
                () = service.shutdown.cancelled() => Err(SwarmServiceError::Cancelled),
                result = tokio::time::timeout_at(deadline, async {
                    let observation = match cached_digest {
                        Some(digest) => digest,
                        None => digests.digest(snapshot.platform_id, registry, &reference, &cancel).await?,
                    };
                    let current = snapshot.applied_image_digest.as_deref().unwrap();
                    let remote = &observation.digest;
                    claim.observation = Some(observation.clone());
                    let changed = if citadel_primitives::image_digests_equal(current, remote) {
                        Default::default()
                    } else {
                        digests.compare_image_content(&snapshot, &observation, deadline, &cancel).await?
                    };
                    Ok((observation, changed))
                }) => result.unwrap_or_else(|_| Err(SwarmServiceError::Runtime("Registry update check timed out.".into()))),
            };
            let update = match &mut scan {
                Ok((observation, changed)) => Some(AutoUpdateState::from_comparison(snapshot.applied_image_digest.as_deref().unwrap(), observation, changed)),
                Err(SwarmServiceError::Runtime(_)) => Some(AutoUpdateState {
                    image_details: Vec::new(),
                    last_checked_at: Utc::now(), status: AutoUpdateStatus::Failed, current_digest: snapshot.applied_image_digest.clone(),
                    remote_digest: snapshot.auto_update_state.remote_digest.clone(),
                    last_error: Some("Registry update check failed. Verify registry connectivity and credentials.".into()),
                }),
                Err(_) => None,
            };
            let completed = tokio::time::timeout(
                Duration::from_secs(5),
                service.store.complete_update_check(&claim, update.as_ref()),
            )
            .await
            .map_err(|_| {
                SwarmServiceError::Storage(
                    "Update check cleanup timed out; recovery will release the lease.".into(),
                )
            })?;
            service.notifier.changed(id, "update");
            let version = completed?;
            let (observation, _) = scan.map_err(|error| match error {
                SwarmServiceError::Runtime(_) => SwarmServiceError::Runtime(
                    "Registry update check failed. Verify registry connectivity and credentials."
                        .into(),
                ),
                other => other,
            })?;
            let checked = service.store.get_authorized(actor, administrator, id).await?;
            if checked.row_version != version
                || (snapshot.is_adopted && checked.applied_image_digest != snapshot.applied_image_digest)
            {
                return Err(SwarmServiceError::Conflict("The Service changed after the update check.".into()));
            }
            Ok((checked, observation))
        }).ok_or(SwarmServiceError::Cancelled)?;
        task.await
            .map_err(|_| SwarmServiceError::Runtime("Image update check was interrupted.".into()))?
    }
}
