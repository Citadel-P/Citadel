/// Immutable container label for environment values supplied by a SOPS file.
pub const SOPS_ENV_LABEL: &str = "com.citadel.sops-env";

/// Match against the original diagnostic so one replacement cannot hide a
/// longer match or expand a mask supplied by an earlier replacement.
pub fn redact_message(message: String, secrets: &[String]) -> String {
    let mut hidden = Vec::new();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        for (start, value) in message.match_indices(secret) {
            if message.len() > 65536 || value.contains('*') {
                return "Sensitive output hidden.".into();
            }
            if hidden.is_empty() {
                hidden.resize(message.len(), false);
            }
            hidden[start..start + value.len()].fill(true);
        }
    }
    if hidden.is_empty() {
        return message;
    }
    let mut output = String::new();
    for (index, ch) in message.char_indices() {
        if !hidden[index] {
            output.push(ch);
        } else if index == 0 || !hidden[index - 1] {
            output.push_str("********");
        }
    }
    output
}

/// Shared environment-name policy for inspection redaction and resource adoption.
pub fn is_sensitive_environment_name(name: &str) -> bool {
    let normalized = name.to_ascii_uppercase();
    let parts: Vec<_> = normalized.split(['_', '.', '-']).collect();
    parts.iter().enumerate().any(|(index, part)| {
        matches!(
            *part,
            "PASSWORD"
                | "PASSWD"
                | "SECRET"
                | "TOKEN"
                | "CREDENTIAL"
                | "CREDENTIALS"
                | "APIKEY"
                | "ACCESSKEY"
                | "PRIVATEKEY"
                | "ENCRYPTIONKEY"
                | "SIGNINGKEY"
                | "CONNECTIONSTRING"
                | "CONNECTIONSTRINGS"
                | "DATABASEURL"
                | "DATABASEDSN"
        ) || parts.get(index + 1).is_some_and(|next| match *part {
            "API" | "ACCESS" | "PRIVATE" | "ENCRYPTION" | "SIGNING" => *next == "KEY",
            "CONNECTION" => matches!(*next, "STRING" | "STRINGS"),
            "DATABASE" => matches!(*next, "URL" | "DSN"),
            _ => false,
        })
    })
}
