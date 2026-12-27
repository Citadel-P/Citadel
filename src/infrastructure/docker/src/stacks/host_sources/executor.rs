use super::roots::Roots;
use crate::client::DockerEndpoint;
use citadel_stacks::{StackError, host::*};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Read {
    PreviewFile(PreviewFile),
    Input {
        selection: HostSpec,
        link: Option<LinkIdentity>,
        input: ProjectInput,
    },
    Inventory(HostSpec),
    Admit {
        snapshot: Box<Capture>,
        link: LinkIdentity,
        rollback: bool,
        admission: citadel_platforms::security::WorkloadAdmission,
    },
    Members(ControlBatch),
    Frozen {
        snapshot: Capture,
        link: LinkIdentity,
    },
    Edit(EditRequest),
    Recover(RecoveryRequest),
    Receipts {
        generation: uuid::Uuid,
        files: Vec<DisplacedReceipt>,
    },
    Roots,
    Discover {
        root: String,
    },
    Inspect {
        inspection: ProjectInspection,
        selection: HostSpec,
        link: Option<LinkIdentity>,
    },
    Link {
        selection: HostSpec,
    },
    Review {
        selection: HostSpec,
        link: LinkIdentity,
    },
    Scan {
        baseline: Capture,
        link: LinkIdentity,
    },
    Observe {
        baseline: Capture,
        link: LinkIdentity,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Reply {
    FilePreview(FilePreview),
    // A verified project can contain a binary or otherwise unpreviewable file.
    // Send no bytes for that tab and keep the rest of the selection usable.
    Input(Option<Input>),
    Inventory(HostProject),
    Admitted,
    CheckedMembers(Vec<super::control::MemberDecision>),
    Edit(EditedFile),
    Recovery(RecoveryObservation),
    ChangedReceipt(Option<uuid::Uuid>),
    Roots(Vec<HostRoot>),
    Projects(DirectoryPage),
    Capture(Capture),
    Scan { state: SourceState, source: Capture },
    Observation(SourceState),
}

#[derive(Clone)]
pub struct HostExecutor {
    directories: Vec<HostDirectory>,
    pub(super) endpoint: DockerEndpoint,
    local_calls: Arc<tokio::sync::Semaphore>,
}

fn unavailable() -> StackError {
    StackError::Conflict("Cannot verify the Local Docker daemon. Check the Unix socket, access to the dockerd process in /proc and the shared mount namespace.".into())
}

#[derive(PartialEq, Eq)]
enum Verified {
    Native(crate::client::LocalDaemon),
    Packaged(crate::client::PackagedDaemon),
}

async fn verify(
    endpoint: &DockerEndpoint,
    daemon: &str,
    vacancy: Option<&str>,
    packaged: bool,
    inspect: bool,
    effects: Option<(&HostModel, Option<&serde_json::Value>)>,
) -> Result<(Verified, bool), StackError> {
    if packaged {
        endpoint
            .verify_packaged_daemon(daemon, vacancy, inspect, effects)
            .await
            .map(|(v, empty)| (Verified::Packaged(v), empty))
            .map_err(|_| unavailable())
    } else {
        endpoint
            .verify_local_daemon(daemon, vacancy, inspect, effects)
            .await
            .map(|(v, empty)| (Verified::Native(v), empty))
            .map_err(|_| unavailable())
    }
}

fn capture(
    roots: Roots,
    selection: HostSpec,
    rendered: Option<&mut Option<serde_json::Value>>,
    link: Option<&LinkIdentity>,
    token: &CancellationToken,
) -> Result<Reply, StackError> {
    let root = roots.get(&selection.root_id)?;
    let mut source = root.capture(&selection, link, token)?;
    let host = root.host_project(&selection.project_directory);
    let handle = tokio::runtime::Handle::try_current().map_err(|_| unavailable())?;
    if let Some(output) = rendered {
        let (_, model, values) = handle
            .block_on(super::compose::prepare(&source, &host, token))?
            .ok_or_else(unavailable)?;
        *output = Some(values);
        source.model = Some(model);
    } else {
        source.model = handle.block_on(super::compose::evaluate(&source, &host, token))?;
    }
    root.check()?;
    Ok(Reply::Capture(source))
}

impl HostExecutor {
    pub fn new(endpoint: DockerEndpoint, local_calls: Arc<tokio::sync::Semaphore>) -> Self {
        Self {
            directories: vec![],
            endpoint,
            local_calls,
        }
    }

    pub fn with_directories(mut self, directories: Vec<HostDirectory>) -> Self {
        self.directories = directories;
        self
    }

    pub(super) async fn image_evidence(
        &self,
        daemon: &str,
        source: &Capture,
        actual: Option<&serde_json::Value>,
    ) -> Result<HostProject, StackError> {
        let model = source.model.as_ref().ok_or_else(unavailable)?;
        let name = source.selection.project_name();
        let (proof, _) = verify(
            &self.endpoint,
            daemon,
            Some(name),
            Roots::packaged(!self.directories.is_empty())?,
            true,
            Some((model, actual)),
        )
        .await?;
        let verified = match proof {
            Verified::Native(v) => v.project,
            Verified::Packaged(v) => v.project,
        };
        verified.ok_or_else(unavailable)
    }

    pub async fn read(
        &self,
        daemon: &str,
        request: Read,
        cancel: CancellationToken,
    ) -> Result<Reply, StackError> {
        request.validate_directories(&self.directories)?;
        let mut reply = self.read_inputs(daemon, request, cancel.clone()).await?;
        let source = match &mut reply {
            Reply::Capture(source) | Reply::Scan { source, .. }
                if source.project.is_some() && source.model.is_some() =>
            {
                source
            }
            _ => return Ok(reply),
        };
        let observed = tokio::select! {
            ()=cancel.cancelled()=>return Err(StackError::Cancelled),
            result=self.image_evidence(daemon,source,None)=>result?,
        };
        let prior = source.project.as_mut().ok_or_else(unavailable)?;
        if !prior.images.is_empty() && prior.images != observed.images {
            return Err(StackError::ProjectIdentityChanged);
        }
        prior.images = observed.images.clone();
        if *prior != observed {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(reply)
    }

    async fn read_inputs(
        &self,
        daemon: &str,
        request: Read,
        cancel: CancellationToken,
    ) -> Result<Reply, StackError> {
        if daemon.is_empty() || cancel.is_cancelled() {
            return Err(unavailable());
        }
        match request {
            Read::Input {
                selection,
                link,
                input,
            } => {
                self.local_source(daemon, cancel, None, false, move |roots, token, _| {
                    let root = roots.get(&selection.root_id)?;
                    root.read_dependency(&selection, link.as_ref(), &input, token)
                        .map(Reply::Input)
                })
                .await
            }
            Read::PreviewFile(request) => {
                let mut executor = self.clone();
                executor.directories.push(HostDirectory {
                    preview_revision: None,
                    approval: request.approval,
                    path: request.directory.clone(),
                    id: request.selection.root_id.clone(),
                    project: vec![],
                    identity: None,
                });
                executor
                    .local_source(daemon, cancel, None, false, move |mut roots, token, _| {
                        let root = roots.for_file(std::path::Path::new(&request.directory))?;
                        root.preview_file(request, token).map(Reply::FilePreview)
                    })
                    .await
            }
            Read::Admit {
                snapshot,
                link,
                rollback,
                admission,
            } => {
                let project = snapshot.selection.project_name().to_owned();
                let endpoint = self.endpoint.clone();
                if self.image_evidence(daemon, &snapshot, None).await?
                    != *snapshot.project.as_ref().ok_or_else(unavailable)?
                {
                    return Err(StackError::ProjectIdentityChanged);
                }
                self.local_source(
                    daemon,
                    cancel,
                    Some(&project),
                    true,
                    move |roots, token, observed| {
                        let root = roots.get(&snapshot.selection.root_id)?;
                        let prior = snapshot.project.as_ref().ok_or_else(unavailable)?;
                        let mut live = observed.ok_or_else(unavailable)?;
                        live.images = prior.images.clone();
                        if snapshot.tree != link.tree
                            || snapshot.mapping != link.mapping
                            || live != *prior
                            || !root.stable_binds(&snapshot)?
                        {
                            return Err(StackError::ProjectIdentityChanged);
                        }
                        if !rollback {
                            let current = root.capture(&snapshot.selection, Some(&link), token)?;
                            if current.inputs != snapshot.inputs
                                || current.binds != snapshot.binds
                                || current.tree != snapshot.tree
                                || current.mapping != snapshot.mapping
                            {
                                return Err(StackError::ProjectIdentityChanged);
                            }
                        }
                        let host = root.host_project(&snapshot.selection.project_directory);
                        let handle =
                            tokio::runtime::Handle::try_current().map_err(|_| unavailable())?;
                        let (_private, model, rendered) = handle
                            .block_on(super::compose::prepare(&snapshot, &host, token))?
                            .ok_or_else(unavailable)?;
                        if snapshot.model.as_ref() != Some(&model) {
                            return Err(StackError::ProjectIdentityChanged);
                        }
                        super::launch::admission(&rendered, prior, &snapshot, &host, &admission)?;
                        handle.block_on(super::launch::storage(
                            root, &endpoint, &snapshot, &admission,
                        ))?;
                        root.check()?;
                        Ok(Reply::Admitted)
                    },
                )
                .await
            }
            Read::Inventory(selection) => {
                selection.validate()?;
                let project = selection.project_name().to_owned();
                self.local_source(
                    daemon,
                    cancel,
                    Some(&project),
                    true,
                    move |roots, _, observed| {
                        roots.get(&selection.root_id)?.check()?;
                        Ok(Reply::Inventory(observed.ok_or_else(unavailable)?))
                    },
                )
                .await
            }
            Read::Members(batch) => {
                if daemon != batch.daemon {
                    return Err(StackError::Forbidden);
                }
                self.verify_members(batch, cancel)
                    .await
                    .map(|(_, decisions)| Reply::CheckedMembers(decisions))
            }
            Read::Frozen { mut snapshot, link } => {
                let project = snapshot.selection.project_name().to_owned();
                self.local_source(
                    daemon,
                    cancel,
                    Some(&project),
                    true,
                    move |roots, token, observed| {
                        let root = roots.get(&snapshot.selection.root_id)?;
                        if snapshot.tree != link.tree
                            || snapshot.mapping != link.mapping
                            || !root.stable_binds(&snapshot)?
                        {
                            return Err(StackError::ProjectIdentityChanged);
                        }
                        let host = root.host_project(&snapshot.selection.project_directory);
                        let handle =
                            tokio::runtime::Handle::try_current().map_err(|_| unavailable())?;
                        let model =
                            handle.block_on(super::compose::evaluate(&snapshot, &host, token))?;
                        if model.is_none() || model != snapshot.model {
                            return Err(StackError::ProjectIdentityChanged);
                        }
                        // Retain the snapshot's reviewed image identities across
                        // rollback even when the current project has changed.
                        let prior = snapshot.project.take().ok_or_else(unavailable)?.images;
                        snapshot.project = observed;
                        super::launch::verify_installed_binds(
                            snapshot.project.as_ref().ok_or_else(unavailable)?,
                            &snapshot,
                            &host,
                        )?;
                        snapshot.project.as_mut().ok_or_else(unavailable)?.images = prior;
                        root.check()?;
                        Ok(Reply::Capture(snapshot))
                    },
                )
                .await
            }
            Read::Receipts { generation, files } => {
                if generation.is_nil() || files.is_empty() || files.len() > 128 {
                    return Err(StackError::Forbidden);
                }
                self.local_source(daemon, cancel, None, false, move |roots, token, _| {
                    for file in files {
                        if token.is_cancelled()
                            || file.generation != generation
                            || file.claim.is_nil()
                        {
                            return Err(StackError::Forbidden);
                        }
                        if !roots.get(&file.root)?.unchanged_receipt(&file)? {
                            return Ok(Reply::ChangedReceipt(Some(file.claim)));
                        }
                    }
                    Ok(Reply::ChangedReceipt(None))
                })
                .await
            }
            Read::Recover(request) => {
                self.local_source(daemon, cancel, None, false, move |roots, token, _| {
                    roots
                        .get(&request.selection.root_id)?
                        .recovery_observation(&request, token)
                        .map(Reply::Recovery)
                })
                .await
            }
            Read::Edit(request) => {
                self.local_source(daemon, cancel, None, false, move |roots, token, _| {
                    let root = roots.get(&request.selection.root_id)?;
                    root.edit(&request, token).map(Reply::Edit)
                })
                .await
            }
            Read::Roots if std::env::var_os("CITADEL_STACK_HOST_ROOTS").is_none() => {
                Ok(Reply::Roots(vec![]))
            }
            Read::Roots => {
                self.local_source(daemon, cancel, None, false, |roots, token, _| {
                    Ok(Reply::Roots(roots.details(token)))
                })
                .await
            }
            Read::Discover { root } => {
                self.local_source(daemon, cancel, None, false, move |roots, _, _| {
                    roots.get(&root)?.discover().map(Reply::Projects)
                })
                .await
            }
            Read::Inspect {
                selection,
                mut link,
                inspection,
            } => {
                selection.validate()?;
                let verify_effects = inspection == ProjectInspection::VerifyEffects;
                let project = selection.project_name().to_owned();
                let (mut reply, values) = self
                    .local_source(
                        daemon,
                        cancel.clone(),
                        Some(&project),
                        true,
                        move |roots, token, observed| {
                            let root = roots.get(&selection.root_id)?;
                            if inspection == ProjectInspection::RevalidateMapping {
                                let identity =
                                    link.as_mut().ok_or(StackError::ProjectIdentityChanged)?;
                                identity.mapping =
                                    root.project_mapping(&selection.project_directory)?;
                            }
                            let host = root.host_project(&selection.project_directory);
                            let mut values = None;
                            let mut reply = capture(
                                roots,
                                selection,
                                verify_effects.then_some(&mut values),
                                link.as_ref(),
                                token,
                            )?;
                            if let Reply::Capture(ref mut source) = reply {
                                let live = observed.ok_or(StackError::ProjectIdentityChanged)?;
                                super::launch::verify_installed_binds(&live, source, &host)?;
                                source.project = Some(live);
                            }
                            Ok((reply, values))
                        },
                    )
                    .await?;
                if verify_effects {
                    let Reply::Capture(ref mut source) = reply else {
                        return Err(unavailable());
                    };
                    let rendered = values.as_ref().ok_or_else(unavailable)?;
                    let verified = tokio::select! {
                        ()=cancel.cancelled()=>return Err(StackError::Cancelled),
                        result=self.image_evidence(daemon,source,Some(rendered))=>result?,
                    };
                    let prior = source.project.as_mut().ok_or_else(unavailable)?;
                    prior.images = verified.images.clone();
                    if *prior != verified {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                }
                Ok(reply)
            }
            Read::Link { selection } => {
                let project = selection.project_name().to_owned();
                self.local_source(
                    daemon,
                    cancel,
                    Some(&project),
                    false,
                    move |roots, token, _| capture(roots, selection, None, None, token),
                )
                .await
            }
            Read::Review { selection, link } => {
                self.local_source(daemon, cancel, None, false, move |roots, token, _| {
                    capture(roots, selection, None, Some(&link), token)
                })
                .await
            }
            Read::Scan { mut baseline, link } => {
                if baseline.tree != link.tree || baseline.mapping != link.mapping {
                    return Err(StackError::ProjectIdentityChanged);
                }
                let project = baseline.selection.project_name().to_owned();
                let (state, mut source, rendered) = self
                    .local_source(
                        daemon,
                        cancel.clone(),
                        Some(&project),
                        true,
                        move |roots, token, observed| {
                            let root = roots.get(&baseline.selection.root_id)?;
                            let state = root.observe(&baseline, token)?;
                            // Evaluate only previously approved bytes. A new reference
                            // on disk never authorizes another dependency read.
                            let host = root.host_project(&baseline.selection.project_directory);
                            let directory = &baseline.selection.project_directory;
                            let dir = root.project(directory)?;
                            if root
                                .checked_mapping(directory, &baseline.mapping)?
                                .is_some()
                                || super::roots::identity(&dir)? != baseline.tree
                            {
                                return Err(StackError::ProjectIdentityChanged);
                            }
                            let mut observed =
                                observed.ok_or(StackError::ProjectIdentityChanged)?;
                            observed.storage_breaks = root.changed_mounts(&dir, &baseline);
                            let state = if observed.storage_breaks.is_empty() {
                                state
                            } else {
                                SourceState::AccessDenied
                            };
                            let mut rendered = None;
                            baseline.model = None;
                            let current = match state {
                                SourceState::Unchanged => true,
                                SourceState::Changed => {
                                    // The worker may intersect, never expand, the approved graph.
                                    // Reject any data contract difference before private rendering.
                                    if let Ok(now) = root.capture_graph(
                                        &baseline.selection,
                                        Some(&link),
                                        token,
                                        None,
                                        Some(&baseline),
                                    ) && now.binds == baseline.binds
                                        && now.mapping == baseline.mapping
                                        && now.tree == baseline.tree
                                    {
                                        baseline.inputs = now.inputs;
                                        true
                                    } else {
                                        false
                                    }
                                }
                                _ => false,
                            };
                            if current {
                                let handle = tokio::runtime::Handle::try_current()
                                    .map_err(|_| unavailable())?;
                                if let Ok(Some((_private, model, values))) = handle
                                    .block_on(super::compose::prepare(&baseline, &host, token))
                                {
                                    baseline.model = Some(model);
                                    rendered = Some(values);
                                }
                            }
                            baseline.project = Some(observed);
                            root.check()?;
                            Ok((state, baseline, rendered))
                        },
                    )
                    .await?;
                // Neither copied Compose labels nor a previously seen hash
                // prove the private environment and command. A mismatch vetoes
                // additions without evicting independently safe survivors.
                if let Some(values) = rendered {
                    let verified = tokio::select! {
                        ()=cancel.cancelled()=>return Err(StackError::Cancelled),
                        result=self.image_evidence(daemon,&source,Some(&values))=>result,
                    };
                    let prior = source.project.as_mut().ok_or_else(unavailable)?;
                    match verified {
                        Ok(observed) => {
                            prior.images = observed.images.clone();
                            if *prior != observed {
                                return Err(StackError::ProjectIdentityChanged);
                            }
                        }
                        Err(_) => source.model = None,
                    }
                }
                Ok(Reply::Scan { state, source })
            }
            Read::Observe { baseline, link } => {
                if link.mapping != baseline.mapping || link.tree != baseline.tree {
                    return Err(StackError::ProjectIdentityChanged);
                }
                self.local_source(daemon, cancel, None, false, move |roots, token, _| {
                    roots
                        .get(&baseline.selection.root_id)?
                        .observe(&baseline, token)
                        .map(Reply::Observation)
                })
                .await
            }
        }
    }

    pub async fn save(
        &self,
        permit: SavePermit,
        request: EditRequest,
        expected: EditedFile,
        cancel: CancellationToken,
    ) -> Result<SaveStatus, StackError> {
        let daemon = permit.daemon.clone();
        let name = request.selection.project_name().to_owned();
        self.local_source(
            &daemon,
            cancel,
            Some(&name),
            true,
            move |roots, token, _| {
                roots
                    .get(&request.selection.root_id)?
                    .exchange(&request, &expected, &permit, token)
            },
        )
        .await
    }
    pub(super) async fn local_source<T: Send + 'static>(
        &self,
        daemon: &str,
        cancel: CancellationToken,
        vacancy: Option<&str>,
        inspect: bool,
        read: impl FnOnce(Roots, &CancellationToken, Option<HostProject>) -> Result<T, StackError>
        + Send
        + 'static,
    ) -> Result<T, StackError> {
        let endpoint = self.endpoint.clone();
        let DockerEndpoint::Unix(_) = &endpoint else {
            return Err(unavailable());
        };
        let permit =
            self.local_calls.clone().try_acquire_owned().map_err(|_| {
                StackError::Conflict("Local Docker is busy. Try again shortly.".into())
            })?;
        let packaged = Roots::packaged(!self.directories.is_empty())?;
        let (before, empty) = tokio::select! {
            () = cancel.cancelled() => return Err(StackError::Cancelled),
            result = verify(&endpoint,daemon, vacancy,packaged,inspect,None) => result?,
        };
        if !inspect && !empty {
            return Err(StackError::ProjectInUse);
        }
        let observed = if inspect {
            match &before {
                Verified::Native(v) => v.project.clone(),
                Verified::Packaged(v) => v.project.clone(),
            }
        } else {
            None
        };
        if inspect && observed.is_none() {
            return Err(StackError::ProjectIdentityChanged);
        }
        let (initial_data, installation, live) = match &before {
            Verified::Native(v) => (v.data_root().to_owned(), None, v.live.clone()),
            Verified::Packaged(v) => (v.data_root.clone(), Some(v.clone()), v.live.clone()),
        };
        let token = cancel.child_token();
        let _guard = token.clone().drop_guard();
        let directories = self.directories.clone();
        let task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if token.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            // Failed reads can return service and destination diagnostics.
            // Verify their origin just as we do for successful reads.
            let result = Roots::load(&initial_data, live, installation.as_ref(), &directories)
                .and_then(|roots| read(roots, &token, observed));
            if token.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            result
        });
        let source = tokio::select! {
            () = cancel.cancelled() => return Err(StackError::Cancelled),
            result = tokio::time::timeout(std::time::Duration::from_secs(10), task) =>
                result.map_err(|_| unavailable())?.map_err(|_| unavailable())?,
        };
        let (after, empty) = tokio::select! {
            () = cancel.cancelled() => return Err(StackError::Cancelled),
            result = verify(&endpoint,daemon, vacancy,packaged,inspect,None) => result?,
        };
        if before != after {
            return Err(StackError::ProjectIdentityChanged);
        }
        if !inspect && !empty {
            return Err(StackError::ProjectInUse);
        }
        source
    }
}
