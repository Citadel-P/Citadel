use crate::configuration::optional_name;
use crate::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertChannelConfiguration {
    #[serde(default, deserialize_with = "optional_name")]
    pub name: String,
    pub alert_destination: String,
    pub url: String,
    pub is_active: bool,
}

impl std::fmt::Debug for AlertChannelConfiguration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlertChannelConfiguration")
            .field("alert_destination", &self.alert_destination)
            .finish_non_exhaustive()
    }
}

impl AlertChannelConfiguration {
    pub fn validate(&mut self) -> Result<(), AlertError> {
        validate_channel(&mut self.name, &self.alert_destination, Some(&mut self.url))
    }
}

pub(crate) fn validate_channel(
    name: &mut String,
    destination: &str,
    url: Option<&mut String>,
) -> Result<(), AlertError> {
    *name = name.trim().to_owned();
    if name.is_empty() {
        *name = destination.to_owned();
    }
    if name.is_empty() || name.chars().count() > 128 {
        return Err(AlertError::Validation(
            "Alert Channel name must contain between 1 and 128 characters.".into(),
        ));
    }
    if !matches!(
        destination,
        "Generic"
            | "Bark"
            | "Discord"
            | "Email"
            | "Gotify"
            | "Google_Chat"
            | "IFTTT"
            | "Join"
            | "Lark"
            | "Mattermost"
            | "Matrix"
            | "Ntfy"
            | "OpsGenie"
            | "Pushbullet"
            | "Pushover"
            | "Rocketchat"
            | "Signal"
            | "Slack"
            | "Teams"
            | "Telegram"
            | "WeCom"
            | "Zulip_Chat"
    ) {
        return Err(AlertError::Validation(
            "Alert destination is invalid.".into(),
        ));
    }
    if let Some(url) = url {
        *url = url.trim().to_owned();
        if url.chars().count() > 4096 || !url.contains("://") || url.contains('\0') {
            return Err(AlertError::Validation(
                "Alert Channel URL must be a non-empty Shoutrrr URL no longer than 4096 characters."
                    .into(),
            ));
        }
    }
    Ok(())
}
