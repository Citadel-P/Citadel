use super::*;

pub struct BindingChange {
    pub actor: citadel_primitives::ActorId,
    pub scope: ResourceBindingScope,
    pub resource_id: Option<Uuid>,
    pub id: Option<Uuid>,
    pub expected: Option<String>,
    pub inherited: Option<String>,
    pub incoming: Option<String>,
    pub entry: Option<BindingEntry>,
}
pub struct BindingEntry {
    pub name: String,
    pub source: BindingSource,
}
pub enum BindingSource {
    Variable(String),
    Existing(Uuid),
    Encrypted(String),
    VaultKvV2(ExternalSecretInput),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExternalSecretInput {
    pub name: String,
    pub credential_id: Uuid,
    pub external_path: String,
    pub external_key: String,
    pub external_version: Option<i32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSecretPatch {
    pub expected: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub confirm_impact: bool,
    pub name: Option<String>,
    pub credential_id: Option<Uuid>,
    pub external_path: Option<String>,
    pub external_key: Option<String>,
    #[serde(default)]
    pub external_version: PatchField<i32>,
}
