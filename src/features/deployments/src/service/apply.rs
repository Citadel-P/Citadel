use super::*;
use citadel_bindings::sops::{ResolvedEnvironment, SopsSource};

impl DeploymentService {
    pub async fn apply(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        recreate: bool,
    ) -> Result<mpsc::Receiver<DeploymentProgress>, DeploymentError> {
        self.apply_tracked(actor_id, administrator, id, recreate)
            .await
            .map(|(_, stream)| stream)
    }

    pub async fn apply_tracked(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        recreate: bool,
    ) -> Result<(i64, mpsc::Receiver<DeploymentProgress>), DeploymentError> {
        self.apply_versioned(actor_id, administrator, id, recreate, None)
            .await
    }

    pub async fn redeploy_versioned(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        expected_version: i64,
    ) -> Result<mpsc::Receiver<DeploymentProgress>, DeploymentError> {
        self.apply_versioned(
            actor_id,
            administrator,
            id,
            true,
            Some(citadel_primitives::auto_update::ApplyVersion {
                row_version: expected_version,
                observation: None,
            }),
        )
        .await
        .map(|(_, stream)| stream)
    }

    pub(super) async fn apply_versioned(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        recreate: bool,
        expected_version: Option<citadel_primitives::auto_update::ApplyVersion>,
    ) -> Result<(i64, mpsc::Receiver<DeploymentProgress>), DeploymentError> {
        self.apply_inner(
            actor_id,
            administrator,
            id,
            recreate,
            expected_version,
            None,
        )
        .await
    }

    pub async fn apply_workflow(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        version: i64,
        node: (Uuid, i32),
    ) -> Result<(), DeploymentError> {
        let expected = citadel_primitives::auto_update::ApplyVersion {
            row_version: version,
            observation: None,
        };
        self.apply_inner(actor, administrator, id, false, Some(expected), Some(node))
            .await
            .map(|_| ())
    }

    async fn apply_inner(
        &self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        recreate: bool,
        expected_version: Option<citadel_primitives::auto_update::ApplyVersion>,
        workflow: Option<(Uuid, i32)>,
    ) -> Result<(i64, mpsc::Receiver<DeploymentProgress>), DeploymentError> {
        if id.is_nil() {
            return Err(DeploymentError::Validation(
                "A Deployment must be selected.".to_owned(),
            ));
        }
        let permit = tokio::time::timeout(
            Duration::from_secs(30),
            Arc::clone(&self.apply_slots).acquire_owned(),
        )
        .await
        .map_err(|_| {
            DeploymentError::Conflict(
                "Deployment Apply capacity is busy. Try again shortly.".to_owned(),
            )
        })?
        .map_err(|_| DeploymentError::Runtime("Deployment Apply is shutting down.".to_owned()))?;
        let claim = match workflow {
            Some(node) => {
                self.store
                    .claim_workflow_apply(
                        actor_id,
                        administrator,
                        id,
                        expected_version.ok_or_else(|| {
                            DeploymentError::Conflict("Missing Deployment version.".into())
                        })?,
                        node,
                    )
                    .await?
            }
            None => {
                self.store
                    .claim_apply_versioned(actor_id, administrator, id, expected_version)
                    .await?
            }
        };
        self.notifier.changed(id, "updated");
        let (sender, receiver) = mpsc::channel(32);
        let logs = self
            .operation_logs
            .as_ref()
            .map(|logs| logs.writer(format!("deployment-{id}-{}", claim.row_version)));
        let (writer, drain) = logs.unzip();
        let operation = ApplyOperation {
            writer,
            actor_id,
            recreate,
            claim: claim.clone(),
            store: Arc::clone(&self.store),
            runtime: Arc::clone(&self.runtime),
            bindings: Arc::clone(&self.bindings),
            notifier: Arc::clone(&self.notifier),
            alerts: self.alerts.clone(),
            sender,
            _permit: permit,
            runtime_applied: false,
        };
        let shutdown = self.shutdown.clone();
        let timeout = self.apply_timeout;
        if !self.tasks.spawn(
            "deployment.apply",
            Box::pin(async move {
                let (result, ()) = tokio::join!(operation.run(&shutdown, timeout), async move {
                    if let Some(drain) = drain {
                        drain.await;
                    }
                });
                result
            }),
        ) {
            self.store
                .fail_apply(
                    actor_id,
                    &claim,
                    "Deployment Apply is shutting down.",
                    None,
                    &[],
                )
                .await?;
            self.notifier.changed(id, "updated");
            return Err(DeploymentError::Cancelled);
        }
        Ok((claim.row_version, receiver))
    }

    pub async fn reconcile_stale_applies(
        &self,
        started_before: i64,
        limit: i64,
    ) -> Result<usize, DeploymentError> {
        let claims = self
            .store
            .stale_apply_claims(started_before, limit.clamp(1, 100))
            .await?;
        let mut reconciled = 0;
        for (actor_id, claim) in claims {
            let cancellation = self.shutdown.child_token();
            let observed = self
                .runtime
                .observe_deployment(
                    claim.platform_id,
                    claim.id,
                    claim.row_version,
                    &cancellation,
                )
                .await;
            let verified = match &observed {
                Ok(Some(result))
                    if claim.stop_requested_at.is_some() && claim.accepts_result(result) =>
                {
                    self.runtime
                        .verify_stopped_replacement(
                            &claim,
                            actor_id.value(),
                            &result.docker_container_id,
                            &cancellation,
                        )
                        .await
                }
                _ => Ok(true),
            };
            cancellation.cancel();
            let Ok(verified) = verified else { continue };
            match observed {
                Ok(Some(result)) if verified && claim.accepts_result(&result) => {
                    self.store
                        .complete_apply(actor_id, &claim, &result, None, &[])
                        .await?;
                }
                Ok(Some(result)) => {
                    let message = if verified {
                        "Deployment Apply was interrupted and the recovered container is not in the requested state."
                    } else {
                        "Citadel could not verify the stopped replacement and its required protections. Review the container and redeploy."
                    };
                    self.store
                        .fail_apply(actor_id, &claim, message, Some(&result), &[])
                        .await?;
                }
                Err(_) => continue, // An unavailable runtime is not evidence of a failed Apply.
                Ok(None) => {
                    let message = "Deployment Apply was interrupted and its runtime outcome could not be confirmed.";
                    self.store
                        .fail_apply(actor_id, &claim, message, None, &[])
                        .await?;
                }
            }
            self.notifier.changed(claim.id, "updated");
            reconciled += 1;
        }
        Ok(reconciled)
    }
}
struct ApplyOperation {
    writer: Option<citadel_activities::operation_logs::Writer>,
    actor_id: ActorId,
    recreate: bool,
    claim: ApplyClaim,
    store: Arc<dyn DeploymentRepository>,
    runtime: Arc<dyn DeploymentRuntime>,
    bindings: Arc<dyn DeploymentBindingResolverPort>,
    notifier: Arc<dyn DeploymentChangeNotifier>,
    alerts: Option<Arc<dyn AlertEventSink>>,
    sender: mpsc::Sender<DeploymentProgress>,
    _permit: OwnedSemaphorePermit,
    runtime_applied: bool,
}

impl ApplyOperation {
    async fn run(
        mut self,
        shutdown: &CancellationToken,
        timeout: Duration,
    ) -> Result<(), DeploymentError> {
        let cancellation = shutdown.child_token();
        let result = tokio::select! {
            biased;
            () = shutdown.cancelled() => Err(DeploymentError::Cancelled),
            result = tokio::time::timeout(timeout, self.execute_inner(&cancellation)) => {
                result.unwrap_or_else(|_| Err(DeploymentError::Runtime(
                    "Deployment Apply timed out.".to_owned(),
                )))
            }
        };
        cancellation.cancel();
        if let Err(error) = result {
            if self.runtime_applied {
                self.send(DeploymentProgress::failure(
                    deployment_error_code(&error),
                    if self.claim.stop_requested_at.is_some() {
                        format!("Container created without starting, but saving the deployment result failed. Recovery will check the container: {error}")
                    } else {
                        format!("Container is running, but saving the deployment result failed. Recovery will check the running container: {error}")
                    },
                ));
                self.notifier.changed(self.claim.id, "updated");
                // Keep successful Docker work out of the failure path. The
                // existing recovery worker owns the still-pending claim.
                return Err(error);
            }
            if matches!(error, DeploymentError::Cancelled)
                || matches!(&error, DeploymentError::Runtime(message) if message == "Deployment Apply timed out.")
            {
                self.send(DeploymentProgress::failure(
                    deployment_error_code(&error),
                    error.to_string(),
                ));
                self.notifier.changed(self.claim.id, "updated");
                return Err(error);
            }
            let message = error.to_string();
            let persisted = self
                .store
                .fail_apply(self.actor_id, &self.claim, &message, None, &[])
                .await;
            let final_error = persisted.err().unwrap_or(error);
            self.send(DeploymentProgress::failure(
                deployment_error_code(&final_error),
                final_error.to_string(),
            ));
            self.notifier.changed(self.claim.id, "updated");
            return Err(final_error);
        }
        Ok(())
    }

    async fn execute_inner(
        &mut self,
        cancellation: &CancellationToken,
    ) -> Result<(), DeploymentError> {
        super::mutations::validate_name(&self.claim.name)?;
        match &self.claim.spec.image {
            DeploymentImageInfo::External { image_tag, .. } => {
                self.send(DeploymentProgress {
                    status: Some("Pulling".into()),
                    ..DeploymentProgress::info(format!("Pulling image {image_tag}"))
                });
            }
            DeploymentImageInfo::Local { .. } | DeploymentImageInfo::Build { .. } => {}
        }
        let image = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
            image = self.runtime.prepare_image(
                self.claim.platform_id,
                &self.claim.spec.image,
                self.claim.registry_association,
                cancellation,
            ) => image?,
        };
        apply_resolved_build(&mut self.claim.spec.image, &image)?;

        self.send(DeploymentProgress {
            status: Some("Configuring".into()),
            ..DeploymentProgress::info("Resolving deployment variables and secrets...")
        });
        let configured_environment = self
            .claim
            .spec
            .environment_variables
            .as_deref()
            .unwrap_or_default();
        let referenced = self
            .configuration_result(referenced_binding_names(configured_environment))
            .await?;
        let links = citadel_primitives::config_file::links(&self.claim.spec.config_files)
            .map_err(DeploymentError::Validation)?;
        let resolution = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
            result = self.bindings.resolve(self.claim.id, &referenced, &links, Some(self.claim.row_version)) => result,
        };
        let resolved = self.configuration_result(resolution).await?;
        let mut environment = self
            .configuration_result(build_environment(
                configured_environment,
                &referenced,
                &resolved,
            ))
            .await?;
        self.send(DeploymentProgress::info(binding_message(&resolved)));
        // Resolve before any destructive operation. Keep plaintext out of
        // persisted claims, binding snapshots and configuration templates.
        let encrypted = if let Some(file) = &self.claim.spec.sops {
            let result = file
                .resolve(
                    self.bindings.sops()?,
                    None,
                    SopsSource::Deployment(self.claim.platform_id),
                    &environment.values,
                    cancellation,
                )
                .await
                .map_err(DeploymentError::from_sops);
            let result = self.configuration_result(result).await?;
            self.send(DeploymentProgress::info(result.summary()));
            Some(result)
        } else {
            None
        };
        self.send(DeploymentProgress {
            status: Some("Applying".into()),
            ..DeploymentProgress::info(format!(
                "Applying deployment to {}...",
                self.claim.platform_address
            ))
        });

        if let Some(files) = &self.claim.spec.config_files {
            citadel_primitives::config_file::validate(files, self.claim.spec.volume_targets()?)
                .map_err(DeploymentError::Validation)?;
        }
        let mut command = RuntimeDeploymentCommand {
            create_only: self.claim.stop_requested_at.is_some(),
            no_new_privileges: false,
            private_cgroup_namespace: false,
            deployment_id: self.claim.id,
            name: self.claim.name.clone(),
            image_id: image.docker_image_id.clone(),
            spec: self.claim.spec.clone(),
            environment_variables: environment.values,
        };
        command.spec.sops = None;
        if !links.is_empty() {
            let variables = resolved
                .entries
                .iter()
                .filter(|e| !e.secret)
                .map(|e| (e.name.to_ascii_lowercase(), e.value.as_str()))
                .collect();
            citadel_primitives::config_file::render(
                self.claim.id,
                &mut command.spec.config_files,
                &variables,
            )
            .map_err(DeploymentError::Validation)?;
        }
        let messages = self
            .runtime
            .admit_container(
                self.claim.platform_id,
                self.actor_id.value(),
                &mut command,
                cancellation,
            )
            .await?;
        self.report_admission(messages).await?;
        self.verify_bindings(&resolved, encrypted.as_ref()).await?;
        if self.recreate
            && let Some(container_id) = self.claim.existing_docker_container_id.as_deref()
        {
            self.runtime
                .delete_container(
                    self.claim.platform_id,
                    container_id,
                    Some(&command.name),
                    cancellation,
                )
                .await?;
            self.send(DeploymentProgress::info(format!(
                "Container deleted: {container_id}"
            )));
            // A delayed inventory event can leave the old row visible after deletion.
            self.claim.previous_container_removed = true;
            let messages = self.runtime
                .admit_container(self.claim.platform_id, self.actor_id.value(), &mut command, cancellation)
                .await
                .map_err(|error| match error {
                    DeploymentError::Cancelled => DeploymentError::Cancelled,
                    error => DeploymentError::Conflict(format!(
                        "The previous container was removed. The replacement could not be admitted: {error}. Review the Platform protections and retry Apply."
                    )),
                })?;
            self.report_admission(messages).await?;
            self.verify_bindings(&resolved, encrypted.as_ref()).await?;
        }

        let labels = command.spec.labels.get_or_insert_with(Default::default);
        if let Some(encrypted) = encrypted {
            encrypted.inject(
                &mut command.environment_variables,
                &mut environment.redaction_values,
            );
            labels.insert(citadel_primitives::SOPS_ENV_LABEL.into(), "true".into());
        }
        labels.insert(
            crate::APPLY_VERSION_LABEL.into(),
            self.claim.row_version.to_string(),
        );
        let mut runtime_result = self
            .runtime
            .apply_container(self.claim.platform_id, &command, cancellation)
            .await
            .map_err(|error| {
                let mut error = redact_error(error, &environment.redaction_values);
                if self.claim.previous_container_removed
                    && let DeploymentError::Runtime(message) | DeploymentError::Conflict(message) =
                        &mut error
                {
                    message.insert_str(0, "The previous container was removed. ");
                }
                error
            })?;
        self.send(DeploymentProgress::info(format!(
            "Container created: {}",
            runtime_result.docker_container_id
        )));
        if !self.claim.accepts_result(&runtime_result) {
            let mut reason = runtime_result.start_error.take()
                .filter(|message| !message.trim().is_empty())
                .unwrap_or_else(|| match runtime_result.state {
                    RuntimeContainerState::Running => "The replacement started unexpectedly. Check the container and stop it if needed.".into(),
                    RuntimeContainerState::Timeout => "Timed out waiting for the container to start or pass its health check. Check the container logs.".into(),
                    RuntimeContainerState::Exited => "The container exited or failed its health check. Check the container logs.".into(),
                    _ => "Docker could not start the container. Check the Docker daemon logs.".into(),
                });
            redact_message(&mut reason, &environment.redaction_values);
            let message = format!("Deployment failed: {reason}");
            self.store
                .fail_apply(
                    self.actor_id,
                    &self.claim,
                    &message,
                    Some(&runtime_result),
                    &environment.snapshots,
                )
                .await?;
            self.send(DeploymentProgress::failure(422, message));
            self.notifier.changed(self.claim.id, "updated");
            return Ok(());
        }
        self.runtime_applied = true;
        self.send(DeploymentProgress {
            status: Some("Saving".into()),
            ..DeploymentProgress::info("Saving deployment result...")
        });
        // Retry only the database transaction, with the original result, digest
        // and binding snapshots. Docker has already succeeded.
        for attempt in 0..3 {
            match self
                .store
                .complete_apply(
                    self.actor_id,
                    &self.claim,
                    &runtime_result,
                    image.digest.as_deref(),
                    &environment.snapshots,
                )
                .await
            {
                Ok(()) => break,
                Err(DeploymentError::Storage(_)) if attempt < 2 => {
                    tokio::time::sleep(Duration::from_millis(100 * (attempt + 1))).await;
                }
                Err(error) => return Err(error),
            }
        }
        self.notifier.changed(self.claim.id, "updated");
        let summary = match self
            .claim
            .admission_messages
            .iter()
            .filter(|item| item.is_violation())
            .count()
        {
            0 if command.create_only => "Deployment updated and remains stopped.".into(),
            0 => "Deployment is now running.".into(),
            1 => "Deployment applied with 1 policy finding.".into(),
            n => format!("Deployment applied with {n} policy findings."),
        };
        self.send(DeploymentProgress {
            status: Some("Completed".into()),
            ..DeploymentProgress::info(summary)
        });
        Ok(())
    }

    async fn verify_bindings(
        &self,
        resolved: &ResolvedDeploymentBindings,
        encrypted: Option<&ResolvedEnvironment>,
    ) -> Result<(), DeploymentError> {
        self.configuration_result(
            self.bindings
                .verify(self.claim.id, &resolved.evidence)
                .await,
        )
        .await?;
        if let Some(encrypted) = encrypted {
            let checked = encrypted
                .evidence
                .verify(self.bindings.sops()?)
                .await
                .map_err(DeploymentError::from_sops);
            self.configuration_result(checked).await?;
        }
        Ok(())
    }

    async fn configuration_result<T>(
        &self,
        result: Result<T, DeploymentError>,
    ) -> Result<T, DeploymentError> {
        let (Some(alerts), Err(error)) = (&self.alerts, &result) else {
            return result;
        };
        let message = match error {
            DeploymentError::Cancelled => return result,
            DeploymentError::Storage(_) => "Could not read the Deployment configuration.".into(),
            _ => error.to_string(),
        };
        let observation = AlertObservation {
            alert_type: "DeploymentConfigurationResolutionFailed".to_owned(),
            info: serde_json::json!({
                "DeploymentId": self.claim.id,
                "DeploymentName": &self.claim.name,
                "Reason": message,
                "HumanMessage": message,
            }),
            resource_id: self.claim.id,
            resource_name: self.claim.name.clone(),
            resource_type: "Deployment".to_owned(),
            deduplication_component: self.claim.row_version.to_string(),
            observed_at: chrono::Utc::now(),
            value: None,
            matched: true,
        };
        let _ = alerts.observe(&observation).await;
        result
    }

    async fn report_admission(
        &mut self,
        messages: Vec<crate::DeploymentAdmissionMessage>,
    ) -> Result<(), DeploymentError> {
        let before = self.claim.admission_messages.len();
        for message in messages {
            if !self.claim.admission_messages.contains(&message) {
                self.send(DeploymentProgress {
                    policy_violation: message.is_violation(),
                    ..DeploymentProgress::info(message.text())
                });
                self.claim.admission_messages.push(message);
            }
        }
        if self.claim.admission_messages.len() > before {
            self.store
                .save_apply_findings(self.actor_id, &self.claim)
                .await?;
        }
        Ok(())
    }

    fn send(&mut self, item: DeploymentProgress) {
        if let Some(logs) = &mut self.writer {
            record_progress(logs, &item);
        }
        if item.error_message.is_some()
            || item.status.as_deref() == Some("Completed")
            || self.sender.capacity() > 1
        {
            let _ = self.sender.try_send(item);
        }
    }
}

pub(super) fn apply_resolved_build(
    image: &mut DeploymentImageInfo,
    prepared: &crate::PreparedDeploymentImage,
) -> Result<(), DeploymentError> {
    match (&*image, prepared.resolved_build.as_ref()) {
        (
            DeploymentImageInfo::Build {
                build_project_id,
                redeploy_on_build,
                ..
            },
            Some(build),
        ) => {
            *image = DeploymentImageInfo::Build {
                build_project_id: *build_project_id,
                redeploy_on_build: *redeploy_on_build,
                resolved_image_reference: Some(build.image_reference.clone()),
                resolved_digest: build.digest.clone(),
                resolved_build_run_id: Some(build.build_run_id),
                applied_image_reference: Some(build.image_reference.clone()),
                applied_digest: prepared.digest.clone().or_else(|| build.digest.clone()),
                applied_build_run_id: Some(build.build_run_id),
                applied_at: Some(chrono::Utc::now()),
            };
            Ok(())
        }
        (DeploymentImageInfo::Build { .. }, None) => Err(DeploymentError::Runtime(
            "Build-backed Deployment image preparation returned no Build provenance.".to_owned(),
        )),
        (_, Some(_)) => Err(DeploymentError::Runtime(
            "Docker returned Build provenance for a non-Build Deployment.".to_owned(),
        )),
        (_, None) => Ok(()),
    }
}

pub(super) fn deployment_error_code(error: &DeploymentError) -> i64 {
    match error {
        DeploymentError::Validation(_) | DeploymentError::FieldValidation { .. } => 400,
        DeploymentError::NotFound => 404,
        DeploymentError::Forbidden => 403,
        DeploymentError::Conflict(_) => 409,
        DeploymentError::LicenseRequired(_) => 403,
        DeploymentError::Runtime(_) | DeploymentError::Storage(_) | DeploymentError::Cancelled => {
            500
        }
    }
}

fn record_progress(
    logs: &mut citadel_activities::operation_logs::Writer,
    item: &DeploymentProgress,
) {
    let Some(text) = item
        .error_message
        .as_deref()
        .or(item.progress_message.as_deref())
        .or(item.stream.as_deref())
    else {
        return;
    };
    let stage = match item.status.as_deref() {
        Some("Configuring") => Some("configure"),
        Some("Applying") => Some("apply"),
        Some("Saving") => Some("save"),
        Some("Pulling") => Some("image"),
        _ => None,
    };
    if item.error_message.is_some() {
        logs.finish(stage, "error", text);
    } else if item.status.as_deref() == Some("Completed") {
        logs.finish(stage, "success", text);
    } else if item.policy_violation {
        logs.finding(text);
    } else {
        logs.push(stage, "info", text);
    }
}
