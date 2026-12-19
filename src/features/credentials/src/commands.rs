use crate::{Material, Scope};
use uuid::Uuid;
pub struct CreateCredential {
    pub name: String,
    pub description: Option<String>,
    pub scope: Scope,
    pub material: Material,
    pub tag_ids: Vec<Uuid>,
}
pub struct UpdateCredential {
    pub row_version: i64,
    pub name: Option<String>,
    pub description: citadel_primitives::PatchField<String>,
    pub tag_ids: Option<Vec<Uuid>>,
}

pub struct ConfigureVault {
    pub row_version: i64,
    pub scope: Scope,
    pub material: Option<Material>,
    pub confirm_redirect: bool,
}

/// Authorization and version evidence for a read check. Never holds login material.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CredentialTest {
    pub actor: citadel_primitives::ActorId,
    pub credential_id: Uuid,
    pub method: crate::Method,
    pub target_id: Uuid,
    pub material_revision: i64,
    pub target_version: i64,
    pub association_version: i64,
}
