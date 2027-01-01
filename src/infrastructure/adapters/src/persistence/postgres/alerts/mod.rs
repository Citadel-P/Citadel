pub use repository::PostgresAlertRepository;
mod repository;
mod rows;
use crate::persistence::postgres::authorization::AUTHORIZED_BY_LEVELS_CTE as AUTHORIZED_CTE;
use rows::*;
mod activity;
use activity::*;
mod channels;
mod delivery;
mod events;
mod queries;
mod rules;
use std::collections::HashMap;

use std::sync::Arc;

use chrono::{DateTime, Utc};

use citadel_alerts::{
    AlertChannel, AlertChannelConfiguration, AlertDeliveryClaim, AlertError, AlertEvent,
    AlertEventFilter, AlertEventPage, AlertObservation, AlertRepository, AlertRule,
    AlertRuleConfiguration, AlertRuleListItem, NewAlertEvent,
};

use citadel_primitives::{ActorId, ResourceType};

use futures_util::future::BoxFuture;

use serde_json::Value;

use sqlx::{AssertSqlSafe, PgPool, Postgres, Row, Transaction};

use uuid::Uuid;

mod validation;
use citadel_alerts::rules::evaluation::observation_matches;
use delivery::enqueue_deliveries;
use validation::*;

mod configuration;

pub mod observations;
pub(crate) mod update_resolution;

mod metric_matches;
mod metric_resets;
pub mod platform_metrics;

pub(crate) mod host_updates;
mod instance_updates;

mod rule_evaluation;
mod workflows;
