use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroize;

#[derive(Debug, thiserror::Error)]
pub enum CredentialError {
    #[error("{0}")]
    Validation(String),
    #[error("Credential not found")]
    NotFound,
    #[error("Access denied")]
    Denied,
    #[error("{0}")]
    Conflict(String),
    #[error("Credential material is unavailable")]
    Credential,
    #[error("Credential storage failed")]
    Storage,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Method {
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

impl Method {
    pub fn is_secret_provider(self) -> bool {
        self.usage() == "SecretProvider"
    }
    pub fn is_private(self) -> bool {
        self.is_secret_provider() || self == Self::SopsAge
    }
    pub fn usage(self) -> &'static str {
        match self {
            Self::Basic | Self::Token | Self::SshKey => "Git",
            Self::Custom | Self::GitHub | Self::DockerHub => "Registry",
            Self::VaultKvV2 | Self::Infisical | Self::Doppler => "SecretProvider",
            Self::SopsAge => "Sops",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::Token => "Token",
            Self::SshKey => "SshKey",
            Self::DockerHub => "DockerHub",
            Self::GitHub => "GitHub",
            Self::Custom => "Custom",
            Self::VaultKvV2 => "VaultKvV2",
            Self::Infisical => "Infisical",
            Self::Doppler => "Doppler",
            Self::SopsAge => "SopsAge",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Scope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,

    pub mount_path: Option<String>,
    pub method: Method,
    pub destination: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub username: Option<String>,
    pub secret: String,
}
impl Drop for Material {
    fn drop(&mut self) {
        self.username.zeroize();
        self.secret.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtectedPayload {
    pub id: Uuid,
    pub scope: Scope,
    pub revision: i64,
    pub material: Material,
}

pub struct SealedCredential {
    pub scope: Scope,
    pub revision: i64,
    pub envelope: String,
}
