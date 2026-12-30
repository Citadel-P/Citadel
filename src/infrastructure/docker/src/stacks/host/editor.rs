//! Editor-only attachments never participate in a deployment capture. A file
//! becomes a Compose input only when the project starts referencing it.
use super::{
    files::{Project, denied},
    project::{declarations, parse_document, relative},
};
use citadel_stacks::{StackError, host::*};
use std::path::Path;

const MAX_TEXT: usize = 12 * 1024 * 1024;

fn extra(role: &str) -> bool {
    matches!(role, "extra_env" | "extra_config")
}

// Check both the current and proposed YAML. A request to create a file must
// never authorize writing into a data mount, secret or label input.
#[derive(Default)]
struct Protected {
    mounts: Vec<String>,
    roles: Vec<(String, String, bool)>,
}
impl Protected {
    fn collect(data: &HostSnapshot, edits: &[HostEdit]) -> Result<Self, StackError> {
        let mut protected = Protected::default();
        let host = &data.selection;
        for file in data.files.iter().filter(|f| f.role == "compose") {
            let current = file.content.as_deref().ok_or_else(denied)?;
            let edited = edits
                .iter()
                .find(|e| e.path == file.path)
                .map(|e| e.content.as_str());
            for text in std::iter::once(current).chain(edited) {
                let doc = parse_document(text).ok_or_else(denied)?;
                protected.roles.extend(declarations(&doc, host.base())?);
                for service in doc["services"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.values())
                {
                    for mount in service["volumes"].as_array().into_iter().flatten() {
                        let source = if let Some(short) = mount.as_str() {
                            let Some((source, _)) = short.split_once(':') else {
                                continue;
                            };
                            if !source.starts_with(['.', '/', '~', '$']) {
                                continue;
                            }
                            source
                        } else if mount["type"] == "bind" {
                            mount["source"].as_str().ok_or_else(denied)?
                        } else {
                            continue;
                        };
                        let path = if Path::new(source).is_absolute() {
                            Path::new(source)
                                .strip_prefix(&host.directory)
                                .ok()
                                .and_then(Path::to_str)
                                .filter(|s| valid_selector(s))
                                .ok_or_else(denied)?
                                .to_owned()
                        } else {
                            relative(host.base(), source)?
                        };
                        protected.mounts.push(path);
                    }
                }
            }
        }
        Ok(protected)
    }
    fn allows(&self, path: &str, role: &str) -> bool {
        // A missing directory needed by a mount or an input cannot become a file.
        let overlaps =
            |other: &str| Path::new(path).starts_with(other) || Path::new(other).starts_with(path);
        !self.mounts.iter().any(|dir| overlaps(dir))
            && self.roles.iter().all(|(p, r, _)| {
                if p != path {
                    return !overlaps(p);
                }
                matches!(
                    (role, r.as_str()),
                    ("extra_env", "env_file") | ("extra_config" | "configs", "configs")
                )
            })
    }
}

fn protected_path(host: &HostSelection, path: &str) -> bool {
    host.compose_paths.iter().any(|p| p == path)
        || host
            .sops_files
            .iter()
            .any(|f| f.path == path || f.logical() == path)
}

/// Resolve the originals that normal capture deliberately omits, before
/// handing the complete batch to the existing revision-checked save path.
pub(super) fn prepare(
    project: &Project,
    data: &mut HostSnapshot,
    approved: &[(String, String)],
    edits: &[HostEdit],
) -> Result<(), StackError> {
    if !project.writable {
        return Err(denied());
    }
    data.editor_files
        .extend(approved.iter().filter(|(_, r)| extra(r)).cloned());
    data.validate_edits(edits)?;
    let mut originals = MAX_TEXT;
    let mut protected = None;
    for edit in edits {
        let name = &edit.path;
        let existing = data.files.iter().position(|f| f.path == *name);
        let role = existing
            .map(|i| data.files[i].role.as_str())
            .or_else(|| data.editor_files.get(name).map(String::as_str));
        let kind = edit.editor_role();
        let Some(editor_role) = kind
            .or_else(|| data.editor_files.get(name).map(String::as_str))
            .or(role.filter(|r| *r == "configs"))
        else {
            if let Some(content) = existing.and_then(|i| data.files[i].content.as_ref()) {
                originals = originals.checked_sub(content.len()).ok_or_else(denied)?;
            }
            continue;
        };
        if protected.is_none() {
            protected = Some(Protected::collect(data, edits)?);
        }
        if protected_path(&data.selection, name)
            || !protected
                .as_ref()
                .is_some_and(|p| p.allows(name, editor_role))
            || !matches!(
                (editor_role, role),
                (_, None)
                    | ("extra_env", Some("project" | "env_file" | "extra_env"))
                    | ("extra_config" | "configs", Some("configs" | "extra_config"))
            )
        {
            return Err(denied());
        }
        let file = if kind.is_some() {
            project.check_new(name)?;
            if existing.is_some_and(|i| !data.files[i].revision.is_empty()) {
                return Err(denied());
            }
            HostFile {
                path: name.clone(),
                role: editor_role.to_owned(),
                required: false,
                writable: true,
                revision: String::new(),
                content: None,
            }
        } else {
            if existing.is_some_and(|i| !data.files[i].writable) {
                return Err(denied());
            }
            let mut file = project.entry(name, "editor", false)?;
            let content = file.content.as_deref().ok_or_else(denied)?;
            if !file.writable || citadel_stacks::sops::encrypted(content) {
                return Err(denied());
            }
            originals = originals.checked_sub(content.len()).ok_or_else(denied)?;
            file.role = role.ok_or_else(denied)?.to_owned();
            file
        };
        if let Some(i) = existing {
            data.files[i] = file;
        } else {
            data.files.push(file);
        }
    }
    Ok(())
}

pub(super) fn view(
    project: &Project,
    data: &mut HostSnapshot,
    approved: &[(String, String)],
    selected: Option<&str>,
) -> Result<(), StackError> {
    let extras = approved.iter().filter(|(_, role)| extra(role));
    let protected = Protected::collect(data, &[]).ok();
    data.can_add_files = project.writable && protected.is_some();
    for file in data
        .files
        .iter_mut()
        .filter(|f| f.role == "configs" && !f.revision.is_empty())
    {
        file.writable &= protected
            .as_ref()
            .is_some_and(|p| p.allows(&file.path, &file.role));
        if selected == Some(&file.path) {
            let source = project.entry(&file.path, "editor", true)?;
            file.revision = source.revision;
            file.content = source.content;
            file.writable &= source.writable
                && !file
                    .content
                    .as_deref()
                    .is_some_and(citadel_stacks::sops::encrypted);
        }
    }
    let mut budget = MAX_TEXT;
    for (path, role) in extras.take(64) {
        if data.files.iter().any(|f| f.path == *path)
            || protected_path(&data.selection, path)
            || !protected.as_ref().is_some_and(|p| p.allows(path, role))
        {
            continue;
        }
        let requested = selected == Some(path);
        let limit = if requested {
            usize::MAX
        } else {
            budget.min(2 * 1024 * 1024)
        };
        // Like mounted configs, additional configs need only metadata until
        // selected. Environment files still need SOPS detection for the tab.
        let mode = if !requested && role == "extra_config" {
            "configs"
        } else {
            "editor"
        };
        let mut source = match project.bounded_entry(path, mode, false, limit) {
            Ok(source) => source,
            Err(error) if requested => return Err(error),
            Err(_) => continue,
        };
        if let Some(content) = &source.content {
            budget = budget.saturating_sub(content.len());
            if citadel_stacks::sops::encrypted(content) {
                source.writable = false;
                data.encrypted_paths.push(path.clone());
            }
        }
        if !requested {
            source.content = None;
        }
        source.role.clone_from(role);
        data.files.push(source);
    }
    Ok(())
}
