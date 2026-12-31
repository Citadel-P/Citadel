//! Image checks keep their own lease; they cannot be mistaken for a failed Apply.
use super::*;
use crate::UpdateBehavior;
use chrono::Utc;
use citadel_primitives::AuthorizedResource;
use citadel_primitives::auto_update::{ApplyVersion, ImageDigestObservation};
use citadel_primitives::{AutoUpdateState, AutoUpdateStatus};

pub struct DeploymentUpdateCheck {
    pub lease_id: Uuid,
    pub observation: Option<ImageDigestObservation>,
    pub deployment: crate::Deployment,
}

pub fn checkable_deployment_image(
    deployment: &crate::Deployment,
) -> Result<(Uuid, &str, Option<&str>), DeploymentError> {
    if deployment.control_state != citadel_primitives::ResourceControlState::Idle {
        return Err(DeploymentError::Conflict(
            "The Deployment is processing another operation.".into(),
        ));
    }
    let DeploymentImageInfo::External {
        registry_id,
        image_tag,
        resolved_digest,
    } = &deployment.spec.image
    else {
        return Err(DeploymentError::Validation(
            "Only external tagged images support update checks.".into(),
        ));
    };
    if registry_id.is_nil() || image_tag.trim().is_empty() || image_tag.contains('@') {
        return Err(DeploymentError::Validation(
            "Only external tagged images support update checks.".into(),
        ));
    }
    if deployment.adopted_container_id.is_some() {
        if deployment.platform_status != citadel_primitives::PlatformStatus::Online {
            return Err(DeploymentError::Conflict(
                "The Platform must be online to verify the adopted image.".into(),
            ));
        }
        if !deployment.has_linked_adoption() {
            return Err(DeploymentError::Conflict(
                "The adopted container is no longer available. Refresh inventory.".into(),
            ));
        }
        return Ok((*registry_id, image_tag, None));
    }
    let current = resolved_digest
        .as_deref()
        .filter(|digest| !digest.trim().is_empty())
        .ok_or_else(|| {
            DeploymentError::Conflict(
                "The Deployment has no applied image digest to compare.".into(),
            )
        })?;
    Ok((*registry_id, image_tag, Some(current)))
}

impl DeploymentService {
    pub async fn check_updates(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        cancellation: &CancellationToken,
    ) -> Result<AuthorizedResource<crate::Deployment>, DeploymentError> {
        let snapshot = self.store.get_authorized(actor, administrator, id).await?;
        self.check_update_snapshot(actor, administrator, snapshot, None, cancellation)
            .await
            .map(|(resource, _)| resource)
    }

    async fn check_update_snapshot(
        &self,
        actor: ActorId,
        administrator: bool,
        snapshot: AuthorizedResource<crate::Deployment>,
        cached_digest: Option<ImageDigestObservation>,
        cancellation: &CancellationToken,
    ) -> Result<
        (
            AuthorizedResource<crate::Deployment>,
            ImageDigestObservation,
        ),
        DeploymentError,
    > {
        let (registry, reference, current) = checkable_deployment_image(&snapshot)?;
        let reference = reference.to_owned();
        let current = current.map(str::to_owned);
        let permit = self
            .apply_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| DeploymentError::Conflict("Deployment operations are busy.".into()))?;
        let service = self.clone();
        let cancel = cancellation.clone();
        self.spawn_result("deployment.update_check", async move {
            let _permit = permit;
            let mut claim = service.store.begin_update_check(actor, administrator, &snapshot).await?;
            service.notifier.changed(snapshot.id, "updated");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
            let mut scan = tokio::select! {
                biased;
                () = cancel.cancelled() => Err(DeploymentError::Cancelled),
                () = service.shutdown.cancelled() => Err(DeploymentError::Cancelled),
                result = tokio::time::timeout_at(deadline, async {
                    let observation = match cached_digest {
                        Some(digest) => digest,
                        None => service.runtime.remote_image_digest(snapshot.platform_id, registry, &reference, &cancel).await?,
                    };
                    let remote = &observation.digest;
                    claim.observation = Some(observation.clone());
                    let baseline = match &current {
                        Some(digest) => digest.clone(),
                        None => service.runtime.adopted_image_digest(&snapshot, &observation, &cancel).await?,
                    };
                    let changed = if citadel_primitives::image_digests_equal(&baseline, remote) {
                        Default::default()
                    } else {
                        service.runtime.compare_image_content(&snapshot, &baseline, &observation, deadline, &cancel).await?
                    };
                    Ok((observation, changed, baseline))
                }) => result.unwrap_or_else(|_| Err(DeploymentError::Runtime("Registry update check timed out.".into()))),
            };
            let identity_conflict = snapshot.adopted_container_id.is_some() && matches!(scan, Err(DeploymentError::Conflict(_)));
            let message = if identity_conflict {
                "Docker could not verify the adopted image. Check the original container, registry and image tag."
            } else {
                "Registry update check failed. Verify connectivity and credentials."
            };
            // A registry outage does not invalidate a previously verified local image.
            let previous = snapshot.auto_update_state.as_ref().filter(|_| !identity_conflict);
            let update = match &mut scan {
                Ok((observation, changed, baseline)) => Some(AutoUpdateState::from_comparison(baseline, observation, changed)),
                Err(DeploymentError::Cancelled) => None,
                Err(_) => Some(AutoUpdateState {
                    image_details: Vec::new(),
                    last_checked_at: Utc::now(), status: AutoUpdateStatus::Failed,
                    current_digest: current.or_else(|| previous.and_then(|state| state.current_digest.clone())),
                    remote_digest: previous.and_then(|state| state.remote_digest.clone()),
                    last_error: Some(message.into()),
                }),
            };
            let completed = tokio::time::timeout(Duration::from_secs(5), service.store.complete_update_check(&claim, update.as_ref())).await
                .map_err(|_| DeploymentError::Runtime("Update check cleanup timed out; recovery will release the lease.".into()))?;
            service.notifier.changed(snapshot.id, "updated");
            let version = completed?;
            let (observation, _, _) = scan.map_err(|error| if matches!(error, DeploymentError::Cancelled) { error } else {
                DeploymentError::Runtime(message.into())
            })?;
            let checked = service.store.get_authorized(actor, administrator, snapshot.id).await?;
            // Inventory changes can detach a container without editing the Deployment.
            if checked.row_version != version || (snapshot.adopted_container_id.is_some()
                && (!checked.has_linked_adoption()
                    || checked.adopted_container_id != snapshot.adopted_container_id
                    || checked.docker_image_id != snapshot.docker_image_id)) {
                return Err(DeploymentError::Conflict("The Deployment changed after the update check.".into()));
            }
            Ok((checked, observation))
        }).ok_or(DeploymentError::Cancelled)?.await.map_err(|_| DeploymentError::Runtime("Update check was interrupted.".into()))?
    }

    pub async fn recover_update_checks(&self) -> Result<usize, DeploymentError> {
        let recovered = self
            .store
            .recover_update_checks(Utc::now().timestamp() - 60, 25)
            .await?;
        for id in &recovered {
            self.notifier.changed(*id, "updated");
        }
        Ok(recovered.len())
    }

    /// Bounded keyset sweep, shared with the on-demand evaluator. No overlapping
    /// mutation is retried; Apply's existing claim and reconciliation own it.
    pub async fn run_scheduled_update_checks(
        &self,
        cancellation: &CancellationToken,
        on_problem: impl Fn(Uuid) + Send + Sync,
    ) -> Result<(), DeploymentError> {
        // Detection/Notify is available in Community. Gate only automatic Apply.
        let actor = ActorId::new(Uuid::from_u128(1));
        let mut after = Uuid::nil();
        loop {
            let batch = self.store.scheduled_update_candidates(after, 25).await?;
            if batch.is_empty() {
                break;
            }
            let mut scopes = Default::default();
            for id in batch {
                after = id;
                if cancellation.is_cancelled() || self.shutdown.is_cancelled() {
                    return Ok(());
                }
                let result = async {
                    let before = self.store.get_authorized(actor, true, id).await?;
                    let (registry, reference, _) = checkable_deployment_image(&before)?;
                    let Some(digest) = self
                        .runtime
                        .cached_image_digest(
                            &mut scopes,
                            before.platform_id,
                            registry,
                            reference,
                            cancellation,
                        )
                        .await?
                    else {
                        return Ok(());
                    };
                    let (checked, observation) = self
                        .check_update_snapshot(
                            actor,
                            true,
                            before.clone(),
                            Some(digest),
                            cancellation,
                        )
                        .await?;
                    if checked.spec != before.spec || checked.platform_id != before.platform_id {
                        return Ok(());
                    }
                    if checked
                        .auto_update_state
                        .as_ref()
                        .is_some_and(|state| state.status == AutoUpdateStatus::Failed)
                        && !cancellation.is_cancelled()
                        && !self.shutdown.is_cancelled()
                    {
                        on_problem(id);
                    }
                    if !checked
                        .auto_update_state
                        .as_ref()
                        .is_some_and(|state| state.status == AutoUpdateStatus::UpdateAvailable)
                    {
                        return Ok(());
                    }
                    if checked.adopted_container_id.is_some()
                        || checked.spec.needs_sops_credential()
                        || checked.spec.update_behavior != UpdateBehavior::AutoDeploy
                        || !self
                            .entitlements
                            .enabled(LicenseCapability::AutomatedOperations)
                            .await?
                        || !self
                            .entitlements
                            .enabled(LicenseCapability::OperationalGuardrails)
                            .await?
                    {
                        self.report_image_update(&checked, "DeploymentImageUpdateAvailable")
                            .await;
                        return Ok(());
                    }
                    let applied = async {
                        let (_, mut output) = self
                            .apply_versioned(
                                actor,
                                true,
                                id,
                                true,
                                Some(ApplyVersion {
                                    row_version: checked.row_version,
                                    observation: Some(observation),
                                }),
                            )
                            .await?;
                        while let Some(item) = output.recv().await {
                            if item.error.is_some() {
                                return Ok(false);
                            }
                        }
                        let after = self.store.get_authorized(actor, true, id).await?;
                        // A stopped replacement is a success, but an immediate crash is not.
                        let applied = after.status == crate::DeploymentStatus::Healthy
                            || (after.status == crate::DeploymentStatus::Stopped
                                && after.probe_health.members.iter().any(|member| {
                                    member.state.eq_ignore_ascii_case("created")
                                        && member.stop_requested_at.is_some()
                                }));
                        Ok::<_, DeploymentError>(
                            applied
                                && after.auto_update_state.as_ref().is_some_and(|state| {
                                    state.status == AutoUpdateStatus::UpToDate
                                }),
                        )
                    }
                    .await;
                    self.report_image_update(
                        &checked,
                        if matches!(applied, Ok(true)) {
                            "DeploymentAutoUpdated"
                        } else {
                            "DeploymentAutoDeployFailed"
                        },
                    )
                    .await;
                    if matches!(applied, Ok(false))
                        && !cancellation.is_cancelled()
                        && !self.shutdown.is_cancelled()
                    {
                        on_problem(id);
                    }
                    applied?;
                    Ok::<_, DeploymentError>(())
                }
                .await;
                if let Err(error) = result {
                    if !cancellation.is_cancelled() && !self.shutdown.is_cancelled() {
                        on_problem(id);
                    }
                    tracing::warn!(%id, %error, "Deployment image update check failed");
                }
            }
        }
        Ok(())
    }

    async fn report_image_update(&self, deployment: &crate::Deployment, kind: &str) {
        let Some(alerts) = &self.alerts else {
            return;
        };
        let Some(state) = &deployment.auto_update_state else {
            return;
        };
        let reason = "Automatic Deployment Apply did not complete. Review the Deployment activity.";
        let observation = AlertObservation {
            alert_type: kind.into(),
            resource_id: deployment.id,
            resource_name: deployment.name.clone(),
            resource_type: "Deployment".into(),
            deduplication_component: state.remote_digest.clone().unwrap_or_default(),
            observed_at: Utc::now(),
            value: None,
            matched: true,
            info: serde_json::json!({ "DeploymentName":deployment.name,"CurrentImage":state.current_digest,"PreviousImage":state.current_digest,
                "LatestImage":state.remote_digest,"UpdatedImage":state.remote_digest,"Reason":reason,
                "HumanMessage": if kind.ends_with("Failed") { reason } else if kind.ends_with("Available") { "A Deployment image update is available." } else { "The Deployment was automatically updated." } }),
        };
        if let Err(error) = alerts.observe(&observation).await {
            tracing::warn!(%error,deployment_id=%deployment.id,"Deployment update Alert evaluation failed");
        }
    }
}
