use super::HostExecutor;
use crate::client::{DockerClient, DockerEndpoint};
use citadel_platforms::containers::ContainerAction;
use citadel_stacks::{StackAction, StackError, host::*};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn stale() -> StackError {
    StackError::ProjectIdentityChanged
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberDecision {
    pub id: String,
    pub denial: Option<String>,
    pub findings: Vec<String>,
}

impl HostExecutor {
    pub(super) async fn verify_members(
        &self,
        batch: ControlBatch,
        cancel: CancellationToken,
    ) -> Result<(HostProject, Vec<MemberDecision>), StackError> {
        batch.selection.validate()?;
        if batch.admission.workload_kind != Some(citadel_primitives::ResourceType::Stack) {
            return Err(StackError::Forbidden);
        }
        let start = matches!(
            batch.action,
            StackAction::Start | StackAction::Restart | StackAction::Resume
        );
        let admission = batch.admission;
        let endpoint = self.endpoint.clone();
        if batch.link.generation.is_nil() || batch.members.is_empty() || batch.members.len() > 512 {
            return Err(stale());
        }
        let daemon = batch.daemon.clone();
        let name = batch.selection.project_name().to_owned();
        let (observed, (docker, storage)) = self
            .local_source(
                &daemon,
                cancel.clone(),
                Some(&name),
                true,
                move |roots, _, project| {
                    let mut observed = project.ok_or_else(stale)?;
                    // Match the complete live regular set at preparation and
                    // again at each use, including IDs not yet in SQL inventory.
                    if batch.boot.is_nil()
                        || observed.boot != batch.boot
                        || observed
                            .instances
                            .iter()
                            .filter(|(_, instance)| !instance.one_off)
                            .map(|(id, _)| id)
                            .ne(batch.members.keys())
                    {
                        return Err(stale());
                    }
                    let root = roots.get(&batch.selection.root_id)?;
                    let host = root.host_path.join(&batch.selection.project_directory);
                    let evidence = Capture {
                        private_inputs: Default::default(),
                        tree: batch.link.tree,
                        mapping: batch.link.mapping,
                        binds: batch.binds,
                        selection: batch.selection,
                        inputs: vec![],
                        verified_project_mapping: None,
                        project: None,
                        model: None,
                    };
                    if !root.stable_binds(&evidence)? {
                        return Err(stale());
                    }
                    for (id, proof) in &batch.members {
                        let live = observed.instances.get(id).ok_or_else(stale)?;
                        let binds = evidence
                            .binds
                            .iter()
                            .filter(|b| b.effective && b.service == live.service);
                        if live.one_off
                            || live.service != proof.service
                            || live.replica != proof.replica
                            || live.replica <= 0
                            || live.contract != proof.contract
                            || live.image_id != proof.image_id
                            || live.mounts != proof.mounts
                            || live.bind_create != proof.bind_create
                            || live.volumes != proof.volumes
                            || observed
                                .instances
                                .values()
                                .filter(|m| {
                                    !m.one_off
                                        && m.service == live.service
                                        && m.replica == live.replica
                                })
                                .count()
                                != 1
                            || live.bind_create.len() != binds.clone().count()
                            || !binds.into_iter().all(|b| {
                                live.bind_create.get(&b.target) == Some(&b.creates_host_path())
                                    && live.mounts.get(&b.target).is_some_and(|(path, rw)| {
                                        std::path::Path::new(path) == host.join(&b.source)
                                            && *rw != b.read_only
                                    })
                            })
                        {
                            return Err(stale());
                        }
                    }
                    observed
                        .instances
                        .retain(|id, _| batch.members.contains_key(id));
                    Ok((observed, root.storage(&endpoint, &evidence)?))
                },
            )
            .await?;
        let mut decisions = Vec::with_capacity(observed.instances.len());
        for id in observed.instances.keys() {
            let mut decision = MemberDecision {
                id: id.clone(),
                denial: None,
                findings: Vec::new(),
            };
            if start {
                let check = tokio::select! {
                    ()=cancel.cancelled()=>return Err(StackError::Cancelled),
                    result=docker.check_container_in_operation(id,&admission,&storage)=>result.map_err(|_|stale())?,
                };
                if &check.id != id {
                    return Err(stale());
                }
                decision.denial = check.denial;
                decision.findings = check.findings;
            }
            decisions.push(decision);
        }
        Ok((observed, decisions))
    }

    pub async fn control(
        &self,
        permit: ControlPermit,
        cancel: CancellationToken,
    ) -> Result<bool, StackError> {
        let DockerEndpoint::Unix(path) = &self.endpoint else {
            return Err(stale());
        };
        let now = chrono::Utc::now().timestamp();
        if permit.permit.is_nil()
            || permit.job.is_nil()
            || permit.fence.is_nil()
            || permit.expires <= now
            || permit.expires > now + 60
            || !permit.batch.members.contains_key(&permit.id)
        {
            return Err(stale());
        }
        let (prior, checks) = self
            .verify_members(permit.batch.clone(), cancel.clone())
            .await?;
        if checks.iter().any(|d| d.denial.is_some()) {
            return Ok(false);
        }
        let current = prior.instances.get(&permit.id).ok_or_else(stale)?;
        let (action, expected) = match permit.batch.action {
            StackAction::Start => (ContainerAction::Start, "running"),
            StackAction::Stop => (ContainerAction::Stop, "exited"),
            StackAction::Pause => (ContainerAction::Pause, "paused"),
            StackAction::Resume => (ContainerAction::Unpause, "running"),
            StackAction::Restart => (ContainerAction::Restart, "running"),
        };
        if cancel.is_cancelled() || permit.expires <= chrono::Utc::now().timestamp() {
            return Err(stale());
        }
        if current.state != expected || permit.batch.action == StackAction::Restart {
            let client = DockerClient::new(path, Duration::from_secs(5)).map_err(|_| stale())?;
            client
                .change_container_state_with_stop_options(
                    &permit.id,
                    action,
                    (None, None),
                    Some(tokio::time::Instant::now() + Duration::from_secs(90)),
                )
                .await
                .map_err(|_| stale())?;
        }
        let (after, checks) = self.verify_members(permit.batch, cancel).await?;
        Ok(checks.iter().all(|d| d.denial.is_none())
            && after
                .instances
                .get(&permit.id)
                .is_some_and(|m| m.state == expected))
    }
}
