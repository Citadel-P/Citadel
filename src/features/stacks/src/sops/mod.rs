//! A Stack authorizes particular uses of encrypted source files. Only an
//! operation copy may contain decrypted data, never the saved Stack spec.
mod plan;
mod selection;

pub use citadel_primitives::sops::encrypted;
pub(crate) use plan::{Plan, map_files};
pub use selection::{SopsConfig, SopsFile, SopsInput, SopsReview};
