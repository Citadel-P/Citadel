use crate::{StackError, environment::valid_key, validation};
use std::collections::{BTreeMap, BTreeSet};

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
/// Check the upload before writing it to a host. Never open a credential here.
pub(crate) fn validate_upload(text: &str) -> Result<(), StackError> {
    inspect(text.as_bytes()).map(|_| ())
}

fn invalid() -> StackError {
    validation(
        "Invalid SOPS dotenv input. Use a file encrypted with native age recipients and full integrity protection.",
    )
}

pub(super) struct Document {
    pub keys: BTreeSet<String>,
    pub recipients: BTreeSet<String>,
}

// Validate the actual flat dotenv grammar before SOPS expands any indexed
// metadata. Unsupported key sources and key groups never reach the CLI.
pub(super) fn inspect(input: &[u8]) -> Result<Document, StackError> {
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
            if !valid_key(key) || !keys.insert(key.to_owned()) || keys.len() > 4096 {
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

pub(crate) fn check_plain(bytes: &[u8], keys: &BTreeSet<String>) -> Result<(), StackError> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if text.contains('\0') || encrypted(text) {
        return Err(invalid());
    }
    let mut names = BTreeSet::new();
    for l in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let (key, _) = l.split_once('=').ok_or_else(invalid)?;
        if !names.insert(key.to_owned()) {
            return Err(invalid());
        }
    }
    if &names != keys {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
