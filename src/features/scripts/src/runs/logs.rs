pub use citadel_primitives::redaction::redact_logs;
use sha2::{Digest, Sha256};

pub fn code_hash(code: &str) -> String {
    let bytes = Sha256::digest(code.as_bytes());
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn joined_logs(stdout: &[u8], stderr: &[u8], truncated: bool) -> String {
    let mut output = String::from_utf8_lossy(stdout).into_owned();
    if !stderr.is_empty() {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&String::from_utf8_lossy(stderr));
    }
    if truncated {
        output.push_str("\n[output truncated]");
    }
    output
}

pub(crate) fn allow_net_authority(base_url: &str) -> String {
    let Ok(url) = url::Url::parse(base_url) else {
        return String::new();
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return String::new();
    }
    match (url.host(), url.port_or_known_default()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        _ => String::new(),
    }
}

pub(crate) fn redact_run_logs(value: &str, token: &str) -> String {
    if token.is_empty() {
        return redact_logs(value);
    }
    redact_logs(&citadel_execution::SecretRedactor::new(&[token]).push(value.as_bytes(), true))
}
