use crate::*;
use chrono::{DateTime, Utc};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub trait AlertEntitlements: Send + Sync {
    fn advanced_alerting(&self) -> BoxFuture<'_, Result<bool, AlertError>>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertObservation {
    pub alert_type: String,
    pub info: Value,
    pub resource_id: Uuid,
    pub resource_name: String,
    pub resource_type: String,
    pub deduplication_component: String,
    pub observed_at: DateTime<Utc>,
    pub value: Option<f64>,
    pub matched: bool,
}

pub trait AlertEventSink: Send + Sync {
    fn observe<'a>(
        &'a self,
        observation: &'a AlertObservation,
    ) -> BoxFuture<'a, Result<Option<AlertEvent>, AlertError>>;
    /// Healthy observations from a single bounded Stack monitor page.
    fn observe_healthy_stack_drift<'a>(
        &'a self,
        observations: &'a [AlertObservation],
    ) -> BoxFuture<'a, Result<(), AlertError>> {
        Box::pin(async move {
            for observation in observations {
                self.observe(observation).await?;
            }
            Ok(())
        })
    }
}

impl<T> AlertEventSink for T
where
    T: AlertRepository + ?Sized,
{
    fn observe<'a>(
        &'a self,
        observation: &'a AlertObservation,
    ) -> BoxFuture<'a, Result<Option<AlertEvent>, AlertError>> {
        self.process_event(observation)
    }
    fn observe_healthy_stack_drift<'a>(
        &'a self,
        observations: &'a [AlertObservation],
    ) -> BoxFuture<'a, Result<(), AlertError>> {
        self.reset_stack_drift(observations)
    }
}

pub trait AlertDelivery: Send + Sync {
    fn send<'a>(
        &'a self,
        url: &'a str,
        event: &'a AlertEvent,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), AlertError>>;
}

pub struct AlertDeliveryClaim {
    pub id: Uuid,
    pub attempt_count: i32,
    pub channel_id: Uuid,
    /// Resolution failures belong to the claimed attempt and use the same retry limit.
    pub url: Result<String, AlertError>,
    pub event: AlertEvent,
}

/// Durable job observations are claimed and acknowledged by their persistence owner.
pub trait PendingAlertObservations: Send + Sync {
    fn process_pending_observation(
        &self,
        owner: uuid::Uuid,
    ) -> futures_util::future::BoxFuture<'_, Result<bool, crate::AlertError>>;
}
