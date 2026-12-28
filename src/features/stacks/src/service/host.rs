use super::*;
use crate::host::*;

impl StackService {
    pub async fn host_files(
        &self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        action: &str,
        query: HostQuery,
    ) -> Result<HostReview, StackError> {
        let cancel = self.shutdown.child_token();
        if !admin && action != "Read" {
            return Err(StackError::Forbidden);
        }
        let mut reply = HostReview::default();
        let mut prior = None;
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
        } else if !admin {
            return Err(StackError::Forbidden);
        }
        let request = match action {
            "Discover" if admin => HostRequest::Discover,
            "Hint" if admin => HostRequest::Hint { project },
            "Read" | "Preview" => HostRequest::Read {
                preview_path: query.path.clone(),
                host: selection.ok_or_else(|| validation("Select a host project."))?,
                project,
                approved: if admin && action == "Preview" || query.stack.is_none() {
                    None
                } else {
                    prior.as_ref().map(HostSnapshot::approved)
                },
            },
            "Save" if admin => {
                let baseline = prior.as_ref().ok_or(StackError::Forbidden)?;
                HostRequest::Save {
                    host: selection.ok_or(StackError::Forbidden)?,
                    project,
                    target: baseline.target.clone(),
                    approved: baseline.approved(),
                    edits: query.edits,
                }
            }
            _ => return Err(StackError::Forbidden),
        };
        let mut disk = self.runtime.host_files(platform, request, &cancel).await?;
        if let Some(id) = query.stack {
            let fresh = self.store.get_authorized(actor, admin, id).await?;
            if Some(fresh.row_version) != version || fresh.platform_id != Some(platform) {
                return Err(StackError::ProjectIdentityChanged);
            }
            if let Some(reference) = &prior {
                if disk.target != reference.target {
                    return Err(StackError::ProjectIdentityChanged);
                }
                reply.changed = disk.changed_files(reference);
                if action == "Read" || action == "Save" {
                    if self
                        .store
                        .record_host_check(
                            id,
                            fresh.row_version,
                            disk.problem.clone(),
                            reply.changed.clone(),
                        )
                        .await?
                        || action == "Save"
                    {
                        self.notifier.changed(id, "hostFiles")
                    }
                }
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
                    "project" | "env_file" | "compose" | "configs" | "label_file"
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
            f.writable &= admin && query.stack.is_some();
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
