use super::HostSpec;
use crate::{CreateStack, StackError};
use citadel_primitives::ActorId;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Copy)]
pub struct SourceSession {
    pub id: Uuid,
    pub expires: i64,
}

#[derive(Clone, Copy)]
pub struct SourceCaller {
    pub session: SourceSession,
    pub actor: ActorId,
    pub credential: Uuid,
    pub administrator: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SourceAction {
    Discover,
    Link,
    Project(Uuid),
    Review(Uuid),
    Change(Uuid),
    Reveal(Uuid),
    Save(Uuid),
    Deploy(Uuid, bool),
    Revoke(Uuid),
    History(Uuid),
    Control(Uuid),
    Unmanage(Uuid),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub directory: String,
    pub files: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryPage {
    pub candidates: Vec<Candidate>,
    pub incomplete: bool,
}

/// Only structural metadata and a private comparison fingerprint survive the
/// offline render. The plaintext model exists solely inside the executor.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct HostModel {
    /// Engine resource names are resolved by the pinned plugin.
    #[serde(default)]
    pub networks: std::collections::BTreeMap<String, NetworkDefinition>,
    #[serde(default)]
    pub volumes: std::collections::BTreeMap<String, String>,
    /// Case-folded names that also influence unapproved or ambiguous inputs.
    /// A matching binding must be refused even if Compose provides a fallback.
    #[serde(default)]
    pub excluded_bindings: Vec<String>,
    #[serde(default)]
    pub consumers: std::collections::BTreeMap<String, Vec<(String, String)>>,
    #[serde(default)]
    pub scope: [u8; 32],
    #[serde(default)]
    pub requires_bindings: bool,
    /// Names unresolved after Compose applies ordered project env and defaults.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_bindings: Vec<String>,
    pub version: String,
    pub executable: String,
    pub digest: [u8; 32],
    pub services: std::collections::BTreeMap<String, HostService>,
    pub cli: String,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkDefinition {
    pub key: String,
    pub internal: bool,
    pub attachable: bool,
    pub ipv6: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct HostService {
    /// Private projection of security-related service settings for masked comparisons.
    #[serde(default)]
    pub privileges: Option<[u8; 32]>,
    #[serde(default)]
    pub environment: std::collections::BTreeMap<String, [u8; 32]>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub pull_policy: String,
    #[serde(default)]
    pub anonymous_storage: bool,
    pub image: String,
    pub replicas: u32,
    pub config_hash: String,
}

/// Private evidence from a complete, bracketed Engine inspection. Never
/// expose this record through the Stack resource or an Activity.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HostProject {
    /// Kernel boot of the verified executor, never supplied by an HTTP client.
    #[serde(default)]
    pub boot: Uuid,
    /// Live observations can carry unresolved storage breaks.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub storage_breaks: std::collections::BTreeSet<String>,
    /// Service to verified image ID and digest of platform and image defaults.
    #[serde(default)]
    pub images: std::collections::BTreeMap<String, (String, [u8; 32])>,
    pub name: String,
    pub resources: [u8; 32],
    pub continuity: [u8; 32],
    #[serde(default)]
    pub volume_identity: Option<[u8; 32]>,
    pub instances: std::collections::BTreeMap<String, HostInstance>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HostInstance {
    pub service: String,
    pub replica: i32,
    pub one_off: bool,
    pub image: String,
    pub image_id: String,
    pub started_at: String,
    pub state: String,
    pub config_hash: String,
    pub security: [u8; 32],
    pub contract: [u8; 32],
    #[serde(default)]
    pub automatic_contract: Option<[u8; 32]>,
    #[serde(default)]
    pub bind_create: std::collections::BTreeMap<String, bool>,
    #[serde(default)]
    pub volumes: std::collections::BTreeMap<String, String>,
    pub mounts: std::collections::BTreeMap<String, (String, bool)>,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PrivateInputs(std::collections::BTreeSet<String>);
impl PrivateInputs {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn key(kind: &str, value: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(kind.as_bytes());
        hash.update(value.as_bytes());
        use std::fmt::Write;
        let mut key = String::with_capacity(64);
        for byte in hash.finalize() {
            write!(&mut key, "{byte:02x}").expect("write to string");
        }
        key
    }

    pub fn allows_document(&self, path: &str, identity: &str) -> bool {
        !self.0.contains(&Self::key("path:", path))
            && !self.0.contains(&Self::key("object:", identity))
    }

    pub fn remember(&mut self, inputs: &[Input], binds: &[BindEvidence]) -> Result<(), StackError> {
        for input in inputs.iter().filter(|input| input.role != "compose") {
            self.0.insert(Self::key("path:", &input.path));
            if let Some((device, rest)) = input.identity.split_once(':') {
                let inode = rest.split(':').next().unwrap_or_default();
                self.0
                    .insert(Self::key("object:", &format!("{device}:{inode}")));
            }
        }
        for bind in binds {
            self.0.insert(Self::key("path:", &bind.source));
            if let Some(id) = bind.identities.last() {
                self.0.insert(Self::key("object:", id));
            }
        }
        if self.0.len() > 8192 {
            return Err(StackError::Conflict("Too many retained private input identities. Review the link before selecting more files.".into()));
        }
        Ok(())
    }
}

/// Only opaque review handles cross the HTTP boundary.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct Capture {
    /// Carried only in the protected snapshot. A private dependency cannot
    /// become editor content through a later rename or selection change.
    #[serde(default, skip_serializing_if = "PrivateInputs::is_empty")]
    pub private_inputs: PrivateInputs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<HostProject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<HostModel>,
    pub binds: Vec<BindEvidence>,
    /// Only returned by a manual reader that verified the entire original
    /// root policy. Never restore this proof from persisted input.
    #[serde(skip)]
    pub verified_project_mapping: Option<String>,
    pub tree: String,
    pub mapping: String,
    pub selection: HostSpec,
    pub inputs: Vec<Input>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct Input {
    pub optional: bool,
    pub role: String,
    pub path: String,
    pub identity: String,
    pub contents: Option<String>,
}

impl Drop for Input {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        if let Some(text) = &mut self.contents {
            text.zeroize();
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SourceState {
    Unchanged,
    Changed,
    Missing,
    Invalid,
    AccessDenied,
    Unavailable,
}

impl SourceState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unchanged => "Unchanged",
            Self::Changed => "Changed",
            Self::Missing => "Missing",
            Self::Invalid => "Invalid",
            Self::AccessDenied => "AccessDenied",
            Self::Unavailable => "Unavailable",
        }
    }
}

pub struct Observation {
    pub stack: Uuid,
    pub target: Target,
    pub baseline: Option<Capture>,
    /// The approved graph can diverge from the release. Preserve the reference
    /// on Core only, so historical files cannot grant a worker new reads.
    pub comparison: Option<Capture>,
    pub reconcile: bool,
    pub scanned: Option<Capture>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
pub struct BindEvidence {
    /// Compose section and source key for read-only file-backed objects.
    /// Their bytes never enter the source capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<(String, String)>,
    pub service: String,
    pub target: String,
    pub source: String,
    pub directory: bool,
    pub read_only: bool,
    pub creation: Option<bool>,
    pub effective: bool,
    pub identities: Vec<String>,
}

impl BindEvidence {
    /// Compose 5.6.1 preserves an absent long-form bind block in the model
    /// but sends a legacy HostConfig.Binds entry to Docker. Only an explicit
    /// false disables source creation. Keep the original option for rendering.
    pub fn creates_host_path(&self) -> bool {
        self.creation.unwrap_or(true)
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct HostDecisions {
    pub last_verified: Option<i64>,
    pub reason: Option<String>,
    pub pending_count: i64,
    pub automatic: Option<Uuid>,
    pub deployment: Option<Uuid>,
}

pub struct SelectionReview {
    pub review: Option<Uuid>,
    pub changed: Vec<String>,
    pub binds: Vec<BindEvidence>,
    pub selection_changed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectInspection {
    Review,
    VerifyEffects,
    RevalidateMapping,
}

impl ProjectInspection {
    pub fn import(automatic: bool) -> Self {
        if automatic {
            Self::VerifyEffects
        } else {
            Self::Review
        }
    }
}

pub struct LinkPreview {
    pub suggested_name: Option<String>,
    pub id: Uuid,
    pub binds: Vec<BindEvidence>,
    pub files: Vec<super::ProjectFile>,
}

/// Availability of the two independent Platform actions on this link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostSourceAccess {
    pub review: bool,
    pub manage: bool,
    pub has_history: bool,
    pub deployment_enabled: bool,
}

pub struct Comparison {
    pub inputs: Vec<super::ProjectFile>,
    pub summary: Vec<String>,
    pub files: Vec<Uuid>,
    pub bind_changes: Vec<super::BindChange>,
    pub bind_sources_changed: bool,
    pub binds: Vec<BindEvidence>,
    pub status_changed: bool,
    pub selection_changed: bool,
    pub requires_review: bool,
    pub cli: Option<String>,
    pub compose_version: Option<String>,
    pub automatic: bool,
    pub deployment: bool,
    pub selection: HostSpec,
    pub changed: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkIdentity {
    pub private_inputs: PrivateInputs,
    pub generation: Uuid,
    pub sequence: i64,
    pub mapping: String,
    pub tree: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub directories: Vec<super::HostDirectory>,
    pub platform: Uuid,
    pub daemon: String,
    pub policy_revision: i64,
    pub link: Option<LinkIdentity>,
}

impl Target {
    pub(crate) fn can_refresh_comparison(&self, next: &Self) -> bool {
        matches!((&self.link,&next.link), (Some(a),Some(b))
            if self.directories == next.directories && self.platform == next.platform && self.daemon == next.daemon
            && self.policy_revision == next.policy_revision && a.generation == b.generation
            && a.mapping == b.mapping && a.tree == b.tree && b.sequence > a.sequence)
    }
}

pub type SourceResult<'a, T> = BoxFuture<'a, Result<T, StackError>>;

pub trait HostRuntime: Send + Sync {
    fn read_input<'a>(
        &'a self,
        _target: &'a Target,
        _selection: &'a HostSpec,
        _input: &'a super::ProjectInput,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, Input> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn inventory<'a>(
        &'a self,
        _target: &'a Target,
        _selection: &'a HostSpec,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, HostProject> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn admit_deployment<'a>(
        &'a self,
        _claim: &'a super::DeploymentClaim,
        _cancel: &'a CancellationToken,
    ) -> SourceResult<'a, ()> {
        Box::pin(async { Err(StackError::Forbidden) })
    }

    fn prepare_control<'a>(
        &'a self,
        _claim: &'a super::ControlClaim,
        _cancel: &'a CancellationToken,
    ) -> SourceResult<'a, crate::PreparedStackState> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn control<'a>(
        &'a self,
        _target: &'a Target,
        _permit: super::ControlPermit,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, bool> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn check_receipts<'a>(
        &'a self,
        _target: &'a Target,
        _receipts: Vec<super::DisplacedReceipt>,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, Option<Uuid>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn frozen<'a>(
        &'a self,
        _target: &'a Target,
        _snapshot: Capture,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn launch<'a>(
        &'a self,
        _claim: &'a super::DeploymentClaim,
        _permit: super::DeployPermit,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, super::DeploymentResult> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn recover_save<'a>(
        &'a self,
        _target: &'a Target,
        _request: super::RecoveryRequest,
        _cancel: tokio_util::sync::CancellationToken,
    ) -> SourceResult<'a, super::RecoveryObservation> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn edit<'a>(
        &'a self,
        _target: &'a Target,
        _request: super::EditRequest,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, super::EditedFile> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn save<'a>(
        &'a self,
        _claim: &'a super::SaveClaim,
        _permit: super::SavePermit,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, super::SaveStatus> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn scan<'a>(
        &'a self,
        _target: &'a Target,
        _baseline: Capture,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, (SourceState, Option<Capture>)> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn inspect_project<'a>(
        &'a self,
        _target: &'a Target,
        _selection: &'a HostSpec,
        _inspection: ProjectInspection,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn observe<'a>(
        &'a self,
        target: &'a Target,
        baseline: Capture,
        cancel: CancellationToken,
    ) -> SourceResult<'a, SourceState>;
    fn preview_file<'a>(
        &'a self,
        _target: &'a Target,
        _request: super::PreviewFile,
        _cancel: CancellationToken,
    ) -> SourceResult<'a, super::FilePreview> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn root_details<'a>(
        &'a self,
        target: &'a Target,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Vec<super::HostRoot>> {
        Box::pin(async move {
            Ok(self
                .roots(target, cancel)
                .await?
                .into_iter()
                .map(|id| super::HostRoot {
                    id,
                    can_render: false,
                    writable: false,
                })
                .collect())
        })
    }
    fn roots<'a>(
        &'a self,
        target: &'a Target,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Vec<String>>;
    fn discover<'a>(
        &'a self,
        target: &'a Target,
        root: &'a str,
        cancel: CancellationToken,
    ) -> SourceResult<'a, DirectoryPage>;
    fn capture<'a>(
        &'a self,
        target: &'a Target,
        selection: &'a HostSpec,
        require_empty: bool,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Capture>;
}

pub trait HostRepository: Send + Sync {
    fn editor_inputs(
        &self,
        _caller: SourceCaller,
        _stack: Uuid,
        _target: Target,
        _viewed: Option<super::ProjectInput>,
    ) -> SourceResult<'_, Vec<super::ProjectFile>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn stage_project(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _directory: super::HostDirectory,
    ) -> SourceResult<'_, ()> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn claim_control(
        &self,
        _caller: SourceCaller,
        _stack: Uuid,
        _target: Target,
        _action: crate::StackAction,
        _boot: Uuid,
    ) -> SourceResult<'_, super::ControlClaim> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn permit_control<'a>(
        &'a self,
        _claim: &'a super::ControlClaim,
        _index: usize,
    ) -> SourceResult<'a, super::ControlPermit> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn finish_control<'a>(
        &'a self,
        _claim: &'a super::ControlClaim,
        _completed: usize,
        _uncertain: bool,
    ) -> SourceResult<'a, ()> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    /// Read the authorized document set and any recoverable save together.
    /// A restored link can expose a recovery handle without an editable selection.
    fn editor_selection(
        &self,
        _caller: SourceCaller,
        _stack: Uuid,
        _target: Target,
    ) -> SourceResult<'_, (Option<HostSpec>, Option<Uuid>)> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn receipts(&self, _generation: Uuid) -> SourceResult<'_, Vec<super::DisplacedReceipt>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn changed_receipt(&self, _generation: Uuid, _claim: Uuid) -> SourceResult<'_, ()> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn recover_attempt(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _stack: Uuid,
        _attempt: Uuid,
        _project: HostProject,
        _review: Option<Uuid>,
    ) -> SourceResult<'_, Option<Uuid>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn attempts(
        &self,
        caller: SourceCaller,
        stack: Uuid,
    ) -> SourceResult<'_, Vec<super::HostAttempt>>;
    fn approved_snapshot(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        release: Uuid,
    ) -> SourceResult<'_, Capture>;
    fn deployment_status(
        &self,
        _caller: SourceCaller,
        _request: super::DeployRequest,
    ) -> SourceResult<'_, Option<super::DeployReview>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn snapshot(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _stack: Uuid,
        _release: Uuid,
    ) -> SourceResult<'_, Capture> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn deploy(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _request: super::DeployRequest,
        _source: Capture,
    ) -> SourceResult<'_, super::Deployment> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    /// Authorize a provider read after executor admission. This does not
    /// issue a permit or move the dispatch fence.
    fn check_deployment_claim<'a>(
        &'a self,
        claim: &'a super::DeploymentClaim,
    ) -> SourceResult<'a, ()>;
    fn deploy_permit<'a>(
        &'a self,
        _claim: &'a super::DeploymentClaim,
    ) -> SourceResult<'a, super::DeployPermit> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn settle_deployment<'a>(
        &'a self,
        _claim: &'a super::DeploymentClaim,
        _result: super::DeploymentResult,
    ) -> SourceResult<'a, super::DeployReview> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn recovery_request(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _stack: Uuid,
        _operation: Uuid,
    ) -> SourceResult<'_, super::RecoveryRequest> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn resolve_save(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _stack: Uuid,
        _operation: Uuid,
        _review: Option<Uuid>,
        _observation: super::RecoveryObservation,
    ) -> SourceResult<'_, super::SaveReview> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn open_file(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _stack: Uuid,
        _file: Uuid,
        _original: super::HostFile,
    ) -> SourceResult<'_, super::FileView> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn save_status<'a>(
        &'a self,
        _caller: SourceCaller,
        _stack: Uuid,
        _op: Uuid,
        _payload: Option<&'a super::SaveFile>,
    ) -> SourceResult<'a, Option<super::SaveReview>> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn save_file(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _stack: Uuid,
        _payload: super::SaveFile,
        _edit: super::EditedFile,
    ) -> SourceResult<'_, super::SaveResult> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn save_permit<'a>(
        &'a self,
        _claim: &'a super::SaveClaim,
    ) -> SourceResult<'a, super::SavePermit> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn settle_save<'a>(
        &'a self,
        _claim: &'a super::SaveClaim,
        _status: super::SaveStatus,
    ) -> SourceResult<'a, ()> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn policy(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _stack: Uuid,
        _source: Capture,
        _action: super::HostDecision,
        _review: Option<Uuid>,
    ) -> SourceResult<'_, super::DecisionReview> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn activate_import(
        &self,
        _caller: SourceCaller,
        _target: Target,
        _stack: Uuid,
        _source: Capture,
    ) -> SourceResult<'_, ()> {
        Box::pin(async { Err(StackError::Forbidden) })
    }
    fn next_observation(&self) -> SourceResult<'_, Option<Observation>>;
    fn activate_members(
        &self,
        admission: super::MembershipAdmission,
        fresh: Capture,
    ) -> SourceResult<'_, ()>;
    fn finish_observation(
        &self,
        check: Observation,
        state: SourceState,
    ) -> SourceResult<'_, super::ObservationResult>;
    fn authorize_source(
        &self,
        caller: SourceCaller,
        platform: Uuid,
        action: SourceAction,
    ) -> SourceResult<'_, Target>;
    fn preview_link(
        &self,
        caller: SourceCaller,
        target: Target,
        source: Capture,
        automatic: bool,
    ) -> SourceResult<'_, Uuid>;
    fn link(
        &self,
        caller: SourceCaller,
        target: Target,
        input: CreateStack,
        source: Capture,
        automatic: bool,
        review: Uuid,
    ) -> SourceResult<'_, Uuid>;
    fn compare(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        source: Capture,
    ) -> SourceResult<'_, Comparison>;
    fn decisions(&self, caller: SourceCaller, stack: Uuid) -> SourceResult<'_, HostDecisions>;
    fn revoke(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        decision: Uuid,
        kind: super::HostDecision,
    ) -> SourceResult<'_, ()>;
    fn change_selection(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        source: Capture,
        review: Option<Uuid>,
    ) -> SourceResult<'_, SelectionReview>;
    fn unmanage(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        expected: i64,
        project: String,
    ) -> SourceResult<'_, ()>;
}

#[cfg(test)]
mod comparison_fence_tests {
    use super::*;
    #[test]
    fn only_a_newer_revision_of_the_same_link_permits_a_new_comparison() {
        let target = Target {
            directories: vec![],
            platform: Uuid::now_v7(),
            daemon: "local".into(),
            policy_revision: 2,
            link: Some(LinkIdentity {
                private_inputs: Default::default(),
                generation: Uuid::now_v7(),
                sequence: 3,
                mapping: "apps".into(),
                tree: "camera".into(),
            }),
        };
        assert!(!target.can_refresh_comparison(&target));
        let mut next = target.clone();
        next.link.as_mut().unwrap().sequence += 1;
        assert!(target.can_refresh_comparison(&next));
        assert!(!next.can_refresh_comparison(&target));
        for change in 0..7 {
            let mut other = next.clone();
            match change {
                0 => other.link = None,
                1 => other.link.as_mut().unwrap().tree.push('x'),
                2 => other.link.as_mut().unwrap().mapping.push('x'),
                3 => other.link.as_mut().unwrap().generation = Uuid::now_v7(),
                4 => other.policy_revision += 1,
                5 => other.platform = Uuid::now_v7(),
                _ => other.daemon.push('x'),
            }
            assert!(!target.can_refresh_comparison(&other));
        }
    }
}
