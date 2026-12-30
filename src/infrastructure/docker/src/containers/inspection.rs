use crate::client::DockerClient;
use citadel_contracts::citadel::shared_models::v1::ContainerStateType;
use citadel_platforms::{
    RuntimeCapabilityError, RuntimeErrorKind, containers::ContainerInspectionPort,
};
pub use citadel_primitives::SOPS_ENV_LABEL;
use futures_util::future::BoxFuture;
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

/// Terminal trust follows the immutable container configuration, including after a grant is revoked.
pub fn terminal_requires_administrator(document: &Value) -> bool {
    let host = &document["HostConfig"];
    !host.is_object()
        || document["Mounts"]
            .as_array()
            .is_none_or(|mounts| mounts.iter().any(|m| m["Type"] == "bind"))
        || host["Privileged"] == true
        || host["NetworkMode"] == "host"
        || ["Devices", "DeviceRequests", "DeviceCgroupRules"]
            .iter()
            .any(|key| {
                host[*key]
                    .as_array()
                    .is_some_and(|values| !values.is_empty())
            })
}
impl ContainerInspectionPort for DockerClient {
    fn processes<'a>(
        &'a self,
        id: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<citadel_platforms::containers::ContainerProcesses, RuntimeCapabilityError>,
    > {
        Box::pin(async move {
            tokio::select! {
                biased;
                () = cancel.cancelled() => Err(RuntimeCapabilityError::new(RuntimeErrorKind::Cancelled, "operation cancelled", false)),
                result = self.container_processes(id) => result.map_err(crate::client::runtime::normalize_docker_error),
            }
        })
    }

    fn inspection<'a>(
        &'a self,
        id: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Value, RuntimeCapabilityError>> {
        Box::pin(async move {
            let document = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(RuntimeCapabilityError::new(RuntimeErrorKind::Cancelled, "operation cancelled", false)),
                result = self.inspect_container_document(id) => result.map_err(crate::client::runtime::normalize_docker_error)?,
            };
            let restricted = terminal_requires_administrator(&document);
            let mut document = document;
            document["TerminalRequiresAdministrator"] = Value::Bool(restricted);
            document["HealthMetadataObserved"] =
                Value::Bool(document.get("Config").is_some_and(Value::is_object));
            map_inspection(document, id)
        })
    }
}
pub fn invalid(message: &str) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(RuntimeErrorKind::Conflict, message, false)
}

/// A SOPS file can supply arbitrary names. The immutable container label
/// remains authoritative after the file is replaced or disconnected.
pub fn redact_protected_entry(entry: &mut String) {
    if let Some(index) = entry.find('=') {
        entry.truncate(index + 1);
        entry.push_str("********");
    }
}

/// Preserve dictionary keys (labels, paths, port names, network names), unlike
/// indiscriminately camel-casing every JSON key. Agent/protobuf containers and
/// Docker responses have the same information but different collection wrappers.
pub fn map_inspection(document: Value, expected_id: &str) -> Result<Value, RuntimeCapabilityError> {
    let mut result = normalize(document, "");
    let protected = result["config"]["labels"][SOPS_ENV_LABEL] == "true";
    if protected
        && let Some(error) = result.pointer_mut("/state/error")
        && error.as_str().is_some_and(|s| !s.is_empty())
    {
        *error = Value::String("********".into());
    }
    let secrets = result
        .pointer("/config/env")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str()?.split_once('='))
        .filter(|(name, value)| {
            !protected
                && !value.is_empty()
                && citadel_primitives::is_sensitive_environment_name(name)
        })
        .map(|(_, value)| value.to_owned())
        .collect::<Vec<_>>();
    if let Some(logs) = result
        .pointer_mut("/state/health/log")
        .and_then(Value::as_array_mut)
    {
        if logs.len() > 5 {
            logs.drain(..logs.len() - 5);
        }
        for log in logs {
            if let Some(output) = log.get_mut("output") {
                redact_health_text(output, &secrets, protected);
            }
        }
    }
    if let Some(command) = result
        .pointer_mut("/config/healthcheck/test")
        .and_then(Value::as_array_mut)
    {
        for (i, argument) in command.iter_mut().enumerate() {
            redact_health_text(argument, &secrets, protected && i > 0);
        }
    }
    if result["id"].as_str() != Some(expected_id) {
        return Err(invalid(
            "Container identity changed. Refresh inventory before inspecting.",
        ));
    }
    if let Some(environment) = result
        .pointer_mut("/config/env")
        .and_then(Value::as_array_mut)
    {
        for entry in environment {
            if let Value::String(entry) = entry
                && (protected
                    || entry.split_once('=').is_some_and(|(name, value)| {
                        !value.is_empty() && citadel_primitives::is_sensitive_environment_name(name)
                    }))
            {
                redact_protected_entry(entry);
            }
        }
    }
    if let Some(status) = result.pointer_mut("/state/status") {
        if let Some(value) = status.as_i64() {
            *status = Value::String(
                i32::try_from(value)
                    .ok()
                    .and_then(|value| ContainerStateType::try_from(value).ok())
                    .unwrap_or(ContainerStateType::Unknown)
                    .as_str_name()
                    .into(),
            );
        } else if let Some(value) = status.as_str() {
            let mut chars = value.chars();
            *status = Value::String(chars.next().map_or_else(String::new, |first| {
                first.to_ascii_uppercase().to_string() + chars.as_str()
            }));
        }
    }
    // Missing mount information is unknown, not proof that a container has no
    // storage. Backup discovery must be able to reject incomplete inspection.
    // Agent repeated fields already serialize a known empty mount list as [].
    for key in ["args", "execIDs"] {
        if result[key].is_null() {
            result[key] = Value::Array(vec![]);
        }
    }
    Ok(result)
}

fn redact_health_text(value: &mut Value, secrets: &[String], protected: bool) {
    if protected {
        *value = Value::String("********".into());
        return;
    }
    if let Some(text) = value.as_str() {
        let mut text = text.to_owned();
        for secret in secrets {
            text = text.replace(secret, "********");
        }
        *value = Value::String(text.chars().take(4096).collect());
    }
}

fn normalize(value: Value, context: &str) -> Value {
    match value {
        Value::Array(items) if context == "networks" => Value::Object(
            items
                .into_iter()
                .filter_map(|mut entry| {
                    let key = entry.get_mut("key")?.take().as_str()?.to_owned();
                    let value = entry.get_mut("value")?.take();
                    Some((key, normalize(value, "endpoint")))
                })
                .collect(),
        ),
        Value::Array(items) => {
            Value::Array(items.into_iter().map(|item| normalize(item, "")).collect())
        }
        Value::Object(map)
            if matches!(
                context,
                "labels"
                    | "annotations"
                    | "storageOpt"
                    | "tmpfs"
                    | "sysctls"
                    | "options"
                    | "driverOpts"
                    | "data"
                    | "logOptions"
            ) =>
        {
            Value::Object(map)
        }
        Value::Object(map) if matches!(context, "exposedPorts" | "volumes") => {
            Value::Array(map.into_iter().map(|(key, _)| Value::String(key)).collect())
        }
        Value::Object(map) if matches!(context, "ports" | "portBindings" | "networks") => {
            Value::Object(
                map.into_iter()
                    .map(|(name, mut value)| {
                        if context != "networks"
                            && let Some(bindings) = value.get_mut("host_port_binding")
                        {
                            value = bindings.take();
                        }
                        (name, normalize(value, ""))
                    })
                    .collect(),
            )
        }
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    let key = field_name(&key);
                    let child = if context == "logConfig" && key == "config" {
                        "logOptions"
                    } else {
                        &key
                    };
                    let value = normalize(value, child);
                    (key, value)
                })
                .collect::<Map<_, _>>(),
        ),
        value => value,
    }
}

fn field_name(name: &str) -> String {
    // Acronyms whose public property spelling differs from protobuf snake_case.
    const ACRONYMS: &[&str] = &[
        "execIDs",
        "containerIDFile",
        "sandboxID",
        "endpointID",
        "networkID",
        "hostIP",
        "dnsNames",
        "linkLocalIPs",
        "secondaryIPAddresses",
        "secondaryIPv6Addresses",
        "globalIPv6Address",
        "globalIPv6PrefixLen",
        "linkLocalIPv6Address",
        "linkLocalIPv6PrefixLen",
        "kernelMemoryTCP",
        "utsMode",
        "ioMaximumBandwidth",
        "oomKilled",
        "rw",
        "tty",
        "ipAddress",
        "ipPrefixLen",
        "ipv6Gateway",
        "ipv4Address",
        "ipv6Address",
        "ipamConfig",
        "dns",
        "dnsOptions",
        "dnsSearch",
    ];
    if let Some(key) = ACRONYMS.iter().find(|key| {
        key.bytes().map(|b| b.to_ascii_lowercase()).eq(name
            .bytes()
            .filter(|b| *b != b'_')
            .map(|b| b.to_ascii_lowercase()))
    }) {
        return (*key).into();
    }
    let mut chars = name.chars();
    let mut result = chars
        .next()
        .map_or_else(String::new, |first| first.to_ascii_lowercase().to_string());
    let mut uppercase = false;
    for ch in chars {
        if ch == '_' {
            uppercase = true;
        } else {
            result.push(if uppercase {
                ch.to_ascii_uppercase()
            } else {
                ch
            });
            uppercase = false;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sops_masks_arbitrary_environment_names_and_probe_details() {
        let document = json!({
            "Id":"abc",
            "Config":{
                "Labels":{(SOPS_ENV_LABEL):"true"},
                "Env":["APP_MODE=private=value\nmore", "EMPTY="],
                "Healthcheck":{"Test":["CMD-SHELL","check private"]}
            },
            "State":{"Error":"private", "Health":{"Log":[{"Output":"private","ExitCode":1}]}}
        });
        let result = map_inspection(document, "abc").unwrap();
        assert_eq!(
            result["config"]["env"],
            json!(["APP_MODE=********", "EMPTY=********"])
        );
        assert_eq!(result["state"]["health"]["log"][0]["exitCode"], 1);
        assert!(!result.to_string().contains("private"));
        assert_eq!(map_inspection(result.clone(), "abc").unwrap(), result);
    }

    #[test]
    fn terminal_trust_uses_effective_mounts_and_namespaces_without_a_live_grant() {
        let mut doc = json!({"HostConfig":{"NetworkMode":"bridge"},"Mounts":[{"Type":"volume"}]});
        assert!(!terminal_requires_administrator(&doc));
        doc["HostConfig"]["NetworkMode"] = json!("host");
        assert!(terminal_requires_administrator(&doc));
        doc["HostConfig"]["NetworkMode"] = json!("bridge");
        doc["Mounts"] = json!([{"Type":"bind"}]);
        assert!(terminal_requires_administrator(&doc));
        assert!(terminal_requires_administrator(&Value::Null));
    }
}
