//! Compose local secrets and configs are live read-only files. Resolve
//! declared keys ourselves before config, then check Compose's typed model.
use super::roots::Root;
use crate::stacks::host_mounts::Bind;
use citadel_stacks::{
    StackError,
    host::{BindEvidence, HostSpec, valid_selector},
};
use serde_yaml_ng::Value;
use std::{collections::BTreeMap, fs::File, path::Path};

#[derive(Default)]
pub(super) struct Objects {
    definitions: BTreeMap<(String, String), String>,
    consumers: Vec<(String, String, String, String)>,
}
fn invalid() -> StackError {
    StackError::Validation("Use a single explicit file per config or secret, a read-only file grant and distinct container paths.".into())
}
fn key(value: &Value) -> Result<&str, StackError> {
    value
        .as_str()
        .filter(|s| {
            valid_selector(s)
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        .ok_or_else(invalid)
}

impl Objects {
    pub(super) fn definitions(&mut self, doc: &Value) -> Result<(), StackError> {
        for section in ["configs", "secrets"] {
            let Some(entries) = doc.get(section) else {
                continue;
            };
            for (name, def) in entries.as_mapping().ok_or_else(invalid)? {
                let name = key(name)?;
                let opts = def
                    .as_mapping()
                    .filter(|m| m.len() == 1)
                    .ok_or_else(invalid)?;
                let path = opts
                    .get("file")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty() && !s.contains(['$', '~', ':']) && s.len() <= 1024)
                    .ok_or_else(invalid)?;
                let path = if path.starts_with(['.', '/']) {
                    path.to_owned()
                } else {
                    format!("./{path}")
                };
                if self.definitions.len() >= 128
                    || self
                        .definitions
                        .insert((section.into(), name.into()), path)
                        .is_some()
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
    pub(super) fn attachments(
        &mut self,
        service: &str,
        section: &str,
        entries: &Value,
    ) -> Result<(), StackError> {
        for entry in entries.as_sequence().ok_or_else(invalid)? {
            let (name, target) = if let Some(opts) = entry.as_mapping() {
                if opts
                    .keys()
                    .any(|k| !matches!(k.as_str(), Some("source" | "target")))
                {
                    return Err(invalid());
                }
                (
                    key(opts.get("source").ok_or_else(invalid)?)?,
                    opts.get("target")
                        .map(|v| v.as_str().ok_or_else(invalid))
                        .transpose()?,
                )
            } else {
                (key(entry)?, None)
            };
            let target = match (section, target) {
                ("secrets", Some(path)) if !path.starts_with('/') => format!("/run/secrets/{path}"),
                ("secrets", None) => format!("/run/secrets/{name}"),
                (_, None) => format!("/{name}"),
                (_, Some(path)) => path.to_owned(),
            };
            if !target.strip_prefix('/').is_some_and(valid_selector)
                || target.contains('$')
                || self.consumers.len() >= 128
            {
                return Err(invalid());
            }
            self.consumers
                .push((service.into(), section.into(), name.into(), target));
        }
        Ok(())
    }
    pub(super) fn secret_source(&self, base: &str, path: &str) -> bool {
        self.definitions.iter().any(|((section, _), source)| {
            section == "secrets"
                && super::binds::local_path(base, source).as_deref().ok() == Some(path)
        })
    }

    pub(super) fn files(&self) -> Result<Vec<(&str, &str)>, StackError> {
        // An unused definition must never become a mount grant.
        self.consumers
            .iter()
            .map(|(_, section, name, _)| {
                let path = self
                    .definitions
                    .get(&(section.clone(), name.clone()))
                    .ok_or_else(invalid)?;
                Ok((section.as_str(), path.as_str()))
            })
            .collect()
    }
    pub(super) fn verify(
        self,
        root: &Root,
        dir: &File,
        selection: &HostSpec,
    ) -> Result<Vec<BindEvidence>, StackError> {
        let mut result = vec![];
        for (service, section, name, target) in self.consumers {
            let key = (section, name);
            let source = self.definitions.get(&key).ok_or_else(invalid)?.clone();
            let mut proof = root.verify_bind(
                dir,
                selection,
                Bind {
                    service,
                    source,
                    target,
                    read_only: true,
                    creation: Some(false),
                    effective: true,
                },
            )?;
            if proof.directory || !root.read_only_file(&selection.project_directory, &proof.source)
            {
                return Err(invalid());
            }
            proof.object = Some(key);
            result.push(proof);
        }
        Ok(result)
    }
}
pub(super) fn distinct_targets(evidence: &[BindEvidence]) -> Result<(), StackError> {
    for (i, item) in evidence.iter().enumerate().filter(|(_, b)| b.effective) {
        if evidence[..i].iter().any(|other| {
            other.effective
                && item.service == other.service
                && (Path::new(&item.target).starts_with(&other.target)
                    || Path::new(&other.target).starts_with(&item.target))
        }) {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Compose maps these two types to read-only Engine bind mounts. Keep
/// their declarations in the native model and expand only for comparison.
pub(crate) fn attachments(
    service: &serde_json::Value,
    model: &serde_json::Value,
) -> Result<Vec<serde_json::Value>, StackError> {
    let mut result = vec![];
    for section in ["configs", "secrets"] {
        let Some(items) = service.get(section) else {
            continue;
        };
        for item in items.as_array().ok_or_else(invalid)? {
            let key = item["source"].as_str().ok_or_else(invalid)?;
            let source = model[section][key]["file"].as_str().ok_or_else(invalid)?;
            let target = item["target"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("/{key}"));
            result.push(serde_json::json!({"type":"bind","source":source,"target":target,"read_only":true,"section":section,"key":key}));
        }
    }
    Ok(result)
}
