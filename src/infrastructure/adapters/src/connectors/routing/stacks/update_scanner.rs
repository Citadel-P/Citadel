use super::*;
use citadel_platforms::SwarmInventoryPort;
use citadel_primitives::ActorId;
use citadel_stacks::{
    ManualStackImageCheck, StackRegistryObservation, StackSpec, StackUpdateCheck,
    StackUpdateScanner, StackUpdateState, evaluate_manual_stack_updates, stack_git_change,
    state_key,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use tokio::time::Instant;

use super::image_inventory::{BatchObservations, StackImageInventory, changed_members};
use crate::connectors::containers::ownership::{Owner, owner};
use crate::persistence::postgres::stacks::runtime_inventory::{ProjectEvidence, project_evidence};

pub struct StackUpdateRuntime {
    batch: Option<BatchObservations>,
    runtime: StackRuntimeRouter,
    git: Arc<citadel_git::GitRepositoryExecutionService>,
}
impl StackUpdateRuntime {
    pub fn new(
        runtime: StackRuntimeRouter,
        git: Arc<citadel_git::GitRepositoryExecutionService>,
    ) -> Self {
        Self {
            runtime,
            git,
            batch: None,
        }
    }
}
impl StackUpdateScanner for StackUpdateRuntime {
    fn image_batch(&self) -> Option<Box<dyn StackUpdateScanner>> {
        Some(Box::new(Self {
            runtime: self.runtime.clone(),
            git: self.git.clone(),
            batch: Some(Default::default()),
        }))
    }
    fn scan_images<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackUpdateCheck, StackError>> {
        // The post-Apply refresh only restores the runtime baseline.
        self.scan_images(stack, false, None, cancel)
    }
    fn scan<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackUpdateCheck, StackError>> {
        Box::pin(async move {
            let started = Instant::now();
            if matches!(stack.spec, Some(StackSpec::Git { .. }))
                && stack
                    .import_reference
                    .as_ref()
                    .is_some_and(|reference| reference.git.is_none())
            {
                return Err(StackError::Conflict("The imported Git revision is unavailable. Deploy the Stack before checking for updates.".into()));
            }
            let mut checked = stack.clone();
            let mut git_association = None;
            if let Some(StackSpec::Git {
                git_repo_id,
                commit_sha,
                ..
            }) = &stack.spec
                && commit_sha
                    .as_deref()
                    .is_none_or(|sha| sha.trim().is_empty())
            {
                let source = self.git.source(*git_repo_id).await.map_err(git_failure)?;
                git_association = Some((*git_repo_id, source.association_version));
                checked.stack_update_state = self.scan_mode(stack, false, cancel).await?.state;
            }
            let mut result = if checked.spec.as_ref().is_some_and(|spec| {
                !matches!(spec, StackSpec::Git { .. }) || spec.common().registry_id.is_some()
            }) {
                self.scan_images(&checked, false, Some(started), cancel)
                    .await?
            } else if matches!(&stack.spec, Some(StackSpec::Git { commit_sha, .. }) if commit_sha.as_deref().is_some_and(|sha| !sha.trim().is_empty()))
            {
                return Err(StackError::Validation("The Stack is pinned to a Git commit and has no Registry configured for image checks.".into()));
            } else {
                checked.stack_update_state.into()
            };
            result.git_association = git_association;
            Ok(result)
        })
    }
    fn scan_cached<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackUpdateCheck, StackError>> {
        self.scan_mode(stack, true, cancel)
    }
    fn scan_images_cached<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackUpdateCheck, StackError>> {
        self.scan_images(stack, true, Some(Instant::now()), cancel)
    }
}
impl StackUpdateRuntime {
    fn scan_mode<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        scheduled: bool,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackUpdateCheck, StackError>> {
        Box::pin(async move {
            let spec = stack.spec.as_ref().ok_or(StackError::NotFound)?;
            if let StackSpec::Git {
                git_repo_id,
                branch,
                commit_sha,
                ..
            } = spec
            {
                if commit_sha
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty())
                {
                    return Err(StackError::Validation(
                        "The Stack is pinned to a Git commit.".into(),
                    ));
                }
                let source = stack
                    .source
                    .as_ref()
                    .filter(|source| {
                        source.source_type == citadel_stacks::StackSource::Git
                            && source.git_repository_id == Some(*git_repo_id)
                            && source.branch.as_deref() == Some(branch)
                            && !source.resolved_commit_sha.is_empty()
                    })
                    .ok_or_else(|| {
                        StackError::Conflict(
                            "The Stack has no applied Git commit to compare.".into(),
                        )
                    })?;
                let (remote, checked_at) = if scheduled {
                    let reference = self
                        .git
                        .synchronized_ref(*git_repo_id, branch)
                        .await
                        .map_err(git_failure)?;
                    // Use the observation's timestamp so a concurrent sync is
                    // still eligible for the next check.
                    (
                        reference.resolved_commit_sha.ok_or_else(|| {
                            git_failure(citadel_git::GitRepositoryExecutionError::NotSynchronized)
                        })?,
                        reference.last_synced_at,
                    )
                } else {
                    let remote = self
                        .git
                        .synchronize_commit(
                            ActorId::new(Uuid::from_u128(1)),
                            *git_repo_id,
                            branch,
                            cancel,
                        )
                        .await
                        .map_err(git_failure)?;
                    (remote, chrono::Utc::now())
                };
                let change = if remote.eq_ignore_ascii_case(&source.resolved_commit_sha) {
                    None
                } else {
                    let changes = self
                        .git
                        .compare(*git_repo_id, &source.resolved_commit_sha, &remote, cancel)
                        .await
                        .map_err(git_failure)?;
                    use citadel_git::GitChangedPathStatus;
                    let removed = changes.files.iter().filter_map(|file| match file.status {
                        GitChangedPathStatus::Deleted => Some(file.path.as_str()),
                        GitChangedPathStatus::Renamed => file.previous_path.as_deref(),
                        _ => None,
                    });
                    let paths = changes.files.iter().map(|file| file.path.as_str());
                    let change = stack_git_change(
                        spec,
                        source,
                        paths.chain(removed.clone()),
                        removed,
                        changes.is_truncated,
                    );
                    // A deployed tree contained only regular files. Additions and
                    // type changes can introduce links even outside the watch paths.
                    let check_tree = changes.is_truncated
                        || changes.files.iter().any(|file| {
                            matches!(
                                file.status,
                                GitChangedPathStatus::Added | GitChangedPathStatus::TypeChanged
                            )
                        });
                    if change.is_some()
                        && check_tree
                        && !self
                            .git
                            .stack_source_supported(*git_repo_id, &remote, cancel)
                            .await
                            .map_err(git_failure)?
                    {
                        Some(citadel_stacks::StackGitChange::UnsupportedSource)
                    } else {
                        change
                    }
                };
                let mut next = stack.stack_update_state.clone();
                let StackUpdateState::Git {
                    recreate_stack_on_new_commit_state,
                    ..
                } = &mut next
                else {
                    return Err(StackError::Storage(
                        "The Stack update state is inconsistent.".into(),
                    ));
                };
                recreate_stack_on_new_commit_state.current_commit_sha =
                    source.resolved_commit_sha.clone();
                recreate_stack_on_new_commit_state.remote_commit_sha = change.map(|_| remote);
                recreate_stack_on_new_commit_state.change = change;
                recreate_stack_on_new_commit_state.last_checked_at = checked_at;
                return Ok(next.into());
            }
            self.scan_images(stack, scheduled, Some(Instant::now()), cancel)
                .await
        })
    }

    fn scan_images<'a>(
        &'a self,
        stack: &'a citadel_stacks::Stack,
        scheduled: bool,
        check_started: Option<Instant>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackUpdateCheck, StackError>> {
        Box::pin(async move {
            let spec = stack.spec.as_ref().ok_or(StackError::NotFound)?;
            if spec.common().registry_id.is_none_or(|id| id.is_nil()) {
                return Err(StackError::Validation(
                    "The Stack has no Registry configured.".into(),
                ));
            }
            let files =
                applied_compose_files(Some(&self.git), spec, stack.source.as_ref(), cancel).await?;
            let reference = stack.import_reference.as_ref();
            let needs_references =
                reference.is_some() || files.iter().any(|file| file.contains('$'));
            let make_checks = |images: Option<&BTreeMap<String, String>>| {
                if let (Some(reviewed), Some(images)) = (reference, images)
                    && (reviewed.services.len() != images.len()
                        || !reviewed
                            .services
                            .iter()
                            .all(|name| images.contains_key(name)))
                {
                    return Err(changed_members());
                }
                let checks = ManualStackImageCheck::for_runtime(stack, scheduled, &files, images)?;
                if checks.len() > 256 {
                    return Err(StackError::Validation(
                        "Too many Stack images to check in one operation.".into(),
                    ));
                }
                Ok(checks)
            };
            let no_images = || {
                evaluate_manual_stack_updates(
                    &stack.stack_update_state,
                    &[],
                    &BTreeMap::new(),
                    None,
                    None,
                )
                .state
                .into()
            };
            let mut checks = if needs_references {
                Vec::new()
            } else {
                // Pinned or Build-only Stacks need neither Docker nor a warm digest cache.
                let checks = make_checks(None)?;
                if checks.is_empty() {
                    return Ok(no_images());
                }
                checks
            };
            use crate::persistence::postgres::registries::pull_configuration;
            if scheduled && !self.runtime.image_cache.wait_ready(cancel).await {
                return Err(StackError::Cancelled);
            }
            let target = self
                .runtime
                .platform(stack.platform_id.ok_or(StackError::NotFound)?)
                .await?;
            let peer = if target.connector == citadel_platforms::ConnectorKind::Local {
                None
            } else {
                Some(self.runtime.agent_for(&target, cancel).await?)
            };
            let owned_id = stack.id.to_string();
            let project = reference
                .map(|r| r.project.clone())
                .or_else(|| spec.common().project_name.clone())
                .unwrap_or_else(|| citadel_stacks::normalize_project_name(&stack.name, stack.id));
            let evidence = if reference.is_some() {
                Some(project_evidence(&self.runtime.pool, stack.id, target.id, &project).await?)
            } else {
                None
            };
            let mut swarm_service_ids = BTreeMap::new();
            let mut deployed_image_ids = BTreeMap::new();
            // An imported Compose project on a manager stays on Docker until conversion.
            let swarm = if stack.platform_type == citadel_platforms::PlatformKind::DockerSwarm
                && reference.is_none_or(|r| r.swarm)
            {
                Some(match &self.batch {
                    Some(batch) => batch.swarm(&target, peer.as_ref())?,
                    None => Default::default(),
                })
            } else {
                None
            };
            let deployed = if let Some(inventory) = &swarm {
                let services = inventory
                    .services
                    .get_or_try_init(|| async {
                        let services = self
                            .runtime
                            .runtime
                            .swarm(target.id, cancel)
                            .await?
                            .list_swarm_services(cancel)
                            .await?;
                        let mut by_project = BTreeMap::<_, Vec<_>>::new();
                        for service in services {
                            if let Some(project) = &service.stack_namespace {
                                by_project.entry(project.clone()).or_default().push(service);
                            }
                        }
                        Ok::<_, citadel_platforms::RuntimeCapabilityError>(by_project)
                    })
                    .await
                    .map_err(runtime_failure)?;
                let services = services
                    .get(&project)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                if needs_references {
                    let images = swarm_references(stack.id, &project, services, evidence.as_ref())?;
                    checks = make_checks(Some(&images))?;
                }
                let deployed = swarm_deployed_digests(
                    evidence
                        .as_ref()
                        .and_then(|e| e.former_owner)
                        .unwrap_or(stack.id),
                    &project,
                    &checks,
                    services,
                )?;
                deployed
                    .into_iter()
                    .map(|(key, (digest, id))| {
                        swarm_service_ids.insert(key.clone(), id);
                        (key, digest)
                    })
                    .collect()
            } else {
                let inventory = StackImageInventory::observe(
                    &self.runtime.docker,
                    &target,
                    peer.as_ref(),
                    self.batch.as_ref(),
                    (!scheduled).then_some((owned_id.as_str(), project.as_str())),
                    cancel,
                )
                .await?;
                let mut images = if needs_references {
                    use citadel_platforms::containers::ContainerInspectionPort;
                    let mut images =
                        inventory.verified_images(stack.id, &project, evidence.as_ref())?;
                    images
                        .resolve_missing(spec, &files, reference.is_some(), async |id| {
                            match &peer {
                                Some(peer) => peer.container_inspection(id, cancel).await,
                                None => self.runtime.docker.inspection(id, cancel).await,
                            }
                            .map_err(runtime_failure)
                        })
                        .await?;
                    checks = make_checks(Some(&images.references))?;
                    images
                } else {
                    Default::default()
                };
                let mut deployed = BTreeMap::new();
                for check in &checks {
                    let mut digests = BTreeSet::new();
                    let image_ids = if check.from_inventory {
                        images
                            .ids
                            .remove(&check.service_name)
                            .ok_or_else(changed_members)?
                    } else {
                        inventory
                            .service_images(&owned_id, &project, &check.service_name)
                            .cloned()
                            .collect()
                    };
                    if image_ids.len() > 16 {
                        return Err(StackError::Conflict(
                            "Too many deployed image variants to compare.".into(),
                        ));
                    }
                    for id in &image_ids {
                        let repo_digests = inventory.images.get(id).ok_or_else(|| {
                            StackError::Conflict(format!(
                                "The deployed image for service '{}' is unavailable.",
                                check.service_name
                            ))
                        })?;
                        let mut identified = false;
                        for digest in repo_digests {
                            if repository(digest) == repository(&check.image_name)
                                && let Some((_, digest)) = digest.rsplit_once('@')
                            {
                                digests.insert(digest.to_owned());
                                identified = true;
                            }
                        }
                        if !identified {
                            let inspector = self
                                .runtime
                                .runtime
                                .images(
                                    stack.platform_id.ok_or(StackError::NotFound)?,
                                    None,
                                    cancel,
                                )
                                .await
                                .map_err(runtime_failure)?;
                            digests.insert(deployed_content_digest(&inspector, id, cancel).await?);
                        }
                    }
                    if digests.len() != 1 {
                        return Err(StackError::Conflict(format!(
                            "The deployed digest for service '{}' is unavailable or ambiguous. Apply with image pulling enabled before checking again.",
                            check.service_name
                        )));
                    }
                    deployed_image_ids
                        .insert(state_key(&check.service_name, &check.image_name), image_ids);
                    deployed.insert(
                        state_key(&check.service_name, &check.image_name),
                        digests.into_iter().next().unwrap(),
                    );
                }
                deployed
            };
            let verify_platform = || async {
                if self.batch.is_some() || reference.is_some() {
                    let current = self.runtime.platform(target.id).await?;
                    if current.connector != target.connector
                        || current.address != target.address
                        || current.node_id != target.node_id
                        || matches!(&peer, Some(crate::connectors::agent::execution::AgentExecutionClient::Edge(session)) if session.is_closed())
                    {
                        return Err(StackError::Conflict(
                            "The Platform connection changed during the image check.".into(),
                        ));
                    }
                }
                Ok(())
            };
            // Take the revision snapshot after inventory I/O. A warm check with
            // equal digests does no further I/O between this fence and evaluation.
            verify_platform().await?;
            if checks.is_empty() {
                return Ok(no_images());
            }
            let selected = checks[0].key.registry_id;
            let scope = pull_configuration::load_scope(&self.runtime.pool, selected)
                .await
                .ok()
                .flatten()
                .ok_or_else(|| {
                    StackError::Conflict("The configured Registry is unavailable.".into())
                })?;
            for check in &mut checks {
                check.resolve_registry(&scope)?;
            }
            let (StackUpdateState::Git {
                recreate_stack_on_new_image_state,
                ..
            }
            | StackUpdateState::WebEditor {
                recreate_stack_on_new_image_state,
            }) = &stack.stack_update_state;
            let prior = &recreate_stack_on_new_image_state.auto_update_states;
            let mut inspected = !scheduled;
            let mut refreshed = Vec::new();
            let mut remote = BTreeMap::new();
            for check in &checks {
                if !remote.contains_key(&check.key) {
                    let reference = check.lookup_reference();
                    let registry = check.key.registry_id;
                    let revision = if registry.is_nil() {
                        "anonymous"
                    } else {
                        &scope.revision
                    };
                    let cached = scheduled
                        .then(|| {
                            self.runtime
                                .image_cache
                                .get_revision(target.id, registry, &reference, revision)
                        })
                        .flatten();
                    // Static prefetch cannot see interpolated or imported tags.
                    // Share observations across Stacks but don't keep reusing
                    // the same result from the previous scheduled pass.
                    let cached = cached.filter(|entry| {
                        !check.from_inventory
                            || !prior.iter().any(|image| {
                                image.service_name == check.service_name
                                    && image.image_name == check.image_name
                                    && image.last_checked_at >= entry.checked_at
                            })
                    });
                    let observation = if let Some(entry) = cached {
                        (entry.digest, entry.checked_at)
                    } else if scheduled && !check.from_inventory {
                        return Err(StackError::Conflict(
                            "No recent registry observation is available.".into(),
                        ));
                    } else {
                        inspected = true;
                        let started = chrono::Utc::now();
                        let entry = crate::connectors::registries::digest::inspect(
                            &self.runtime.pool,
                            self.runtime.credentials.as_deref(),
                            &self.runtime.docker,
                            peer.clone(),
                            check.key.registry_id,
                            &reference,
                            cancel,
                        )
                        .await
                        .map_err(|_| {
                            if scheduled {
                                self.runtime.image_cache.failed(target.id,registry,&reference,revision,started);
                            }
                            StackError::Runtime(
                                "Registry update check failed. Verify connectivity and credentials.".into(),
                            )
                        })?;
                        if entry.revision != revision {
                            return Err(StackError::Conflict(
                                "Registry configuration changed during the check.".into(),
                            ));
                        }
                        if scheduled {
                            refreshed.push((registry, reference, entry.clone()));
                        }
                        (entry.digest, entry.checked_at)
                    };
                    remote.insert(check.key.clone(), observation);
                }
            }
            let adapter = crate::connectors::registries::image_updates::ImageUpdateAdapter {
                credentials: self.runtime.credentials.clone(),
                pool: self.runtime.pool.clone(),
                runtime: self.runtime.runtime.clone(),
                cache: self.runtime.image_cache.clone(),
            };
            let platform = stack.platform_id.ok_or(StackError::NotFound)?;
            let mut content_changes = BTreeMap::new();
            let mut comparisons = BTreeMap::new();
            for check in &checks {
                let key = state_key(&check.service_name, &check.image_name);
                let current = &deployed[&key];
                let (latest, checked_at) = &remote[&check.key];
                if scheduled
                    && prior.iter().any(|image| {
                        image.service_name == check.service_name
                            && image.image_name == check.image_name
                            && image.last_checked_at > *checked_at
                            && image.remote_digest.as_deref().is_some_and(|digest| {
                                !citadel_primitives::image_digests_equal(digest, latest)
                            })
                    })
                {
                    return Err(StackError::Conflict(
                        "The cached registry observation predates a newer Stack image check."
                            .into(),
                    ));
                }
                if citadel_primitives::image_digests_equal(current, latest) {
                    content_changes.insert(key, Default::default());
                    continue;
                }
                inspected = true;
                let comparison =
                    crate::connectors::registries::workload_updates::WorkloadImageCheck {
                        platform,
                        registry: check.key.registry_id,
                        reference: &check.lookup_reference(),
                        current,
                        remote: latest,
                        revision: &scope.revision,
                    };
                let targets = if let (Some(id), Some(inventory)) =
                    (swarm_service_ids.get(&key), &swarm)
                {
                    let (nodes, tasks) = inventory
                        .placement
                        .get_or_try_init(|| async {
                            let manager = self.runtime.runtime.swarm(platform, cancel).await?;
                            tokio::try_join!(
                                manager.list_swarm_nodes(cancel),
                                manager.list_swarm_tasks(cancel)
                            )
                        })
                        .await
                        .map_err(runtime_failure)?;
                    crate::connectors::registries::workload_updates::swarm_targets(id, nodes, tasks)
                        .map_err(runtime_failure)?
                } else {
                    let ids = &deployed_image_ids[&key];
                    if ids.len() > 16 {
                        return Err(StackError::Conflict(
                            "Too many deployed image variants to compare.".into(),
                        ));
                    }
                    let mut targets = BTreeSet::new();
                    for id in ids {
                        targets.insert(
                            adapter
                                .deployed_image_target(&comparison, Some(id), cancel)
                                .await
                                .map_err(runtime_failure)?,
                        );
                    }
                    targets.into_iter().collect()
                };
                let changed = adapter
                    .compare_workload(&comparison, &targets, cancel)
                    .await
                    .map_err(runtime_failure)?;
                comparisons.insert(key, changed);
            }
            let oldest_checked_at = remote.values().map(|(_, at)| *at).min().ok_or_else(|| {
                StackError::Conflict("No registry observation is available.".into())
            })?;
            if inspected {
                if let Some(started) = check_started {
                    adapter
                        .describe_changes(
                            comparisons.values_mut(),
                            oldest_checked_at,
                            started + citadel_stacks::STACK_UPDATE_TIMEOUT,
                            cancel,
                        )
                        .await;
                }
                content_changes.extend(
                    comparisons
                        .into_iter()
                        .map(|(key, value)| (key, value.finish())),
                );
                verify_platform().await?;
            }
            if inspected
                && pull_configuration::current_revision(&self.runtime.pool, selected)
                    .await
                    .map_err(|_| {
                        StackError::Conflict("Cannot verify Registry configuration.".into())
                    })?
                    .as_ref()
                    != Some(&scope.revision)
            {
                return Err(StackError::Conflict(
                    "Registry configuration changed during the check.".into(),
                ));
            }
            for (registry, reference, entry) in refreshed {
                self.runtime.image_cache.set_revision(
                    target.id,
                    registry,
                    entry.revision,
                    &reference,
                    entry.digest,
                    entry.checked_at,
                );
            }
            let evaluation = evaluate_manual_stack_updates(
                &stack.stack_update_state,
                &checks,
                &remote,
                Some(&deployed),
                Some(&content_changes),
            );
            Ok(StackUpdateCheck {
                git_association: None,
                state: evaluation.state,
                registry: Some(StackRegistryObservation {
                    registry_id: selected,
                    revision: scope.revision,
                    oldest_checked_at,
                }),
            })
        })
    }
}

/// A running container can retain an untagged image after a newer pull moves its
/// tag and removes RepoDigests. Inspect that exact image, never the current tag.
async fn deployed_content_digest(
    runtime: &dyn citadel_platforms::images::ImageInspectionPort,
    image_id: &str,
    cancel: &CancellationToken,
) -> Result<String, StackError> {
    let image = runtime
        .image_identity(image_id, cancel)
        .await
        .map_err(runtime_failure)?;
    if image.id != image_id {
        return Err(StackError::Conflict(
            "The deployed image identity changed during the check.".into(),
        ));
    }
    image.content_digest.filter(|digest| {
        digest.strip_prefix("sha256:").is_some_and(|hash| {
            hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    }).ok_or_else(|| StackError::Conflict(
        "The deployed image has no comparable repository or manifest digest. Image update status cannot be determined.".into(),
    ))
}
/// Reads a fixed revision from the local cache, never a branch head.
pub(crate) async fn applied_compose_files(
    git: Option<&citadel_git::GitRepositoryExecutionService>,
    spec: &StackSpec,
    source: Option<&citadel_stacks::StackReleaseSource>,
    cancel: &CancellationToken,
) -> Result<Vec<String>, StackError> {
    let files = match spec {
        StackSpec::Host { snapshot, .. } => {
            let inputs = snapshot.as_ref().ok_or_else(|| {
                StackError::Conflict("Deploy this Stack before checking its images.".into())
            })?;
            inputs.source(&inputs.selection)?.compose_contents()?
        }
        StackSpec::WebEditor { compose_file, .. } => vec![compose_file.clone()],
        StackSpec::Git {
            git_repo_id,
            branch,
            compose_paths,
            ..
        } => {
            let source = source
                .filter(|source| {
                    source.source_type == citadel_stacks::StackSource::Git
                        && source.git_repository_id == Some(*git_repo_id)
                        && source.branch.as_deref() == Some(branch)
                        && source.compose_paths == *compose_paths
                        && !source.resolved_commit_sha.is_empty()
                })
                .ok_or_else(|| {
                    StackError::Conflict("Apply the Stack before checking its images.".into())
                })?;
            let snapshot = git
                .ok_or(StackError::NotFound)?
                .stack_snapshot_files(
                    *git_repo_id,
                    Some(&source.resolved_commit_sha),
                    Some(&source.compose_paths),
                    cancel,
                )
                .await
                .map_err(git_failure)?;
            source
                .compose_paths
                .iter()
                .map(|path| {
                    let file = snapshot
                        .files
                        .iter()
                        .find(|file| file.relative_path == *path)
                        .ok_or_else(|| {
                            StackError::Conflict("An applied Compose file is unavailable.".into())
                        })?;
                    String::from_utf8(file.content.clone()).map_err(|_| {
                        StackError::Validation("The Compose file is not UTF-8.".into())
                    })
                })
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    Ok(files)
}

pub(super) fn runtime_failure(_: impl std::fmt::Display) -> StackError {
    StackError::Runtime("Could not inspect the Stack's deployed images.".into())
}
fn git_failure(_: citadel_git::GitRepositoryExecutionError) -> StackError {
    StackError::Runtime(
        "Git update check failed. Verify repository connectivity and credentials.".into(),
    )
}
fn repository(reference: &str) -> String {
    let reference = reference.split('@').next().unwrap_or(reference);
    let reference = match reference.rfind(':') {
        Some(index) if reference.rfind('/').is_none_or(|slash| index > slash) => {
            &reference[..index]
        }
        _ => reference,
    };
    let reference = reference
        .strip_prefix("docker.io/")
        .or_else(|| reference.strip_prefix("index.docker.io/"))
        .unwrap_or(reference);
    reference
        .strip_prefix("library/")
        .unwrap_or(reference)
        .to_ascii_lowercase()
}

fn swarm_references(
    stack: Uuid,
    project: &str,
    services: &[citadel_platforms::RuntimeSwarmService],
    evidence: Option<&ProjectEvidence>,
) -> Result<BTreeMap<String, String>, StackError> {
    use citadel_swarm_services::SwarmServiceOwnership::{CitadelStack, DockerStackExternal};
    let mut expected = evidence.map(|e| e.services.iter().collect::<BTreeSet<_>>());
    if let Some(ids) = &expected
        && (ids.is_empty() || services.len() != ids.len())
    {
        return Err(changed_members());
    }
    let mut images = BTreeMap::new();
    let prefix = format!("{project}_");
    for service in services {
        if let (Some(evidence), Some(expected)) = (evidence, &mut expected) {
            if !expected.remove(&service.id)
                || !matches!(service.ownership, DockerStackExternal | CitadelStack)
                || !owner(&service.labels)
                    .is_ok_and(|value| value == evidence.former_owner.map(Owner::Stack))
            {
                return Err(changed_members());
            }
        } else if service.ownership != CitadelStack || service.stack_id != Some(stack) {
            continue;
        }
        let name = service
            .name
            .strip_prefix(&prefix)
            .filter(|name| !name.is_empty())
            .ok_or_else(changed_members)?;
        // Swarm resolves tags to tag@digest. A digest without a retained tag
        // must never turn into an implicit :latest check.
        let image = service
            .image
            .split_once('@')
            .filter(|(reference, _)| {
                reference
                    .rsplit('/')
                    .next()
                    .is_some_and(|last| last.contains(':'))
            })
            .map_or(service.image.as_str(), |(reference, _)| reference);
        if service.stack_namespace.as_deref() != Some(project)
            || images.insert(name.to_owned(), image.to_owned()).is_some()
        {
            return Err(changed_members());
        }
    }
    Ok(images)
}

fn swarm_deployed_digests(
    stack_id: Uuid,
    project: &str,
    checks: &[citadel_stacks::ManualStackImageCheck],
    services: &[citadel_platforms::RuntimeSwarmService],
) -> Result<BTreeMap<String, (String, String)>, StackError> {
    let owner = stack_id.to_string();
    let mut deployed = BTreeMap::new();
    for check in checks {
        let name = format!("{project}_{}", check.service_name);
        let matching = services
            .iter()
            .filter(|service| {
                service.name == name
                    && service.stack_namespace.as_deref() == Some(project)
                    && !service.labels.contains_key("com.citadel.service-id")
                    && !service.labels.contains_key("com.citadel.deployment-id")
                    && service
                        .labels
                        .get("com.citadel.stack-id")
                        .is_none_or(|id| id == &owner)
            })
            .collect::<Vec<_>>();
        let digest = if matching.len() == 1
            && repository(&matching[0].image) == repository(&check.image_name)
        {
            matching[0]
                .image
                .rsplit_once('@')
                .map(|(_, digest)| digest)
                .filter(|digest| {
                    digest.strip_prefix("sha256:").is_some_and(|hash| {
                        hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                })
        } else {
            None
        };
        let digest = digest.ok_or_else(|| StackError::Conflict(format!(
            "The deployed digest for Swarm service '{}' is unavailable or ambiguous. Deploy the Stack with registry access before checking again.", check.service_name
        )))?;
        deployed.insert(
            state_key(&check.service_name, &check.image_name),
            (digest.to_owned(), matching[0].id.clone()),
        );
    }
    Ok(deployed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_platforms::RuntimeSwarmService;
    use citadel_stacks::{ManualStackImageCheck, StackImageKey};

    struct Inspector {
        image: citadel_platforms::images::ImageInspection,
        expected_id: String,
    }
    impl citadel_platforms::images::ImageInspectionPort for Inspector {
        fn exposed_ports<'a>(
            &'a self,
            _: &'a str,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<Vec<String>, citadel_platforms::RuntimeCapabilityError>> {
            unreachable!()
        }
        fn inspect_image<'a>(
            &'a self,
            id: &'a str,
            cancel: &'a CancellationToken,
        ) -> BoxFuture<
            'a,
            Result<
                citadel_platforms::images::ImageInspection,
                citadel_platforms::RuntimeCapabilityError,
            >,
        > {
            Box::pin(async move {
                assert_eq!(
                    id, self.expected_id,
                    "inspect the deployed ID, never the moved tag"
                );
                if cancel.is_cancelled() {
                    return Err(citadel_platforms::RuntimeCapabilityError::new(
                        citadel_platforms::RuntimeErrorKind::Cancelled,
                        "cancelled",
                        false,
                    ));
                }
                Ok(self.image.clone())
            })
        }
    }

    #[tokio::test]
    async fn untagged_running_image_preserves_its_immutable_content_baseline() {
        // Voting App on the demo: a newer pull moved redis:7-alpine, leaving
        // the running image without tags/RepoDigests but with an OCI descriptor.
        let id = "sha256:57e4255cc971b1c8d6f8a6ca283ac01bc3ecdd914273ef6bfaede87aaecd6541";
        let inspector = Inspector {
            expected_id: id.into(),
            image: citadel_platforms::images::ImageInspection {
                id: id.into(),
                content_digest: Some(id.into()),
                os: "linux".into(),
                architecture: "amd64".into(),
                ..Default::default()
            },
        };
        assert_eq!(
            deployed_content_digest(&inspector, id, &CancellationToken::new())
                .await
                .unwrap(),
            id
        );
    }

    #[tokio::test]
    async fn missing_invalid_or_mismatched_image_identity_cannot_become_a_baseline() {
        let id = format!("sha256:{}", "a".repeat(64));
        let mut inspector = Inspector {
            expected_id: id.clone(),
            image: citadel_platforms::images::ImageInspection {
                id: id.clone(),
                ..Default::default()
            },
        };
        let cancel = CancellationToken::new();
        // A classic config ID must never be sent to the manifest endpoint.
        inspector.image.config_digest = Some(id.clone());
        assert!(
            deployed_content_digest(&inspector, &id, &cancel)
                .await
                .is_err()
        );
        for invalid in ["sha256:short", "sha256:zzzz", "", "redis:7-alpine"] {
            inspector.image.content_digest = Some(invalid.into());
            assert!(
                deployed_content_digest(&inspector, &id, &cancel)
                    .await
                    .is_err()
            );
        }
        inspector.image.content_digest = Some(id.clone());
        inspector.image.id = "different-image".into();
        assert!(
            deployed_content_digest(&inspector, &id, &cancel)
                .await
                .is_err()
        );
        inspector.image.id = id.clone();
        cancel.cancel();
        assert!(
            deployed_content_digest(&inspector, &id, &cancel)
                .await
                .is_err()
        );
    }

    fn check() -> ManualStackImageCheck {
        ManualStackImageCheck {
            service_name: "web".into(),
            image_name: "nginx:alpine".into(),
            from_inventory: false,
            key: StackImageKey {
                registry_id: Uuid::nil(),
                repository: "nginx".into(),
                tag: "alpine".into(),
            },
        }
    }
    fn service(owner: Uuid) -> RuntimeSwarmService {
        RuntimeSwarmService {
            name: "demo_web".into(),
            stack_namespace: Some("demo".into()),
            image: format!("docker.io/library/nginx:alpine@sha256:{}", "a".repeat(64)),
            labels: BTreeMap::from([("com.citadel.stack-id".into(), owner.to_string())]),
            ..Default::default()
        }
    }
    #[tokio::test]
    async fn missing_git_revision_cannot_substitute_the_current_branch_for_imported_images() {
        let spec: StackSpec = serde_json::from_value(serde_json::json!({
            "$type":"Git", "gitRepoId":Uuid::now_v7(), "branch":"main",
            "composePaths":["compose.yml"],"updateBehavior":"Notify"
        }))
        .unwrap();
        assert!(matches!(
            applied_compose_files(None, &spec, None, &CancellationToken::new()).await,
            Err(StackError::Conflict(_))
        ));
    }

    #[test]
    fn imported_swarm_tags_require_verified_ids_namespace_and_owner() {
        let former = Uuid::now_v7();
        let stack = Uuid::now_v7();
        let mut web = service(former);
        web.labels
            .insert("com.citadel.managed".into(), "true".into());
        web.labels
            .insert("com.docker.stack.namespace".into(), "demo".into());
        web.id = "one".into();
        let mut web = web.normalize_ownership();
        let evidence = ProjectEvidence {
            services: vec!["one".into()],
            former_owner: Some(former),
            ..Default::default()
        };
        let observed = |service: &RuntimeSwarmService| {
            swarm_references(
                stack,
                "demo",
                std::slice::from_ref(service),
                Some(&evidence),
            )
        };
        assert_eq!(
            observed(&web).unwrap()["web"],
            "docker.io/library/nginx:alpine"
        );
        web.image = format!("registry.test:5000/web@sha256:{}", "a".repeat(64));
        assert_eq!(observed(&web).unwrap()["web"], web.image);
        web.id = "two".into();
        assert!(observed(&web).is_err());
        web.id = "one".into();
        web.stack_namespace = Some("other".into());
        assert!(observed(&web).is_err());
        web.labels
            .insert("com.citadel.stack-id".into(), Uuid::now_v7().to_string());
        assert!(observed(&web.normalize_ownership()).is_err());
    }

    #[test]
    fn swarm_digest_comes_from_manager_service_even_without_local_tasks() {
        let owner = Uuid::now_v7();
        let service = service(owner);
        let checks = vec![check()];
        let deployed = swarm_deployed_digests(owner, "demo", &checks, &[service])
            .unwrap()
            .into_iter()
            .map(|(key, (digest, _))| (key, digest))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            deployed[&state_key("web", "nginx:alpine")],
            format!("sha256:{}", "a".repeat(64))
        );
        let remote = BTreeMap::from([(
            checks[0].key.clone(),
            (format!("sha256:{}", "b".repeat(64)), chrono::Utc::now()),
        )]);
        let evaluation = evaluate_manual_stack_updates(
            &StackUpdateState::WebEditor {
                recreate_stack_on_new_image_state: Default::default(),
            },
            &checks,
            &remote,
            Some(&deployed),
            None,
        );
        assert_eq!(evaluation.baselines_created, 0);
        assert_eq!(evaluation.available_updates.len(), 1);
    }
    #[test]
    fn swarm_digest_rejects_wrong_ownership_namespace_image_missing_and_ambiguous_services() {
        let owner = Uuid::now_v7();
        let good = service(owner);
        let mut wrong_namespace = good.clone();
        wrong_namespace.stack_namespace = Some("other".into());
        let mut unpinned = good.clone();
        unpinned.image = "nginx:alpine".into();
        let mut malformed = good.clone();
        malformed.image = "nginx:alpine@sha256:bad".into();
        let mut changed_repo = good.clone();
        changed_repo.image = format!("redis@sha256:{}", "a".repeat(64));
        let mut managed_service = good.clone();
        managed_service
            .labels
            .insert("com.citadel.service-id".into(), Uuid::now_v7().to_string());
        for services in [
            vec![],
            vec![service(Uuid::now_v7())],
            vec![wrong_namespace],
            vec![unpinned],
            vec![malformed],
            vec![changed_repo],
            vec![managed_service],
            vec![good.clone(), good],
        ] {
            assert!(swarm_deployed_digests(owner, "demo", &[check()], &services).is_err());
        }
    }
}
