use super::*;

// Only the initiating operator's response can include foreign Docker names.
pub(super) async fn caller_error(
    error: StackError,
    store: &dyn StackRepository,
    actor: ActorId,
    administrator: bool,
    platform: Uuid,
) -> StackError {
    if let StackError::ProjectOwnership { ref detail, .. } = error {
        if administrator
            || store
                .can_read_platform(actor, platform)
                .await
                .unwrap_or(false)
        {
            return StackError::Conflict(detail.clone());
        }
        return StackError::Conflict(error.to_string());
    }
    error
}

async fn applied_container_ids(
    runtime: &dyn StackRuntime,
    claim: &StackOperationClaim,
    cancellation: &CancellationToken,
) -> Option<AppliedStackContainers> {
    let cancel = cancellation.child_token();
    let _guard = cancel.clone().drop_guard();
    match tokio::time::timeout(
        Duration::from_secs(10),
        runtime.applied_containers(claim, &cancel),
    )
    .await
    {
        Ok(Ok(evidence)) => Some(evidence),
        _ => {
            tracing::warn!(stack_id=%claim.stack_id, "Stack applied, but its container IDs could not be read for the activity");
            None
        }
    }
}

// Runtime output has already been redacted before this summary is persisted.
pub(super) fn apply_failure_message(result: &StackRuntimeResult) -> String {
    let exit_code = result
        .messages
        .iter()
        .rev()
        .find_map(|item| item.exit_code.filter(|code| *code != 0));
    let header = exit_code.map_or_else(
        || "Stack deployment failed.".to_owned(),
        |code| format!("Stack deployment failed (exit code {code})."),
    );
    // Policy advisories are appended separately, even if Docker output was redacted.
    let output = result.messages.iter().rev().filter(|item| {
        !matches!(
            item.event_type,
            StackApplyEventType::CommandCompleted | StackApplyEventType::PolicyFinding
        )
    });
    let detail = output
        .clone()
        .find_map(StackProgressItem::error_detail)
        .or_else(|| {
            output
                .filter_map(|item| item.message.as_deref())
                .map(str::trim)
                .find(|text| !text.is_empty())
        });
    let Some(details) = detail else {
        return header;
    };
    // Keep the tail where Docker normally emits the failure, after redaction.
    let start = details
        .char_indices()
        .rev()
        .nth(4095)
        .map_or(0, |(offset, _)| offset);
    format!("{header}\n{}", &details[start..])
}

impl StackService {
    pub async fn apply(
        &self,
        actor: impl Into<crate::StackCaller>,
        administrator: bool,
        input: ApplyStack,
    ) -> Result<mpsc::Receiver<StackProgressItem>, StackError> {
        self.start_apply(actor.into(), administrator, input.id, None)
            .await
            .map(|(_, stream)| stream)
    }

    pub async fn rollback(
        &self,
        actor: impl Into<crate::StackCaller>,
        administrator: bool,
        input: RollbackStack,
    ) -> Result<mpsc::Receiver<StackProgressItem>, StackError> {
        self.rollback_tracked(actor.into(), administrator, input)
            .await
            .map(|(_, stream)| stream)
    }

    pub async fn rollback_tracked(
        &self,
        caller: crate::StackCaller,
        administrator: bool,
        input: RollbackStack,
    ) -> Result<(i64, mpsc::Receiver<StackProgressItem>), StackError> {
        self.start_apply(
            caller,
            administrator,
            input.stack_id,
            Some(input.release_id),
        )
        .await
    }

    async fn start_apply(
        &self,
        caller: crate::StackCaller,
        administrator: bool,
        id: Uuid,
        rollback: Option<Uuid>,
    ) -> Result<(i64, mpsc::Receiver<StackProgressItem>), StackError> {
        self.start_apply_versioned(
            caller.actor(),
            administrator,
            id,
            rollback,
            crate::StackApplyOptions {
                caller: Some(caller),
                ..Default::default()
            },
        )
        .await
    }

    pub async fn apply_versioned(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        expected_version: i64,
    ) -> Result<mpsc::Receiver<StackProgressItem>, StackError> {
        self.apply_selected(
            actor,
            administrator,
            id,
            crate::StackApplyOptions {
                host_revision: None,
                git_inputs: None,
                image_observation: None,
                source_commit: None,
                caller: None,
                expected_version: Some(expected_version),
                service_names: Vec::new(),
            },
        )
        .await
    }

    pub async fn apply_selected(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        options: crate::StackApplyOptions,
    ) -> Result<mpsc::Receiver<StackProgressItem>, StackError> {
        self.apply_selected_tracked(actor, administrator, id, options)
            .await
            .map(|(_, stream)| stream)
    }

    pub async fn apply_selected_tracked(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        options: crate::StackApplyOptions,
    ) -> Result<(i64, mpsc::Receiver<StackProgressItem>), StackError> {
        self.start_apply_versioned(actor, administrator, id, None, options)
            .await
    }

    async fn start_apply_versioned(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        rollback: Option<Uuid>,
        options: crate::StackApplyOptions,
    ) -> Result<(i64, mpsc::Receiver<StackProgressItem>), StackError> {
        let permit = self.reserve_apply_capacity()?;
        self.start_apply_with_permit(
            actor,
            administrator,
            id,
            rollback,
            None,
            options,
            permit,
            None,
        )
        .await
    }

    pub(crate) fn reserve_apply_capacity(
        &self,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, StackError> {
        self.operations.clone().try_acquire_owned().map_err(|_| {
            StackError::Conflict("Too many Stack operations are already running.".to_owned())
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_apply_with_permit(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        rollback: Option<Uuid>,
        webhook_job_id: Option<Uuid>,
        options: crate::StackApplyOptions,
        permit: tokio::sync::OwnedSemaphorePermit,
        applied_commit: Option<tokio::sync::oneshot::Sender<String>>,
    ) -> Result<(i64, mpsc::Receiver<StackProgressItem>), StackError> {
        let source_commit = options.source_commit.clone();
        let host_revision = options.host_revision.clone();
        let claim = self
            .store
            .claim_apply_versioned(actor, administrator, id, rollback, webhook_job_id, options)
            .await?;
        self.notifier.changed(id, "processing");
        let runtime = Arc::clone(&self.runtime);
        let source_materializer = self.source_materializer.clone();
        let store = Arc::clone(&self.store);
        let bindings = Arc::clone(&self.bindings);
        let sops = self.sops.clone();
        let build_images = self.build_images.clone();
        let notifier = Arc::clone(&self.notifier);
        let alerts = self.alerts.clone();
        let update_scanner = self.update_scanner.clone();
        let cancellation = self.shutdown.child_token();
        let timeout = self.timeout;
        let (sender, receiver) = mpsc::channel(32);
        let logs = self
            .operation_logs
            .as_ref()
            .map(|logs| logs.writer(format!("stack-{id}-{}", claim.row_version)));
        let rejected_claim = claim.clone();
        if !self.tasks.spawn(
            "stack.apply",
            Box::pin(async move {
                let _permit = permit;
                let public_error = std::sync::OnceLock::new();
                let execute = |sender| {
                    execute_apply(
                        runtime,
                        source_materializer,
                        store,
                        bindings,
                        sops,
                        build_images,
                        notifier,
                        alerts,
                        update_scanner,
                        actor,
                        administrator,
                        claim,
                        webhook_job_id,
                        source_commit,
                        host_revision,
                        cancellation,
                        timeout,
                        sender,
                        &public_error,
                        applied_commit,
                    )
                };
                if let Some((logs, drain)) = logs {
                    let (tx, rx) = mpsc::channel(32);
                    let (result, (), ()) = tokio::join!(
                        execute(tx),
                        drain,
                        logs.forward(rx, sender, |logs, item| record_progress(
                            logs,
                            item,
                            public_error.get().map(String::as_str)
                        ))
                    );
                    result
                } else {
                    execute(sender).await
                }
            }),
        ) {
            self.store
                .reject_apply(actor, &rejected_claim, "Server is shutting down.")
                .await?;
            self.notifier.changed(id, "failed");
            return Err(StackError::Cancelled);
        }
        Ok((rejected_claim.row_version, receiver))
    }

    pub async fn reconcile_stale_operations(
        &self,
        older_than: Duration,
        limit: i64,
    ) -> Result<usize, StackError> {
        let cutoff = chrono::Utc::now().timestamp()
            - i64::try_from(older_than.as_secs()).unwrap_or(i64::MAX);
        let claims = self
            .store
            .stale_apply_claims(cutoff, limit.clamp(1, 100))
            .await?;
        let mut count = 0;
        for (actor, claim) in claims {
            let result = tokio::time::timeout(
                Duration::from_secs(30),
                self.runtime.observe(&claim, &self.shutdown.child_token()),
            )
            .await;
            match result {
                Ok(Ok(Some(result)))
                    if claim.platform_type != citadel_platforms::PlatformKind::DockerSwarm
                        && matches!(
                            result.status,
                            StackReleaseStatus::Failed | StackReleaseStatus::TimedOut
                        ) =>
                {
                    let message = result
                        .messages
                        .last()
                        .and_then(|item| item.message.as_deref())
                        .unwrap_or("Stack runtime reported a failed deployment.");
                    self.store.fail_apply(actor, &claim, message, false).await?;
                    self.notifier.changed(claim.stack_id, "failed");
                    count += 1;
                }
                Ok(Ok(_)) => {
                    // Observation retains the live project. Reused containers and Swarm
                    // task counts cannot prove that the interrupted Apply completed.
                    self.store
                        .expire_apply(actor, &claim, "Stack Apply was interrupted and completion could not be confirmed. Verify the workload before retrying.")
                        .await?;
                    self.notifier.changed(claim.stack_id, "reconciled");
                    count += 1;
                }
                _ => {}
            }
        }
        let remaining = limit
            .clamp(1, 100)
            .saturating_sub(i64::try_from(count).unwrap_or(limit));
        let mut remaining = remaining;
        if remaining > 0 {
            for (actor, claim) in self.store.stale_state_claims(cutoff, remaining).await? {
                let snapshot = self
                    .runtime
                    .runtime_snapshot(
                        claim.platform_id,
                        &claim.project_name,
                        orchestration(&claim.platform_type),
                        &self.shutdown.child_token(),
                    )
                    .await?;
                if let Some(status) = stable_runtime_status(&snapshot) {
                    let container_ids = snapshot
                        .containers
                        .iter()
                        .map(|container| container.docker_container_id.clone())
                        .collect::<Vec<_>>();
                    let outcome = format!(
                        "Recovery observed {}. Command completion was not confirmed.",
                        status.as_str()
                    );
                    self.store
                        .complete_state(
                            actor,
                            &claim,
                            status,
                            &container_ids,
                            crate::StackStateOutcome::Unconfirmed(&outcome),
                        )
                        .await?;
                    self.notifier.changed(claim.stack_id, "stateReconciled");
                    count += 1;
                }
            }
            remaining = limit
                .clamp(1, 100)
                .saturating_sub(i64::try_from(count).unwrap_or(limit));
        }
        if remaining > 0 {
            for (actor, claim) in self.store.stale_delete_claims(cutoff, remaining).await? {
                if claim.platform_offline {
                    self.store
                        .complete_delete(actor, std::slice::from_ref(&claim))
                        .await?;
                    self.notifier.changed(claim.stack_id, "deleted");
                    count += 1;
                    continue;
                }
                let orchestration = orchestration(&claim.platform_type);
                let snapshot = self
                    .runtime
                    .runtime_snapshot(
                        claim.platform_id,
                        &claim.project_name,
                        orchestration,
                        &self.shutdown.child_token(),
                    )
                    .await?;
                if snapshot.containers.is_empty() && snapshot.services.is_empty() {
                    self.store
                        .complete_delete(actor, std::slice::from_ref(&claim))
                        .await?;
                    self.notifier.changed(claim.stack_id, "deleted");
                    count += 1;
                } else {
                    self.store.release_delete(&[claim.stack_id]).await?;
                    self.notifier.changed(claim.stack_id, "deleteRecovered");
                    count += 1;
                }
            }
        }
        Ok(count)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_apply(
    runtime: Arc<dyn StackRuntime>,
    source_materializer: Option<Arc<dyn StackSourceMaterializerPort>>,
    store: Arc<dyn StackRepository>,
    bindings: Arc<dyn StackBindingResolverPort>,
    sops: Option<Arc<dyn citadel_bindings::sops::SopsResolver>>,
    build_images: Option<Arc<dyn StackBuildImageResolverPort>>,
    notifier: Arc<dyn StackChangeNotifier>,
    alerts: Option<Arc<dyn AlertEventSink>>,
    update_scanner: Option<Arc<dyn StackUpdateScanner>>,
    actor: ActorId,
    administrator: bool,
    mut claim: StackOperationClaim,
    webhook_job_id: Option<Uuid>,
    source_commit: Option<String>,
    host_revision: Option<String>,
    cancellation: CancellationToken,
    timeout: Duration,
    sender: mpsc::Sender<StackProgressItem>,
    public_error: &std::sync::OnceLock<String>,
    applied_commit: Option<tokio::sync::oneshot::Sender<String>>,
) -> Result<(), StackError> {
    // Preparation can fail before Docker sees a request. Settle the claim
    // and notify other subscribers even when the progress stream has gone.
    let reject = async |claim: &StackOperationClaim, message: &str| {
        let persisted = store.reject_apply(actor, claim, message).await;
        if persisted.is_ok() {
            notifier.changed(claim.stack_id, "failed");
        }
        let _ = sender
            .send(StackProgressItem::completed(
                StackReleaseStatus::Failed,
                message,
            ))
            .await;
        persisted
    };
    let fail_before_runtime = async |claim: &StackOperationClaim, message: &str| {
        reject(claim, message).await?;
        Err(StackError::Runtime(message.to_owned()))
    };
    let _ = sender
        .send(StackProgressItem::stage(
            "prepare",
            "Resolving Stack variables and secrets...",
        ))
        .await;
    if let StackSpec::Host { host, snapshot, .. } = &mut claim.spec
        && claim.operation != "Rollback"
    {
        // The baseline authorizes this read. Only a verified capture can
        // describe the inputs of this attempt if preparation fails.
        let baseline = snapshot.take();
        let captured = async {
            let baseline = baseline.as_ref().ok_or(StackError::NotFound)?;
            let automatic = host_revision.is_none();
            let disk = runtime
                .host_files(
                    claim.platform_id,
                    crate::host::HostRequest::Read {
                        restricted: false,
                        preview_path: None,
                        host: host.clone(),
                        project: claim.project_name.clone(),
                        approved: (!administrator || automatic).then(|| baseline.approved()),
                    },
                    &cancellation,
                )
                .await?;
            if disk.target != baseline.target
                || match &host_revision {
                    Some(review) => &disk.review_revision() != review,
                    None => disk.revision != baseline.revision,
                }
                || disk.problem.is_some()
            {
                return Err(StackError::Conflict(
                    "Host inputs changed. Review the current files.".into(),
                ));
            }
            if automatic
                && store
                    .host_reference(claim.stack_id, true)
                    .await?
                    .is_none_or(|a| a.revision != disk.revision)
            {
                return Err(StackError::Conflict(
                    "Host automation requires an unchanged applied revision.".into(),
                ));
            }
            Ok(disk)
        }
        .await;
        if let Err(e) = captured.and_then(|disk| claim.spec.pin_host(disk)) {
            return fail_before_runtime(&claim, &e.to_string()).await;
        }
    }
    let mut source = match super::source::materialize(
        source_materializer.as_deref(),
        &claim.spec,
        super::source::Selection::Apply(ActorId::new(claim.actor_id), source_commit.as_deref()),
        &cancellation,
    )
    .await
    {
        Ok(source) => source,
        Err(error) => return fail_before_runtime(&claim, &error.to_string()).await,
    };
    if let (Some(job), Some(commit)) = (webhook_job_id, source.resolved_commit_sha.as_deref())
        && let Err(error) = store.record_webhook_revision(job, &claim, commit).await
    {
        return fail_before_runtime(&claim, &error.to_string()).await;
    }
    let attachments = claim.spec.common().files.as_deref().unwrap_or_default();
    let original = attachments
        .iter()
        .any(|file| file.bindings.as_ref().is_some_and(|l| !l.is_empty()))
        .then(|| source.clone());
    let mut consumed = BTreeSet::new();
    if let Err(error) = crate::files::prepare_inputs(&mut source, &claim, &mut consumed) {
        return fail_before_runtime(&claim, &error.to_string()).await;
    }
    let mut compose_files = match source.compose_contents() {
        Ok(files) => files,
        Err(error) => {
            return fail_before_runtime(&claim, &error.to_string()).await;
        }
    };
    let resolved_build_images = if claim.spec.common().build_image_bindings.is_empty() {
        Vec::new()
    } else {
        let Some(resolver) = build_images else {
            return fail_before_runtime(&claim, "Stack Build image resolution is unavailable.")
                .await;
        };
        match resolver
            .resolve(&claim.spec.common().build_image_bindings)
            .await
        {
            Ok(resolved) => resolved,
            Err(error) => {
                return fail_before_runtime(&claim, &error.to_string()).await;
            }
        }
    };
    if !resolved_build_images.is_empty() {
        for resolved in &resolved_build_images {
            let _ = sender
                .send(StackProgressItem::system(format!(
                    "Resolved service '{}' from Build{}.",
                    resolved.service_name,
                    resolved
                        .build_run_id
                        .map(|id| format!(" Run {id}"))
                        .unwrap_or_default()
                )))
                .await;
        }
    }
    let mut model = match parse_compose(&compose_files) {
        Ok(value) => value,
        Err(error) => {
            let message = error.to_string();
            report_stack_configuration_failure(alerts.as_ref(), &claim, &message).await;
            reject(&claim, &message).await?;
            return Err(error);
        }
    };
    let release_source = git_source(
        &claim.spec,
        source.resolved_commit_sha.as_deref(),
        source_commit,
        &compose_files,
    );
    let names = model.variables.iter().cloned().collect::<Vec<_>>();
    let links = attachments
        .iter()
        .filter(|file| file.project || consumed.contains(&file.path))
        .flat_map(|file| file.bindings.iter().flatten().cloned())
        .collect::<Vec<_>>();
    let resolution = tokio::select! {
        biased;
        () = cancellation.cancelled() => Err(StackError::Cancelled),
        result = tokio::time::timeout(timeout, bindings.resolve(claim.stack_id, &names, &links, Some(claim.row_version))) =>
            result.unwrap_or_else(|_| Err(StackError::Validation("Binding resolution timed out.".into()))),
    };
    let resolved = match resolution {
        Ok(value) => value,
        Err(error) => {
            let message = error.to_string();
            report_stack_configuration_failure(alerts.as_ref(), &claim, &message).await;
            reject(&claim, &message).await?;
            return Err(error);
        }
    };
    if let Some(mut input) = original {
        match crate::file_bindings::render(&mut input, &claim, &consumed, &resolved)
            .and_then(|()| input.compose_contents())
        {
            Ok(rendered) => {
                source = input;
                compose_files = rendered;
            }
            Err(error) => {
                return fail_before_runtime(&claim, &error.to_string()).await;
            }
        }
    }
    let protected = match super::protected::prepare_apply(
        sops.as_deref(),
        runtime.as_ref(),
        &mut claim,
        &mut source,
        &cancellation,
        &sender,
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return fail_before_runtime(&claim, &error.to_string()).await,
    };
    if let StackSpec::Host { services, .. } = &claim.spec {
        model.services.retain(|s| services.contains(&s.name));
    }
    if claim
        .service_names
        .iter()
        .any(|name| !model.services.iter().any(|service| service.name == *name))
    {
        return fail_before_runtime(
            &claim,
            "A selected Service does not exist in the materialized Stack configuration.",
        )
        .await;
    }
    if !resolved_build_images.is_empty() {
        let override_path = ".citadel/citadel.build-images.yml".to_owned();
        source.files.push(StackSourceFile {
            relative_path: override_path.clone(),
            content: build_image_override(&resolved_build_images).into_bytes(),
        });
        source.compose_paths.push(override_path);
    }
    let (environment, redactions) = match resolve_environment(&model, &resolved, &source) {
        Ok(value) => value,
        Err(error) => {
            let message = error.to_string();
            report_stack_configuration_failure(alerts.as_ref(), &claim, &message).await;
            reject(&claim, &message).await?;
            return Err(error);
        }
    };
    let _ = sender
        .send(StackProgressItem::system(
            resolution_message::compose_resolution_message(
                &model,
                &resolved,
                source.env_file_paths.len(),
                &redactions,
            ),
        ))
        .await;
    // A build may redeploy just one service from a newer branch head.
    // Only a full Apply can advance the Stack's release and source.
    if claim.service_names.is_empty()
        && let Some(source) = release_source.as_ref()
        && let Err(error) = store.record_apply_source(&mut claim, source).await
    {
        return fail_before_runtime(&claim, &error.to_string()).await;
    }
    let host_source = source.host.as_ref().and_then(|host| {
        host.source_fingerprint(claim.platform_id, claim.stack_id, &claim.project_name)
    });
    let labels_override = match create_ownership_labels_override(
        &compose_files,
        claim.stack_id,
        claim.release_id,
        claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm,
        host_source.as_deref(),
    ) {
        Ok(value) => value,
        Err(error) => {
            let message = error.to_string();
            reject(&claim, &message).await?;
            return Err(error);
        }
    };
    // Only immutable binding snapshots are needed after execution. Parsed YAML,
    // copied Compose text and resolved secret values are preparation-only.
    drop(compose_files);
    let compose_names = model
        .variables
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    drop(model);
    let snapshots = resolved
        .entries
        .into_iter()
        .filter(|entry| compose_names.contains(&entry.name.to_ascii_lowercase()))
        .map(|entry| entry.snapshot)
        .collect::<Vec<_>>();
    let labels_override_path = ".citadel/citadel.labels.yml".to_owned();
    source.files.push(StackSourceFile {
        relative_path: labels_override_path.clone(),
        content: labels_override.into_bytes(),
    });
    source.labels_override_path = Some(labels_override_path);
    if let Err(error) = source.validate_input_size(&environment) {
        return fail_before_runtime(&claim, &error.to_string()).await;
    }
    let _ = sender
        .send(StackProgressItem::stage(
            "apply",
            "Submitting Stack deployment to Docker...",
        ))
        .await;
    if let Err(error) = bindings.verify(claim.stack_id, &resolved.evidence).await {
        return fail_before_runtime(&claim, &error.to_string()).await;
    }
    if let (Some(evidence), Some(resolver)) = (protected, sops.as_ref())
        && let Err(error) = evidence
            .verify(resolver.as_ref())
            .await
            .map_err(StackError::from_sops)
    {
        return fail_before_runtime(&claim, &error.to_string()).await;
    }
    let progress = StackProgress {
        apply: Some(ApplyProgressClaim {
            store: store.clone(),
            stack: claim.stack_id,
            release: claim.release_id,
            version: claim.row_version,
        }),
        ..StackProgress::new(sender.clone(), redactions.clone(), cancellation.clone())
    };
    let outcome = tokio::time::timeout(
        timeout,
        runtime.apply(
            &claim,
            &source,
            &environment,
            &cancellation,
            Some(&progress),
        ),
    )
    .await;
    // Runtime has finished borrowing the bundle. Completion retries only need
    // release_source and snapshots, not repository bytes or environment values.
    drop(source);
    drop(environment);
    drop(progress);
    match outcome {
        Ok(Ok(mut result)) => {
            redact_runtime_messages(&mut result, &redactions);
            let findings = result.policy_findings();
            let outcome_message = if result.status == StackReleaseStatus::Healthy {
                let action = if claim.operation == "Rollback" {
                    "Stack rolled back"
                } else {
                    "Stack applied"
                };
                match findings.len() {
                    0 => format!("{action} successfully."),
                    1 => format!("{action} with 1 policy finding."),
                    n => format!("{action} with {n} policy findings."),
                }
            } else {
                // Keep the redacted Docker diagnostic in the reserved final
                // entry even if the original output exceeded the log budget.
                let diagnostic = apply_failure_message(&result);
                let _ = public_error.set(diagnostic.clone());
                std::iter::once(diagnostic)
                    .chain(findings)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let persistence = if result.status == StackReleaseStatus::Healthy {
                // Commit the release even when a progress observer has fallen behind.
                let _ =
                    sender.try_send(StackProgressItem::stage("save", "Saving Stack release..."));
                let container_ids =
                    applied_container_ids(runtime.as_ref(), &claim, &cancellation).await;
                let applied_at = chrono::Utc::now();
                for binding in &mut claim.spec.common_mut().build_image_bindings {
                    if !claim.service_names.is_empty()
                        && !claim
                            .service_names
                            .iter()
                            .any(|name| name == &binding.service_name)
                    {
                        continue;
                    }
                    if let Some(resolved) = resolved_build_images.iter().find(|resolved| {
                        resolved
                            .service_name
                            .eq_ignore_ascii_case(&binding.service_name)
                    }) {
                        binding.record_applied(resolved, applied_at);
                    }
                }
                // Retry only completion persistence, preserving the source,
                // bindings and build provenance of the successful Docker run.
                for attempt in 0..3 {
                    match store
                        .complete_apply(
                            actor,
                            &claim,
                            &result,
                            &snapshots,
                            release_source.as_ref(),
                            container_ids.as_ref(),
                        )
                        .await
                    {
                        Ok(()) => break,
                        Err(StackError::Storage(_)) if attempt < 2 => {
                            tokio::time::sleep(Duration::from_millis(100 * (attempt + 1))).await;
                        }
                        Err(error) => {
                            let mut terminal = StackProgressItem::completed(
                                StackReleaseStatus::Unknown,
                                format!(
                                    "Docker completed the Stack deployment, but saving its result failed. Recovery will check the deployed Stack: {error}"
                                ),
                            );
                            terminal.stage = Some("save");
                            let _ = sender.send(terminal).await;
                            notifier.changed(claim.stack_id, "outcomeUnknown");
                            return Err(error);
                        }
                    }
                }
                // Report this operation's committed SHA even if another Apply
                // changes the current release before the scheduler reads it.
                if let (Some(reply), Some(revision)) = (applied_commit, release_source) {
                    let _ = reply.send(revision.resolved_commit_sha);
                }
                if let Err(error) = super::update_checks::refresh_applied_images(
                    store.as_ref(),
                    update_scanner.as_deref(),
                    actor,
                    administrator,
                    &claim,
                    &cancellation,
                )
                .await
                {
                    tracing::warn!(stack_id=%claim.stack_id, %error, "Stack deployed, but image update status could not be refreshed");
                    let _ = sender.send(StackProgressItem::system(
                        "Stack deployed, but image update status could not be refreshed. Run Check for updates to retry.",
                    )).await;
                }
                notifier.changed(claim.stack_id, "applied");
                Ok(())
            } else {
                let denied = result.messages.iter().any(|m| {
                    m.event_type == StackApplyEventType::CommandCompleted && m.policy_rule.is_some()
                });
                let persistence = if denied {
                    store.reject_apply(actor, &claim, &outcome_message).await
                } else {
                    store
                        .fail_apply(actor, &claim, &outcome_message, false)
                        .await
                };
                notifier.changed(claim.stack_id, "failed");
                persistence
            };
            let mut terminal = StackProgressItem::completed(
                result.status,
                outcome_message.lines().next().unwrap_or(&outcome_message),
            );
            terminal.stage = Some(if result.status == StackReleaseStatus::Healthy {
                "save"
            } else {
                "apply"
            });
            let _ = sender.send(terminal).await;
            persistence?;
            if result.status != StackReleaseStatus::Healthy {
                return Err(StackError::Runtime(outcome_message));
            }
        }
        Ok(Err(error)) => {
            let unknown = matches!(error, StackError::Runtime(_) | StackError::Cancelled);
            let message = redact(error.to_string(), &redactions);
            let persisted = if unknown {
                store.fail_apply(actor, &claim, &message, true).await
            } else {
                store.reject_apply(actor, &claim, &message).await
            };
            notifier.changed(
                claim.stack_id,
                if unknown { "outcomeUnknown" } else { "failed" },
            );
            // The one-time response may include foreign Docker names. Save only
            // the error permitted by Stack access if Platform access changes.
            let _ = public_error.set(message.clone());
            let response = caller_error(
                error,
                store.as_ref(),
                actor,
                administrator,
                claim.platform_id,
            )
            .await;
            let _ = sender
                .send(StackProgressItem::completed(
                    StackReleaseStatus::Failed,
                    redact(response.to_string(), &redactions),
                ))
                .await;
            persisted?;
            return Err(StackError::Runtime(message));
        }
        Err(_) => {
            let message = "Stack operation timed out before its Docker outcome could be confirmed.";
            let persisted = store.fail_apply(actor, &claim, message, true).await;
            notifier.changed(claim.stack_id, "outcomeUnknown");
            let _ = sender
                .send(StackProgressItem::completed(
                    StackReleaseStatus::TimedOut,
                    message,
                ))
                .await;
            persisted?;
            return Err(StackError::Runtime(message.to_owned()));
        }
    }
    Ok(())
}

pub(super) fn build_image_override(bindings: &[ResolvedStackBuildImageBinding]) -> String {
    let mut output = String::from("services:\n");
    for binding in bindings {
        output.push_str("  ");
        output.push_str(&yaml_quote(&binding.service_name));
        output.push_str(":\n    image: ");
        output.push_str(&yaml_quote(&binding.image_reference));
        output.push('\n');
    }
    output
}

pub(super) fn yaml_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(super) async fn report_stack_configuration_failure(
    alerts: Option<&Arc<dyn AlertEventSink>>,
    claim: &StackOperationClaim,
    message: &str,
) {
    let Some(alerts) = alerts else { return };
    let observation = AlertObservation {
        alert_type: "StackConfigurationResolutionFailed".to_owned(),
        info: serde_json::json!({
            "StackId": claim.stack_id,
            "StackName": claim.name,
            "Reason": message,
            "HumanMessage": message,
        }),
        resource_id: claim.stack_id,
        resource_name: claim.name.clone(),
        resource_type: "Stack".to_owned(),
        deduplication_component: claim.release_id.to_string(),
        observed_at: chrono::Utc::now(),
        value: None,
        matched: true,
    };
    if let Err(error) = alerts.observe(&observation).await {
        tracing::warn!(%error, stack_id=%claim.stack_id, "Stack configuration Alert evaluation failed");
    }
}

pub(super) fn git_source(
    spec: &StackSpec,
    resolved: Option<&str>,
    source_commit: Option<String>,
    compose_files: &[String],
) -> Option<crate::StackReleaseSource> {
    match (spec, resolved) {
        (
            StackSpec::Git {
                git_repo_id,
                branch,
                commit_sha,
                compose_paths,
                working_directory,
                compose_env_files_from_repo,
                watch_paths,
                additional_env_file_from_repo,
                ..
            },
            Some(resolved_commit_sha),
        ) => Some(crate::StackReleaseSource {
            source_type: crate::StackSource::Git,
            git_repository_id: Some(*git_repo_id),
            git_repository_name: None,
            branch: Some(branch.clone()),
            // An image-only Apply requests the deployed SHA without pinning the saved spec.
            requested_commit_sha: source_commit.or_else(|| commit_sha.clone()),
            resolved_commit_sha: resolved_commit_sha.to_owned(),
            compose_paths: compose_paths.clone(),
            env_file_paths: if compose_env_files_from_repo.is_empty() {
                additional_env_file_from_repo.clone()
            } else {
                compose_env_files_from_repo.clone()
            },
            git_repository_url: None,
            working_directory: working_directory.clone().or_else(|| {
                compose_paths[0]
                    .rsplit_once('/')
                    .map(|(parent, _)| parent.to_owned())
            }),
            watch_paths: Some(watch_paths.clone()),
            compose_env_files_from_repo: Some(if compose_env_files_from_repo.is_empty() {
                additional_env_file_from_repo.clone()
            } else {
                compose_env_files_from_repo.clone()
            }),
            compose_digest: Some(compose_digest(compose_files)),
        }),
        _ => None,
    }
}

fn record_progress(
    logs: &mut citadel_activities::operation_logs::Writer,
    item: &StackProgressItem,
    public_error: Option<&str>,
) {
    use crate::StackApplyEventType::*;
    let message = item.message.as_deref().unwrap_or_default();
    match item.event_type {
        CommandCompleted => {
            let level = if item.exit_code == Some(0) {
                "success"
            } else {
                "error"
            };
            logs.finish(item.stage, level, public_error.unwrap_or(message));
        }
        PolicyFinding => logs.finding(message),
        _ => {
            let severity = if item.error_detail().is_some() {
                "error"
            } else {
                item.severity.as_deref().unwrap_or("info")
            };
            logs.push(item.stage, severity, message);
        }
    }
}
