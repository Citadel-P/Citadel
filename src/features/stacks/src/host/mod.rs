//! Source selection, membership and project deployment are separate authorities.
mod adoption;
mod comparison;
mod control;
pub use control::*;
mod deployment;
mod editor;
pub use deployment::*;
pub use editor::*;
pub mod ownership;
mod policy;
pub use policy::{DecisionReview, HostDecision, MembershipAdmission, ObservationResult};
mod project_file;
pub use project_file::{FilePreview, PreviewFile, ProjectFile, ProjectGrant, ProjectInput};
mod selection;
mod source;

pub use comparison::{BindChange, BindChangeKind};
pub use selection::{
    HostDirectory, HostEnvMode, HostImages, HostPrebuilt, HostRoot, HostSpec, pinned,
    valid_project_directory, valid_root_id, valid_selector,
};
pub use source::{
    BindEvidence, Candidate, Capture, Comparison, DirectoryPage, HostDecisions, HostInstance,
    HostModel, HostProject, HostRepository, HostRuntime, HostService, HostSourceAccess, Input,
    LinkIdentity, LinkPreview, NetworkDefinition, Observation, PrivateInputs, ProjectInspection,
    SelectionReview, SourceAction, SourceCaller, SourceResult, SourceSession, SourceState, Target,
};
