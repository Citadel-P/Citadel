use chrono::Utc;
use citadel_bindings::{
    BindingChange, BindingError, BindingRepository, BindingSource, ExternalSecretInput,
    ExternalSecretPatch, ResourceBinding, ResourceBindingKind, ResourceBindingScope,
    ResourceBindings, SecretDefinition, SecretDeliveryMode, SecretProviderType,
};
use futures_util::future::BoxFuture;

use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgPool, Postgres, Row, Transaction};
use uuid::Uuid;
mod queries;
use queries::*;
mod rows;
use rows::*;
mod changes;
pub(crate) mod lifecycle;
mod providers;
mod repository;
mod workload;
pub use repository::PostgresBindingRepository;

pub mod secret_resolver;
pub(super) mod sops;

pub(crate) mod access;
pub(crate) mod files;
pub(crate) mod import;
