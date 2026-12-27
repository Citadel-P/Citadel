//! Only direct, complete service environment assignments are eligible for
//! private values. The native renderer checks that the assignment actually
//! wins after file merging, profiles, dotenv expansion and path translation.
use super::capture::control;
use citadel_stacks::{StackError, host::Capture};
use serde_yaml_ng::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Consumers = BTreeMap<String, Vec<(String, String)>>;

fn variable(text: &str) -> Option<&str> {
    let expression = text.strip_prefix("${")?.strip_suffix('}')?;
    let end = expression.find([':', '?', '-']).unwrap_or(expression.len());
    let (name, default) = expression.split_at(end);
    if name.is_empty()
        || name.len() > 128
        || name.starts_with(|c: char| c.is_ascii_digit())
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || control(&name.to_ascii_uppercase())
        || name.eq_ignore_ascii_case("COMPOSE_PROJECT_NAME")
        || default.contains(['$', '{', '}'])
        || !(default.is_empty()
            || [":?", "?", ":-", "-"]
                .iter()
                .any(|op| default.starts_with(op)))
    {
        return None;
    }
    Some(name)
}

fn inspect(value: &Value, blocked: &mut BTreeSet<String>) {
    match value {
        Value::Mapping(m) => {
            for (k, v) in m {
                inspect(k, blocked);
                inspect(v, blocked);
            }
        }
        Value::Sequence(items) => {
            for item in items {
                inspect(item, blocked);
            }
        }
        Value::String(text) => exclude(text, blocked),
        _ => (),
    }
}
fn exclude(text: &str, blocked: &mut BTreeSet<String>) {
    // A conservative veto only. This never introduces a destination.
    for part in text.split("$$").flat_map(|s| s.split('$').skip(1)) {
        let key = part
            .trim_start_matches('{')
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");
        if !key.is_empty() {
            blocked.insert(key.to_ascii_lowercase());
        }
    }
}
#[derive(Default)]
pub(super) struct Candidates {
    pub slots: Consumers,
    pub blocked: BTreeSet<String>,
    /// A true value means that an explicit empty assignment also fails.
    pub required: BTreeMap<String, bool>,
}

pub(super) fn candidates(source: &Capture) -> Result<Candidates, StackError> {
    let mut required = BTreeMap::new();
    let mut blocked = BTreeSet::new();
    let mut slots = Consumers::new();
    let mut seen = BTreeSet::new();
    for input in &source.inputs {
        let Some(text) = input.contents.as_deref() else {
            continue;
        };
        if input.role != "compose" {
            exclude(text, &mut blocked);
            continue;
        }
        let mut yaml: Value =
            serde_yaml_ng::from_str(text).map_err(|_| StackError::ProjectIdentityChanged)?;
        yaml.apply_merge()
            .map_err(|_| StackError::ProjectIdentityChanged)?;
        if let Some(services) = yaml.get_mut("services").and_then(Value::as_mapping_mut) {
            for (name, service) in services {
                let Some(name) = name.as_str() else {
                    continue;
                };
                let Some(env) = service.get_mut("environment") else {
                    continue;
                };
                let mut register = |key: &str, value: &str| -> Result<bool, StackError> {
                    let Some(var) = variable(value) else {
                        return Ok(false);
                    };
                    let op = &value[2 + var.len()..value.len() - 1];
                    if op.is_empty() || op.starts_with('?') || op.starts_with(":?") {
                        *required.entry(var.to_owned()).or_default() |= op.starts_with(":?");
                    }
                    let slot = (name.to_owned(), key.to_owned());
                    if !seen.insert(slot.clone()) {
                        return Err(StackError::Conflict(
                            "Review duplicate private environment destinations.".into(),
                        ));
                    }
                    slots.entry(var.to_owned()).or_default().push(slot);
                    Ok(true)
                };
                match env {
                    Value::Mapping(map) => {
                        for (key, value) in map {
                            if let (Some(key), Some(text)) = (key.as_str(), value.as_str())
                                && register(key, text)?
                            {
                                *value = Value::Null;
                            }
                        }
                    }
                    Value::Sequence(items) => {
                        for item in items {
                            if let Some((key, text)) = item.as_str().and_then(|v| v.split_once('='))
                                && register(key, text)?
                            {
                                *item = Value::Null;
                            }
                        }
                    }
                    _ => return Err(StackError::ProjectIdentityChanged),
                }
            }
        }
        inspect(&yaml, &mut blocked);
    }
    let mut spellings = BTreeSet::new();
    if slots.len() > 128
        || slots
            .keys()
            .any(|k| !spellings.insert(k.to_ascii_lowercase()))
    {
        return Err(StackError::Conflict(
            "Use unique environment binding names.".into(),
        ));
    }
    slots.retain(|name, _| !blocked.contains(&name.to_ascii_lowercase()));
    if blocked.len() > 1024 {
        return Err(StackError::Conflict(
            "Too many interpolation references.".into(),
        ));
    }
    required.retain(|name, _| slots.contains_key(name));
    Ok(Candidates {
        slots,
        blocked,
        required,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escaped_dollars_do_not_shadow_a_real_consumer() {
        let mut blocked = BTreeSet::new();
        exclude(
            "$$SAVE $${LITERAL} $$$EXPOSED ${OUTER:-${INNER}}",
            &mut blocked,
        );
        assert_eq!(
            blocked,
            BTreeSet::from(["exposed".into(), "inner".into(), "outer".into()])
        );
    }
    #[test]
    fn only_a_whole_environment_value_can_introduce_a_binding() {
        assert_eq!(variable("${API_KEY:?required}"), Some("API_KEY"));
        for value in [
            "$API_KEY",
            "$${API_KEY}",
            "${HOME}",
            "${DOCKER_HOST}",
            "${A:-${B}}",
            "prefix${API_KEY}",
            "${KEY:+enabled}",
        ] {
            assert!(variable(value).is_none());
        }
    }
}
