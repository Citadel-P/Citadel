//! Workload interpolation must never supply variables to the host executable.
use super::{StackError, runtime_io};
use std::io::Write;
use std::path::Path;
use tempfile::NamedTempFile;

const PREFIX: &str = "CITADEL_STACK_INPUT_";

fn valid_key(key: &str) -> bool {
    let mut chars = key.bytes();
    chars
        .next()
        .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == b'_' || c.is_ascii_alphanumeric())
}

fn invalid() -> StackError {
    StackError::Validation(
        "Invalid Stack interpolation variable. Use one NAME=value assignment per line.".into(),
    )
}

pub(super) fn inputs(entries: &[String]) -> Result<(String, Vec<String>), StackError> {
    let mut dotenv = String::new();
    let mut native = Vec::new();
    for entry in entries {
        let (key, value) = entry.split_once('=').ok_or_else(invalid)?;
        if !valid_key(key) || value.contains('\0') {
            return Err(invalid());
        }
        // Compose interprets these names as CLI configuration when read from an env file.
        if key.starts_with("COMPOSE_") || key.starts_with("BUILDX_") || key.starts_with("DOCKER_") {
            return Err(StackError::Validation(format!(
                "The Stack variable {key} is reserved for the Docker CLI. Set it in the service environment instead."
            )));
        }
        let escaped = value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "$$")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        dotenv.push_str(&format!("{key}=\"{escaped}\"\n"));
        native.push(format!("{PREFIX}{key}={value}"));
    }
    Ok((dotenv, native))
}

const MAX_SOURCE_BYTES: usize = 12 * 1024 * 1024;

pub(super) async fn read_source(path: &Path, budget: usize) -> Result<Vec<u8>, StackError> {
    use tokio::io::AsyncReadExt;
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    // Opening a FIFO for blocking reads could stall shutdown before metadata validation.
    #[cfg(unix)]
    options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    let file = options.open(path).await.map_err(runtime_io)?;
    if !file.metadata().await.map_err(runtime_io)?.is_file() {
        return Err(StackError::Validation(
            "Stack source must be a regular file.".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.take(budget as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(runtime_io)?;
    if bytes.len() > budget {
        return Err(StackError::Validation(
            "Stack source exceeds the size limit.".into(),
        ));
    }
    Ok(bytes)
}

pub(super) async fn repository_inputs(
    files: &[std::path::PathBuf],
) -> Result<(String, Vec<String>), StackError> {
    let mut entries = Vec::new();
    let mut dotenv = String::new();
    let mut remaining = MAX_SOURCE_BYTES;
    for file in files {
        let bytes = read_source(file, remaining).await?;
        remaining -= bytes.len();
        let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
        dotenv.push_str(text);
        dotenv.push('\n');
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .strip_prefix("export ")
                .unwrap_or(line)
                .split_once('=')
                .ok_or_else(invalid)?;
            let key = key.trim();
            if !valid_key(key) {
                return Err(invalid());
            }
            let value = value.trim();
            let value = if value.starts_with(['\'', '"']) {
                let quote = value.chars().next().unwrap();
                let mut value = String::new();
                let mut rest = &line.split_once('=').ok_or_else(invalid)?.1.trim_start()[1..];
                loop {
                    let mut escaped = false;
                    let mut closed = false;
                    for (index, ch) in rest.char_indices() {
                        if ch == quote && !escaped {
                            let suffix = rest[index + 1..].trim_start();
                            if !suffix.is_empty() && !suffix.starts_with('#') {
                                return Err(invalid());
                            }
                            closed = true;
                            break;
                        }
                        if escaped && ch == quote {
                            value.pop();
                        }
                        value.push(ch);
                        escaped = ch == '\\' && !escaped;
                    }
                    if closed {
                        break;
                    }
                    rest = lines.next().ok_or_else(invalid)?;
                    value.push('\n');
                }
                value
            } else {
                value
                    .split_once(" #")
                    .map_or(value, |(v, _)| v.trim_end())
                    .to_owned()
            };
            remaining = remaining
                .checked_sub(std::mem::size_of::<String>())
                .ok_or_else(invalid)?;
            entries.push(format!("{key}={value}"));
        }
    }
    Ok((dotenv, entries))
}

// Keep the Docker CLI's own interpolation grammar, including nested defaults and $$.
fn namespace_variables(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c != '$' {
            continue;
        }
        if chars.next_if_eq(&'$').is_some() {
            out.push('$');
            continue;
        }
        if chars.next_if_eq(&'{').is_some() {
            out.push('{');
        }
        if chars
            .peek()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
        {
            out.push_str(PREFIX);
        }
    }
    out
}

fn rewrite(value: &mut serde_yaml_ng::Value) {
    use serde_yaml_ng::Value;
    match value {
        Value::String(s) => *s = namespace_variables(s),
        Value::Mapping(m) => m.values_mut().for_each(rewrite),
        Value::Sequence(s) => s.iter_mut().for_each(rewrite),
        Value::Tagged(t) => rewrite(&mut t.value),
        _ => {}
    }
}

// Use sibling files to preserve the Docker CLI's resolution of relative paths.
pub(super) async fn native_file(path: &Path) -> Result<NamedTempFile, StackError> {
    use serde_yaml_ng::Value;
    let input = read_source(path, MAX_SOURCE_BYTES).await?;
    let mut yaml: Value = serde_yaml_ng::from_slice(&input)
        .map_err(|_| StackError::Validation("Invalid Swarm Stack YAML.".into()))?;
    rewrite(&mut yaml);
    if let Some(services) = yaml.get_mut("services").and_then(Value::as_mapping_mut) {
        for service in services.values_mut() {
            match service.get_mut("environment") {
                Some(Value::Mapping(vars)) => {
                    for (k, v) in vars {
                        if v.is_null()
                            && let Some(key) = k.as_str()
                            && valid_key(key)
                        {
                            *v = Value::String(format!("${{{PREFIX}{key}}}"));
                        }
                    }
                }
                Some(Value::Sequence(vars)) => {
                    for v in vars {
                        if let Some(key) = v.as_str()
                            && valid_key(key)
                        {
                            *v = Value::String(format!("{key}=${{{PREFIX}{key}}}"));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut file = NamedTempFile::new_in(path.parent().ok_or_else(invalid)?).map_err(runtime_io)?;
    serde_yaml_ng::to_writer(&mut file, &yaml)
        .map_err(|_| StackError::Validation("Could not stage Swarm Stack YAML.".into()))?;
    file.flush().map_err(runtime_io)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_shell_controls_out_of_the_process_environment() {
        let (dotenv, process) = inputs(&["PATH=/app/bin".into(), "APP=a\nB=two".into()]).unwrap();
        assert_eq!(process[0], "CITADEL_STACK_INPUT_PATH=/app/bin");
        assert_eq!(dotenv.lines().count(), 2);
        assert!(inputs(&["COMPOSE_FILE=other.yaml".into()]).is_err());
    }
    #[tokio::test]
    async fn quoted_repository_values_keep_comments_and_multiline_data_in_scope() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("stack.env");
        let text = "LABEL='a # value' # comment\nDESCRIPTION='first\nsecond'\nNEXT=last\n";
        tokio::fs::write(&file, text).await.unwrap();
        let (_, entries) = repository_inputs(&[file]).await.unwrap();
        assert_eq!(
            entries,
            ["LABEL=a # value", "DESCRIPTION=first\nsecond", "NEXT=last"]
        );
    }

    #[test]
    fn native_interpolation_preserves_escaping_and_defaults() {
        assert_eq!(
            namespace_variables("$$APP ${A:-${B}} $PATH"),
            "$$APP ${CITADEL_STACK_INPUT_A:-${CITADEL_STACK_INPUT_B}} $CITADEL_STACK_INPUT_PATH"
        );
    }
}
