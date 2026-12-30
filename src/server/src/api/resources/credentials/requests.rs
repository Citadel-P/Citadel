use citadel_primitives::PatchField;
use serde::Deserialize;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Deserialize, utoipa::ToSchema)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum Authentication {
    Anonymous {},
    Credential {
        #[serde(rename = "credentialId")]
        credential_id: Uuid,
    },
}
impl Authentication {
    pub fn id(self) -> Option<Uuid> {
        match self {
            Self::Anonymous {} => None,
            Self::Credential { credential_id } => Some(credential_id),
        }
    }
}
pub fn reference(value: PatchField<Authentication>) -> PatchField<Uuid> {
    match value {
        PatchField::Missing => PatchField::Missing,
        PatchField::Value(Authentication::Anonymous {}) => PatchField::Null,
        PatchField::Value(Authentication::Credential { credential_id }) => {
            PatchField::Value(credential_id)
        }
        PatchField::Null => unreachable!("null rejected by deserializer"),
    }
}
pub fn authentication_patch<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<PatchField<Authentication>, D::Error> {
    Authentication::deserialize(d).map(PatchField::Value)
}
#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize, utoipa::ToSchema)]
pub enum CredentialMethod {
    Basic,
    Token,
    SshKey,
    DockerHub,
    GitHub,
    Custom,
    VaultKvV2,
    Infisical,
    Doppler,
    SopsAge,
}
macro_rules! methods{
    ($($m:ident),*)=>{
        impl From<CredentialMethod> for citadel_credentials::Method{
            fn from(v:CredentialMethod)->Self{match v{$(CredentialMethod::$m=>Self::$m,)*}}
        }
        impl From<citadel_credentials::Method> for CredentialMethod{
            fn from(v:citadel_credentials::Method)->Self{match v{$(citadel_credentials::Method::$m=>Self::$m,)*}}
        }
    }
}
methods!(
    Basic, Token, SshKey, DockerHub, GitHub, Custom, VaultKvV2, Infisical, Doppler, SopsAge
);

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialMaterial {
    #[schema(write_only)]
    pub username: Option<String>,
    #[schema(write_only)]
    pub secret: String,
}
impl From<CredentialMaterial> for citadel_credentials::Material {
    fn from(v: CredentialMaterial) -> Self {
        Self {
            username: v.username,
            secret: v.secret,
        }
    }
}
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialInput {
    pub name: String,
    pub description: Option<String>,
    pub method: CredentialMethod,
    pub destination: String,
    pub project: Option<String>,
    pub environment: Option<String>,
    pub config: Option<String>,
    pub mount_path: Option<String>,
    pub material: CredentialMaterial,
    #[serde(default)]
    pub tag_ids: Vec<Uuid>,
}
impl From<CredentialInput> for citadel_credentials::CreateCredential {
    fn from(v: CredentialInput) -> Self {
        Self {
            name: v.name,
            description: v.description,
            scope: citadel_credentials::Scope {
                project: v.project,
                environment: v.environment,
                config: v.config,
                mount_path: v.mount_path,
                method: v.method.into(),
                destination: v.destination,
            },
            material: v.material.into(),
            tag_ids: v.tag_ids,
        }
    }
}
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialPatch {
    pub row_version: i64,
    pub name: Option<String>,
    #[serde(default)]
    #[schema(value_type=Option<String>,required=false)]
    pub description: PatchField<String>,
    pub tag_ids: Option<Vec<Uuid>>,
}
impl From<CredentialPatch> for citadel_credentials::UpdateCredential {
    fn from(v: CredentialPatch) -> Self {
        Self {
            row_version: v.row_version,
            name: v.name,
            description: v.description,
            tag_ids: v.tag_ids,
        }
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplaceCredentialMaterial {
    pub row_version: i64,
    pub material: Option<CredentialMaterial>,
    pub destination: Option<String>,
    pub mount_path: Option<String>,
    #[serde(default)]
    pub confirm_redirect: bool,
}
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteCredentialsInput {
    pub ids: Vec<Uuid>,
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialTestInput {
    pub target_id: Uuid,
}
