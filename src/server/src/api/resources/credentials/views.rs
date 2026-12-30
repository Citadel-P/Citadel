use super::requests::CredentialMethod;
use crate::api::resources::{capabilities::ResourceCapabilitiesView, tags::views::TagSummary};
use chrono::{DateTime, Utc};
use citadel_primitives::SpecificPermission;
use serde::Serialize;
use uuid::Uuid;
#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CredentialView {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub usage: String,
    pub method: CredentialMethod,
    pub destination: String,
    pub project: Option<String>,
    pub environment: Option<String>,
    pub config: Option<String>,
    pub mount_path: Option<String>,
    pub created_by_actor_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
    pub material_revision: i64,
    pub configured: bool,
    /// Distinct visible resources, counting Global bindings as one shared scope.
    pub visible_uses: i64,
    pub tags: Vec<TagSummary>,
}
impl From<citadel_credentials::Credential> for CredentialView {
    fn from(v: citadel_credentials::Credential) -> Self {
        Self {
            id: v.id,
            name: v.name,
            description: v.description,
            usage: v.scope.method.usage().into(),
            method: v.scope.method.into(),
            destination: v.scope.destination,
            project: v.scope.project,
            environment: v.scope.environment,
            config: v.scope.config,
            mount_path: v.scope.mount_path,
            created_by_actor_id: v.created_by_actor_id.value(),
            created_at: v.created_at,
            updated_at: v.updated_at,
            row_version: v.row_version,
            material_revision: v.material_revision,
            configured: true,
            visible_uses: v.visible_uses,
            tags: v.tags.into_iter().map(Into::into).collect(),
        }
    }
}
#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizedCredentialView {
    #[serde(flatten)]
    pub credential: CredentialView,
    pub capabilities: ResourceCapabilitiesView,
    pub can_use: bool,
    pub can_replace: bool,
}
impl AuthorizedCredentialView {
    pub fn new(
        v: citadel_credentials::Credential,
        grant: Option<citadel_identity::PermissionGrant>,
        admin: bool,
    ) -> Self {
        let capabilities = ResourceCapabilitiesView::from(grant);
        let can_use = capabilities.can_read
            && (v.scope.method != citadel_credentials::Method::SopsAge || capabilities.can_execute)
            && grant.is_some_and(|g| g.has_specific(SpecificPermission::Use));
        Self {
            credential: v.into(),
            capabilities,
            can_use: admin || can_use,
            can_replace: admin
                || capabilities.can_write
                    && grant.is_some_and(|g| g.has_specific(SpecificPermission::ManageCredentials)),
        }
    }
}
#[derive(Serialize, utoipa::ToSchema)]
pub struct CredentialsResponse {
    pub credentials: Vec<AuthorizedCredentialView>,
    pub capabilities: ResourceCapabilitiesView,
}
#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CredentialUseView {
    /// Resource ID, or the nil UUID for Global bindings.
    pub id: Uuid,
    pub name: String,
    pub resource_type: String,
    /// Citadel secret definition names used by this resource. Empty for direct logins.
    pub secret_names: Vec<String>,
    pub can_write: bool,
    /// Target availability only. A test also requires target Write and Credential Use.
    pub supports_read_check: bool,
}

pub(crate) async fn visible_id(
    identity: &citadel_identity::IdentityService,
    principal: &citadel_identity::ActorPrincipal,
    id: Option<Uuid>,
) -> Option<Uuid> {
    let id = id?;
    identity
        .authorize_resource(
            principal,
            citadel_primitives::ResourceType::Credential,
            id,
            citadel_primitives::PermissionLevel::Read,
            None,
        )
        .await
        .ok()
        .map(|_| id)
}

pub(crate) async fn authorized_credentials(
    identity: &citadel_identity::IdentityService,
    principal: &citadel_identity::ActorPrincipal,
    credentials: Vec<citadel_credentials::Credential>,
) -> Result<Vec<AuthorizedCredentialView>, crate::api::error::ApiError> {
    let ids = credentials.iter().map(|c| c.id).collect::<Vec<_>>();
    let grants = identity
        .permissions_for_resources(
            principal,
            citadel_primitives::ResourceType::Credential,
            &ids,
        )
        .await?;
    Ok(credentials
        .into_iter()
        .map(|c| {
            let grant = grants.get(&c.id).copied().flatten();
            AuthorizedCredentialView::new(c, grant, principal.is_administrator())
        })
        .collect())
}
