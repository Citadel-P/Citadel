//! Shared PostgreSQL recovery bundle construction and restoration.
mod builder;
mod files;
mod keys;
mod postgres;
mod recovery;
mod versions;

pub use builder::PgDumpSystemBackupBuilder;
pub use keys::RecoveryAssets;
pub use recovery::{CitadelSystemRestoreOptions, restore_citadel_system};
pub(crate) use recovery::{inspect_recovery_bundle, restore_checkpoint_database};
pub(crate) use versions::verify_backup_tools;

#[cfg(test)]
mod parity_tests;
#[cfg(test)]
mod tests;
