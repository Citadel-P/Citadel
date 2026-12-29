use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetReason {
    pub code: String,
    pub occurrences: i64,
    pub target: Option<Uuid>,
    pub observed_at: Option<String>,
    pub evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_evidence: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "image_details"
    )]
    pub image_details: Vec<citadel_primitives::auto_update::ImageUpdateTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}

// Stack update state uses PascalCase in storage. The dashboard reads only the
// selected service's details, keeping the complete Stack document out of each row.
fn image_details<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<citadel_primitives::auto_update::ImageUpdateTarget>, D::Error> {
    use citadel_primitives::json_keys::{PropertyCase, map_property_keys};
    let value = serde_json::Value::deserialize(deserializer)?;
    serde_json::from_value(map_property_keys(value, PropertyCase::Camel, &[]))
        .map_err(serde::de::Error::custom)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetRow {
    pub kind: String,
    pub id: Uuid,
    pub platform_id: Option<Uuid>,
    pub name: String,
    pub state: String,
    pub reasons: Vec<FleetReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_ports: Option<Vec<String>>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateCount {
    pub kind: String,
    pub state: String,
    pub count: i64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetPage {
    pub states: Vec<StateCount>,
    pub alerts: i64,
    pub total: i64,
    pub problems: i64,
    #[serde(default)]
    pub security: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_state: Option<SecurityState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_valid_until: Option<String>,
    /// Delay measured by the same clock that classified the checks. Internal to realtime.
    #[serde(default, skip_serializing)]
    pub security_valid_for_ms: Option<u64>,
    #[serde(default)]
    pub can_configure_security: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_platform_id: Option<Uuid>,
    pub updates: i64,
    #[serde(default)]
    pub backups: i64,
    #[serde(default)]
    pub security_total: i64,
    pub rows: Vec<FleetRow>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SecurityState {
    Disabled,
    NoWorkloads,
    Pending,
    Incomplete,
    Checked,
}
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
pub enum FleetRead {
    Summary,
    Attention,
    OpenAlerts,
    States,
    Members,
}
#[derive(Clone, Debug, PartialEq)]
pub struct FleetFilter {
    pub read: FleetRead,
    pub tags: Vec<String>,
    pub kinds: Vec<String>,
    pub state: Option<String>,
    pub search: Option<String>,
    pub tab: crate::AttentionTab,
    pub offset: i64,
    pub limit: i64,
}

impl FleetFilter {
    /// Every attention tab carries the counts for the other tabs in the same scope.
    pub fn includes_backup_attention(&self) -> bool {
        self.read == FleetRead::Attention
            && (self.kinds.is_empty()
                || self.kinds.iter().any(|k| {
                    matches!(
                        k.as_str(),
                        "BackupPolicy" | "Deployment" | "Stack" | "SwarmService"
                    )
                }))
    }
}
