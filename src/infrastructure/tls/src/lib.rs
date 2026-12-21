#![forbid(unsafe_code)]
//! Process-wide Rustls policy shared by Core and Agent.

mod provider;

pub use provider::{ensure_provider, install_provider};
