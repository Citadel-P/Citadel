//! SOPS is the only optional executable managed on Core.
mod inventory;
pub(crate) use inventory::inventory;
mod installer;
pub(crate) use installer::{Activation, admission, prepare, status};
pub use installer::{SopsExecutable, executable, installed};
#[cfg(target_os = "linux")]
mod files;
