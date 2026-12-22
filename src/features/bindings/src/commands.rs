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
    External(ExternalSecretInput),
}

#[derive(Debug, Clone)]
pub struct ExternalSecretInput {
    pub name: String,
    pub reference: ExternalReference,
}
#[derive(Debug, Clone, Default)]
pub struct ExternalSecretPatch {
    pub expected: String,
    pub confirm_impact: bool,
    pub name: Option<String>,
    pub reference: Option<ExternalReference>,
}
