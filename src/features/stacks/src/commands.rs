use std::collections::BTreeMap;

use serde_json::Value;

use crate::*;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackCaller {
    Principal(citadel_primitives::ActorId),
    /// A human principal with licensed access to delegated Platform security.
    /// The repository checks the grant on the source Platform inside the move.
    SecurityDelegate(citadel_primitives::ActorId),
    Workflow {
        actor: citadel_primitives::ActorId,
        run: Uuid,
    },
    Action {
        actor: citadel_primitives::ActorId,
        run: Uuid,
    },
    InteractiveAdministrator(citadel_primitives::ActorId),
}
impl From<citadel_primitives::ActorId> for StackCaller {
    fn from(actor: citadel_primitives::ActorId) -> Self {
        Self::Principal(actor)
    }
}
impl StackCaller {
    pub fn actor(self) -> citadel_primitives::ActorId {
        match self {
            Self::Principal(actor)
            | Self::InteractiveAdministrator(actor)
            | Self::SecurityDelegate(actor)
            | Self::Workflow { actor, .. }
            | Self::Action { actor, .. } => actor,
        }
    }
    pub(crate) fn authorize_new_source(self, spec: &StackSpec) -> Result<(), StackError> {
        if spec.common().sops.is_some() && matches!(self, Self::Action { .. }) {
            return Err(StackError::Forbidden);
        }
        self.authorize_commands(spec)
    }
    pub fn authorize_commands(self, spec: &StackSpec) -> Result<(), StackError> {
        if spec.has_host_commands() && !matches!(self, Self::InteractiveAdministrator(_)) {
            return Err(StackError::Forbidden);
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct CreateStack {
    pub name: String,
    pub platform_id: Uuid,
    pub description: Option<String>,
    pub stack_source: StackSource,
    pub spec: StackSpec,
    pub drift_policy: Option<StackDriftPolicy>,
    pub tag_ids: Vec<Uuid>,
    pub duplicate_source: Option<DuplicateStackSource>,
}

#[derive(Debug, Clone)]
pub struct UpdateStack {
    pub name: Option<String>,
    pub platform_id: Option<Uuid>,
    pub description: Option<Option<String>>,
    pub stack_source: Option<StackSource>,
    pub spec: Option<Value>,
    pub drift_policy: Option<StackDriftPolicy>,
    pub row_version: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct RenameStack {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Copy)]
pub struct ApplyStack {
    pub id: Uuid,
    pub recreate: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
pub struct RollbackStack {
    pub stack_id: Uuid,
    pub release_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StackApplyOptions {
    pub host_revision: Option<String>,
    pub git_inputs: Option<crate::GitCheckInputs>,
    pub image_observation: Option<StackRegistryObservation>,
    pub source_commit: Option<String>,
    pub caller: Option<StackCaller>,
    pub expected_version: Option<i64>,
    pub service_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportComposeProject {
    pub name: String,
    pub platform_id: Uuid,
    pub project_name: String,
    pub description: Option<String>,
    pub spec: StackSpec,
    pub tag_ids: Vec<Uuid>,
    pub import_kind: StackImportKind,
    pub preview_fingerprint: String,
    pub detected_secret_values: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct DuplicateStackSource {
    pub id: Uuid,
    pub name: String,
}
