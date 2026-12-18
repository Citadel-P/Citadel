use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
pub enum RegistryKind {
    Custom,
    DockerHub,
    GitHub,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
pub enum RegistryOwnerKind {
    User,
    Organization,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
#[serde(tag = "$type", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum RegistrySpec {
    Custom {
        #[serde(skip_serializing_if = "Option::is_none", rename = "nameSpace")]
        name_space: Option<String>,
    },
    DockerHub {
        #[serde(rename = "nameSpace", skip_serializing_if = "Option::is_none")]
        name_space: Option<String>,
    },
    GitHub {
        #[serde(rename = "nameSpace")]
        name_space: String,
        #[serde(rename = "ownerKind")]
        owner_kind: RegistryOwnerKind,
    },
}
