//! Validate flat SOPS dotenv documents before credential access and after decryption.
use crate::environment::valid_name;
use std::collections::{BTreeMap, BTreeSet};

/// Only counts belong in the deployment progress stream.
pub fn summary(files: usize, entries: usize) -> String {
    format!(
        "Decrypted {files} SOPS {} containing {entries} {}.",
        if files == 1 { "file" } else { "files" },
        if entries == 1 { "entry" } else { "entries" }
    )
}

pub fn encrypted(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start_matches('\u{feff}').trim_start();
        line.starts_with("sops_mac=")
            || line.starts_with("sops_age__")
            || line.starts_with("sops_version=")
            || line
                .split_once('=')
                .is_some_and(|(_, v)| v.trim_start().starts_with("ENC[AES256_GCM,"))
    })
}
/// Check the upload before storing it. Never open a credential here.
pub fn validate_upload(text: &str) -> Result<(), &'static str> {
    inspect(text.as_bytes()).map(|_| ())
}

fn invalid() -> &'static str {
    "Invalid SOPS dotenv input. Use a file encrypted with native age recipients and full integrity protection."
}

pub struct Document {
    pub keys: BTreeSet<String>,
    pub recipients: BTreeSet<String>,
}

// Validate the actual flat dotenv grammar before SOPS expands any indexed
// metadata. Unsupported key sources and key groups never reach the CLI.
pub fn inspect(input: &[u8]) -> Result<Document, &'static str> {
    if input.len() > 512 * 1024 || input.contains(&0) {
        return Err(invalid());
    }
    let text = std::str::from_utf8(input).map_err(|_| invalid())?;
    let mut keys = BTreeSet::new();
    let mut metadata = BTreeMap::new();
    let mut identities = BTreeMap::new();
    for line in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let (key, value) = line.split_once('=').ok_or_else(invalid)?;
        let Some(field) = key.strip_prefix("sops_") else {
            if !valid_name(key) || !keys.insert(key.to_owned()) || keys.len() > 4096 {
                return Err(invalid());
            }
            continue;
        };
        if metadata.insert(field, value).is_some() {
            return Err(invalid());
        }
        match field {
            "version"
            | "mac"
            | "lastmodified"
            | "encrypted_regex"
            | "unencrypted_regex"
            | "encrypted_suffix"
            | "unencrypted_suffix"
            | "encrypted_comment_regex"
            | "unencrypted_comment_regex" => (),
            "mac_only_encrypted" if value == "false" => (),
            _ => {
                let (index, attribute) = field
                    .strip_prefix("age__list_")
                    .and_then(|s| s.split_once("__map_"))
                    .ok_or_else(invalid)?;
                let n = index.parse::<usize>().map_err(|_| invalid())?;
                if n >= 32 || index != n.to_string() {
                    return Err(invalid());
                }
                let pair = identities.entry(n).or_insert((false, None));
                match attribute {
                    "enc" if value.starts_with("-----BEGIN AGE ENCRYPTED FILE-----") => {
                        pair.0 = true
                    }
                    "recipient"
                        if value.starts_with("age1")
                            && value.len() <= 4096
                            && value
                                .bytes()
                                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) =>
                    {
                        pair.1 = Some(value.to_owned())
                    }
                    _ => return Err(invalid()),
                }
            }
        }
    }
    if keys.is_empty()
        || identities.is_empty()
        || !metadata.contains_key("version")
        || !metadata
            .get("mac")
            .is_some_and(|s| s.starts_with("ENC[AES256_GCM,"))
    {
        return Err(invalid());
    }
    let mut recipients = BTreeSet::new();
    for (i, (index, (has_body, recipient))) in identities.into_iter().enumerate() {
        if i != index || !has_body || !recipients.insert(recipient.ok_or_else(invalid)?) {
            return Err(invalid());
        }
    }
    Ok(Document { keys, recipients })
}

// SOPS writes an LF after each value. Preserve literal CRs in the value.
fn entries(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

pub fn check_plain<'a>(bytes: &'a [u8], keys: &BTreeSet<String>) -> Result<&'a str, &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if text.contains('\0') || encrypted(text) {
        return Err(invalid());
    }
    let mut names = BTreeSet::new();
    for l in entries(text) {
        let (key, _) = l.split_once('=').ok_or_else(invalid)?;
        if !names.insert(key.to_owned()) {
            return Err(invalid());
        }
    }
    if &names != keys {
        return Err(invalid());
    }
    Ok(text)
}

/// Convert verified SOPS dotenv output to Docker environment entries. SOPS
/// escapes newlines only. Quotes, dollars and additional '=' are literal.
pub fn environment(bytes: &[u8], keys: &BTreeSet<String>) -> Result<Vec<String>, &'static str> {
    let text = check_plain(bytes, keys)?;
    Ok(entries(text)
        .map(|line| line.replace("\\n", "\n"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_preserves_literal_values_and_checks_names_before_delivery() {
        let keys = BTreeSet::from(["TOKEN".into(), "EMPTY".into()]);
        let values = environment(b"# skip\nTOKEN=\"${RAW}=one\\ntwo\"\r\nEMPTY=\n", &keys).unwrap();
        assert_eq!(values, ["TOKEN=\"${RAW}=one\ntwo\"\r", "EMPTY="]);
        for invalid in [
            "TOKEN=x\nEMPTY=x\nEXTRA=x",
            "TOKEN=x\nTOKEN=y",
            "TOKEN=x\nEMPTY=\0",
            "TOKEN=x\nEMPTY=ENC[AES256_GCM,...]",
        ] {
            assert!(environment(invalid.as_bytes(), &keys).is_err());
        }
    }

    #[test]
    fn rejects_ambiguous_documents_and_non_age_metadata_before_execution() {
        let text = "TOKEN=ENC[AES256_GCM,...]\nPLAIN_unencrypted=test\nsops_age__list_0__map_recipient=age1fixture\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_version=3.13.3\nsops_mac=ENC[AES256_GCM,...]\n";
        let doc = inspect(text.as_bytes()).unwrap();
        assert_eq!(doc.keys.len(), 2);
        assert!(check_plain(b"TOKEN=abc\nPLAIN_unencrypted=test\n", &doc.keys).is_ok());
        assert!(check_plain(b"TOKEN=only", &doc.keys).is_err());
        for extra in [
            "TOKEN=duplicate",
            "sops_age__list_0__map_recipient=age1x",
            "sops_aws_profile=profile",
            "sops_mac_only_encrypted=true",
            "sops_age__list_500000__map_enc=invalid",
            "sops_kms__list_0__map_arn=unsupported",
            "sops_key_groups__list_0=x",
        ] {
            assert!(inspect(format!("{text}{extra}").as_bytes()).is_err());
        }
    }
}
