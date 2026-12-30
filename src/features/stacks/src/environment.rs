//! Parse project env inputs identically in Core and the Docker executors.
//! Preserve the original file for Compose. Never consult the host environment.
use crate::StackError;

/// Compose can interpret these variables as CLI settings before the project loads.
pub fn reserved_cli_key(key: &str) -> bool {
    ["DOCKER_", "BUILDX_", "COMPOSE_"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

pub fn has_cli_settings(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start_matches('\u{feff}').trim_start();
        let key = line
            .strip_prefix("export")
            .filter(|tail| tail.starts_with(char::is_whitespace))
            .unwrap_or(line)
            .trim_start();
        reserved_cli_key(key)
    })
}

pub fn valid_key(key: &str) -> bool {
    let mut chars = key.bytes();
    chars
        .next()
        .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == b'_' || c.is_ascii_alphanumeric())
}

pub fn invalid() -> StackError {
    StackError::Validation(
        "Invalid Stack interpolation variable. Use one NAME=value assignment per line.".into(),
    )
}

pub fn parse(text: &str, remaining: &mut usize) -> Result<Vec<String>, StackError> {
    parse_project(text, remaining, false)
}

pub fn parse_project(
    text: &str,
    remaining: &mut usize,
    native_swarm: bool,
) -> Result<Vec<String>, StackError> {
    assignments(text, remaining, native_swarm, |_, _, _| Ok(()))
}

/// Preserve the original value span for file interpolation, before decoding quotes.
pub(crate) fn assignments<'a>(
    text: &'a str,
    remaining: &mut usize,
    native_swarm: bool,
    mut visit: impl FnMut(&'a str, std::ops::Range<usize>, Option<char>) -> Result<(), StackError>,
) -> Result<Vec<String>, StackError> {
    if text.contains('\0') {
        return Err(invalid());
    }
    let mut entries = Vec::new();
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
        let comment_only =
            value.starts_with(char::is_whitespace) && value.trim_start().starts_with('#');
        let value = value.trim();
        let single_quoted = value.starts_with('\'');
        let double_quoted = value.starts_with('"');
        let offset = |part: &str| part.as_ptr() as usize - text.as_ptr() as usize;
        let start = offset(value);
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
                        visit(key, start..offset(&rest[index..]) + 1, Some(quote))?;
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
            let raw = value
                .char_indices()
                .find(|(i, ch)| {
                    *ch == '#' && *i > 0 && value.as_bytes()[i - 1].is_ascii_whitespace()
                })
                .map_or(value, |(i, _)| value[..i].trim_end());
            // Keep the existing project parser's output. A comment following
            // an empty assignment is never a destination for file bindings.
            let span_len = if comment_only { 0 } else { raw.len() };
            visit(key, start..start + span_len, None)?;
            raw.to_owned()
        };
        // Native stack deploy receives process values directly, without
        // Compose's dotenv expansion or double-quoted escape decoding.
        if native_swarm
            && !single_quoted
            && (value.contains('$') || (double_quoted && value.contains('\\')))
        {
            return Err(StackError::Validation(format!(
                "Swarm project variable {key} needs a resolved value. Use single quotes for literal dollar signs or backslashes."
            )));
        }
        *remaining = remaining
            .checked_sub(std::mem::size_of::<String>())
            .ok_or_else(invalid)?;
        entries.push(format!("{key}={value}"));
    }

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swarm_rejects_unresolved_values_but_accepts_literal_dollars() {
        for text in [
            "BASE=repo\nTAG=${BASE}-v1",
            "TAG=\"$BASE-v1\"",
            "TAG=\"a\\nb\"",
        ] {
            let error = parse_project(text, &mut 4096, true)
                .unwrap_err()
                .to_string();
            assert!(error.contains("TAG") && !error.contains("BASE"));
            assert!(parse(text, &mut 4096).is_ok());
        }
        assert_eq!(
            parse_project("TAG='${BASE}' # literal", &mut 4096, true).unwrap(),
            ["TAG=${BASE}"]
        );
    }

    #[test]
    fn assignments_preserve_values_without_host_expansion() {
        let text = "# header\r\nexport TAG=one=two # comment\r\nEMPTY=\r\nMULTI='first\r\nsecond'\nPRICE=$$5\n";
        assert_eq!(
            parse(text, &mut 4096).unwrap(),
            ["TAG=one=two", "EMPTY=", "MULTI=first\nsecond", "PRICE=$$5"]
        );
        for invalid in ["BAD KEY=sentinel", "A='sentinel", "A=sentinel\0"] {
            assert!(
                !parse(invalid, &mut 4096)
                    .unwrap_err()
                    .to_string()
                    .contains("sentinel")
            );
        }
    }
}
