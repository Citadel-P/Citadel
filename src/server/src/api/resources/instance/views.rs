use serde::Serialize;

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseConnectionsView {
    pub maximum: u32,
    pub open: u32,
    pub idle: u32,
    pub borrowed: u32,
    pub shared_buffers_bytes: Option<u64>,
}

impl From<citadel_instance::DatabaseConnections> for DatabaseConnectionsView {
    fn from(value: citadel_instance::DatabaseConnections) -> Self {
        Self {
            maximum: value.maximum,
            open: value.open,
            idle: value.idle,
            borrowed: value.borrowed,
            shared_buffers_bytes: value.shared_buffers_bytes,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstallationSettingsView {
    pub configuration: super::configuration::InstanceConfigurationView,
    pub effective_configuration: super::configuration::InstanceConfigurationView,
    pub running_configuration: super::configuration::InstanceConfigurationView,
    pub deployment_overrides: super::configuration::InstanceOverridesView,
    pub restart_required: bool,
    pub update_checks_enabled: bool,
    pub update_check_interval_hours: i32,
    pub update_checks_allowed: bool,
    #[schema(value_type = crate::api::resources::vocabulary::MfaPolicySchema)]
    pub mfa_policy: citadel_identity::MfaPolicy,
    #[schema(value_type = crate::api::resources::vocabulary::MfaPolicySchema)]
    pub minimum_mfa_policy: citadel_identity::MfaPolicy,
}

impl InstallationSettingsView {
    pub fn new(
        settings: citadel_instance::InstallationSettings,
        policy: citadel_instance::InstallationPolicy,
    ) -> Self {
        Self {
            restart_required: settings.configuration.effective(&policy.overrides) != policy.running,
            effective_configuration: settings.configuration.effective(&policy.overrides).into(),
            configuration: settings.configuration.into(),
            running_configuration: policy.running.into(),
            deployment_overrides: policy.overrides.into(),
            update_checks_enabled: settings.update_checks_enabled,
            update_check_interval_hours: settings.update_check_interval_hours,
            update_checks_allowed: policy.update_checks_allowed,
            mfa_policy: settings.mfa_policy,
            minimum_mfa_policy: policy.minimum_mfa_policy,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstanceRestartView {
    pub available: bool,
    pub pending: bool,
    pub boot_id: Option<uuid::Uuid>,
}

#[derive(Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSecurityConfig {
    pub api_https: bool,
    pub edge_https: bool,
    pub external_encryption_key: bool,
    pub external_signing_key: bool,
    /// Core uses a custom Direct Agent signing file instead of the managed signing root.
    pub custom_agent_signing_key: bool,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSecurityView {
    pub observed_at: chrono::DateTime<chrono::Utc>,
    pub configuration: InstanceSecurityConfig,
    pub ingress: Option<super::super::common::IngressTransportView>,
    pub require_direct_agent_https: bool,
    pub database_ssl_mode: &'static str,
    pub database_backend: Option<DatabaseTransportView>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseTransportView {
    pub encrypted: bool,
    pub version: Option<String>,
    pub cipher: Option<String>,
    pub client_certificate: bool,
}

impl From<citadel_instance::DatabaseTransport> for DatabaseTransportView {
    fn from(value: citadel_instance::DatabaseTransport) -> Self {
        Self {
            encrypted: value.encrypted,
            version: value.version,
            cipher: value.cipher,
            client_certificate: value.client_certificate,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CoreToolView {
    pub name: String,
    pub version: Option<String>,
    pub bundled: bool,
}

impl From<citadel_instance::tools::ToolVersion> for CoreToolView {
    fn from(value: citadel_instance::tools::ToolVersion) -> Self {
        Self {
            name: value.name,
            version: value.version,
            bundled: value.bundled,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SopsAvailabilityView {
    pub ready: bool,
    pub can_manage: bool,
    pub revision: String,
    pub state: Option<&'static str>,
    pub approved_version: Option<&'static str>,
    pub version: Option<String>,
    pub architecture: Option<&'static str>,
    pub size: Option<usize>,
    pub message: Option<&'static str>,
}

impl SopsAvailabilityView {
    pub fn new(status: citadel_instance::tools::SopsStatus, admin: bool) -> Self {
        Self {
            ready: status.version.is_some(),
            can_manage: admin,
            revision: status.revision,
            state: admin.then_some(status.state),
            approved_version: admin.then_some(status.approved_version),
            version: status.version.filter(|_| admin),
            architecture: admin.then_some(status.architecture),
            size: admin.then_some(status.size),
            message: status.message.filter(|_| admin),
        }
    }
}
