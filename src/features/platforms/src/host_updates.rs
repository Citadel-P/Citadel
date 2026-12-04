//! Latest complete package observation from one opted-in host.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostUpdates {
    pub checking: bool,
    pub unavailable: bool,
    pub queried_at: Option<DateTime<Utc>>,
    pub refreshed_at: Option<DateTime<Utc>>,
    pub total: u32,
    /// Count across the complete query, before limiting the displayed package list.
    pub security_count: Option<u32>,
    pub packages: Vec<HostPackage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPackage {
    pub name: String,
    pub version: String,
    pub architecture: String,
    pub classification: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostUpdatesSummary {
    pub checking: bool,
    pub unavailable: bool,
    pub queried_at: Option<DateTime<Utc>>,
    pub refreshed_at: Option<DateTime<Utc>>,
    pub total: u32,
}
