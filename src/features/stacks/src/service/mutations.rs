use super::*;
use citadel_primitives::AuthorizedResource;
impl StackService {
    /// Evaluates the bounded set of active Stacks whose drift policy is enabled.
    /// A failure on one Stack is returned to the caller for diagnostics without
    /// preventing the remaining candidates from being checked.
    /// The daemon-event fast path shares the same reconciliation and persisted
    /// drift state as the sweep, but never reverses an intentional stop/pause.
    pub async fn monitor_container_event(&self, id: Uuid) -> Result<(), StackError> {
        let actor = ActorId::new(Uuid::from_u128(1));
        let stack = self.store.get_authorized(actor, true, id).await?;
        if !event_drift_eligible(&stack) {
            return Ok(());
        }
        let stack: crate::StackDriftContext = stack.resource.into();
        let can_auto_fix = stack.drift_policy.mode == crate::StackDriftMode::AutoFix
            && self.operational_guardrails_enabled().await?;
        let (report, _) = self.monitor_candidate(&stack, actor, can_auto_fix).await?;
        if let Some((status, info)) = drift_status_update(&stack, &report)
            && self.store.record_drift(&stack, status, info).await?
        {
            self.notifier.changed(id, "driftChanged");
        }
        Ok(())
    }

    pub async fn create(
        &self,
        caller: impl Into<crate::StackCaller>,
        administrator: bool,
        input: CreateStack,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        self.create_with_host_files(caller, administrator, input, None)
            .await
    }

    pub async fn create_with_host_files(
        &self,
        caller: impl Into<crate::StackCaller>,
        administrator: bool,
        mut input: CreateStack,
        new_files: Option<Vec<crate::host::HostEdit>>,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        let caller = caller.into();
        let actor = caller.actor();
        normalize_name(&mut input.name)?;
        normalize_description(&mut input.description)?;
        if input.platform_id.is_nil() {
            return Err(validation("A Platform must be selected."));
        }
        if input.stack_source != input.spec.source() {
            return Err(validation(
                "Stack source and specification type must match.",
            ));
        }
        if input.spec.common().file_set_id.is_some()
            || (input.duplicate_source.is_some() && input.spec.common().files.is_some())
        {
            return Err(validation(
                "Saved file sets cannot be copied between Stacks.",
            ));
        }
        input.spec = input.spec.for_create();
        input.spec.derive_host_mappings();
        caller.authorize_new_source(&input.spec)?;
        input.spec.validate()?;
        input.drift_policy = Some(input.drift_policy.unwrap_or_default().normalized());
        if input.duplicate_source.is_some() {
            input
                .spec
                .validate_duplicate(input.drift_policy.as_ref().expect("normalized above"))?;
        }
        input.tag_ids = normalize_tags(&input.tag_ids);
        if input.tag_ids.len() > 100 {
            return Err(validation("A Stack cannot contain more than 100 Tags."));
        }
        let creating_files = new_files.is_some();
        if matches!(input.spec, StackSpec::Host { .. }) {
            if input.duplicate_source.is_some() {
                return Err(StackError::Forbidden);
            }
            let capture = self
                .prepare_host_project(actor, administrator, &input, new_files)
                .await?;
            input.spec.link_host(capture)?;
        } else if creating_files {
            return Err(validation("Only Host Stacks can create files on the host."));
        }
        if input.spec.common().sops.is_some()
            || matches!(&input.spec,StackSpec::Host{snapshot:Some(disk),..} if !disk.encrypted_paths.is_empty())
            || input
                .spec
                .common()
                .files
                .iter()
                .flatten()
                .any(|f| f.content.as_deref().is_some_and(crate::sops::encrypted))
        {
            self.prepare_sops_save(
                (actor, administrator),
                input.platform_id,
                &mut input.spec,
                None,
            )
            .await?;
        }
        self.persist_creation(actor, administrator, &input, creating_files)
            .await
    }

    pub(super) async fn persist_creation(
        &self,
        actor: ActorId,
        administrator: bool,
        input: &CreateStack,
        creating_files: bool,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        let created = self.store.create(actor, administrator, input).await.map_err(|error| {
            // A database rollback cannot undo a write to an independent host.
            // Retain original files and make recovery explicit instead of replaying the write.
            if creating_files && !matches!(error, StackError::Forbidden) {
                StackError::Conflict("Files were created on the host. Refresh Stacks and load the directory to link it if needed.".into())
            } else {
                error
            }
        })?;
        self.notifier.changed(created.id, "created");
        Ok(created)
    }

    pub async fn update(
        &self,
        caller: impl Into<crate::StackCaller>,
        administrator: bool,
        id: Uuid,
        mut input: UpdateStack,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        let caller = caller.into();
        let actor = caller.actor();
        let current = self.store.get_authorized(actor, administrator, id).await?;
        let expected = input.row_version.unwrap_or(current.row_version);
        let spec = self
            .prepare_update(caller, administrator, &current, &mut input)
            .await?;
        let updated = self
            .store
            .update(caller, administrator, id, expected, &input, &spec)
            .await?;
        self.notifier.changed(id, "updated");
        Ok(updated)
    }

    pub(super) async fn prepare_update(
        &self,
        caller: crate::StackCaller,
        administrator: bool,
        current: &crate::Stack,
        input: &mut UpdateStack,
    ) -> Result<StackSpec, StackError> {
        if let Some(name) = input.name.as_mut() {
            normalize_name(name)?;
        }
        if let Some(description) = input.description.as_mut() {
            normalize_description(description)?;
        }
        if input
            .spec
            .as_ref()
            .is_some_and(|patch| patch.get("files").is_some())
            && input.row_version.is_none()
        {
            return Err(validation(
                "Include the current Stack version when saving files.",
            ));
        }
        let mut api = serde_json::to_value(current.spec.as_ref().ok_or_else(|| {
            StackError::Storage("Stack has no current specification.".to_owned())
        })?)
        .map_err(|error| StackError::Storage(error.to_string()))?;
        if let Some(patch) = &input.spec {
            merge_json(&mut api, patch);
        }
        let attached = api.get("files").is_some();
        let mut spec: StackSpec = serde_json::from_value(api).map_err(|error| {
            if attached {
                validation("Invalid Stack specification. Check the attached files.")
            } else {
                validation(&format!("Invalid Stack specification: {error}"))
            }
        })?;
        if input
            .stack_source
            .is_some_and(|source| source != spec.source())
            || current.stack_source != spec.source()
        {
            return Err(validation("A Stack source type cannot be changed."));
        }
        spec.derive_host_mappings();
        caller.authorize_commands(&spec)?;
        spec.validate()?;
        let before = current.spec.as_ref().ok_or(StackError::NotFound)?;
        let moving = input
            .platform_id
            .is_some_and(|p| Some(p) != current.platform_id);
        let mut host_changed = false;
        if let (StackSpec::Host { host: prior, .. }, StackSpec::Host { host, .. }) =
            (before, &mut spec)
        {
            if moving {
                return Err(StackError::ProjectIdentityChanged);
            }
            if host.target.is_empty() {
                host.target.clone_from(&prior.target);
            }
            host_changed = host != prior;
            if host_changed
                && (!administrator
                    || host.target != prior.target
                    || host.directory != prior.directory)
            {
                return Err(StackError::Forbidden);
            }
        }
        let prior = before.common().sops.as_ref();
        let next = spec.common().sops.as_ref();
        // Disconnecting keeps the encrypted inputs pending. The transaction still
        // authorizes the change and checks the version, even if the source is offline.
        let disconnect = matches!((prior, next), (Some(old), Some(new))
            if old.credential_id.is_some() && new.credential_id.is_none() && old.files == new.files);
        let check_sops = (prior != next && !disconnect)
            || (next.is_some() && (moving || before.sops_inputs_changed(&spec)))
            || spec
                .common()
                .files
                .iter()
                .flatten()
                .any(|f| f.content.as_deref().is_some_and(crate::sops::encrypted));
        if (disconnect || check_sops)
            && (input.row_version.is_none() || matches!(caller, crate::StackCaller::Action { .. }))
        {
            return Err(StackError::Forbidden);
        }
        if host_changed || check_sops {
            let target = input
                .platform_id
                .or(current.platform_id)
                .ok_or(StackError::NotFound)?;
            let mut selected = spec.clone();
            if matches!(spec, StackSpec::Host { .. }) {
                // Both the selection and SOPS must use the exact Host revision reviewed in the form.
                let disk = self
                    .preview_host_spec(
                        caller.actor(),
                        administrator,
                        target,
                        Some(current.id),
                        &spec,
                    )
                    .await?;
                selected.pin_host(disk)?;
            }
            if check_sops {
                self.review_files(caller.actor(), administrator, current.id, &mut selected)
                    .await?;
                self.prepare_sops_save(
                    (caller.actor(), administrator),
                    target,
                    &mut selected,
                    None,
                )
                .await?;
                // Settings never advance the last successful Host release.
                spec.common_mut().sops = selected.common_mut().sops.take();
            }
        }
        Ok(spec)
    }

    pub async fn update_metadata(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        mut description: Option<String>,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        normalize_description(&mut description)?;
        let updated = self
            .store
            .update_metadata(actor, administrator, id, description.as_deref())
            .await?;
        self.notifier.changed(id, "updated");
        Ok(updated)
    }

    pub async fn rename(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        mut name: String,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        normalize_name(&mut name)?;
        let updated = self.store.rename(actor, administrator, id, &name).await?;
        self.notifier.changed(id, "renamed");
        Ok(updated)
    }
}
