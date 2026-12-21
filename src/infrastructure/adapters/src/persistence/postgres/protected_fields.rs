//! Only the persistence adapter handles encrypted webhook and channel fields.
use citadel_identity::SecretProtector;
use citadel_primitives::WebhookConfig;
use sqlx::types::Json;

pub(super) type Protector<'a> = Option<&'a dyn SecretProtector>;
const FAILED: &str = "Could not protect or open a stored credential.";

pub(super) fn seal(key: Protector<'_>, value: &str) -> Result<String, &'static str> {
    key.ok_or(FAILED)?
        .protect(value.as_bytes())
        .map_err(|_| FAILED)
}

pub(super) fn open(key: Protector<'_>, envelope: &str) -> Result<String, &'static str> {
    let bytes = key.ok_or(FAILED)?.unprotect(envelope).map_err(|_| FAILED)?;
    std::str::from_utf8(&bytes)
        .map(str::to_owned)
        .map_err(|_| FAILED)
}

pub(super) fn seal_webhook(
    key: Protector<'_>,
    config: Option<&WebhookConfig>,
) -> Result<Option<Json<WebhookConfig>>, &'static str> {
    let mut config = config.cloned();
    if let Some(secret) = config.as_mut().and_then(|hook| hook.secret.as_mut()) {
        *secret = seal(key, secret)?;
    }
    Ok(config.map(Json))
}

pub(super) fn open_webhook(
    key: Protector<'_>,
    mut config: Option<WebhookConfig>,
) -> Result<Option<WebhookConfig>, &'static str> {
    if let Some(secret) = config.as_mut().and_then(|hook| hook.secret.as_mut()) {
        *secret = open(key, secret)?;
    }
    Ok(config)
}

// Stack and Service specs use PascalCase in PostgreSQL. Only transform the
// webhook field, never an unrelated user-supplied "Secret" in a workload.
pub(super) fn seal_spec(
    key: Protector<'_>,
    mut value: serde_json::Value,
) -> Result<serde_json::Value, &'static str> {
    if let Some(serde_json::Value::String(secret)) = value.pointer_mut("/Webhook/Secret") {
        *secret = seal(key, secret)?;
    }
    Ok(value)
}

pub(super) fn open_spec(
    key: Protector<'_>,
    mut value: serde_json::Value,
) -> Result<serde_json::Value, &'static str> {
    if let Some(serde_json::Value::String(secret)) = value.pointer_mut("/Webhook/Secret") {
        *secret = open(key, secret)?;
    }
    Ok(value)
}
