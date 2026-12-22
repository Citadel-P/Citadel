use super::*;

#[derive(Debug, PartialEq, Eq)]
pub struct BindingUse {
    pub binding_id: Option<Uuid>,
    pub secret_id: Option<Uuid>,
    pub resource_type: String,
    pub resource_id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceBindingKind {
    Variable,
    Secret,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceBindingScope {
    Global,
    Stack,
    Deployment,
    SwarmService,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecretDeliveryMode {
    EnvironmentVariable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecretProviderType {
    InternalEncrypted,
    VaultCompatibleKvV2,
    Infisical,
    Doppler,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceBinding {
    pub id: Uuid,
    pub name: String,
    pub kind: ResourceBindingKind,
    pub scope: ResourceBindingScope,
    pub resource_id: Option<Uuid>,
    pub value: Option<String>,
    pub secret_id: Option<Uuid>,
    pub secret_delivery_mode: Option<SecretDeliveryMode>,
    pub target_path: Option<String>,
    pub is_inherited: bool,
    pub revision: String,
    pub secret_revision: Option<String>,
    pub inherited_secret_revision: Option<String>,
    pub inherited_secret_id: Option<Uuid>,
    pub inherited_kind: Option<ResourceBindingKind>,
    pub inherited_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceBindings {
    pub entries: Vec<ResourceBinding>,
    pub effective_entries: Vec<ResourceBinding>,
}

#[derive(Clone, Copy)]
pub struct BindingValidation<'a> {
    pub name: &'a str,
    pub kind: ResourceBindingKind,
    pub scope: ResourceBindingScope,
    pub resource_id: Option<Uuid>,
    pub value: Option<&'a str>,
    pub secret_id: Option<Uuid>,
    pub delivery: Option<SecretDeliveryMode>,
    pub target_path: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretDefinition {
    pub id: Uuid,
    pub name: String,
    pub provider_type: SecretProviderType,
    pub credential_id: Option<Uuid>,
    pub external_path: Option<String>,
    pub external_key: Option<String>,
    pub external_version: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub revision: String,
    pub credential_name: Option<String>,
    pub global: bool,
}

/// Scope authorized by Core before a Secret is created; never supplied as a raw client grant.
#[derive(Debug, Clone, Copy)]
pub enum SecretUseScope {
    Global,
    Resource {
        resource_type: citadel_primitives::ResourceType,
        resource_id: Uuid,
    },
    Creator(citadel_primitives::ActorId),
}
