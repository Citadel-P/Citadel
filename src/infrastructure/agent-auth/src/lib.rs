#![forbid(unsafe_code)]
//! The single Agent authentication format shared by Core and Agent.

mod signatures;
mod transcripts;

pub use signatures::{PUBLIC_KEY_LEN, SIGNATURE_LEN, SigningKey, VerifyingKey};
pub use transcripts::{acceptance, direct_request, direct_session, edge_challenge};
