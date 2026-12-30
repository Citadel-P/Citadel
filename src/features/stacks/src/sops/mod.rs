//! A Stack authorizes particular uses of encrypted source files. Only an
//! operation copy may contain decrypted data, never the saved Stack spec.
mod document;
mod plan;
mod selection;

pub use document::encrypted;
pub(crate) use document::validate_upload;
pub(crate) use plan::{Plan, map_files};
pub use selection::{
    OpenedDocuments, SopsConfig, SopsFile, SopsInput, SopsResolver, SopsReview, SopsSource,
};
