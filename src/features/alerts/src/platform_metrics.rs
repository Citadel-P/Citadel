//! Threshold/version observations are independent of the persistence transport.
use crate::{AlertError, AlertEventSink, AlertObservation};
use futures_util::future::BoxFuture;

pub struct PlatformMetricSample {
    pub name: String,
    pub agent_version: Option<String>,
    pub cpu_usage: Option<f64>,
    pub memory_usage: Option<f64>,
    pub disk_usage: Option<f64>,
    pub disk_used_bytes: Option<i64>,
    pub disk_total_bytes: Option<i64>,
}

/// A flush serializes consumers and acknowledges only the exact sample revisions
/// successfully observed. Cancellation/failure must leave unacknowledged rows retryable.
#[derive(Debug)]
pub struct PlatformAlertBacklog {
    /// Exact below the diagnostic scan cap; otherwise a lower bound.
    pub pending: usize,
    pub capped: bool,
    pub oldest_created: Option<i64>,
    pub blocks_compaction: bool,
}

pub trait PlatformAlertBatchStore: Send + Sync {
    fn backlog(&self) -> BoxFuture<'_, Result<PlatformAlertBacklog, AlertError>>;
    fn flush_pending<'a>(&'a self, batch_size: i64) -> BoxFuture<'a, Result<usize, AlertError>>;
}

pub async fn observe_platform_metrics(
    alerts: &dyn AlertEventSink,
    platform_id: uuid::Uuid,
    sample: &PlatformMetricSample,
    core_version: &str,
) -> Result<(), AlertError> {
    for observation in platform_metric_observations(platform_id, sample, core_version) {
        alerts.observe(&observation).await?;
    }
    Ok(())
}

/// Construct observations without I/O so a persistence unit can evaluate them
/// using its already borrowed connection.
pub fn platform_metric_observations(
    platform_id: uuid::Uuid,
    sample: &PlatformMetricSample,
    core_version: &str,
) -> Vec<AlertObservation> {
    let mut observations = Vec::with_capacity(4);
    let name = &sample.name;
    let version = sample.agent_version.as_deref().unwrap_or_default();
    if !version.is_empty() {
        // Build metadata does not change a release; patch and prerelease do.
        let same_release = version.split('+').next() == core_version.split('+').next();
        let message = if same_release {
            format!(
                "Platform '{name}' Agent {version} and Core {core_version} are on the same release."
            )
        } else {
            format!(
                "Platform '{name}' Agent version {version} differs from Core version {core_version}."
            )
        };
        let observation = AlertObservation {
            alert_type: "PlatformVersionMismatch".into(),
            info: serde_json::json!({"PlatformName":name,"AgentVersion":version,"CoreVersion":core_version,"HumanMessage":message}),
            resource_id: platform_id,
            resource_name: name.to_owned(),
            resource_type: "Platform".into(),
            deduplication_component: "version".into(),
            observed_at: chrono::Utc::now(),
            value: None,
            matched: !same_release,
        };
        observations.push(observation);
    }
    let values = [
        ("PlatformCpuHigh", "CPU", sample.cpu_usage),
        ("PlatformRamHigh", "RAM", sample.memory_usage),
        ("PlatformDiskHigh", "disk", sample.disk_usage),
    ];
    for (alert_type, label, value) in values {
        let Some(value) = value.filter(|value| value.is_finite() && (0.0..=100.0).contains(value))
        else {
            continue;
        };
        let observation = AlertObservation {
            alert_type: alert_type.to_owned(),
            info: serde_json::json!({
                "PlatformName": name,
                "Value": value,
                "DiskUsagePercent": if alert_type == "PlatformDiskHigh" { Some(value) } else { None },
                "DiskUsedBytes": sample.disk_used_bytes,
                "DiskTotalBytes": sample.disk_total_bytes,
                "HumanMessage": format!("Platform '{name}' {label} usage is {value:.1}%."),
            }),
            resource_id: platform_id,
            resource_name: name.to_owned(),
            resource_type: "Platform".to_owned(),
            deduplication_component: "utilization".to_owned(),
            observed_at: chrono::Utc::now(),
            value: Some(value),
            matched: true,
        };
        observations.push(observation);
    }
    observations
}

#[cfg(test)]
mod tests;
