//! Evaluate the last successful PackageKit result independently for each host.
use crate::{AlertObservation, AlertType};
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

pub struct HostUpdateCheck {
    pub platform_id: Uuid,
    pub platform_name: String,
    pub node_id: String,
    pub hostname: Option<String>,
    pub queried_at: DateTime<Utc>,
    pub refreshed_at: DateTime<Utc>,
    pub security_count: Option<i64>,
}

impl HostUpdateCheck {
    /// Allow two scheduled six-hour metadata refreshes before reporting staleness.
    pub fn stale_at(&self) -> DateTime<Utc> {
        self.queried_at.min(self.refreshed_at) + Duration::hours(12)
    }

    pub fn observations(&self, host_id: Uuid, now: DateTime<Utc>) -> Vec<AlertObservation> {
        let host = self
            .hostname
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                if self.node_id.is_empty() {
                    &self.platform_name
                } else {
                    &self.node_id
                }
            });
        let observation = |kind: AlertType, matched, message: String| AlertObservation {
            alert_type: kind.as_str().into(),
            resource_type: "Platform".into(),
            resource_id: self.platform_id,
            resource_name: self.platform_name.clone(),
            deduplication_component: host_id.to_string(),
            observed_at: now,
            matched,
            value: None,
            info: serde_json::json!({
                "HumanMessage": message,
                "DockerNodeId": self.node_id,
                "LastSuccessfulCheck": self.queried_at,
                "LastRefresh": self.refreshed_at,
                "SecurityUpdateCount": self.security_count,
            }),
        };
        let stale = now >= self.stale_at();
        let mut results = Vec::with_capacity(2);
        if let Some(count) = self.security_count.filter(|_| !stale) {
            results.push(observation(
                AlertType::PlatformHostSecurityUpdatesAvailable,
                count > 0,
                format!(
                    "Host {host} has {count} pending security {}.",
                    if count == 1 { "update" } else { "updates" }
                ),
            ));
        }
        results.push(observation(AlertType::PlatformHostUpdateChecksStale, stale,
            format!("Host {host} last refreshed package metadata at {} and last completed a package check at {}.", self.refreshed_at, self.queried_at)));
        results
    }
}
