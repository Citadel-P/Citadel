use super::protected_fields::{Protector, open_spec, seal_spec};
use chrono::Utc;
use citadel_activities::{
    ActivityEvent, ActivityEventInfo, ActivityResourceType, ActivitySourceResource, ActivityStatus,
    AdmissionMessages, StackActivitySnapshot, StackResultActivitySnapshot,
};
use citadel_primitives::ActorId;
use citadel_primitives::{EffectivePermission, PermissionPolicy, PermissionRequirement};
use citadel_stacks::permissions as policy;
use citadel_stacks::{
    CreateStack, GitCheckInputs, ImportComposeProject, ResourceBindingSnapshot,
    StackCheckCandidate, StackDeletionClaim, StackDriftPolicy, StackError, StackFilter,
    StackImportClaim, StackOperationClaim, StackRelease, StackReleaseSource, StackReleaseStatus,
    StackRepository, StackRuntimeResult, StackSource, StackSpec, StackStateClaim, StackUpdateState,
    UpdateStack, normalize_project_name,
};
use citadel_tags::TagSummary;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::persistence::postgres::activities::store::insert_activity;
mod drift;
mod update_checks;
mod webhooks;

const READ: i32 = 1;
mod repository;
pub use repository::PostgresStackRepository;

mod queries;
use queries::*;

mod mutations;
use mutations::*;

mod apply;
mod git_releases;
mod host;

mod delete;

mod state;

mod rows;
use rows::*;

mod authorization;
use authorization::*;

mod activity;
use activity::*;

pub mod bindings;
mod sops;

pub mod release_resources;

pub mod build_images;

pub(crate) mod runtime_inventory;

pub(crate) use mutations::create_in_transaction;
mod files;
