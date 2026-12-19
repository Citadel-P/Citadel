use crate::api::resources::bindings::spec::ResourceBindingScope;
use citadel_primitives::PatchField;
use citadel_primitives::ResourceType;
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InternalSecretInput {
    pub(crate) name: String,
    #[schema(write_only)]
    pub(crate) value: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SecretScopeQuery {
    #[serde(default)]
    pub(crate) include_unassigned: bool,
    pub(crate) scope: Option<ResourceBindingScope>,
    pub(crate) resource_id: Option<Uuid>,
    pub(crate) target_resource_type: Option<ResourceType>,
    pub(crate) target_resource_id: Option<Uuid>,
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum BindingSourceInput {
    Variable {
        value: String,
    },
    Existing {
        #[serde(rename = "secretId")]
        secret_id: Uuid,
    },
    Encrypted {
        #[schema(write_only)]
        value: String,
    },
    VaultKvV2 {
        #[serde(rename = "credentialId")]
        credential_id: Uuid,
        #[serde(rename = "externalPath")]
        external_path: String,
        #[serde(rename = "externalKey")]
        external_key: String,
        #[serde(rename = "externalVersion")]
        external_version: Option<i32>,
    },
}
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindingInput {
    pub name: String,
    pub source: BindingSourceInput,
    pub id: Option<Uuid>,
    pub expected: Option<String>,
    pub inherited: Option<String>,
    pub incoming: Option<String>,
}
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteBinding {
    pub expected: String,
    pub inherited: Option<String>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExternalSecretInput {
    pub name: String,
    pub credential_id: Uuid,
    pub external_path: String,
    pub external_key: String,
    pub external_version: Option<i32>,
}

impl From<ExternalSecretInput> for citadel_bindings::ExternalSecretInput {
    fn from(value: ExternalSecretInput) -> Self {
        Self {
            name: value.name,
            credential_id: value.credential_id,
            external_path: value.external_path,
            external_key: value.external_key,
            external_version: value.external_version,
        }
    }
}

impl From<citadel_bindings::ExternalSecretInput> for ExternalSecretInput {
    fn from(value: citadel_bindings::ExternalSecretInput) -> Self {
        Self {
            name: value.name,
            credential_id: value.credential_id,
            external_path: value.external_path,
            external_key: value.external_key,
            external_version: value.external_version,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExternalSecretPatch {
    /// Current secret definition revision, including the linked credential.
    pub expected: String,
    #[serde(default)]
    pub confirm_impact: bool,
    pub name: Option<String>,
    pub credential_id: Option<Uuid>,
    pub external_path: Option<String>,
    pub external_key: Option<String>,
    #[serde(default)]
    #[schema(value_type = Option<i32>, required = false)]
    pub external_version: PatchField<i32>,
}

impl From<ExternalSecretPatch> for citadel_bindings::ExternalSecretPatch {
    fn from(value: ExternalSecretPatch) -> Self {
        Self {
            name: value.name,
            expected: value.expected,
            confirm_impact: value.confirm_impact,
            credential_id: value.credential_id,
            external_path: value.external_path,
            external_key: value.external_key,
            external_version: value.external_version,
        }
    }
}

impl From<citadel_bindings::ExternalSecretPatch> for ExternalSecretPatch {
    fn from(value: citadel_bindings::ExternalSecretPatch) -> Self {
        Self {
            name: value.name,
            expected: value.expected,
            confirm_impact: value.confirm_impact,
            credential_id: value.credential_id,
            external_path: value.external_path,
            external_key: value.external_key,
            external_version: value.external_version,
        }
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestSecretProviderInput {
    pub credential_id: Option<Uuid>,
    pub address: String,
    pub mount_path: String,
    #[schema(write_only)]
    pub token: Option<String>,
}

impl From<TestSecretProviderInput> for citadel_bindings::TestSecretProviderInput {
    fn from(value: TestSecretProviderInput) -> Self {
        Self {
            credential_id: value.credential_id,
            address: value.address,
            mount_path: value.mount_path,
            token: value.token,
        }
    }
}

impl From<citadel_bindings::TestSecretProviderInput> for TestSecretProviderInput {
    fn from(value: citadel_bindings::TestSecretProviderInput) -> Self {
        Self {
            credential_id: value.credential_id,
            address: value.address,
            mount_path: value.mount_path,
            token: value.token,
        }
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestExternalSecretInput {
    pub credential_id: Uuid,
    pub external_path: String,
    pub external_key: String,
    pub external_version: Option<i32>,
}

impl From<TestExternalSecretInput> for citadel_bindings::VaultReference {
    fn from(value: TestExternalSecretInput) -> Self {
        Self {
            credential_id: value.credential_id,
            external_path: value.external_path,
            external_key: value.external_key,
            external_version: value.external_version,
        }
    }
}

impl From<citadel_bindings::VaultReference> for TestExternalSecretInput {
    fn from(value: citadel_bindings::VaultReference) -> Self {
        Self {
            credential_id: value.credential_id,
            external_path: value.external_path,
            external_key: value.external_key,
            external_version: value.external_version,
        }
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(untagged)]
pub enum AccessTest {
    Saved(SavedSecretTest),
    Candidate(TestExternalSecretInput),
}
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedSecretTest {
    pub secret_id: Uuid,
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReplaceInternalSecretInput {
    pub(crate) expected: String,
    pub(crate) confirm_impact: bool,
    #[schema(write_only)]
    pub(crate) value: String,
}
