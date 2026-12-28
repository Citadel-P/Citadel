use super::{Capture, HostInstance};
use crate::StackError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostDecision {
    Admit,
    AdmitRelease(Uuid),
    Decline,
    Automatic,
    Bounded {
        max_replicas: u16,
        private_network: bool,
        literal: Option<[u8; 32]>,
    },
    Deployment,
}
impl HostDecision {
    pub fn purpose(self) -> &'static str {
        match self {
            Self::Admit | Self::AdmitRelease(_) | Self::Decline => "Members",
            Self::Automatic | Self::Bounded { .. } => "Automatic",
            Self::Deployment => "Deployment",
        }
    }
    pub fn administrator(self) -> bool {
        self.automatic() || self == Self::Deployment
    }
    pub fn automatic(self) -> bool {
        matches!(self, Self::Automatic | Self::Bounded { .. })
    }
    pub fn literal(service: &str, key: &str, value: &str) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        for part in [service, key, value] {
            digest.update((part.len() as u64).to_le_bytes());
            digest.update(part.as_bytes());
        }
        digest.finalize().into()
    }
    pub fn bounds(self) -> (u32, bool, Option<[u8; 32]>) {
        match self {
            Self::Bounded {
                max_replicas,
                private_network,
                literal,
            } => (max_replicas as u32, private_network, literal),
            _ => (0, false, None),
        }
    }
}

/// A committed reservation confers no container rights. Core consumes it
/// once, after a fresh read from the same executor.
pub struct MembershipAdmission {
    pub stack: Uuid,
    pub target: super::Target,
    pub review: Option<(super::SourceCaller, HostDecision)>,
    pub expected: [u8; 32],
    pub remember_network: bool,
}

#[derive(Default)]
pub struct ObservationResult {
    pub changed: bool,
    pub admission: Option<(MembershipAdmission, Capture)>,
}

pub struct DecisionReview {
    pub admission: Option<(MembershipAdmission, Capture)>,
    pub effects: Vec<String>,
    pub binds: Vec<super::BindEvidence>,
    pub expires_at: Option<i64>,
    pub review: Option<Uuid>,
    pub members: Vec<String>,
    pub services: Vec<String>,
}
impl super::HostService {
    pub fn reviewable_pull(&self) -> bool {
        match self.pull_policy.as_str() {
            "never" => true,
            "always" => super::pinned(&self.image),
            "missing" | "if_not_present" => {
                super::pinned(&self.image)
                    || self
                        .image
                        .rsplit('/')
                        .next()
                        .and_then(|s| s.rsplit_once(':'))
                        .is_some_and(|(_, tag)| !tag.is_empty() && tag != "latest")
            }
            _ => false,
        }
    }
}
impl super::HostProject {
    /// Compare the installed, normalized contract, including command, private
    /// environment, host options and attachments. Never return the raw values.
    pub fn differences_from(&self, release: &Self) -> Vec<String> {
        let mut differences = Vec::new();
        if self.name != release.name
            || self.continuity != release.continuity
            || self.volume_identity != release.volume_identity
        {
            differences
                .push("Network or storage identity differs from the confirmed release.".into());
        }
        let slot = |a: &HostInstance, b: &HostInstance| {
            !a.one_off && !b.one_off && a.service == b.service && a.replica == b.replica
        };
        for live in self.instances.values().filter(|m| !m.one_off) {
            let mismatch = match release.instances.values().find(|prior| slot(live, prior)) {
                None => "replica count differs",
                Some(prior) if prior.image_id != live.image_id || prior.image != live.image => {
                    "running image differs"
                }
                Some(prior)
                    if prior.mounts != live.mounts
                        || prior.volumes != live.volumes
                        || prior.bind_create != live.bind_create =>
                {
                    "storage differs"
                }
                Some(prior)
                    if prior.contract != live.contract || prior.config_hash != live.config_hash =>
                {
                    "command, environment, network or container settings differ"
                }
                Some(_) => continue,
            };
            differences.push(format!(
                "{} #{} · {mismatch} from the confirmed release",
                live.service, live.replica
            ));
        }
        if release
            .instances
            .values()
            .filter(|m| !m.one_off)
            .any(|prior| !self.instances.values().any(|m| slot(m, prior)))
        {
            differences.push("A replica from the confirmed release is missing.".into());
        }
        differences
    }
}

impl Capture {
    pub fn permits_replacement(&self, next: &Self, instance: &HostInstance) -> bool {
        self.permits_member(next, instance, HostDecision::Automatic, false)
    }

    /// The only permitted differences from the sealed baseline are those
    /// in this grant. Engine evidence is verified independently at the
    /// executor against a fresh private render of the approved input graph.
    pub fn permits_member(
        &self,
        next: &Self,
        instance: &HostInstance,
        action: HostDecision,
        after_empty: bool,
    ) -> bool {
        let (Some(model), Some(live), Some(approved), Some(observed)) =
            (&self.model, &next.model, &self.project, &next.project)
        else {
            return false;
        };
        let Some(service) = live.services.get(&instance.service) else {
            return false;
        };
        let (max, network, literal) = action.bounds();
        let same_network = approved.continuity == observed.continuity;
        let new_default = network
            && after_empty
            && !model.volumes.is_empty()
            && model.networks.len() == 1
            && model
                .networks
                .values()
                .all(|n| n.key == "default" && !n.attachable && !n.ipv6 && !n.internal)
            && approved.volume_identity.is_some()
            && approved.volume_identity == observed.volume_identity;
        let upper = if max == 0 { service.replicas } else { max };
        if !action.automatic()
            || self.tree != next.tree
            || self.mapping != next.mapping
            || self.selection != next.selection
            || self.binds != next.binds
            || !model.within_limits(live, literal)
            || approved.name != observed.name
            || approved.images != observed.images
            || approved
                .images
                .get(&instance.service)
                .is_none_or(|(id, _)| id != &instance.image_id)
            || !(same_network || new_default)
            || instance.one_off
            || instance.replica <= 0
            || instance.replica as u32 > upper
            || service.config_hash != instance.config_hash
            || instance.image != service.image
        {
            tracing::debug!(
                same_network,
                same_model = model == live,
                same_images = approved.images == observed.images,
                same_storage = self.binds == next.binds,
                same_hash = service.config_hash == instance.config_hash,
                "Host candidate outside approved scope"
            );
            return false;
        }
        let matches = approved.instances.values().any(|original| {
            !original.one_off
                && original.service == instance.service
                && original.image_id == instance.image_id
                && original.mounts == instance.mounts
                && original.bind_create == instance.bind_create
                && original.volumes == instance.volumes
                && ((same_network
                    && original.replica == instance.replica
                    && original.contract == instance.contract)
                    || (original.automatic_contract.is_some()
                        && original.automatic_contract == instance.automatic_contract))
        });
        if !matches {
            tracing::debug!("Host candidate does not match the approved container settings");
        }
        matches
    }

    pub fn verify_scope(&self, action: HostDecision) -> Result<(), StackError> {
        let project = self
            .project
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        let model = self
            .model
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        if project.name != self.selection.project_name() {
            return Err(StackError::ProjectIdentityChanged);
        }
        if action.administrator()
            && model
                .services
                .values()
                .any(|service| service.anonymous_storage)
        {
            return Err(StackError::Conflict(
                "Replace anonymous mounts with reviewed named volumes before approval.".into(),
            ));
        }
        if action == HostDecision::Deployment && !model.services.values().any(|s| s.replicas > 0) {
            return Err(StackError::Conflict("A Host deployment needs at least one active replica. Review the selected profiles and scale.".into()));
        }
        if action == HostDecision::Deployment
            && model
                .services
                .values()
                .any(|service| !service.reviewable_pull())
        {
            return Err(StackError::Conflict(
                "Preload the image. For pulls use a pinned repository digest, or select pull_policy: never."
                    .into(),
            ));
        }
        if action.administrator()
            && (model.services.len() != project.images.len()
                || model
                    .services
                    .keys()
                    .any(|name| !project.images.contains_key(name)))
        {
            return Err(StackError::Conflict(
                "Verify the exact image and its defaults for each service before approval.".into(),
            ));
        }
        if action != HostDecision::Deployment || !project.instances.is_empty() {
            self.import_candidates()?;
        }
        if matches!(action, HostDecision::AdmitRelease(_))
            && project.instances.values().any(|m| {
                m.one_off
                    || project
                        .images
                        .get(&m.service)
                        .is_none_or(|(id, _)| id != &m.image_id)
                    || !model.services.get(&m.service).is_some_and(|s| {
                        s.image == m.image && m.replica > 0 && m.replica as u32 <= s.replicas
                    })
            })
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        let (max, network, literal) = action.bounds();
        if action.automatic()
            && (max > 128
                || (max != 0
                    && (model.services.len() * max as usize > 512
                        || model.services.values().any(|s| s.replicas > max)))
                || (network
                    && (model.volumes.is_empty()
                        || model.networks.len() != 1
                        || model
                            .networks
                            .values()
                            .any(|n| n.key != "default" || n.attachable || n.ipv6 || n.internal)))
                || (literal.is_some()
                    && (model.requires_bindings
                        || !model.consumers.is_empty()
                        || model.scope == [0; 32])))
        {
            return Err(StackError::Conflict("Use explicit replica limits, a private default network with a named volume, and literal environment settings without bindings.".into()));
        }
        if action.automatic()
            && (project
                .instances
                .values()
                .any(|m| !self.permits_replacement(self, m))
                || model.services.iter().any(|(s, d)| {
                    project
                        .instances
                        .values()
                        .filter(|m| &m.service == s)
                        .count()
                        > d.replicas as usize
                        || d.replicas == 0
                        || !project.instances.values().any(|item| &item.service == s)
                }))
        {
            return Err(StackError::Conflict("Automatic requires an approved baseline matching every active service, slot, image and mount.".into()));
        }
        Ok(())
    }
}

impl super::HostModel {
    fn within_limits(&self, live: &Self, literal: Option<[u8; 32]>) -> bool {
        if self == live {
            return true;
        }
        let Some(literal) = literal else {
            return false;
        };
        if self.scope == [0; 32]
            || self.scope != live.scope
            || self.executable != live.executable
            || self.version != live.version
            || self.requires_bindings
            || live.requires_bindings
            || !self.consumers.is_empty()
            || !live.consumers.is_empty()
            || self.excluded_bindings != live.excluded_bindings
            || self.services.keys().ne(live.services.keys())
        {
            return false;
        }
        let mut used = false;
        for (service, original) in &self.services {
            let current = &live.services[service];
            if original.environment.keys().ne(current.environment.keys()) {
                return false;
            }
            for (key, value) in &current.environment {
                if &original.environment[key] != value {
                    if used || *value != literal {
                        return false;
                    }
                    used = true;
                }
            }
        }
        used
    }
}
