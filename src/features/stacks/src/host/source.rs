use super::HostSpec;
use crate::{CreateStack, StackError};
use citadel_primitives::ActorId;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Copy)]
pub struct SourceCaller {
    pub actor: ActorId,
    pub credential: Uuid,
    pub administrator: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SourceAction {
    Discover,
    Link,
    Review(Uuid),
    Unmanage(Uuid),
}

pub struct Candidate {
    pub directory: String,
    pub files: Vec<String>,
}
pub struct DirectoryPage {
    pub candidates: Vec<Candidate>,
    pub incomplete: bool,
}

/// Only opaque review handles cross the HTTP boundary.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct Capture {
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
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
pub struct BindEvidence {
    pub service: String,
    pub target: String,
    pub source: String,
    pub directory: bool,
    pub read_only: bool,
    pub creation: Option<bool>,
    pub effective: bool,
    pub identities: Vec<String>,
}

pub struct LinkPreview {
    pub id: Uuid,
    pub binds: Vec<BindEvidence>,
}

/// Availability of the two independent Platform actions on this link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostSourceAccess {
    pub review: bool,
    pub manage: bool,
}

pub struct Comparison {
    pub bind_changes: Vec<super::BindChange>,
    pub bind_sources_changed: bool,
    pub binds: Vec<BindEvidence>,
    pub status_changed: bool,
    pub selection: HostSpec,
    pub changed: Vec<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct LinkIdentity {
    pub generation: Uuid,
    pub sequence: i64,
    pub mapping: String,
    pub tree: String,
}

#[derive(PartialEq, Eq)]
pub struct Target {
    pub platform: Uuid,
    pub daemon: String,
    pub policy_revision: i64,
    pub link: Option<LinkIdentity>,
}

pub type SourceResult<'a, T> = BoxFuture<'a, Result<T, StackError>>;

pub trait HostRuntime: Send + Sync {
    fn observe<'a>(
        &'a self,
        target: &'a Target,
        baseline: Capture,
        cancel: CancellationToken,
    ) -> SourceResult<'a, SourceState>;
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
    fn next_observation(&self) -> SourceResult<'_, Option<Observation>>;
    fn finish_observation(&self, check: Observation, state: SourceState) -> SourceResult<'_, bool>;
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
    ) -> SourceResult<'_, Uuid>;
    fn link(
        &self,
        caller: SourceCaller,
        target: Target,
        input: CreateStack,
        source: Capture,
        review: Uuid,
    ) -> SourceResult<'_, Uuid>;
    fn compare(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        source: Capture,
    ) -> SourceResult<'_, Comparison>;
    fn unmanage(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        expected: i64,
        project: String,
    ) -> SourceResult<'_, ()>;
}
