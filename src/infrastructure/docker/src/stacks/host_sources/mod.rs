mod bindings;
mod binds;
mod capture;
mod compose;
mod control;
mod executor;
mod launch;
pub(crate) mod objects;
pub use launch::{HostCompletion, HostLaunch, RegistryLogin};
mod editor;
pub mod mutation;
pub(super) mod plugin;
mod roots;
pub(super) mod staging;
mod wire;
pub use executor::{HostExecutor, Read, Reply};
pub use wire::{AGENT_READ_VERIFIED, MAX_HOST_PAYLOAD};
#[cfg(test)]
mod tests;
