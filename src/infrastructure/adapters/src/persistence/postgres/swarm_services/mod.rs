use super::protected_fields::{Protector, open_spec, seal_spec};
use chrono::{DateTime, Utc};
use citadel_activities::{
    ActivityEvent, ActivityEventInfo, ActivityStatus, SwarmServiceActivitySnapshot,
};
use citadel_primitives::AutoUpdateState;
use citadel_primitives::{ActorId, ResourceType};
use citadel_primitives::{
    EffectivePermission, PermissionLevel, PermissionPolicy, PermissionRequirement,
};
use citadel_swarm_services::permissions as policy;
use citadel_swarm_services::{
    CreateSwarmService, RenameSwarmService, RuntimeServiceResult, ServiceDeletionClaim,
    ServiceOperationClaim, ServiceOperationFailure, ServiceOperationKind, SwarmServiceError,
    SwarmServiceFilter, SwarmServiceOperation, SwarmServiceRepository, SwarmServiceSpec,
    UpdateSwarmService,
};
use futures_util::future::BoxFuture;
use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::persistence::postgres::activities::store::insert_activity;

mod adoption;
mod updates;
pub use adoption::PostgresSwarmServiceAdoption;

mod repository;
pub use repository::PostgresSwarmServiceRepository;

mod queries;
use queries::*;

mod mutations;
use mutations::*;

mod delete;
pub(crate) use delete::remove_service;

mod apply;

mod rows;
use rows::*;

mod authorization;
use authorization::*;

mod activity;
use activity::service_creation_activity;
pub(crate) use activity::{
    activity_snapshot, admission_messages, insert_swarm_activity, operation_warnings,
    split_admission_messages,
};

pub mod bindings;

pub(crate) mod runtime_observation;

pub(crate) use mutations::create_in_transaction;
