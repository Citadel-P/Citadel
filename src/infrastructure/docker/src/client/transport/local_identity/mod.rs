//! A fresh Engine exchange with Linux credentials on the response bytes.
mod connection;
mod effects;
pub(super) type Effects<'a> = Option<(
    &'a citadel_stacks::host::HostModel,
    Option<&'a serde_json::Value>,
)>;
mod inventory;
mod networking;
mod packaged;
mod project;
pub(crate) use packaged::PackagedDaemon;

pub use inventory::LocalDaemon;

#[cfg(test)]
mod tests;
