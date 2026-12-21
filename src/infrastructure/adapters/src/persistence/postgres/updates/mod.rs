use super::{
    activities::store::insert_activity,
    identity::{
        authorization_cache::AuthorizationCache, users::repository::lock_identity_mutations,
    },
};
use chrono::{DateTime, Utc};
use citadel_activities::{ActivityEvent, ActivityEventInfo, ActivityStatus};
use citadel_identity::{ADMIN_ROLE_ID, SYSTEM_ACTOR_ID};
use citadel_primitives::ActorId;
use citadel_updates::{
    CheckState, CompletionReceipt, CoreIdentity, ReleaseCheckRepository, ReleaseNotice,
    UpdateActor, UpdateError, UpdateJournal, UpdateOperation, UpdatePhase, UpdatePlan,
    UpdateRepository, release_version,
};
use futures_util::future::BoxFuture;
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::sync::Arc;
use uuid::Uuid;

mod acceptance;
mod activity;
pub use acceptance::{check_committed_update_receipt, check_target_update_database};
mod agents;
pub(crate) use agents::read_update_agent_versions;
mod authorization;
mod availability;
mod checkpoint;
mod checks;
pub(crate) use checks::database_endpoint;
mod credentials;
mod rotation;
pub(crate) use checkpoint::check_checkpoint_source;
pub use rotation::rotate_encryption_key;
mod claims;
mod drain;
mod preflight;
mod queries;
mod recovery;
mod restore;
pub(crate) use restore::{
    finish_checkpoint_restore, require_empty_restore_database, verify_restored_credentials,
};
mod repository;
mod reviews;
mod startup;
pub use preflight::read_update_database_state;

use activity::{activity, operation_activity};
use authorization::{authorize, instance};
pub use queries::read_instance_identity;
pub use repository::PostgresUpdateRepository;
use repository::storage;
pub use startup::{
    can_initialize_registration, check_startup_updates, set_registration_deferred,
    startup_update_owned,
};

mod agent_operations;
mod schedule;

pub(crate) mod agent_inventory;
