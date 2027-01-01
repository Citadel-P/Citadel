use crate::*;
use citadel_primitives::ActorId;
use citadel_primitives::WebhookConfig;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptConfiguration {
    /// Provenance for an explicitly reviewed configuration copy; never runtime state.
    #[serde(default)]
    pub duplicate_source_id: Option<Uuid>,
    pub name: String,
    pub description: Option<String>,
    pub code: String,
    #[serde(default)]
    pub contract: ScriptContract,
    pub default_args_json: Option<String>,
    pub enabled: bool,
    pub schedule_enabled: bool,
    pub schedule_cron: Option<String>,
    pub schedule_time_zone: Option<String>,
    pub webhook: Option<WebhookConfig>,
    pub timeout_seconds: Option<i32>,
    pub alert_on_failure: bool,
    #[serde(default)]
    pub executor: crate::ScriptExecutor,
    pub run_as_actor_id: Option<Uuid>,
    #[serde(default)]
    pub tag_ids: Vec<Uuid>,
}

impl ScriptConfiguration {
    pub fn validate(&mut self, default_actor: ActorId) -> Result<(), ScriptError> {
        self.executor.validate()?;
        if self.duplicate_source_id.is_some()
            && (self.enabled
                || self.webhook.is_some()
                || self.schedule_enabled
                || self
                    .run_as_actor_id
                    .is_some_and(|id| id != default_actor.value()))
        {
            return Err(ScriptError::Validation("Configuration copies must be disabled, have their schedule and webhook off, and run as the creating actor. Configure these on the new Script after review.".into()));
        }
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() || self.name.chars().count() > 128 {
            return Err(ScriptError::Validation(
                "Script name must contain between 1 and 128 characters.".to_owned(),
            ));
        }
        if self
            .description
            .as_ref()
            .is_some_and(|value| value.chars().count() > 600)
        {
            return Err(ScriptError::Validation(
                "Script description cannot exceed 600 characters.".to_owned(),
            ));
        }
        if self.code.trim().is_empty() || self.code.len() > 256 * 1024 {
            return Err(ScriptError::Validation(
                "Script code must contain between 1 byte and 256 KiB.".to_owned(),
            ));
        }
        let args = self.default_args_json.as_deref().unwrap_or("{}");
        if args.len() > 64 * 1024 {
            return Err(ScriptError::Validation(
                "Script default arguments cannot exceed 64 KiB.".to_owned(),
            ));
        }
        let Ok(defaults) = serde_json::from_str::<Value>(args) else {
            return Err(ScriptError::Validation(
                "Default arguments must be a JSON object.".to_owned(),
            ));
        };
        self.contract.detect_outputs(&self.code)?;
        self.contract.validate(&defaults, self.schedule_enabled)?;
        let timeout = self.timeout_seconds.unwrap_or(300);
        if !(1..=86_400).contains(&timeout) {
            return Err(ScriptError::Validation(
                "Script timeout must be between 1 and 86400 seconds.".to_owned(),
            ));
        }
        if self.schedule_enabled
            && self
                .schedule_cron
                .as_deref()
                .is_none_or(|value| value.trim().is_empty())
        {
            return Err(ScriptError::Validation(
                "Enabled schedules require a cron expression.".to_owned(),
            ));
        }
        if self.tag_ids.len() > 100 {
            return Err(ScriptError::Validation(
                "At most 100 tags can be assigned.".into(),
            ));
        }
        self.tag_ids.sort_unstable();
        self.tag_ids.dedup();
        if self
            .schedule_cron
            .as_ref()
            .is_some_and(|value| value.len() > 128)
            || self
                .schedule_time_zone
                .as_ref()
                .is_some_and(|value| value.len() > 128)
            || self.run_as_actor_id.is_some_and(|id| id.is_nil())
        {
            return Err(ScriptError::Validation("Schedule fields must be at most 128 characters and Run-as Actor must not be empty.".into()));
        }
        if let Some(expression) = self
            .schedule_cron
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            citadel_primitives::schedule::CronSchedule::parse(
                expression,
                self.schedule_time_zone.as_deref().unwrap_or("UTC"),
            )
            .map_err(|error| ScriptError::Validation(error.into()))?;
        } else if self
            .schedule_time_zone
            .as_deref()
            .is_some_and(|zone| zone.parse::<chrono_tz::Tz>().is_err())
        {
            return Err(ScriptError::Validation(
                "Schedule time zone is invalid.".into(),
            ));
        }
        if let Some(webhook) = &self.webhook {
            webhook
                .validate()
                .map_err(|error| ScriptError::Validation(error.to_string()))?;
        }
        self.default_args_json = Some(args.to_owned());
        self.timeout_seconds = Some(timeout);
        self.schedule_time_zone = Some(
            self.schedule_time_zone
                .take()
                .unwrap_or_else(|| "UTC".to_owned()),
        );
        self.run_as_actor_id = Some(self.run_as_actor_id.unwrap_or(default_actor.value()));
        Ok(())
    }
}
