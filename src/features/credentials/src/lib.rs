#![forbid(unsafe_code)]
mod commands;
mod model;
pub mod permissions;
mod read_models;
mod repository;
mod service;
mod validation;

pub use commands::{ConfigureVault, CreateCredential, CredentialTest, UpdateCredential};
use model::ProtectedPayload;
pub use model::{CredentialError, Material, Method, Scope, SealedCredential};
pub use read_models::{Credential, CredentialUse};
pub use repository::{CredentialProtector, CredentialRepository, RegistryLogin};
pub use service::CredentialService;
pub use validation::{git_remote, registry_authority, validate_target};
