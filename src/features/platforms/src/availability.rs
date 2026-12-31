use chrono::{DateTime, Utc};
use citadel_primitives::{PlatformStatus, quiet_hours};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Availability {
    pub enabled: bool,
    pub resume_at: Option<DateTime<Utc>>,
    pub reason: Option<String>,
    pub windows: Vec<Value>,
}

impl Default for Availability {
    fn default() -> Self {
        Self {
            enabled: true,
            resume_at: None,
            reason: None,
            windows: Vec::new(),
        }
    }
}

impl Availability {
    pub fn validate(&mut self, now: DateTime<Utc>) -> Result<(), String> {
        self.reason = self
            .reason
            .take()
            .map(|text| text.trim().to_owned())
            .filter(|s| !s.is_empty());
        if self.enabled && (self.resume_at.is_some() || self.reason.is_some()) {
            return Err("Only disabled Platforms can have a resume time or reason.".into());
        }
        if self.resume_at.is_some_and(|at| at <= now) {
            return Err("Choose a future resume time.".into());
        }
        if self
            .reason
            .as_ref()
            .is_some_and(|s| s.chars().count() > 256)
            || self.windows.len() > 32
        {
            return Err(
                "Use at most 256 characters for the reason and 32 maintenance windows.".into(),
            );
        }
        quiet_hours::validate_maintenance(&self.windows)
    }

    pub fn evaluate(
        &mut self,
        previous: PlatformStatus,
        now: DateTime<Utc>,
    ) -> (PlatformStatus, Option<DateTime<Utc>>) {
        if !self.enabled {
            if self.resume_at.is_none_or(|at| at > now) {
                return (PlatformStatus::Disabled, self.resume_at);
            }
            self.enabled = true;
            self.resume_at = None;
            self.reason = None;
        }
        let (active, next) = quiet_hours::maintenance_window(&self.windows, now);
        let status = if active {
            PlatformStatus::Maintenance
        } else if previous.paused() {
            PlatformStatus::Offline
        } else {
            previous
        };
        (status, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PlatformStatus::*;
    use chrono::Duration;
    #[test]
    fn manual_pause_wins_and_expiry_rechecks_the_current_window() {
        let start = "2026-12-31T23:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let mut settings = Availability {
            enabled: false,
            reason: Some("Upgrade".into()),
            resume_at: None,
            windows: vec![
                serde_json::json!({"$type":"Weekly","dayOfWeek":"Thursday","timezone":"UTC","startTime":"23:00","endTime":"01:00"}),
            ],
        };
        assert_eq!(settings.evaluate(Online, start), (Disabled, None));
        settings.resume_at = Some(start + Duration::minutes(20));
        settings.validate(start).unwrap();
        assert_eq!(
            settings.evaluate(Disabled, start),
            (Disabled, settings.resume_at)
        );
        assert_eq!(
            settings.evaluate(Disabled, start + Duration::hours(1)),
            (Maintenance, Some(start + Duration::hours(2)))
        );
        assert!(settings.enabled && settings.reason.is_none() && settings.resume_at.is_none());
        assert_eq!(
            settings.evaluate(Maintenance, start + Duration::hours(2)),
            (Offline, Some(start + Duration::days(7)))
        );
    }
}
