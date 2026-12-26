//! Source selection, membership and project deployment are separate authorities.
mod comparison;
pub mod ownership;
mod selection;
mod source;

pub use comparison::{BindChange, BindChangeKind};
pub use selection::{HostEnvMode, HostSpec, valid_root_id, valid_selector};
pub use source::{
    BindEvidence, Candidate, Capture, Comparison, DirectoryPage, HostRepository, HostRuntime,
    HostSourceAccess, Input, LinkIdentity, LinkPreview, Observation, SourceAction, SourceCaller,
    SourceResult, SourceState, Target,
};
