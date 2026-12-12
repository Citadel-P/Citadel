use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Plain text only. Credentials belong in a Secret.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigFile {
    pub path: String,
    pub target: String,
    pub revision: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bindings: Option<Vec<crate::file_binding::FileBinding>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}
impl std::fmt::Debug for ConfigFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigFile")
            .field("path", &self.path)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}
impl ConfigFile {
    pub fn volume(&self, owner: Uuid) -> Option<String> {
        Some(format!(
            "citadel-file-{}-{}",
            owner.simple(),
            self.revision?.simple()
        ))
    }
}
pub fn metadata(files: &Option<Vec<ConfigFile>>) -> Option<Vec<ConfigFile>> {
    files.as_ref().map(|files| {
        files
            .iter()
            .map(|f| ConfigFile {
                bindings: None,
                path: f.path.clone(),
                target: f.target.clone(),
                revision: f.revision,
                content: None,
            })
            .collect()
    })
}
/// Docker cleans absolute mount paths. Compare components, including the root,
/// and reject traversal rather than guessing how the daemon will resolve it.
pub fn overlaps(a: &str, b: &str) -> bool {
    let a = std::path::Path::new(a);
    let b = std::path::Path::new(b);
    a.starts_with(b)
        || b.starts_with(a)
        || a.components()
            .chain(b.components())
            .any(|part| part == std::path::Component::ParentDir)
}

pub fn validate(files: &[ConfigFile], mut destinations: Vec<String>) -> Result<(), String> {
    let mut names = std::collections::BTreeSet::new();
    if files.len() > 64
        || files
            .iter()
            .filter_map(|f| f.content.as_ref())
            .map(String::len)
            .sum::<usize>()
            > 4 * 1024 * 1024
    {
        return Err("Attach at most 64 files totaling 4 MiB.".into());
    }
    for file in files {
        if !names.insert(&file.path)
            || !file.target.starts_with('/')
            || [&file.path, &file.target[1..]].into_iter().any(|s| {
                s.len() > 512
                    || s.contains(['\\', ':', '$'])
                    || s.chars().any(char::is_control)
                    || s.split('/').any(|p| {
                        p.trim() != p
                            || p.len() > 255
                            || matches!(p, "" | "." | ".." | ".git" | ".citadel")
                    })
            })
        {
            return Err(
                "Choose a unique relative file path and an absolute container destination.".into(),
            );
        }
        if file
            .content
            .as_ref()
            .is_some_and(|s| s.len() > 500 * 1024 || s.contains('\0'))
        {
            return Err("Use UTF-8 configuration text up to 500 KiB per file.".into());
        }
        if destinations.iter().any(|d| overlaps(d, &file.target)) {
            return Err("Configuration files need separate destinations from other mounts, configs and secrets.".into());
        }
        destinations.push(file.target.clone());
    }
    Ok(())
}

use crate::file_binding::{self, FileBinding, Values};

pub fn links(files: &Option<Vec<ConfigFile>>) -> Result<Vec<FileBinding>, String> {
    let mut result = Vec::new();
    for file in files.iter().flatten() {
        if let Some(links) = file.bindings.as_ref() {
            file_binding::validate_config(
                file.content.as_deref().ok_or(file_binding::INVALID)?,
                links,
            )?;
            result.extend_from_slice(links);
        }
    }
    Ok(result)
}

/// Only call on the runtime copy. Stored desired and applied metadata continue
/// to refer to the template revision even when variable values rotate.
pub fn render(
    owner: Uuid,
    files: &mut Option<Vec<ConfigFile>>,
    values: &Values<'_>,
) -> Result<(), String> {
    let Some(files) = files else { return Ok(()) };
    for file in files.iter_mut() {
        if let Some(links) = file.bindings.take().filter(|l| !l.is_empty()) {
            let text = file_binding::render_config(
                file.content.as_deref().ok_or(file_binding::INVALID)?,
                &links,
                values,
            )?;
            file.revision = Some(file_binding::material_id(owner, &file.path, &text));
            file.content = Some(text);
        }
    }
    validate(files, vec![])
}
