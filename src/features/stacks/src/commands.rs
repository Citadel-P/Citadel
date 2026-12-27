use serde_json::Value;

use crate::*;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackCaller {
    Principal(citadel_primitives::ActorId),
    /// A human principal with licensed access to delegated Platform security.
    /// The repository checks the grant on the source Platform inside the move.
    SecurityDelegate(citadel_primitives::ActorId),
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
            | Self::Action { actor, .. } => actor,
        }
    }
    pub fn authorize_commands(self, spec: &StackSpec) -> Result<(), StackError> {
        if spec.has_host_commands() && !matches!(self, Self::InteractiveAdministrator(_)) {
            return Err(StackError::Forbidden);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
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

impl CreateStack {
    pub(crate) fn normalize(&mut self) -> Result<(), StackError> {
        normalize_name(&mut self.name)?;
        normalize_description(&mut self.description)?;
        if self.platform_id.is_nil() {
            return Err(validation("A Platform must be selected."));
        }
        self.tag_ids = normalize_tags(&self.tag_ids);
        if self.tag_ids.len() > 100 {
            return Err(validation("A Stack cannot contain more than 100 Tags."));
        }
        self.spec.require_source(self.stack_source)?;
        if self.spec.common().file_set_id.is_some()
            || (self.duplicate_source.is_some() && self.spec.common().files.is_some())
        {
            return Err(validation(
                "Saved file sets cannot be copied between Stacks.",
            ));
        }
        if self.stack_source == StackSource::Host {
            if self.duplicate_source.is_some() || self.drift_policy.is_some() {
                return Err(validation(
                    "Host links cannot copy resources or enable automation.",
                ));
            }
            self.drift_policy = Some(StackDriftPolicy::disabled());
        } else {
            self.drift_policy = Some(self.drift_policy.take().unwrap_or_default().normalized());
        }
        Ok(())
    }

    pub(crate) fn reviewed_selection(&mut self) -> Result<&host::HostSpec, StackError> {
        self.normalize()?;
        let StackSpec::Host(selection) = &self.spec else {
            return Err(validation("A Host selection is required."));
        };
        selection.validate()?;
        Ok(selection)
    }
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
    pub git_inputs: Option<crate::GitCheckInputs>,
    pub image_observation: Option<StackRegistryObservation>,
    pub source_commit: Option<String>,
    pub caller: Option<StackCaller>,
    pub expected_version: Option<i64>,
    pub service_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportComposeProject {
    pub stack: CreateStack,
    pub project_name: String,
    pub import_kind: StackImportKind,
    pub preview_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateStackSource {
    pub id: Uuid,
    pub name: String,
}
