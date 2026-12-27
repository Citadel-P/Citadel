//! Frozen Host invocations have no generic Compose flags or shell fragments.
//! Execution and verified effects are independent of membership.
use super::{HostExecutor, compose};
use crate::client::{DockerClient, DockerEndpoint};
use citadel_stacks::{StackError, host::*};
use futures_util::StreamExt;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryLogin {
    pub host: String,
    pub namespace: Option<String>,
    pub auth: String,
}
impl Drop for RegistryLogin {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.auth.zeroize();
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostLaunch {
    pub registry: Option<RegistryLogin>,
    pub platform: Uuid,
    pub job: Uuid,
    pub fence: Uuid,
    pub policy_revision: i64,
    pub admission: citadel_platforms::security::WorkloadAdmission,
    pub values: HostValues,
    pub daemon: String,
    pub link: LinkIdentity,
    pub inputs: Capture,
    pub rollback: Option<Uuid>,
    pub permit: Uuid,
    pub expires: i64,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum HostCompletion {
    /// Authenticated terminal response. The permit was consumed and no
    /// command may be launched by this executor for this attempt.
    Rejected,
    Finished(HostEffects),
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostEffects {
    pub success: bool,
    pub verified: bool,
    pub observed: Box<HostProject>,
}

fn stale() -> StackError {
    StackError::ProjectIdentityChanged
}

/// Apply the same daemon-wide storage protections as ordinary workloads,
/// in addition to the file, mount, volume and peer evidence of this project.
pub(super) async fn storage(
    root: &super::roots::Root,
    endpoint: &DockerEndpoint,
    inputs: &Capture,
    policy: &citadel_platforms::security::WorkloadAdmission,
) -> Result<(), StackError> {
    let model = inputs.model.as_ref().ok_or_else(stale)?;
    let host = root.host_path.join(&inputs.selection.project_directory);
    let sources = inputs
        .binds
        .iter()
        .filter(|b| b.effective)
        .map(|b| {
            host.join(&b.source)
                .into_os_string()
                .into_string()
                .map_err(|_| stale())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut volumes = std::collections::BTreeMap::new();
    for name in model.volumes.keys() {
        let required = inputs.project.as_ref().is_some_and(|p| {
            p.instances
                .values()
                .any(|m| m.volumes.values().any(|v| v == name))
        });
        // Each declared attachment is checked independently by admission.
        // Look up backing storage even when the object has no live users.
        volumes.insert(name.clone(), (required, true));
    }
    if sources.is_empty() && volumes.is_empty() {
        return Ok(());
    }
    let (docker, mounts) = root.storage(endpoint, inputs)?;
    docker
        .verify_binds_in_operation(&sources, &mounts)
        .await
        .map_err(|message| StackError::Conflict(message.into()))?;
    docker
        .verify_volumes_in_operation(&volumes, policy.storage, &mounts)
        .await
        .map_err(|error| StackError::Conflict(error.message().into()))
}

pub(super) fn admission(
    rendered: &Value,
    before: &HostProject,
    inputs: &Capture,
    host: &Path,
    policy: &citadel_platforms::security::WorkloadAdmission,
) -> Result<(), StackError> {
    use crate::stacks::{StackOrchestrationMode, protections};
    use citadel_platforms::security::PolicyMode;
    if policy.workload_kind != Some(citadel_primitives::ResourceType::Stack) {
        return Err(StackError::Forbidden);
    }
    let services = rendered["services"].as_object().ok_or_else(stale)?;
    if services.is_empty()
        || !inputs
            .model
            .as_ref()
            .is_some_and(|m| m.services.values().any(|s| s.replicas > 0))
        || rendered["name"] != before.name
        || before.name != inputs.selection.project_name()
    {
        return Err(stale());
    }
    for (name, service) in services {
        let attachments = super::objects::attachments(service, rendered)?;
        let mut normalized;
        let service = if attachments.is_empty() {
            service
        } else {
            normalized = service.clone();
            let mut mounts = service["volumes"].as_array().cloned().unwrap_or_default();
            mounts.extend(attachments);
            normalized["volumes"] = Value::Array(mounts);
            &normalized
        };
        for mount in service["volumes"].as_array().into_iter().flatten() {
            match mount["type"].as_str() {
                Some("bind") if policy.storage.use_host_binds => {}
                Some("volume")
                    if policy
                        .storage
                        .allows(mount["read_only"].as_bool().unwrap_or(false)) => {}
                Some("tmpfs") => {}
                _ => return Err(StackError::Forbidden),
            }
        }
        let assessment = protections::evaluate(
            name,
            service,
            &rendered["volumes"],
            &rendered["networks"],
            protections::PolicyEvaluation {
                admission: policy,
                orchestration: StackOrchestrationMode::DockerCompose,
                image_non_root: false,
            },
        );
        if policy.policy.mode == PolicyMode::Enforced
            && (assessment.truncated || !assessment.findings.is_empty())
        {
            return Err(StackError::Conflict(
                "The effective service settings violate the Platform workload protections.".into(),
            ));
        }
        if inputs
            .model
            .as_ref()
            .and_then(|m| m.services.get(name))
            .is_none_or(|s| {
                !s.reviewable_pull()
                    || s.image != service["image"]
                    || service["pull_policy"].as_str().unwrap_or("missing") != s.pull_policy
            })
            || service.get("container_name").is_some()
            || service.get("build").is_some()
            || service.get("privileged").is_some()
            || service.get("devices").is_some()
        {
            return Err(StackError::Conflict("Verify the preloaded image, service permissions and resource mappings before deployment.".into()));
        }
        for bind in inputs
            .binds
            .iter()
            .filter(|b| b.service == *name && b.effective)
        {
            let path = host.join(&bind.source);
            if !service["volumes"].as_array().is_some_and(|mounts| {
                mounts.iter().any(|m| {
                    m["type"] == "bind"
                        && m["target"] == bind.target
                        && m["source"]
                            .as_str()
                            .is_some_and(|p| Path::new(&p.replace("$$", "$")) == path)
                        && m["read_only"].as_bool().unwrap_or(false) == bind.read_only
                })
            }) {
                return Err(stale());
            }
        }
    }
    verify_installed_binds(before, inputs, host)?;
    let mut slots = BTreeSet::new();
    for m in before.instances.values() {
        let declared = services.get(&m.service).ok_or_else(stale)?;
        for (target, name) in &m.volumes {
            let mount = declared["volumes"]
                .as_array()
                .and_then(|v| {
                    v.iter()
                        .find(|m| m["target"] == *target && m["type"] == "volume")
                })
                .ok_or_else(stale)?;
            let key = mount["source"].as_str().ok_or_else(stale)?;
            if rendered["volumes"][key]["name"] != *name {
                return Err(stale());
            }
        }
        if m.one_off || !services.contains_key(&m.service) || !slots.insert((&m.service, m.replica))
        {
            return Err(stale());
        }
    }
    Ok(())
}

/// Manual ownership cannot approve an unreviewed host mount, including
/// one inherited from an earlier CLI invocation. One-offs never join.
pub(super) fn verify_installed_binds(
    project: &HostProject,
    inputs: &Capture,
    host: &Path,
) -> Result<(), StackError> {
    if project
        .instances
        .values()
        .filter(|m| !m.one_off)
        .any(|m| !installed(m, inputs, host))
    {
        return Err(StackError::Conflict("The installed bind source, access or creation mode differs from the selected Compose files. Inspect the live mounts before reviewing again.".into()));
    }
    Ok(())
}

fn installed(m: &HostInstance, inputs: &Capture, host: &Path) -> bool {
    let mut wanted = inputs
        .binds
        .iter()
        .filter(|b| b.effective && b.service == m.service);
    m.bind_create.len() == wanted.clone().count()
        && wanted.all(|b| {
            m.bind_create.get(&b.target) == Some(&b.creates_host_path())
                && m.mounts.get(&b.target).is_some_and(|(path, rw)| {
                    Path::new(path) == host.join(&b.source) && *rw != b.read_only
                })
        })
}

fn settled(
    model: &HostModel,
    before: &HostProject,
    after: &HostProject,
    inputs: &Capture,
    host: &Path,
    events: &[(String, String)],
) -> bool {
    if before.boot.is_nil()
        || before.boot != after.boot
        || before.images != after.images
        || before.name != after.name
        || (!before.instances.is_empty() && before.continuity != after.continuity)
    {
        return false;
    }
    let mut required: BTreeSet<_> = model
        .services
        .iter()
        .flat_map(|(name, s)| (1..=s.replicas).map(move |i| (name, i)))
        .collect();
    for (id, m) in &after.instances {
        if m.one_off || m.state != "running" || !required.remove(&(&m.service, m.replica as u32)) {
            return false;
        }
        let spec = &model.services[&m.service];
        if after
            .images
            .get(&m.service)
            .is_none_or(|(id, _)| id != &m.image_id)
            || m.image != spec.image
            || m.config_hash != spec.config_hash
        {
            return false;
        }
        for bind in inputs
            .binds
            .iter()
            .filter(|b| b.effective && b.service == m.service)
        {
            if m.bind_create.get(&bind.target) != Some(&bind.creates_host_path())
                || !m.mounts.get(&bind.target).is_some_and(|(path, rw)| {
                    Path::new(path) == host.join(&bind.source) && *rw != bind.read_only
                })
            {
                return false;
            }
        }
        let activity = events
            .iter()
            .filter(|(actor, _)| actor == id)
            .map(|(_, action)| action.as_str())
            .collect::<Vec<_>>();
        if let Some(old) = before.instances.get(id) {
            if old.service != m.service
                || old.replica != m.replica
                || old.image_id != m.image_id
                || old.config_hash != m.config_hash
            {
                return false;
            }
            if old.state == "running" {
                if old.started_at != m.started_at
                    || old.contract != m.contract
                    || !activity.is_empty()
                {
                    return false;
                }
            } else if activity != ["start"] {
                return false;
            }
        } else if activity != ["create", "start"] {
            // A final running ID cannot fill in a missing lifecycle event.
            return false;
        }
    }
    if !required.is_empty() {
        return false;
    }
    for (id, prior) in before
        .instances
        .iter()
        .filter(|(id, _)| !after.instances.contains_key(*id))
    {
        // An unchanged slot is outside the planned replacement set, even
        // if a concurrent CLI invocation manufactured an identical successor.
        if after.instances.values().any(|next| {
            prior.service == next.service
                && prior.replica == next.replica
                && prior.config_hash == next.config_hash
                && prior.image_id == next.image_id
        }) {
            return false;
        }
        let retired = events
            .iter()
            .filter(|(actor, _)| actor == id)
            .map(|(_, action)| action.as_str())
            .collect::<Vec<_>>();
        if retired.last() != Some(&"destroy")
            || retired.iter().filter(|v| **v == "destroy").count() != 1
            || (prior.state == "running" && retired.iter().filter(|v| **v == "die").count() != 1)
        {
            return false;
        }
    }
    events.iter().all(|(id, action)| match action.as_str() {
        "create" => !before.instances.contains_key(id) && after.instances.contains_key(id),
        "start" => after.instances.contains_key(id),
        "destroy" | "die" | "stop" | "kill" => {
            before.instances.contains_key(id) && !after.instances.contains_key(id)
        }
        _ => false,
    })
}

impl HostExecutor {
    pub async fn launch(
        &self,
        plan: HostLaunch,
        cancel: CancellationToken,
    ) -> Result<HostCompletion, StackError> {
        let DockerEndpoint::Unix(path) = &self.endpoint else {
            return Err(stale());
        };
        let now = chrono::Utc::now().timestamp();
        if plan.permit.is_nil()
            || plan.job.is_nil()
            || plan.fence.is_nil()
            || plan.platform.is_nil()
            || plan.policy_revision < 0
            || plan.expires <= now
            || plan.expires > now + 60
            || plan.link.generation.is_nil()
            || plan.inputs.mapping != plan.link.mapping
            || plan.inputs.tree != plan.link.tree
            || plan.rollback.is_some_and(|id| id.is_nil())
        {
            return Err(stale());
        }
        let project = plan.inputs.selection.project_name().to_owned();
        let daemon = plan.daemon.clone();
        let client = DockerClient::new(path, Duration::from_secs(5))
            .map_err(|_| StackError::Conflict("Cannot open a fresh Docker client.".into()))?;
        let filters = HashMap::from([
            ("type".to_string(), vec!["container".to_string()]),
            (
                "label".to_string(),
                vec![format!("com.docker.compose.project={project}")],
            ),
        ]);
        let mut stream = client
            .events(None, Some(&filters))
            .await
            .map_err(|_| StackError::Conflict("Cannot verify the Docker event interval.".into()))?;
        let mut events = vec![];
        let mut gap = false;
        let dispatch = std::sync::atomic::AtomicBool::new(false);
        let invalid = std::sync::atomic::AtomicBool::new(false);
        use std::sync::atomic::Ordering;
        let endpoint = self.endpoint.clone();
        let command = async {
            let (invocation, inputs, host, rendered) = self
                .local_source(
                    &daemon,
                    cancel.clone(),
                    Some(&project),
                    true,
                    move |roots, token, observed| {
                        let mut inputs = plan.inputs;
                        let mut observed = observed.ok_or_else(stale)?;
                        observed.images = inputs.project.as_ref().ok_or_else(stale)?.images.clone();
                        if inputs.project.as_ref() != Some(&observed) {
                            return Err(StackError::Conflict(
                                "The live project changed before dispatch.".into(),
                            ));
                        }
                        let root = roots.get(&inputs.selection.root_id)?;
                        if !root.stable_binds(&inputs)? {
                            return Err(stale());
                        }
                        if plan.rollback.is_none() {
                            let mut current =
                                root.capture(&inputs.selection, Some(&plan.link), token)?;
                            current.project = Some(observed);
                            let model = inputs.model.take();
                            if current != inputs {
                                return Err(StackError::Conflict(
                                    "The selected files changed before dispatch.".into(),
                                ));
                            }
                            inputs.model = model;
                        }
                        let host = root.host_path.join(&inputs.selection.project_directory);
                        let handle = tokio::runtime::Handle::try_current().map_err(|_| stale())?;
                        let (mut invocation, model, rendered) = handle
                            .block_on(compose::prepare(&inputs, &host, token))?
                            .ok_or_else(stale)?;
                        if inputs.model.as_ref() != Some(&model) {
                            return Err(StackError::Conflict(
                                "The Compose model changed before dispatch.".into(),
                            ));
                        }
                        handle.block_on(invocation.authorize_values(
                            &mut inputs,
                            &rendered,
                            plan.values,
                            token,
                        ))?;
                        let rendered = handle.block_on(invocation.render(token))?;
                        admission(
                            &rendered,
                            inputs.project.as_ref().ok_or_else(stale)?,
                            &inputs,
                            &host,
                            &plan.admission,
                        )?;
                        handle.block_on(storage(root, &endpoint, &inputs, &plan.admission))?;
                        root.check()?;
                        if !root.stable_binds(&inputs)? {
                            return Err(stale());
                        }
                        Ok((invocation, inputs, host, rendered))
                    },
                )
                .await?;
            let proof = self.image_evidence(&daemon, &inputs, None).await?;
            if inputs.project.as_ref() != Some(&proof)
                || invalid.load(Ordering::Acquire)
                || cancel.is_cancelled()
                || chrono::Utc::now().timestamp() >= plan.expires
            {
                return Err(stale());
            }
            dispatch.store(true, Ordering::Release);
            let success = invocation
                .up(path, plan.registry.as_ref(), &rendered, &cancel)
                .await?;
            drop(invocation);
            let result = self
                .local_source(
                    &daemon,
                    cancel.clone(),
                    Some(&project),
                    true,
                    move |roots, _, observed| {
                        let mut observed = observed.ok_or_else(stale)?;
                        let root = roots.get(&inputs.selection.root_id)?;
                        if !root.stable_binds(&inputs)? {
                            let dir = root.project(&inputs.selection.project_directory)?;
                            observed.storage_breaks = root.changed_mounts(&dir, &inputs);
                            if observed.storage_breaks.is_empty() {
                                return Err(stale());
                            }
                        }
                        // A stale or wrong attachment is evidence even if the
                        // original source reappears before the next scan.
                        for m in observed.instances.values().filter(|m| !m.one_off) {
                            if !installed(m, &inputs, &host) {
                                observed.storage_breaks.insert(m.service.clone());
                            }
                        }
                        Ok((inputs, observed, host))
                    },
                )
                .await?;
            let (inputs, mut after, host) = result;
            match self.image_evidence(&daemon, &inputs, Some(&rendered)).await {
                Ok(mut evidence) => {
                    evidence.storage_breaks.clone_from(&after.storage_breaks);
                    after.images = evidence.images.clone();
                    if after != evidence {
                        invalid.store(true, Ordering::Release);
                    }
                }
                Err(_) => invalid.store(true, Ordering::Release),
            }
            Ok::<_, StackError>((success, (inputs, after), host))
        };
        tokio::pin!(command);
        let (success, (inputs, observed), host) = loop {
            tokio::select! {
                biased;
                item=stream.next(),if !gap=>match item{
                    Some(Ok(e)) if e.resource_type=="container"&&events.len()<4096=>{
                        if matches!(e.action.as_str(),"start"|"create"|"destroy"|"die"|"stop"|"kill"|"restart"|"pause"|"unpause"){
                            if !dispatch.load(Ordering::Acquire) {invalid.store(true,Ordering::Release);}
                            events.push((e.actor.id,e.action));
                        }
                    }
                    _=>{gap=true;invalid.store(true,Ordering::Release);},
                },
                result=&mut command=> match result {
                    Ok(result)=>break result,
                    Err(_) if !dispatch.load(Ordering::Acquire) =>return Ok(HostCompletion::Rejected),
                    Err(error)=>return Err(error),
                },
            }
        };
        let verified = observed.storage_breaks.is_empty()
            && !gap
            && !invalid.load(Ordering::Acquire)
            && settled(
                inputs.model.as_ref().ok_or_else(stale)?,
                inputs.project.as_ref().ok_or_else(stale)?,
                &observed,
                &inputs,
                &host,
                &events,
            );
        Ok(HostCompletion::Finished(HostEffects {
            success,
            verified,
            observed: Box::new(observed),
        }))
    }
}

#[cfg(test)]
mod tests;
