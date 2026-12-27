use super::*;
use citadel_docker::stacks::host_sources::{HostExecutor, Read, Reply};
use citadel_stacks::host::*;

impl StackRuntimeRouter {
    async fn host_admission(
        &self,
        claim: &DeploymentClaim,
    ) -> Result<citadel_platforms::security::WorkloadAdmission, StackError> {
        use crate::persistence::postgres::platforms::security;
        security::wait_for_prior_policy_write(&self.pool, claim.target.platform)
            .await
            .map_err(storage)?;
        let (revision, admission) = security::execution_admission(
            &self.pool,
            claim.target.platform,
            citadel_primitives::ResourceType::Stack,
            claim.request.stack,
            claim.caller.actor.value(),
        )
        .await
        .map_err(storage)?;
        if revision != claim.target.policy_revision {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(admission)
    }

    // Direct Docker Info encodes an inactive swarm as nodeID="". Only
    // nonempty node IDs identify a node. SQL also requires a Standalone
    // descriptor, and the executor verifies swarm inactivity independently.
    async fn read_host(
        &self,
        target: &Target,
        request: Read,
        cancel: CancellationToken,
    ) -> Result<Reply, StackError> {
        let platform = self.platform(target.platform).await?;
        if platform.connector != citadel_platforms::ConnectorKind::Local {
            if !citadel_docker::stacks::host_sources::AGENT_READ_VERIFIED
                || platform
                    .node_id
                    .as_deref()
                    .is_some_and(|node| !node.is_empty())
            {
                return Err(StackError::Forbidden);
            }
            let agent = self.agent_for(&platform, &cancel).await?;
            return tokio::time::timeout(
                std::time::Duration::from_secs(25),
                agent.read_host_source(target, request, &cancel),
            )
            .await
            .map_err(|_| StackError::ProjectIdentityChanged)?;
        }
        HostExecutor::new(self.docker.endpoint().clone(), self.local_calls.clone())
            .with_directories(target.directories.clone())
            .read(&target.daemon, request, cancel)
            .await
    }
}

impl HostRuntime for StackRuntimeRouter {
    fn read_input<'a>(
        &'a self,
        target: &'a Target,
        selection: &'a HostSpec,
        input: &'a ProjectInput,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Input> {
        Box::pin(async move {
            let request = Read::Input {
                selection: selection.clone(),
                link: target.link.clone(),
                input: input.clone(),
            };
            match self.read_host(target, request, cancel).await? {
                Reply::Input(None) => Err(StackError::Validation(
                    "Preview unavailable. Choose a readable UTF-8 project file up to 2 MiB. Secrets and files in writable container mounts stay protected.".into()
                )),
                Reply::Input(Some(value)) if value.path == input.path && value.role == input.role => {
                    Ok(value)
                }
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn inventory<'a>(
        &'a self,
        target: &'a Target,
        selection: &'a HostSpec,
        cancel: CancellationToken,
    ) -> SourceResult<'a, HostProject> {
        Box::pin(async move {
            match self
                .read_host(target, Read::Inventory(selection.clone()), cancel)
                .await?
            {
                Reply::Inventory(project)
                    if project.name == selection.project_name() && !project.boot.is_nil() =>
                {
                    Ok(project)
                }
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn admit_deployment<'a>(
        &'a self,
        claim: &'a DeploymentClaim,
        cancel: &'a CancellationToken,
    ) -> SourceResult<'a, ()> {
        Box::pin(async move {
            let request = Read::Admit {
                snapshot: Box::new(claim.private_snapshot()?),
                link: claim
                    .target
                    .link
                    .clone()
                    .ok_or(StackError::ProjectIdentityChanged)?,
                rollback: claim.request.rollback.is_some(),
                admission: self.host_admission(claim).await?,
            };
            match self
                .read_host(&claim.target, request, cancel.clone())
                .await?
            {
                Reply::Admitted => Ok(()),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }

    fn prepare_control<'a>(
        &'a self,
        claim: &'a ControlClaim,
        cancel: &'a CancellationToken,
    ) -> SourceResult<'a, citadel_stacks::PreparedStackState> {
        Box::pin(async move {
            let started = chrono::Utc::now();
            let Reply::CheckedMembers(checks) = self
                .read_host(
                    &claim.target,
                    Read::Members(claim.batch.clone()),
                    cancel.clone(),
                )
                .await?
            else {
                return Err(StackError::ProjectIdentityChanged);
            };
            if checks.iter().map(|d| &d.id).ne(claim.batch.members.keys()) {
                return Err(StackError::ProjectIdentityChanged);
            }
            let mut result = citadel_stacks::PreparedStackState {
                ids: claim.batch.members.keys().cloned().collect(),
                policy_revision: Some(claim.target.policy_revision),
                ..Default::default()
            };
            let denial = checks.iter().find_map(|d| d.denial.clone());
            if matches!(
                claim.batch.action,
                StackAction::Start | StackAction::Restart | StackAction::Resume
            ) && claim.batch.admission.policy.mode
                != citadel_platforms::security::PolicyMode::Disabled
            {
                let findings = checks.into_iter().map(|d| (d.id, d.findings)).collect();
                result.findings =
                    crate::persistence::postgres::platforms::containers::admission::record_stack(
                        &self.pool,
                        claim.operation,
                        claim.stack,
                        claim.caller.actor.value(),
                        claim.target.platform,
                        claim.batch.action.as_str(),
                        findings,
                        claim.target.policy_revision,
                        started,
                    )
                    .await
                    .map_err(agent_error)?;
            }
            if let Some(reason) = denial {
                return Err(StackError::RuntimeRejected(reason));
            }
            Ok(result)
        })
    }

    fn control<'a>(
        &'a self,
        target: &'a Target,
        permit: ControlPermit,
        cancel: CancellationToken,
    ) -> SourceResult<'a, bool> {
        Box::pin(async move {
            use citadel_docker::stacks::host_sources::mutation::{Completion, Mutation};
            let platform = self.platform(target.platform).await?;
            if permit.platform != target.platform
                || target.daemon != permit.batch.daemon
                || target.link.as_ref() != Some(&permit.batch.link)
                || platform.node_id.as_deref().is_some_and(|n| !n.is_empty())
            {
                return Err(StackError::Forbidden);
            }
            if platform.connector == citadel_platforms::ConnectorKind::Local {
                return HostExecutor::new(self.docker.endpoint().clone(), self.local_calls.clone())
                    .with_directories(target.directories.clone())
                    .control(permit, cancel)
                    .await;
            }
            let agent = self.agent_for(&platform, &cancel).await?;
            let (job, fence, expected) = (permit.job, permit.fence, permit.id.clone());
            match agent
                .mutate_host_stack(target, Mutation::State(permit), job, fence, &cancel)
                .await?
            {
                Completion::State { id, verified } if id == expected => Ok(verified),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn check_receipts<'a>(
        &'a self,
        target: &'a Target,
        files: Vec<DisplacedReceipt>,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Option<Uuid>> {
        Box::pin(async move {
            let generation = target
                .link
                .as_ref()
                .ok_or(StackError::ProjectIdentityChanged)?
                .generation;
            let ids = files.iter().map(|f| f.claim).collect::<Vec<_>>();
            match self
                .read_host(target, Read::Receipts { generation, files }, cancel)
                .await?
            {
                Reply::ChangedReceipt(id) if id.is_none_or(|v| ids.contains(&v)) => Ok(id),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn frozen<'a>(
        &'a self,
        target: &'a Target,
        snapshot: Capture,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        Box::pin(async move {
            let link = target
                .link
                .clone()
                .ok_or(StackError::ProjectIdentityChanged)?;
            match self
                .read_host(target, Read::Frozen { snapshot, link }, cancel)
                .await?
            {
                Reply::Capture(capture) if capture.project.is_some() => Ok(capture),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn launch<'a>(
        &'a self,
        claim: &'a DeploymentClaim,
        permit: DeployPermit,
        cancel: CancellationToken,
    ) -> SourceResult<'a, DeploymentResult> {
        Box::pin(async move {
            use citadel_docker::stacks::host_sources::HostLaunch;
            let target = &claim.target;
            let platform = self.platform(target.platform).await?;
            if platform
                .node_id
                .as_deref()
                .is_some_and(|node| !node.is_empty())
            {
                return Err(StackError::Forbidden);
            }
            let admission = self.host_admission(claim).await?;
            let registry = if let Some((id, revision, true)) = claim.registry {
                self.stack_registry(Some(id), Some((id, revision)))
                    .await?
                    .map(
                        |login| citadel_docker::stacks::host_sources::RegistryLogin {
                            host: login.host,
                            namespace: login.namespace,
                            auth: login.auth.to_string(),
                        },
                    )
            } else {
                None
            };
            let plan = HostLaunch {
                registry,
                job: claim.id,
                fence: claim.fence,
                platform: target.platform,
                policy_revision: target.policy_revision,
                admission,
                values: permit.values,
                daemon: target.daemon.clone(),
                link: target
                    .link
                    .clone()
                    .ok_or(StackError::ProjectIdentityChanged)?,
                inputs: claim.private_snapshot()?,
                rollback: claim.request.rollback,
                permit: permit.id,
                expires: permit.expires,
            };
            let finished = if platform.connector == citadel_platforms::ConnectorKind::Local {
                HostExecutor::new(self.docker.endpoint().clone(), self.local_calls.clone())
                    .with_directories(target.directories.clone())
                    .launch(plan, cancel.clone())
                    .await?
            } else {
                use citadel_docker::stacks::host_sources::mutation::{Completion, Mutation};
                let agent = self.agent_for(&platform, &cancel).await?;
                let result = agent
                    .mutate_host_stack(
                        target,
                        Mutation::Deploy(plan),
                        claim.id,
                        claim.fence,
                        &cancel,
                    )
                    .await?;
                let Completion::Deploy(value) = result else {
                    return Err(StackError::ProjectIdentityChanged);
                };
                value
            };
            let citadel_docker::stacks::host_sources::HostCompletion::Finished(finished) = finished
            else {
                return Ok(DeploymentResult::ExecutorRejected);
            };
            // Independently resample through the router after the authenticated
            // command response. A competing recreation in transit invalidates
            // release confirmation, including a same-model replacement.
            let verified = finished.verified
                && self
                    .frozen(target, claim.private_snapshot()?, cancel)
                    .await
                    .is_ok_and(|fresh| fresh.project.as_ref() == Some(finished.observed.as_ref()));
            Ok(DeploymentResult::Finished {
                success: finished.success,
                verified,
                observed: finished.observed,
            })
        })
    }
    fn recover_save<'a>(
        &'a self,
        target: &'a Target,
        request: RecoveryRequest,
        cancel: CancellationToken,
    ) -> SourceResult<'a, RecoveryObservation> {
        Box::pin(async move {
            let claim = request.claim;
            if target.link.as_ref() != Some(&request.link) {
                return Err(StackError::ProjectIdentityChanged);
            }
            match self
                .read_host(target, Read::Recover(request), cancel)
                .await?
            {
                Reply::Recovery(value) if value.claim == claim => Ok(value),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn edit<'a>(
        &'a self,
        target: &'a Target,
        request: EditRequest,
        cancel: CancellationToken,
    ) -> SourceResult<'a, EditedFile> {
        Box::pin(async move {
            if target.link.as_ref() != Some(&request.link) {
                return Err(StackError::ProjectIdentityChanged);
            }
            match self.read_host(target, Read::Edit(request), cancel).await? {
                Reply::Edit(file) => Ok(file),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn save<'a>(
        &'a self,
        claim: &'a SaveClaim,
        permit: SavePermit,
        cancel: CancellationToken,
    ) -> SourceResult<'a, SaveStatus> {
        Box::pin(async move {
            let target = &claim.target;
            let source = claim
                .edit
                .proposed
                .as_ref()
                .ok_or(StackError::ProjectIdentityChanged)?;
            let index = source
                .selection
                .compose_paths
                .iter()
                .position(|p| p == &claim.edit.original.input.path)
                .ok_or(StackError::ProjectIdentityChanged)?;
            let request = EditRequest {
                selection: source.selection.clone(),
                index,
                link: target
                    .link
                    .clone()
                    .ok_or(StackError::ProjectIdentityChanged)?,
                candidate: source
                    .inputs
                    .iter()
                    .find(|i| i.role == "compose" && i.path == claim.edit.original.input.path)
                    .and_then(|i| i.contents.clone()),
            };
            if permit.platform != target.platform
                || permit.daemon != target.daemon
                || permit.claim != claim.id
                || permit.fence != claim.fence
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            let platform = self.platform(target.platform).await?;
            if platform
                .node_id
                .as_deref()
                .is_some_and(|node| !node.is_empty())
            {
                return Err(StackError::Forbidden);
            }
            let bytes = zeroize::Zeroizing::new(
                serde_json::to_vec(&claim.edit).map_err(|_| StackError::ProjectIdentityChanged)?,
            );
            let expected =
                serde_json::from_slice(&bytes).map_err(|_| StackError::ProjectIdentityChanged)?;
            if platform.connector != citadel_platforms::ConnectorKind::Local {
                use citadel_docker::stacks::host_sources::mutation::{Completion, Mutation};
                let agent = self.agent_for(&platform, &cancel).await?;
                let result = agent
                    .mutate_host_stack(
                        target,
                        Mutation::Save {
                            permit,
                            request,
                            expected,
                        },
                        claim.id,
                        claim.fence,
                        &cancel,
                    )
                    .await?;
                return match result {
                    Completion::Save(
                        status @ (SaveStatus::Saved | SaveStatus::Conflict | SaveStatus::Unknown),
                    ) => Ok(status),
                    _ => Err(StackError::ProjectIdentityChanged),
                };
            }
            HostExecutor::new(self.docker.endpoint().clone(), self.local_calls.clone())
                .with_directories(target.directories.clone())
                .save(permit, request, expected, cancel)
                .await
        })
    }

    fn scan<'a>(
        &'a self,
        target: &'a Target,
        baseline: Capture,
        cancel: CancellationToken,
    ) -> SourceResult<'a, (SourceState, Option<Capture>)> {
        Box::pin(async move {
            let link = target
                .link
                .clone()
                .ok_or(StackError::ProjectIdentityChanged)?;
            match self
                .read_host(target, Read::Scan { baseline, link }, cancel)
                .await?
            {
                Reply::Scan { state, source } => Ok((state, Some(source))),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn inspect_project<'a>(
        &'a self,
        target: &'a Target,
        selection: &'a HostSpec,
        inspection: ProjectInspection,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        Box::pin(async move {
            let request = Read::Inspect {
                inspection,
                selection: selection.clone(),
                link: target.link.clone(),
            };
            match self.read_host(target, request, cancel).await? {
                Reply::Capture(value)
                    if &value.selection == selection && value.project.is_some() =>
                {
                    Ok(value)
                }
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn observe<'a>(
        &'a self,
        target: &'a Target,
        baseline: Capture,
        cancel: CancellationToken,
    ) -> SourceResult<'a, SourceState> {
        Box::pin(async move {
            let link = target
                .link
                .clone()
                .ok_or(StackError::ProjectIdentityChanged)?;
            match self
                .read_host(target, Read::Observe { baseline, link }, cancel)
                .await?
            {
                Reply::Observation(value) => Ok(value),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn roots<'a>(
        &'a self,
        target: &'a Target,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Vec<String>> {
        Box::pin(async move {
            Ok(self
                .root_details(target, cancel)
                .await?
                .into_iter()
                .map(|r| r.id)
                .collect())
        })
    }
    fn preview_file<'a>(
        &'a self,
        target: &'a Target,
        request: PreviewFile,
        cancel: CancellationToken,
    ) -> SourceResult<'a, FilePreview> {
        Box::pin(async move {
            match self
                .read_host(target, Read::PreviewFile(request), cancel)
                .await?
            {
                Reply::FilePreview(value) => Ok(value),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn root_details<'a>(
        &'a self,
        target: &'a Target,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Vec<HostRoot>> {
        Box::pin(async move {
            match self.read_host(target, Read::Roots, cancel).await? {
                Reply::Roots(value) => Ok(value),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn discover<'a>(
        &'a self,
        target: &'a Target,
        root: &'a str,
        cancel: CancellationToken,
    ) -> SourceResult<'a, DirectoryPage> {
        Box::pin(async move {
            match self
                .read_host(
                    target,
                    Read::Discover {
                        root: root.to_owned(),
                    },
                    cancel,
                )
                .await?
            {
                Reply::Projects(value) => Ok(value),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
    fn capture<'a>(
        &'a self,
        target: &'a Target,
        selection: &'a HostSpec,
        require_empty: bool,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        Box::pin(async move {
            let request = match (&target.link, require_empty) {
                (Some(link), false) => Read::Review {
                    selection: selection.clone(),
                    link: link.clone(),
                },
                (None, true) => Read::Link {
                    selection: selection.clone(),
                },
                _ => return Err(StackError::ProjectIdentityChanged),
            };
            match self.read_host(target, request, cancel).await? {
                Reply::Capture(value) if &value.selection == selection => Ok(value),
                _ => Err(StackError::ProjectIdentityChanged),
            }
        })
    }
}
