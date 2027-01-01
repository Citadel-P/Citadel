//! Public, bounded values which may cross Script and workflow boundaries.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub type ParameterValues = BTreeMap<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ParameterType {
    String,
    Number,
    Boolean,
    #[serde(rename = "string[]")]
    Strings,
}

fn public_text(s: &str) -> bool {
    if s.len() > 4096 || s.contains('\0') || crate::redaction::redact_logs(s) != s {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if lower.contains("private key-----")
        || lower.contains("x-amz-signature=")
        || lower.contains("bearer ")
        || lower.contains("bearer\t")
    {
        return false;
    }
    // A public result may be stored in both Script and workflow history.
    // Reject common credential assignments and userinfo in embedded URLs.
    if lower.split("://").skip(1).any(|tail| {
        let authority = tail.split(['/', '?', '#']).next().unwrap_or_default();
        authority
            .split_whitespace()
            .next()
            .is_some_and(|part| part.contains('@'))
    }) {
        return false;
    }
    !lower.match_indices([':', '=']).any(|(i, _)| {
        let key = lower[..i]
            .trim_end_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '.' | '-'))
            .next()
            .unwrap_or_default();
        crate::is_sensitive_environment_name(key)
            || matches!(key, "authorization" | "passphrase" | "pat")
    })
}

impl ParameterType {
    pub fn accepts(self, value: &Value) -> bool {
        match self {
            Self::String => value.as_str().is_some_and(public_text),
            Self::Number => value
                .as_f64()
                .is_some_and(|n| n.abs() <= 9_007_199_254_740_991.0),
            Self::Boolean => value.is_boolean(),
            Self::Strings => value.as_array().is_some_and(|items| {
                items.len() <= 64 && items.iter().all(|v| Self::String.accepts(v))
            }),
        }
    }
}

pub fn public_field_name(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase().replace('_', "");
    name.len() <= 64
        && name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(normalized.as_str(), "prototype" | "constructor" | "pat")
        && ![
            "password",
            "passwd",
            "secret",
            "token",
            "credential",
            "apikey",
            "privatekey",
            "accesskey",
            "passphrase",
            "authorization",
        ]
        .iter()
        .any(|key| normalized.contains(key))
}
