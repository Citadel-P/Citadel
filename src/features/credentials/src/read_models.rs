use crate::Scope;
use chrono::{DateTime, Utc};
use citadel_primitives::ActorId;
use uuid::Uuid;
pub struct Credential {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub scope: Scope,
    pub row_version: i64,
    pub material_revision: i64,
    pub created_by_actor_id: ActorId,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub tags: Vec<citadel_tags::TagSummary>,
    pub visible_uses: i64,
    /// Actor-specific change marker for linked resources. Never sent to clients.
    pub usage_revision: Option<Vec<u8>>,
}

pub struct CredentialUse {
    pub id: Uuid,
    pub resource_type: String,
    pub secret_names: Vec<String>,
    pub can_write: bool,
    pub supports_read_check: bool,
    pub name: String,
}
