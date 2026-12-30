use crate::api::resources::{
    bindings::spec::{
        ResourceBindingKind, ResourceBindingScope, SecretDeliveryMode, SecretProviderType,
    },
    capabilities::ResourceCapabilitiesView,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GlobalBindingsResponse {
    #[serde(flatten)]
    pub(crate) bindings: ResourceBindingsView,
    pub(crate) usage: Vec<BindingUseView>,
    pub(crate) capabilities: ResourceCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SecretDefinitionsResponse {
    pub(crate) secrets: Vec<SecretDefinitionView>,
    pub(crate) capabilities: ResourceCapabilitiesView,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResourceBindingView {
    pub id: Uuid,
    pub name: String,
    pub kind: ResourceBindingKind,
    pub scope: ResourceBindingScope,
    #[schema(required = true)]
    pub resource_id: Option<Uuid>,
    #[schema(required = true)]
    pub value: Option<String>,
    #[schema(required = true)]
    pub secret_id: Option<Uuid>,
    #[schema(required = true)]
    pub secret_delivery_mode: Option<SecretDeliveryMode>,
    #[schema(required = true)]
    pub target_path: Option<String>,
    pub is_inherited: bool,
    pub revision: String,
    pub secret_revision: Option<String>,
    pub inherited_secret_revision: Option<String>,
    pub inherited_secret_id: Option<Uuid>,
    pub inherited_kind: Option<ResourceBindingKind>,
    pub inherited_revision: Option<String>,
}

impl From<ResourceBindingView> for citadel_bindings::ResourceBinding {
    fn from(value: ResourceBindingView) -> Self {
        Self {
            id: value.id,
            name: value.name,
            kind: value.kind.into(),
            scope: value.scope.into(),
            resource_id: value.resource_id,
            value: value.value,
            secret_id: value.secret_id,
            secret_delivery_mode: value.secret_delivery_mode.map(|item| item.into()),
            target_path: value.target_path,
            is_inherited: value.is_inherited,
            revision: value.revision,
            secret_revision: value.secret_revision,
            inherited_secret_revision: value.inherited_secret_revision,
            inherited_secret_id: value.inherited_secret_id,
            inherited_kind: value.inherited_kind.map(Into::into),
            inherited_revision: value.inherited_revision,
        }
    }
}

impl From<citadel_bindings::ResourceBinding> for ResourceBindingView {
    fn from(value: citadel_bindings::ResourceBinding) -> Self {
        Self {
            id: value.id,
            name: value.name,
            kind: value.kind.into(),
            scope: value.scope.into(),
            resource_id: value.resource_id,
            value: value.value,
            secret_id: value.secret_id,
            secret_delivery_mode: value.secret_delivery_mode.map(|item| item.into()),
            target_path: value.target_path,
            is_inherited: value.is_inherited,
            revision: value.revision,
            secret_revision: value.secret_revision,
            inherited_secret_revision: value.inherited_secret_revision,
            inherited_secret_id: value.inherited_secret_id,
            inherited_kind: value.inherited_kind.map(Into::into),
            inherited_revision: value.inherited_revision,
        }
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResourceBindingsView {
    pub entries: Vec<ResourceBindingView>,
    pub effective_entries: Vec<ResourceBindingView>,
}

impl From<ResourceBindingsView> for citadel_bindings::ResourceBindings {
    fn from(value: ResourceBindingsView) -> Self {
        Self {
            entries: value.entries.into_iter().map(|item| item.into()).collect(),
            effective_entries: value
                .effective_entries
                .into_iter()
                .map(|item| item.into())
                .collect(),
        }
    }
}

impl From<citadel_bindings::ResourceBindings> for ResourceBindingsView {
    fn from(value: citadel_bindings::ResourceBindings) -> Self {
        Self {
            entries: value.entries.into_iter().map(|item| item.into()).collect(),
            effective_entries: value
                .effective_entries
                .into_iter()
                .map(|item| item.into())
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SecretDefinitionView {
    pub id: Uuid,
    pub name: String,
    pub provider_type: SecretProviderType,
    #[schema(required = true)]
    pub credential_id: Option<Uuid>,
    #[schema(required = true)]
    pub external_path: Option<String>,
    #[schema(required = true)]
    pub external_key: Option<String>,
    #[schema(required = true)]
    pub external_version: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub revision: String,
    pub credential_name: Option<String>,
    pub global: bool,
}

impl From<SecretDefinitionView> for citadel_bindings::SecretDefinition {
    fn from(value: SecretDefinitionView) -> Self {
        Self {
            id: value.id,
            name: value.name,
            provider_type: value.provider_type.into(),
            credential_id: value.credential_id,
            external_path: value.external_path,
            external_key: value.external_key,
            external_version: value.external_version,
            created_at: value.created_at,
            updated_at: value.updated_at,
            revision: value.revision,
            credential_name: value.credential_name,
            global: value.global,
        }
    }
}

impl From<citadel_bindings::SecretDefinition> for SecretDefinitionView {
    fn from(value: citadel_bindings::SecretDefinition) -> Self {
        Self {
            id: value.id,
            name: value.name,
            provider_type: value.provider_type.into(),
            credential_id: value.credential_id,
            external_path: value.external_path,
            external_key: value.external_key,
            external_version: value.external_version,
            created_at: value.created_at,
            updated_at: value.updated_at,
            revision: value.revision,
            credential_name: value.credential_name,
            global: value.global,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BindingUseView {
    #[schema(required = true)]
    binding_id: Option<Uuid>,
    #[schema(required = true)]
    secret_id: Option<Uuid>,
    resource_type: String,
    resource_id: Uuid,
    name: String,
}

impl From<citadel_bindings::BindingUse> for BindingUseView {
    fn from(value: citadel_bindings::BindingUse) -> Self {
        Self {
            binding_id: value.binding_id,
            secret_id: value.secret_id,
            resource_type: value.resource_type,
            resource_id: value.resource_id,
            name: value.name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadSopsReview {
    pub names: Vec<String>,
    pub material_revision: i64,
}

#[derive(Serialize, utoipa::ToSchema)]
pub struct WorkloadSopsFile {
    pub revision: Uuid,
    pub content: String,
}
