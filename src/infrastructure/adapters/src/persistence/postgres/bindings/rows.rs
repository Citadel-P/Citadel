use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

pub(super) fn source_revision(row: &PgRow) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(row.get::<&str, _>("source_version")))
}

pub(super) fn map_binding(row: PgRow, inherited: bool) -> Result<ResourceBinding, BindingError> {
    let kind = parse_binding_kind(&row.try_get::<String, _>("kind").map_err(storage)?)?;
    Ok(ResourceBinding {
        id: row.try_get("id").map_err(storage)?,
        name: row.try_get("name").map_err(storage)?,
        kind,
        scope: parse_scope(&row.try_get::<String, _>("scope").map_err(storage)?)?,
        resource_id: row.try_get("resourceid").map_err(storage)?,
        value: if kind == ResourceBindingKind::Variable {
            row.try_get("value").map_err(storage)?
        } else {
            None
        },
        secret_id: row.try_get("secretid").map_err(storage)?,
        secret_delivery_mode: row
            .try_get::<Option<String>, _>("secretdeliverymode")
            .map_err(storage)?
            .map(|v| parse_delivery(&v))
            .transpose()?,
        target_path: row.try_get("targetpath").map_err(storage)?,
        is_inherited: inherited,
        revision: row.get("evidence"),
        secret_revision: (kind == ResourceBindingKind::Secret).then(|| source_revision(&row)),
        inherited_secret_revision: None,
        inherited_secret_id: None,
        inherited_kind: None,
        inherited_revision: None,
    })
}

pub(super) fn map_secret_definition(row: PgRow) -> Result<SecretDefinition, BindingError> {
    Ok(SecretDefinition {
        id: row.try_get("id").map_err(storage)?,
        name: row.try_get("name").map_err(storage)?,
        provider_type: parse_provider_type(
            &row.try_get::<String, _>("providertype").map_err(storage)?,
        )?,
        credential_id: row.try_get("credentialid").map_err(storage)?,
        external_path: row.try_get("externalpath").map_err(storage)?,
        external_key: row.try_get("externalkey").map_err(storage)?,
        external_version: row.try_get("externalversion").map_err(storage)?,
        revision: source_revision(&row),
        credential_name: row.try_get("credentialname").map_err(storage)?,
        global: row.try_get("isglobal").map_err(storage)?,
        updated_at: row.try_get("updatedat").map_err(storage)?,
        created_at: row.try_get("createdat").map_err(storage)?,
    })
}

pub(super) fn parse_binding_kind(v: &str) -> Result<ResourceBindingKind, BindingError> {
    match v {
        "Variable" => Ok(ResourceBindingKind::Variable),
        "Secret" => Ok(ResourceBindingKind::Secret),
        _ => Err(BindingError::Storage(format!(
            "Unknown binding kind '{v}'."
        ))),
    }
}

pub(super) fn parse_scope(v: &str) -> Result<ResourceBindingScope, BindingError> {
    match v {
        "Global" => Ok(ResourceBindingScope::Global),
        "Stack" => Ok(ResourceBindingScope::Stack),
        "Deployment" => Ok(ResourceBindingScope::Deployment),
        "SwarmService" => Ok(ResourceBindingScope::SwarmService),
        _ => Err(BindingError::Storage(format!(
            "Unknown binding scope '{v}'."
        ))),
    }
}

pub(super) fn parse_delivery(v: &str) -> Result<SecretDeliveryMode, BindingError> {
    match v {
        "EnvironmentVariable" => Ok(SecretDeliveryMode::EnvironmentVariable),
        _ => Err(BindingError::Storage(format!(
            "Unknown Secret delivery mode '{v}'."
        ))),
    }
}

pub(super) fn parse_provider_type(v: &str) -> Result<SecretProviderType, BindingError> {
    match v {
        "InternalEncrypted" => Ok(SecretProviderType::InternalEncrypted),
        "Infisical" => Ok(SecretProviderType::Infisical),
        "Doppler" => Ok(SecretProviderType::Doppler),
        "VaultCompatibleKvV2" => Ok(SecretProviderType::VaultCompatibleKvV2),
        _ => Err(BindingError::Storage(format!(
            "Unknown Secret provider type '{v}'."
        ))),
    }
}
