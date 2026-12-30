use crate::api::resources::bindings::spec::ResourceBindingScope;
use crate::api::resources::credentials::requests::CredentialMaterial;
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
    External {
        reference: TestExternalSecretInput,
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

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExternalSecretInput {
    pub name: String,
    pub reference: TestExternalSecretInput,
}
impl From<ExternalSecretInput> for citadel_bindings::ExternalSecretInput {
    fn from(v: ExternalSecretInput) -> Self {
        Self {
            name: v.name,
            reference: v.reference.into(),
        }
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExternalSecretPatch {
    pub expected: String,
    pub confirm_impact: bool,
    pub name: Option<String>,
    #[serde(default, deserialize_with = "replacement")]
    #[schema(value_type = TestExternalSecretInput, required = false)]
    pub reference: Option<TestExternalSecretInput>,
}
fn replacement<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<TestExternalSecretInput>, D::Error> {
    TestExternalSecretInput::deserialize(d).map(Some)
}
impl From<ExternalSecretPatch> for citadel_bindings::ExternalSecretPatch {
    fn from(v: ExternalSecretPatch) -> Self {
        Self {
            name: v.name,
            expected: v.expected,
            confirm_impact: v.confirm_impact,
            reference: v.reference.map(Into::into),
        }
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(tag = "method", deny_unknown_fields)]
pub enum ProviderSettings {
    VaultKvV2 {
        destination: String,
        #[serde(rename = "mountPath")]
        mount_path: String,
    },
    Infisical {
        destination: String,
        project: String,
        environment: String,
    },
    Doppler {
        project: String,
        config: String,
    },
}
impl From<ProviderSettings> for citadel_credentials::Scope {
    fn from(s: ProviderSettings) -> Self {
        use citadel_credentials::Method;
        match s {
            ProviderSettings::VaultKvV2 {
                destination,
                mount_path,
            } => Self {
                method: Method::VaultKvV2,
                destination,
                mount_path: Some(mount_path),
                project: None,
                environment: None,
                config: None,
            },
            ProviderSettings::Infisical {
                destination,
                project,
                environment,
            } => Self {
                method: Method::Infisical,
                destination,
                mount_path: None,
                project: Some(project),
                environment: Some(environment),
                config: None,
            },
            ProviderSettings::Doppler { project, config } => Self {
                method: Method::Doppler,
                destination: "https://api.doppler.com".into(),
                mount_path: None,
                project: Some(project),
                environment: None,
                config: Some(config),
            },
        }
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum TestSecretProviderInput {
    Stored {
        #[serde(rename = "credentialId")]
        credential_id: Uuid,
    },
    New {
        scope: ProviderSettings,
        material: CredentialMaterial,
    },
    Replacement {
        #[serde(rename = "credentialId")]
        credential_id: Uuid,
        material: CredentialMaterial,
        #[serde(rename = "vaultScope")]
        vault_scope: Option<ProviderSettings>,
    },
}
impl From<TestSecretProviderInput> for citadel_bindings::TestSecretProviderInput {
    fn from(input: TestSecretProviderInput) -> Self {
        match input {
            TestSecretProviderInput::Stored { credential_id } => Self::Stored(credential_id),
            TestSecretProviderInput::New { scope, material } => {
                Self::New(scope.into(), material.into())
            }
            TestSecretProviderInput::Replacement {
                credential_id,
                material,
                vault_scope,
            } => Self::Replacement {
                credential_id,
                material: material.into(),
                vault_scope: vault_scope.map(Into::into),
            },
        }
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(tag = "method", deny_unknown_fields)]
pub enum TestExternalSecretInput {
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
    Infisical {
        #[serde(rename = "credentialId")]
        credential_id: Uuid,
        #[serde(rename = "externalPath", default = "root_folder")]
        external_path: String,
        #[serde(rename = "externalKey")]
        external_key: String,
    },
    Doppler {
        #[serde(rename = "credentialId")]
        credential_id: Uuid,
        #[serde(rename = "externalKey")]
        external_key: String,
    },
}
fn root_folder() -> String {
    "/".into()
}
impl From<TestExternalSecretInput> for citadel_bindings::ExternalReference {
    fn from(input: TestExternalSecretInput) -> Self {
        match input {
            TestExternalSecretInput::VaultKvV2 {
                credential_id,
                external_path,
                external_key,
                external_version,
            } => Self::VaultKvV2(citadel_bindings::VaultReference {
                credential_id,
                external_path,
                external_key,
                external_version,
            }),
            TestExternalSecretInput::Infisical {
                credential_id,
                external_path,
                external_key,
            } => Self::Infisical {
                credential_id,
                folder: external_path,
                key: external_key,
            },
            TestExternalSecretInput::Doppler {
                credential_id,
                external_key,
            } => Self::Doppler {
                credential_id,
                key: external_key,
            },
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

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewWorkloadSopsInput {
    pub row_version: i64,
    pub credential_id: Uuid,
}
