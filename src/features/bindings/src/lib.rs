#![forbid(unsafe_code)]
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
mod model;
pub use model::{
    BindingUse, BindingValidation, ResourceBinding, ResourceBindingKind, ResourceBindingScope,
    ResourceBindings, SecretDefinition, SecretDeliveryMode, SecretProviderType, SecretUseScope,
};
mod commands;
pub use commands::{
    BindingChange, BindingEntry, BindingSource, ExternalSecretInput, ExternalSecretPatch,
};
mod validation;
pub use validation::validate_binding;

mod repository;
pub use repository::{BindingMutation, BindingRepository};
mod error;
mod reference;
pub use error::{BindingError, SecretValueError};
pub use reference::ExternalReference;
mod name_validation;
use name_validation::validate_name;
pub use repository::SecretProtector;
mod service;
pub use service::SecretService;
pub mod secret_providers;
pub mod sops;
pub use secret_providers::{
    SecretProviderTester, SecretTestResult, TestSecretProviderInput, VaultReference,
};
