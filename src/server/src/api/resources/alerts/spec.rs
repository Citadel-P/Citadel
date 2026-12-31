//! Typed alert HTTP values. OpenAPI derives from the same types used for decoding.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
pub enum AlertDestination {
    Generic,
    Bark,
    Discord,
    Email,
    Gotify,
    #[serde(rename = "Google_Chat")]
    GoogleChat,
    #[serde(rename = "IFTTT")]
    Ifttt,
    Join,
    Lark,
    Mattermost,
    Matrix,
    Ntfy,
    OpsGenie,
    Pushbullet,
    Pushover,
    Rocketchat,
    Signal,
    Slack,
    Teams,
    Telegram,
    WeCom,
    #[serde(rename = "Zulip_Chat")]
    ZulipChat,
}
impl AlertDestination {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Generic => "Generic",
            Self::Bark => "Bark",
            Self::Discord => "Discord",
            Self::Email => "Email",
            Self::Gotify => "Gotify",
            Self::GoogleChat => "Google_Chat",
            Self::Ifttt => "IFTTT",
            Self::Join => "Join",
            Self::Lark => "Lark",
            Self::Mattermost => "Mattermost",
            Self::Matrix => "Matrix",
            Self::Ntfy => "Ntfy",
            Self::OpsGenie => "OpsGenie",
            Self::Pushbullet => "Pushbullet",
            Self::Pushover => "Pushover",
            Self::Rocketchat => "Rocketchat",
            Self::Signal => "Signal",
            Self::Slack => "Slack",
            Self::Teams => "Teams",
            Self::Telegram => "Telegram",
            Self::WeCom => "WeCom",
            Self::ZulipChat => "Zulip_Chat",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
pub enum AlertResourceType {
    Platform,
    Deployment,
    Stack,
    GitRepository,
    Webhook,
    Script,
    Build,
    BuildAgentPool,
    Workflow,
    BackupPolicy,
    License,
    Updates,
    SwarmService,
}
impl From<citadel_alerts::AlertResourceType> for AlertResourceType {
    fn from(value: citadel_alerts::AlertResourceType) -> Self {
        match value {
            citadel_alerts::AlertResourceType::Platform => Self::Platform,
            citadel_alerts::AlertResourceType::Deployment => Self::Deployment,
            citadel_alerts::AlertResourceType::Stack => Self::Stack,
            citadel_alerts::AlertResourceType::GitRepository => Self::GitRepository,
            citadel_alerts::AlertResourceType::Webhook => Self::Webhook,
            citadel_alerts::AlertResourceType::Script => Self::Script,
            citadel_alerts::AlertResourceType::Build => Self::Build,
            citadel_alerts::AlertResourceType::Workflow => Self::Workflow,
            citadel_alerts::AlertResourceType::BuildAgentPool => Self::BuildAgentPool,
            citadel_alerts::AlertResourceType::BackupPolicy => Self::BackupPolicy,
            citadel_alerts::AlertResourceType::License => Self::License,
            citadel_alerts::AlertResourceType::Updates => Self::Updates,
            citadel_alerts::AlertResourceType::SwarmService => Self::SwarmService,
        }
    }
}

impl AlertResourceType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Platform => "Platform",
            Self::Deployment => "Deployment",
            Self::Stack => "Stack",
            Self::GitRepository => "GitRepository",
            Self::Webhook => "Webhook",
            Self::Script => "Script",
            Self::Build => "Build",
            Self::Workflow => "Workflow",
            Self::BuildAgentPool => "BuildAgentPool",
            Self::BackupPolicy => "BackupPolicy",
            Self::License => "License",
            Self::Updates => "Updates",
            Self::SwarmService => "SwarmService",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
pub enum DayOfWeek {
    Sunday,
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
}
impl DayOfWeek {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sunday => "Sunday",
            Self::Monday => "Monday",
            Self::Tuesday => "Tuesday",
            Self::Wednesday => "Wednesday",
            Self::Thursday => "Thursday",
            Self::Friday => "Friday",
            Self::Saturday => "Saturday",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AlertResourceScope {
    pub resource_id: Uuid,
    pub resource_type: AlertResourceType,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
#[serde(tag = "$type")]
pub enum AlertQuietHour {
    Daily {
        #[serde(default)]
        #[schema(required = true)]
        name: String,
        description: Option<String>,
        #[serde(rename = "startTime")]
        start_time: String,
        #[serde(rename = "endTime")]
        end_time: String,
        timezone: String,
    },
    Weekly {
        #[serde(default)]
        #[schema(required = true)]
        name: String,
        description: Option<String>,
        #[serde(rename = "startTime")]
        start_time: String,
        #[serde(rename = "endTime")]
        end_time: String,
        timezone: String,
        #[serde(rename = "dayOfWeek")]
        day_of_week: DayOfWeek,
    },
}

pub(super) fn decode<T: DeserializeOwned>(value: Value) -> Result<T, citadel_alerts::AlertError> {
    serde_json::from_value(value).map_err(|error| {
        citadel_alerts::AlertError::Storage(format!("Invalid stored alert data: {error}"))
    })
}
