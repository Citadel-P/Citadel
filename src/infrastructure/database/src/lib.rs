#![forbid(unsafe_code)]

mod catalog;
mod connection;
mod runner;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod version;
pub use catalog::AppliedMigration;
pub use connection::{PostgresTls, connection_options};
pub use version::{admit_database, admit_database_at_startup, server_version};

pub use runner::{MigrationError, MigrationOutcome, MigrationRunner, expected_checksums};

pub const SCHEMA_SQL: &str = include_str!("schema/schema.sql");
pub const MIGRATION_MANIFEST_JSON: &str = include_str!("../generated/migrations.json");
