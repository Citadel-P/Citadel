use super::*;
use crate::host::*;

impl StackService {
    pub(super) async fn prepare_host_project(
        &self,
        actor: ActorId,
        administrator: bool,
        input: &CreateStack,
        files: Option<Vec<HostEdit>>,
    ) -> Result<HostSnapshot, StackError> {
        let StackSpec::Host {
            host,
            common,
            revision,
            ..
        } = &input.spec
        else {
            return Err(StackError::Forbidden);
        };
        let project = common
            .project_name
            .as_deref()
            .ok_or(StackError::Forbidden)?;
        let platform = input.platform_id;
        let cancel = self.shutdown.child_token();
        let Some(edits) = files else {
            let capture = self
                .preview_host_spec(actor, administrator, platform, None, &input.spec)
                .await?;
            self.check_unused_project(platform, &capture.project)
                .await?;
            return Ok(capture);
        };
        if !revision.is_empty() || !host.target.is_empty() || edits.is_empty() || edits.len() > 64 {
            return Err(validation(
                "Select a new Host project and provide its files.",
            ));
        }
        if !administrator {
            self.store
                .authorize_host_files(actor, administrator, platform, None)
                .await?;
        }
        if input.spec.common().sops.is_some()
            || edits.iter().any(|e| crate::sops::encrypted(&e.content))
        {
            return Err(validation(
                "Create encrypted files externally, then load the existing project.",
            ));
        }
        let inspected = self
            .runtime
            .host_files(
                platform,
                HostRequest::Inspect {
                    directory: host.directory.clone(),
                    restricted: !administrator,
                },
                &cancel,
            )
            .await?;
        if !inspected.new_project {
            return Err(StackError::Conflict(
                "The directory already contains files. Load the project instead.".into(),
            ));
        }
        let daemon = inspected
            .target
            .rsplitn(3, ':')
            .nth(2)
            .filter(|s| !s.is_empty())
            .ok_or(StackError::ProjectIdentityChanged)?;
        self.check_unused_project(platform, project).await?;
        self.store
            .check_host_creation(
                actor,
                administrator,
                input,
                daemon.strip_suffix(":missing").unwrap_or(daemon),
            )
            .await?;
        let request = HostRequest::Create {
            host: host.clone(),
            project: project.to_owned(),
            edits,
            target: inspected.target,
        };
        self.runtime.host_files(platform, request, &cancel).await
    }

    async fn check_unused_project(&self, platform: Uuid, project: &str) -> Result<(), StackError> {
        let snapshot = self
            .runtime
            .runtime_snapshot(
                platform,
                project,
                StackOrchestrationMode::DockerCompose,
                &self.shutdown.child_token(),
            )
            .await?;
        if !snapshot.containers.is_empty() {
            return Err(validation(
                "Import the existing Compose project before deploying.",
            ));
        }
        Ok(())
    }

    pub async fn host_files(
        &self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        action: &str,
        query: HostQuery,
    ) -> Result<HostReview, StackError> {
        let cancel = self.shutdown.child_token();
        if !admin {
            if query.stack.is_none() || action == "Save" {
                self.store
                    .authorize_host_files(actor, admin, platform, query.stack)
                    .await?;
            } else if action != "Read" {
                return Err(StackError::Forbidden);
            }
        }
        let mut reply = HostReview::default();
        let mut prior = None;
        let mut saving = None;
        let mut settings = None;
        let mut version = None;
        let mut project = query.project;
        let mut selection = query.selection;
        if let Some(id) = query.stack {
            let current = self.store.get_authorized(actor, admin, id).await?;
            if current.platform_id != Some(platform) {
                return Err(StackError::Forbidden);
            }
            let Some(StackSpec::Host {
                host,
                common,
                needs_container_review,
                ..
            }) = &current.spec
            else {
                return Err(StackError::NotFound);
            };
            version = Some(current.row_version);
            let name = common.project_name.as_ref().ok_or(StackError::NotFound)?;
            let members = matches!(action, "Members" | "PreviewMembers");
            let requires_idle = members || action == "Save";
            if requires_idle && query.version != version {
                return Err(StackError::Conflict(
                    "The Stack changed. Reload and retry.".into(),
                ));
            }
            if requires_idle
                && current.control_state != citadel_primitives::ResourceControlState::Idle
            {
                return Err(StackError::Conflict(
                    "Wait for the current Stack operation to finish.".into(),
                ));
            }
            if members && admin {
                if !needs_container_review {
                    return Err(StackError::Conflict(
                        "No containers need review. Refresh this Stack.".into(),
                    ));
                }
                // Like the Deploy preview, only an explicit administrator request
                // can read new dependencies. Never accept a different host path.
                let preview = action == "PreviewMembers";
                let reference = self
                    .store
                    .host_reference(id, false)
                    .await?
                    .ok_or(StackError::NotFound)?;
                let disk = self
                    .runtime
                    .host_files(
                        platform,
                        HostRequest::Read {
                            restricted: false,
                            preview_path: None,
                            host: host.clone(),
                            project: name.clone(),
                            approved: (!preview).then(|| reference.approved()),
                        },
                        &cancel,
                    )
                    .await?;
                if disk.target != reference.target {
                    return Err(StackError::ProjectIdentityChanged);
                }
                if let Some(problem) = disk.problem {
                    if query.revision.is_some() {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    reply.disk.problem = Some(problem);
                    return Ok(reply);
                }
                let claim = self
                    .runtime
                    .host_members(platform, id, name, &cancel)
                    .await?;
                if claim
                    .services
                    .iter()
                    .any(|service| !disk.services.contains(&service.name))
                {
                    return Err(validation(
                        "Review the selected Compose files. A Docker service is missing from this project.",
                    ));
                }
                reply.disk.revision =
                    compose_digest(&[import_runtime_fingerprint(&claim), disk.review_revision()]);
                reply.containers = claim.container_names.clone();
                if preview && query.revision.is_none() {
                    reply.disk.files = disk.files;
                    for file in &mut reply.disk.files {
                        file.content = None;
                        file.writable = false;
                    }
                }
                if let Some(revision) = query.revision {
                    if revision != reply.disk.revision {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    self.store
                        .refresh_host_members(actor, admin, id, current.row_version, claim)
                        .await?;
                    self.notifier.changed(id, "imported");
                }
                return Ok(reply);
            }
            if action != "Preview" || !admin {
                selection = Some(host.clone())
            }
            project = name.clone();
            prior = Some(
                self.store
                    .host_reference(id, false)
                    .await?
                    .ok_or(StackError::NotFound)?,
            );
            if action == "Save"
                && common.sops.as_ref().is_some_and(|s| {
                    s.files.iter().any(|f| {
                        query
                            .edits
                            .iter()
                            .any(|e| e.path == f.path || e.path == f.logical())
                    })
                })
            {
                return Err(validation("Update SOPS files outside Citadel."));
            }
            if action == "Save" {
                if let Some((caller, mut patch)) = query.settings {
                    if caller.actor() != actor || patch.platform_id.is_some_and(|p| p != platform) {
                        return Err(StackError::Forbidden);
                    }
                    if patch.row_version.is_some_and(|v| v != current.row_version) {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    let spec = self
                        .prepare_update(caller, admin, &current, &mut patch)
                        .await?;
                    // The write and its observation both refer to the current selection.
                    if !matches!(&spec, StackSpec::Host { host: next, common, .. }
                        if next == host && common.project_name.as_ref() == Some(name))
                    {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    if spec.common().sops != common.sops {
                        return Err(validation(
                            "Save the Host file edits first, then review and save SOPS access separately.",
                        ));
                    }
                    settings = Some(HostSettingsUpdate {
                        caller,
                        administrator: admin,
                        patch,
                        spec,
                    });
                }
                saving = Some(current.resource);
            }
        }
        let request = match action {
            "Discover" if query.stack.is_none() => HostRequest::Discover,
            "Hint" if query.stack.is_none() => HostRequest::Hint {
                project,
                restricted: !admin,
            },
            "Inspect" if query.stack.is_none() => HostRequest::Inspect {
                directory: query
                    .path
                    .clone()
                    .ok_or_else(|| validation("Select a project directory."))?,
                restricted: !admin,
            },
            "Read" | "Preview" => HostRequest::Read {
                // Existing links remain pinned to their approved inputs and target.
                restricted: !admin && query.stack.is_none(),
                preview_path: query.path.clone(),
                host: selection.ok_or_else(|| validation("Select a host project."))?,
                project,
                approved: if admin && action == "Preview" || query.stack.is_none() {
                    None
                } else {
                    prior.as_ref().map(HostSnapshot::editor_approved)
                },
            },
            "Save" => {
                let baseline = prior.as_ref().ok_or(StackError::Forbidden)?;
                baseline.validate_edits(&query.edits)?;
                HostRequest::Save {
                    restricted: !admin,
                    host: selection.ok_or(StackError::Forbidden)?,
                    project,
                    target: baseline.target.clone(),
                    approved: baseline.editor_approved(),
                    edits: query.edits.clone(),
                }
            }
            _ => return Err(StackError::Forbidden),
        };
        let mut disk = self.runtime.host_files(platform, request, &cancel).await?;
        if let (Some(id), Some(reference)) = (query.stack, &mut prior) {
            if disk.target != reference.target {
                return Err(StackError::ProjectIdentityChanged);
            }
            if saving.is_some() && !disk.save_originals.is_empty() {
                reference.compact_for_comparison();
            }
            reply.changed = disk.changed_files(reference);
            // Do not lose the audit record if permissions or settings changed
            // while the executor was saving. Reauthorize before returning data.
            if let Some(stack) = saving {
                let (committed_version, warning) = self
                    .store
                    .record_host_save(
                        actor,
                        &stack,
                        &disk,
                        &reply.changed,
                        &query.edits,
                        settings.as_ref(),
                    )
                    .await?;
                version = Some(committed_version);
                reply.settings_error = warning;
                disk.save_originals.clear();
                self.notifier.changed(id, "hostFiles");
            }
            let fresh = self.store.get_authorized(actor, admin, id).await?;
            if Some(fresh.row_version) != version || fresh.platform_id != Some(platform) {
                return Err(StackError::ProjectIdentityChanged);
            }
            if action == "Read"
                && self
                    .store
                    .record_host_check(
                        id,
                        fresh.row_version,
                        disk.problem.clone(),
                        reply.changed.clone(),
                    )
                    .await?
            {
                self.notifier.changed(id, "hostFiles")
            }
        }
        if action == "Preview" && disk.problem.is_none() && !disk.project.is_empty() {
            reply.owner = self
                .store
                .find_import_owner(platform, &disk.project)
                .await?;
            let snapshot = self
                .runtime
                .runtime_snapshot(
                    platform,
                    &disk.project,
                    StackOrchestrationMode::DockerCompose,
                    &cancel,
                )
                .await?;
            reply.containers = snapshot
                .containers
                .into_iter()
                .map(|c| format!("{} · {}", c.service_name, c.state))
                .collect();
        }
        for f in &mut disk.files {
            if action != "Read"
                || (query.stack.is_none() && disk.problem.is_some())
                || query.path.as_deref() != Some(&f.path)
                || !matches!(
                    f.role.as_str(),
                    "project"
                        | "env_file"
                        | "compose"
                        | "configs"
                        | "label_file"
                        | "extra_env"
                        | "extra_config"
                )
            {
                f.content = None
            } else if let Some(old) = prior.as_ref().and_then(|b| {
                b.files
                    .iter()
                    .find(|o| o.path == f.path && o.role == f.role)
            }) {
                reply.original = old.content.clone()
            }
            f.writable &= query.stack.is_some();
        }
        if !disk.revision.is_empty() {
            disk.revision = disk.review_revision();
        }
        reply.disk = disk;
        Ok(reply)
    }

    pub async fn monitor_host_sources(
        &self,
        after: Option<Uuid>,
        limit: i64,
    ) -> Result<Option<Uuid>, StackError> {
        // Look ahead one ID so an exactly full last page does not consume
        // another five-minute cycle just to reset the cursor.
        let limit = limit.clamp(1, 100);
        let mut ids = self.store.host_candidates(after, limit + 1).await?;
        let more = ids.len() > limit as usize;
        ids.truncate(limit as usize);
        self.check_host_sources(&ids, &mut BTreeMap::new()).await?;
        Ok(if more { ids.last().copied() } else { None })
    }

    pub async fn check_host_sources(
        &self,
        ids: &[Uuid],
        revisions: &mut BTreeMap<Uuid, (i64, String)>,
    ) -> Result<(), StackError> {
        use futures_util::{StreamExt, stream};
        // Bound slow or disconnected executors without holding up a whole drift pass.
        let checks = ids
            .iter()
            .map(|&id| {
                let previous = revisions.remove(&id);
                async move { (id, self.check_host_source(id, previous).await) }
            })
            .collect::<Vec<_>>();
        let mut results = stream::iter(checks).buffer_unordered(4);
        while let Some((id, result)) = results.next().await {
            match result {
                Ok(Some(observation)) => {
                    revisions.insert(id, observation);
                }
                Ok(None) => {}
                Err(StackError::Cancelled) => return Err(StackError::Cancelled),
                Err(_) => tracing::warn!("Failed to record a Host Stack source observation"),
            }
        }
        Ok(())
    }

    async fn check_host_source(
        &self,
        id: Uuid,
        previous: Option<(i64, String)>,
    ) -> Result<Option<(i64, String)>, StackError> {
        let actor = ActorId::new(Uuid::from_u128(1));

        if self.shutdown.is_cancelled() {
            return Err(StackError::Cancelled);
        }
        let stack = match self.store.get_authorized(actor, true, id).await {
            Ok(stack) => stack,
            Err(StackError::NotFound) => return Ok(None),
            Err(e) => return Err(e),
        };
        let Some(StackSpec::Host {
            host,
            common,
            changed_files,
            source_problem,
            ..
        }) = &stack.spec
        else {
            return Ok(None);
        };
        if stack.control_state != citadel_primitives::ResourceControlState::Idle {
            return Ok(None);
        }
        let Some(reference) = self.store.host_reference(id, false).await? else {
            return Ok(None);
        };
        let project = common.project_name.clone().unwrap_or_default();
        let known = previous
            .filter(|(version, _)| *version == stack.row_version)
            .map(|(_, revision)| revision);
        // A save or editor read can change the stored observation without
        // bumping rowVersion. Reconcile it before accepting a short response.
        let read = match &known {
            Some(revision)
                if source_problem.is_none()
                    && changed_files.is_empty() == (*revision == reference.revision) =>
            {
                HostRequest::Check {
                    host: host.clone(),
                    project,
                    approved: reference.approved(),
                    known_revision: revision.clone(),
                }
            }
            _ => HostRequest::Read {
                restricted: false,
                preview_path: None,
                host: host.clone(),
                project,
                approved: Some(reference.approved()),
            },
        };
        let cancel = self.shutdown.child_token();
        let platform = stack.platform_id.ok_or(StackError::NotFound)?;
        let result = tokio::select! {
            ()=self.shutdown.cancelled()=>return Err(StackError::Cancelled),
            ()=tokio::time::sleep(Duration::from_secs(10))=>{cancel.cancel();Err(StackError::Cancelled)},
            result=self.runtime.host_files(platform,read,&cancel)=>result
        };
        let (problem, changed, revision) = match result {
            Ok(data) if data.target == reference.target => {
                if data.files.is_empty()
                    && data.problem.is_none()
                    && known.as_ref() == Some(&data.revision)
                {
                    return Ok(Some((stack.row_version, data.revision)));
                }
                (
                    data.problem.clone(),
                    data.changed_files(&reference),
                    Some(data.revision),
                )
            }
            _ => (
                Some("Host files unavailable. Check Platform connectivity and access.".into()),
                vec![],
                None,
            ),
        };
        // Another edit can change the bytes without changing the filenames.
        let edited = !changed.is_empty() && known != revision;
        let updated = self
            .store
            .record_host_check(id, stack.row_version, problem, changed)
            .await?;
        if updated || edited {
            self.notifier.changed(id, "hostFiles");
        }
        Ok(revision.map(|revision| (stack.row_version, revision)))
    }
}
