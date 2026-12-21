#![forbid(unsafe_code)]
//! The single Agent authentication format shared by Core and Agent.

mod signatures;
mod transcripts;

pub use signatures::{SIGNATURE_LEN, SigningKey, VerifyingKey};
pub use transcripts::{direct_request, direct_session, edge_challenge};
