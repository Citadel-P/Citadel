//! A reviewed source, never its resolved value. Name is the exact template spelling.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileBinding {
    pub name: String,
    pub binding_id: Uuid,
    pub scope: String,
    pub kind: String,
    /// Opaque identity of the selected secret, independent of its value/version.
    pub secret_ref: Option<Uuid>,
    /// An env secret must be approved for every destination key in this revision.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub destinations: Vec<String>,
}

use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const LIMIT: usize = 500 * 1024;
pub const INVALID: &str = "Review file binding sources and destinations in Config → Files.";
pub const TOO_LARGE: &str = "The rendered file exceeds 500 KiB.";
pub fn append(out: &mut String, text: &str) -> Result<(), String> {
    if out.len() + text.len() > LIMIT {
        return Err(TOO_LARGE.into());
    }
    out.push_str(text);
    Ok(())
}

pub fn material_id(owner: Uuid, path: &str, text: &str) -> Uuid {
    let digest = Sha256::new()
        .chain_update(owner.as_bytes())
        .chain_update(path.as_bytes())
        .chain_update([0])
        .chain_update(text.as_bytes())
        .finalize();
    Uuid::from_slice(&digest[..16]).expect("digest prefix")
}

pub struct Token<'a> {
    pub name: &'a str,
    pub start: usize,
    pub end: usize,
    pub escaped: bool,
}

/// Skip the whole of a native expansion, including any nested defaults.
pub fn tokens(text: &str) -> impl Iterator<Item = Token<'_>> {
    let bytes = text.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < bytes.len() {
            let start = i;
            i += 1;
            if bytes[start] != b'$' {
                continue;
            }
            let escaped = bytes.get(i) == Some(&b'$');
            i += usize::from(escaped);
            if bytes.get(i) != Some(&b'{') {
                continue;
            }
            i += 1;
            let name_start = i;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                match bytes[i] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            if depth != 0 {
                break;
            }
            let name = &text[name_start..i - 1];
            if name
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Some(Token {
                    name,
                    start,
                    end: i,
                    escaped,
                });
            }
        }
        None
    })
}

pub fn validate<'a>(
    links: &[FileBinding],
    names: impl Iterator<Item = &'a str>,
    secrets: bool,
) -> Result<(), String> {
    if links.is_empty() {
        return Ok(());
    }
    let mut wanted = BTreeSet::new();
    for link in links {
        if link.name.len() > 128
            || !wanted.insert(link.name.as_str())
            || (link.kind != "Variable" && !(secrets && link.kind == "Secret"))
        {
            return Err(INVALID.into());
        }
    }
    for name in names {
        wanted.remove(name);
    }
    if !wanted.is_empty() {
        return Err(INVALID.into());
    }
    Ok(())
}

pub fn validate_config(text: &str, links: &[FileBinding]) -> Result<(), String> {
    validate(
        links,
        tokens(text).filter(|t| !t.escaped).map(|t| t.name),
        false,
    )
}

pub type Values<'a> = BTreeMap<String, &'a str>;
pub fn render_config(
    text: &str,
    links: &[FileBinding],
    values: &Values<'_>,
) -> Result<String, String> {
    validate_config(text, links)?;
    let names = links
        .iter()
        .map(|l| l.name.as_str())
        .collect::<BTreeSet<_>>();
    let mut out = String::new();
    let mut pos = 0;
    for token in tokens(text).filter(|t| names.contains(t.name)) {
        append(&mut out, &text[pos..token.start])?;
        let value = if token.escaped {
            &text[token.start + 1..token.end]
        } else {
            *values
                .get(&token.name.to_ascii_lowercase())
                .ok_or(INVALID)?
        };
        append(&mut out, value)?;
        pos = token.end;
    }
    append(&mut out, &text[pos..])?;
    if out.contains('\0') {
        return Err(INVALID.into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn variable() -> FileBinding {
        FileBinding {
            name: "HOST".into(),
            binding_id: Uuid::now_v7(),
            scope: "Global".into(),
            kind: "Variable".into(),
            secret_ref: None,
            destinations: vec![],
        }
    }
    #[test]
    fn config_expands_exact_spelling_once_and_bounds_output() {
        let text = r#"a=${HOST} b=$${HOST} c=${host} d=${X:-${HOST}} e=$host"#;
        let values = Values::from([("host".into(), "${OTHER}")]);
        assert_eq!(render_config(text, &[], &values).unwrap(), text);
        assert_eq!(
            render_config(text, &[variable()], &values).unwrap(),
            r#"a=${OTHER} b=${HOST} c=${host} d=${X:-${HOST}} e=$host"#
        );
        let big = "x".repeat(LIMIT);
        assert!(
            render_config(
                text,
                &[variable()],
                &Values::from([("host".into(), big.as_str())])
            )
            .is_err()
        );
        assert!(
            validate_config(
                text,
                &[FileBinding {
                    kind: "Secret".into(),
                    ..variable()
                }]
            )
            .is_err()
        );
    }
    #[test]
    fn managed_material_is_immutable_and_owner_scoped() {
        let owner = Uuid::now_v7();
        let id = material_id(owner, "one", "value");
        assert_eq!(id, material_id(owner, "one", "value"));
        assert_ne!(id, material_id(owner, "one", "rotated"));
        assert_ne!(id, material_id(Uuid::now_v7(), "one", "value"));
    }
}
