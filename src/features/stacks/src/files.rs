//! Text files owned by a Stack. Only an opaque set ID is part of the release.
use crate::{StackApplySource, StackError, StackSourceFile, StackSpec, validation};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub struct ActivityFilesQuery {
    pub stack_source: crate::StackSource,
    pub platform_id: Uuid,
    pub activity_id: Uuid,
    pub path: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct FileComparison {
    pub path: String,
    pub role: String,
    pub changed: bool,
    pub original: Option<String>,
    pub content: Option<String>,
}

/// Disclose one file at a time, starting with the first change.
pub fn select_file(
    mut files: Vec<FileComparison>,
    path: Option<&str>,
    comparing: bool,
) -> Result<Vec<FileComparison>, StackError> {
    let selected = match path {
        Some(path) => files
            .iter()
            .position(|f| f.path == path)
            .ok_or(StackError::NotFound)?,
        None if comparing => files.iter().position(|f| f.changed).unwrap_or(files.len()),
        None => 0,
    };
    for (index, file) in files.iter_mut().enumerate() {
        if index != selected {
            file.original = None;
            file.content = None;
        }
    }
    Ok(files)
}

#[derive(Clone, Copy, Debug)]
pub enum FileRequest {
    Metadata,
    /// Internal preparation. Contents never leave Core through the file API.
    Prepare,
    Reveal(Uuid),
    Download(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileKind {
    Environment,
    Config,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StackFile {
    pub path: String,
    pub kind: FileKind,
    #[serde(default)]
    pub project: bool,
    pub revision: Option<Uuid>,
    #[serde(default, skip_serializing)]
    pub bindings: Option<Vec<citadel_primitives::file_binding::FileBinding>>,
    #[serde(default, skip_serializing)]
    pub content: Option<String>,
}
impl std::fmt::Debug for StackFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StackFile")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}
pub(crate) fn overlaps(a: &str, b: &str) -> bool {
    a == b
        || a.strip_prefix(b).is_some_and(|s| s.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|s| s.starts_with('/'))
}
pub fn validate(files: &[StackFile], spec: &StackSpec) -> Result<(), StackError> {
    if files.len() > 64 {
        return Err(validation("Attach at most 64 files."));
    }
    if !files.is_empty() && spec.has_host_commands() {
        return Err(validation(
            "Remove deploy hooks before attaching Stack files.",
        ));
    }
    let mut bytes = 0;
    for (i, file) in files.iter().enumerate() {
        let path = &file.path;
        if path.len() > 512
            || path.contains(['\\', ':', '$'])
            || path.chars().any(char::is_control)
            || path.split('/').any(|p| {
                p.trim() != p || p.len() > 255 || matches!(p, "" | "." | ".." | ".git" | ".citadel")
            })
            || overlaps(path, "compose.yml")
            || files[..i].iter().any(|other| overlaps(path, &other.path))
            || spec
                .common()
                .env_file_path
                .as_deref()
                .is_some_and(|p| overlaps(path, p.trim_start_matches("./")))
        {
            return Err(validation(
                "Use a unique project-relative file path outside reserved and generated paths.",
            ));
        }
        if file.kind == FileKind::Config && (file.project || matches!(spec, StackSpec::Git { .. }))
        {
            return Err(validation(
                "Only environment files can supply Compose variables or be attached to a Git Stack.",
            ));
        }
        if let Some(text) = &file.content {
            bytes += text.len();
            if text.contains('\0') || text.len() > 500 * 1024 || bytes > 4 * 1024 * 1024 {
                return Err(validation(
                    "Use UTF-8 text up to 500 KiB per file and 4 MiB in total.",
                ));
            }
            if crate::sops::encrypted(text) {
                if file.kind != FileKind::Environment
                    || file.bindings.as_ref().is_some_and(|l| !l.is_empty())
                {
                    return Err(validation(
                        "SOPS inputs must be environment files without file bindings.",
                    ));
                }
                continue;
            }
            if let Some(links) = file.bindings.as_ref().filter(|l| !l.is_empty()) {
                match file.kind {
                    FileKind::Environment => {
                        crate::file_bindings::validate_env(text, links, file.project)?
                    }
                    FileKind::Config => {
                        citadel_primitives::file_binding::validate_config(text, links)
                            .map_err(StackError::Validation)?
                    }
                }
            }
            if file.project {
                crate::environment::parse(text, &mut (12 * 1024 * 1024))
                    .map_err(|_| validation(&format!("Invalid assignment in '{path}'.")))?;
            }
        } else if file.revision.is_none() {
            return Err(validation("Supply content for each new file."));
        }
    }
    Ok(())
}

pub(crate) fn resolve_file(project: &str, relative: &str) -> Option<String> {
    if relative.starts_with('/') || relative.contains(['$', '\\']) {
        return None;
    }
    let mut parts = Vec::new();
    for part in project.split('/').chain(relative.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Keep project-relative paths and YAML merge semantics identical during
/// file discovery, credential review and deployment.
pub(crate) fn compose_base(source: &StackApplySource) -> &str {
    if let Some(host) = &source.host {
        return host.base();
    }
    source
        .compose_paths
        .first()
        .and_then(|path| path.rsplit_once('/'))
        .map_or("", |(base, _)| base)
}

pub(crate) fn compose_document(
    source: &StackApplySource,
    path: &str,
) -> Result<(usize, serde_yaml_ng::Value), StackError> {
    let index = source
        .files
        .iter()
        .position(|f| f.relative_path == path)
        .ok_or_else(|| validation("Missing Compose document."))?;
    let mut doc = serde_yaml_ng::from_slice(&source.files[index].content)
        .map_err(|_| validation("Invalid Compose document."))?;
    crate::compose::resolve_compose_merges(&mut doc)?;
    Ok((index, doc))
}

pub(crate) struct EnvFile<'a> {
    pub path: &'a str,
    pub resolved: String,
    pub required: bool,
    pub standard: bool,
}

/// An unresolved path is allowed for discovery, but cannot authorize a binding.
pub(crate) fn env_files<'a>(
    env: &'a serde_yaml_ng::Value,
    base: &'a str,
) -> impl Iterator<Item = Option<EnvFile<'a>>> {
    env.as_sequence()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(env))
        .iter()
        .map(move |entry| {
            let path = entry.get("path").unwrap_or(entry).as_str()?;
            Some(EnvFile {
                path,
                resolved: resolve_file(base, path)?,
                required: entry.get("required").and_then(|v| v.as_bool()) != Some(false),
                standard: entry.get("format").is_none_or(|v| v == "default"),
            })
        })
}

// A plain relative bind can be a data directory. Only require files that
// were managed by this Stack before the edit.
pub fn validate_removed_configs(
    previous: &[StackFile],
    files: &[StackFile],
    spec: &StackSpec,
) -> Result<(), StackError> {
    let Some(text) = spec.compose_file() else {
        return Ok(());
    };
    let removed: std::collections::BTreeSet<_> = previous
        .iter()
        .filter(|f| {
            f.kind == FileKind::Config
                && !files
                    .iter()
                    .any(|next| next.kind == f.kind && next.path == f.path)
        })
        .map(|f| f.path.as_str())
        .collect();
    if removed.is_empty() {
        return Ok(());
    }
    let mut doc: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(text).map_err(|_| validation("Invalid Compose document."))?;
    crate::compose::resolve_compose_merges(&mut doc)?;
    for (name, service) in doc["services"].as_mapping().into_iter().flatten() {
        for mount in service["volumes"].as_sequence().into_iter().flatten() {
            let source = if let Some(short) = mount.as_str() {
                short.split_once(':').map(|(src, _)| src)
            } else if mount["type"].as_str() == Some("bind") {
                mount["source"].as_str()
            } else {
                None
            };
            if let Some(src) = source.filter(|s| s.starts_with("./") || s.starts_with("../"))
                && let Some(path) = resolve_file("", src)
                && removed.contains(path.as_str())
            {
                return Err(validation(&format!(
                    "Service {} needs {path}. Restore the file or update its volume mount before saving.",
                    name.as_str().unwrap_or("in this Stack")
                )));
            }
        }
    }
    Ok(())
}

pub fn attach(source: &mut StackApplySource, spec: &StackSpec) -> Result<(), StackError> {
    let Some(files) = &spec.common().files else {
        return Ok(());
    };
    validate(files, spec)?;
    let dir = source
        .working_directory
        .trim_end_matches('/')
        .trim_start_matches("./");
    let mut bytes: usize = source.files.iter().map(|f| f.content.len()).sum();
    for file in files {
        let path = if dir == "." || dir.is_empty() {
            file.path.clone()
        } else {
            format!("{dir}/{}", file.path)
        };
        if source
            .files
            .iter()
            .any(|f| overlaps(&path, &f.relative_path))
        {
            return Err(validation(&format!(
                "A source file conflicts with '{path}'. Move or remove the attachment."
            )));
        }
        let content = file
            .content
            .as_ref()
            .ok_or_else(|| validation("A saved file revision is unavailable."))?;
        bytes += content.len();
        if bytes > 12 * 1024 * 1024 || source.files.len() >= 511 {
            return Err(validation(
                "The combined Stack source exceeds the file or byte limit.",
            ));
        }
        if source
            .env_file_paths
            .iter()
            .chain(&source.compose_paths)
            .any(|p| resolve_file("", p).as_ref() == Some(&path))
        {
            return Err(validation(
                "An attachment cannot replace a repository Compose or project environment file.",
            ));
        }
        if file.project {
            source.env_file_paths.push(path.clone());
        }
        source.files.push(StackSourceFile {
            relative_path: path,
            content: content.as_bytes().to_vec(),
        });
    }
    Ok(())
}

/// Bindings are written by the executor relative to the working directory.
/// Check the same destination during SOPS review and operation preparation.
pub(crate) fn generated_env_path(
    source: &StackApplySource,
    spec: &StackSpec,
) -> Result<Option<String>, StackError> {
    let Some(relative) = spec
        .common()
        .env_file_path
        .as_deref()
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let conflict = || validation("The generated Bindings file conflicts with a project path.");
    let path = resolve_file(&source.working_directory, relative).ok_or_else(conflict)?;
    if path.is_empty()
        || relative.split('/').any(|p| p == "..")
        || path.split('/').any(|p| matches!(p, ".citadel" | ".git"))
        || source
            .files
            .iter()
            .any(|f| overlaps(&path, &f.relative_path))
        || spec
            .common()
            .sops
            .iter()
            .flat_map(|c| &c.files)
            .any(|f| overlaps(&path, &f.path) || overlaps(&path, f.logical()))
    {
        return Err(conflict());
    }
    Ok(Some(path))
}

pub(crate) fn stage_inputs(
    source: &mut StackApplySource,
    spec: &StackSpec,
) -> Result<(), StackError> {
    attach(source, spec)?;
    if let Some(config) = &spec.common().sops {
        crate::sops::map_files(source, &config.files)?;
    }
    Ok(())
}

/// Resolve exact project files in the operation copy only. Never reinterpret
/// host mounts or rewrite the stored Compose document.
pub fn prepare(
    source: &mut StackApplySource,
    claim: &crate::StackOperationClaim,
) -> Result<(), StackError> {
    prepare_inputs(source, claim, &mut Default::default())
}

pub(crate) fn prepare_inputs(
    source: &mut StackApplySource,
    claim: &crate::StackOperationClaim,
    consumed: &mut std::collections::BTreeSet<String>,
) -> Result<(), StackError> {
    source.generated_env_path = claim.spec.common().env_file_path.clone();
    let files = claim.spec.common().files.as_deref().unwrap_or_default();
    if files.is_empty()
        && claim.spec.common().sops.is_none()
        && !matches!(claim.spec, StackSpec::Git { .. })
        && source.generated_env_path.is_none()
    {
        return Ok(());
    }
    stage_inputs(source, &claim.spec)?;
    let swarm = claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm;
    use serde_yaml_ng::Value;
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeMap, BTreeSet};
    let project = compose_base(source).to_owned();
    let resolve = |relative: &str| resolve_file(&project, relative);
    let run_path = |s: &str| match source
        .working_directory
        .trim_end_matches('/')
        .trim_start_matches("./")
    {
        "" | "." => s.to_owned(),
        base => format!("{base}/{s}"),
    };
    let mut private_paths = files
        .iter()
        .filter(|f| f.kind == FileKind::Environment)
        .map(|f| run_path(&f.path))
        .collect::<BTreeSet<_>>();
    private_paths.extend(generated_env_path(source, &claim.spec)?);
    if let StackSpec::Host { snapshot, .. } = &claim.spec {
        // Host configs stay on the daemon. Only the generated bindings file
        // belongs to this staging area, and it cannot fill an absent input.
        let captured = snapshot
            .as_ref()
            .ok_or_else(|| validation("Missing host revision."))?;
        if private_paths.iter().any(|path| {
            !crate::host::valid_selector(path)
                || captured.files.iter().any(|f| overlaps(&f.path, path))
        }) {
            return Err(validation(
                "The generated Bindings file conflicts with a host input.",
            ));
        }
        source.private_environment = true;
        return Ok(());
    }
    if let Some(config) = &claim.spec.common().sops {
        for f in &config.files {
            if source.compose_paths.contains(&f.path)
                || source.compose_paths.iter().any(|p| p == f.logical())
            {
                return Err(validation("Protected files cannot replace Compose inputs."));
            }
            private_paths.insert(f.path.clone());
            private_paths.insert(f.logical().to_owned());
        }
    }
    source.private_environment |= !private_paths.is_empty();
    let linked = files
        .iter()
        .filter(|file| {
            file.bindings
                .as_ref()
                .is_some_and(|links| !links.is_empty())
        })
        .map(|file| (run_path(&file.path), file))
        .collect::<BTreeMap<_, _>>();
    let mut configs = BTreeMap::new();
    for file in files.iter().filter(|f| f.kind == FileKind::Config) {
        configs.insert(
            run_path(&file.path),
            file.revision
                .ok_or_else(|| validation("Missing file revision."))?,
        );
    }
    if matches!(claim.spec, StackSpec::Git { .. }) {
        for file in &source.files {
            if private_paths.contains(&file.relative_path)
                || source.compose_paths.contains(&file.relative_path)
                || file.content.contains(&0)
                || file.content.len() > 500 * 1024
                || std::str::from_utf8(&file.content).is_err()
            {
                continue;
            }
            let digest = Sha256::new()
                .chain_update(claim.stack_id.as_bytes())
                .chain_update(file.relative_path.as_bytes())
                .chain_update([0])
                .chain_update(&file.content)
                .finalize();
            configs.insert(
                file.relative_path.clone(),
                Uuid::from_slice(&digest[..16]).expect("digest prefix"),
            );
        }
    }
    let protected = |p: &str| {
        !private_paths.is_empty()
            && (p.contains('$')
                || resolve(p).is_some_and(|s| {
                    s.is_empty() || private_paths.iter().any(|file| overlaps(file, &s))
                }))
    };
    // Only inspect selected project inputs and declared service files. A
    // monorepo may contain unrelated encrypted files from other projects.
    let mut dotenv_paths: BTreeSet<_> = source.env_file_paths.iter().cloned().collect();
    let available = source
        .files
        .iter()
        .map(|f| f.relative_path.clone())
        .chain(private_paths.iter().cloned())
        .collect::<BTreeSet<_>>();
    // Compose resolves Config mappings across the entire project. Collect
    // consumers and the last file definition before rewriting any service.
    let mut documents = Vec::new();
    let mut definitions = BTreeMap::new();
    let mut other_sources = BTreeSet::new();
    let mut consumers = BTreeSet::new();
    for path in &source.compose_paths {
        let (index, doc) = compose_document(source, path)?;
        if let Some(entries) = doc.get("configs") {
            for (key, def) in entries
                .as_mapping()
                .ok_or_else(|| validation("Invalid Config definitions."))?
            {
                let name = key
                    .as_str()
                    .ok_or_else(|| validation("Invalid Config name."))?;
                if !def.is_mapping()
                    || def
                        .get("external")
                        .is_some_and(|value| value.as_bool() != Some(false))
                    || ["environment", "content"]
                        .iter()
                        .any(|k| def.get(*k).is_some())
                {
                    other_sources.insert(name.to_owned());
                }
                if let Some(file) = def.get("file") {
                    let file = file
                        .as_str()
                        .ok_or_else(|| validation("Invalid Config path."))?;
                    if protected(file) {
                        return Err(validation(
                            "Use private env files only for environment variables.",
                        ));
                    }
                    let resolved = resolve(file)
                        .ok_or_else(|| validation("Use a project-relative Config file."))?;
                    definitions.insert(name.to_owned(), resolved);
                }
            }
        }
        if let Some(services) = doc.get("services").and_then(Value::as_mapping) {
            for (name, service) in services {
                if let Some(refs) = service.get("configs") {
                    for entry in refs
                        .as_sequence()
                        .ok_or_else(|| validation("Use a list of service Configs."))?
                    {
                        let key = entry
                            .get("source")
                            .unwrap_or(entry)
                            .as_str()
                            .ok_or_else(|| validation("Invalid service Config reference."))?;
                        if claim.service_names.is_empty()
                            || claim
                                .service_names
                                .iter()
                                .any(|n| Some(n.as_str()) == name.as_str())
                        {
                            consumers.insert(key.to_owned());
                        }
                    }
                }
            }
        }
        documents.push((index, doc));
    }
    for (name, path) in &definitions {
        if other_sources.contains(name) {
            return Err(validation(
                "A file-backed Config cannot also use another source.",
            ));
        }
        if (!swarm || consumers.contains(name)) && !configs.contains_key(path) {
            return Err(validation(&format!(
                "Config {name} needs a regular UTF-8 file at {path}."
            )));
        }
    }
    for (index, mut doc) in documents {
        let input = &mut source.files[index];
        if source.private_environment
            && (doc.get("include").is_some()
                || doc["services"].as_mapping().is_some_and(|s| {
                    s.values().any(|service| {
                        ["build", "extends", "label_file"]
                            .iter()
                            .any(|k| service.get(*k).is_some())
                    })
                }))
        {
            return Err(validation(
                "Private files cannot be staged with Compose build, include, extends or label_file. Use a prebuilt image.",
            ));
        }
        let mut changed = false;
        if doc
            .get("secrets")
            .and_then(Value::as_mapping)
            .is_some_and(|entries| {
                entries
                    .values()
                    .any(|def| def["file"].as_str().is_some_and(protected))
            })
        {
            return Err(validation(
                "Use private env files only for environment variables.",
            ));
        }
        if let Some(entries) = doc.get_mut("configs").and_then(Value::as_mapping_mut) {
            entries.retain(|key, def| {
                let Some(name) = key.as_str() else {
                    return true;
                };
                let Some(path) = definitions.get(name) else {
                    return true;
                };
                changed = true;
                if !swarm || !consumers.contains(name) {
                    return false;
                }
                if let Some(file) = linked.get(path) {
                    consumed.insert(file.path.clone());
                }
                def["name"] = Value::String(format!("citadel-{}", configs[path].simple()));
                true
            });
        }
        let mut used = BTreeSet::new();
        let mut volume_for = |src: &str| -> Result<String, StackError> {
            if swarm {
                return Err(validation(
                    "Use a file-backed Docker Config for Swarm instead of a relative file mount.",
                ));
            }
            if claim.spec.has_host_commands() {
                return Err(validation(
                    "Remove deploy hooks before using managed file mounts.",
                ));
            }
            let revision = configs
                .get(src)
                .ok_or_else(|| validation("Missing configuration file."))?;
            let volume = format!(
                "citadel-file-{}-{}",
                claim.stack_id.simple(),
                revision.simple()
            );
            source.config_volumes.insert(src.to_owned(), volume.clone());
            used.insert(volume.clone());
            Ok(volume)
        };
        if let Some(services) = doc.get_mut("services").and_then(Value::as_mapping_mut) {
            for (name, service) in services.iter_mut() {
                let name = name.as_str().unwrap_or("unknown");
                let selected = if claim.service_names.is_empty() {
                    swarm
                        || service.get("profiles").is_none_or(|profiles| {
                            profiles.as_sequence().is_some_and(Vec::is_empty)
                        })
                } else {
                    claim.service_names.iter().any(|n| n == name)
                };
                if !linked.is_empty()
                    && source.compose_paths.len() > 1
                    && service.get("profiles").is_some()
                {
                    return Err(validation(
                        "Service profiles across multiple Compose files make file binding consumers ambiguous.",
                    ));
                }
                if let Some(env) = service.get("env_file") {
                    if !linked.is_empty() && matches!(env, Value::Tagged(_)) {
                        return Err(validation(
                            "Use untagged env_file entries with file bindings.",
                        ));
                    }
                    for entry in env_files(env, &project) {
                        let Some(input) = entry else {
                            if !linked.is_empty() {
                                return Err(validation(
                                    "Use static project-relative env_file paths with file bindings.",
                                ));
                            }
                            continue;
                        };
                        if let Some(file) = linked.get(&input.resolved) {
                            if file.kind != FileKind::Environment || !input.standard {
                                return Err(validation(
                                    "File bindings require standard environment files. Remove raw mode or the link.",
                                ));
                            }
                            if selected {
                                consumed.insert(file.path.clone());
                            }
                        }
                        if input.required
                            && !available.contains(&input.resolved)
                            && !claim.spec.has_host_commands()
                        {
                            return Err(validation(&format!(
                                "Service {name} needs {}. Attach the file or correct env_file.",
                                input.path
                            )));
                        }
                        dotenv_paths.insert(input.resolved);
                    }
                }
                if let Some(mounts) = service.get_mut("volumes").and_then(Value::as_sequence_mut) {
                    for mount in mounts.iter_mut() {
                        let (src, target, ro) = if let Some(short) = mount.as_str() {
                            let mut parts = short.split(':');
                            (
                                parts.next().unwrap_or_default(),
                                parts.next().unwrap_or_default(),
                                parts.next() == Some("ro") && parts.next().is_none(),
                            )
                        } else {
                            if mount["type"].as_str() != Some("bind") {
                                continue;
                            }
                            (
                                mount["source"].as_str().unwrap_or_default(),
                                mount["target"].as_str().unwrap_or_default(),
                                mount["read_only"].as_bool().unwrap_or_default(),
                            )
                        };
                        // Compose resolves interpolated sources before the executor's
                        // final bind check. Swarm cannot use the staged source directory.
                        if (src.starts_with('.')
                            || (swarm || !linked.is_empty()) && src.contains('$'))
                            && protected(src)
                        {
                            return Err(validation(
                                "Do not mount private environment files or their parent directories.",
                            ));
                        }
                        if !src.starts_with("./") && !src.starts_with("../") {
                            continue;
                        }
                        let Some(src) = resolve(src).filter(|s| configs.contains_key(s)) else {
                            continue;
                        };
                        if !ro {
                            return Err(validation(
                                "Managed configuration files require :ro. Use a data volume for writable files.",
                            ));
                        }
                        if selected && let Some(file) = linked.get(&src) {
                            consumed.insert(file.path.clone());
                        }
                        *mount = managed_mount(&volume_for(&src)?, target)?;
                    }
                }
                if !swarm
                    && !definitions.is_empty()
                    && let Some(refs) = service.get_mut("configs").and_then(Value::as_sequence_mut)
                {
                    let mut remaining = Vec::new();
                    let mut added = Vec::new();
                    for entry in std::mem::take(refs) {
                        let key = entry
                            .get("source")
                            .unwrap_or(&entry)
                            .as_str()
                            .unwrap_or_default();
                        let Some(src) = definitions.get(key) else {
                            remaining.push(entry);
                            continue;
                        };
                        if ["uid", "gid", "mode"]
                            .iter()
                            .any(|k| entry.get(*k).is_some())
                        {
                            return Err(validation(
                                "Standalone managed Configs do not support uid, gid or mode.",
                            ));
                        }
                        let target = entry["target"]
                            .as_str()
                            .map_or_else(|| format!("/{key}"), str::to_owned);
                        if selected && let Some(file) = linked.get(src) {
                            consumed.insert(file.path.clone());
                        }
                        added.push(managed_mount(&volume_for(src)?, &target)?);
                    }
                    *refs = remaining;
                    if !added.is_empty() {
                        if service["volumes"].is_null() {
                            service["volumes"] = Value::Sequence(Vec::new())
                        }
                        service["volumes"]
                            .as_sequence_mut()
                            .ok_or_else(|| validation("Invalid service volumes."))?
                            .extend(added);
                    }
                }
            }
        }
        for volume in used {
            if doc.get("volumes").and_then(|v| v.get(&volume)).is_some() {
                return Err(validation("A reserved managed volume name is in use."));
            }
            doc["volumes"][&volume] = serde_yaml_ng::to_value(serde_json::json!({"external":true}))
                .map_err(|_| validation("Invalid managed volume."))?;
            changed = true;
        }
        if changed {
            input.content = serde_yaml_ng::to_string(&doc)
                .map_err(|_| validation("Could not render managed file mounts."))?
                .into_bytes();
        }
    }
    if claim.spec.common().sops.is_none()
        && source.files.iter().any(|f| {
            dotenv_paths.contains(&f.relative_path)
                && std::str::from_utf8(&f.content).is_ok_and(crate::sops::encrypted)
        })
    {
        return Err(validation(
            "Connect a SOPS credential before deploying protected files.",
        ));
    }
    Ok(())
}

fn managed_mount(name: &str, target: &str) -> Result<serde_yaml_ng::Value, StackError> {
    if !target.starts_with('/') || target == "/" || target.split('/').any(|p| p == "..") {
        return Err(validation("Choose an absolute file destination."));
    }
    serde_yaml_ng::to_value(serde_json::json!({"type":"volume","source":name,"target":target,"read_only":true,"volume":{"nocopy":true,"subpath":"content"}})).map_err(|_|validation("Invalid managed mount."))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (StackApplySource, crate::StackOperationClaim) {
        let compose = "services:\n  web:\n    image: caddy:${TAG}\n    env_file: [.env, ./env/web.env]\n    volumes: ['./Caddyfile:/etc/caddy/Caddyfile:ro']\n";
        let source = StackApplySource {
            host: None,
            protected_dotenv: false,
            private_environment: false,
            generated_env_path: None,
            config_volumes: Default::default(),
            files: vec![StackSourceFile {
                relative_path: "compose.yml".into(),
                content: compose.as_bytes().to_vec(),
            }],
            compose_paths: vec!["compose.yml".into()],
            env_file_paths: vec![],
            working_directory: ".".into(),
            resolved_commit_sha: None,
            labels_override_path: None,
        };
        let mut spec = StackSpec::WebEditor {
            compose_file: compose.into(),
            common: Default::default(),
            update_behavior: crate::StackUpdateBehavior::Disabled,
        };
        spec.common_mut().files = Some(
            [
                (".env", "TAG=2-alpine\r\n", FileKind::Environment, true),
                (
                    "env/web.env",
                    "TAG=service-only",
                    FileKind::Environment,
                    false,
                ),
                ("Caddyfile", "revision-one", FileKind::Config, false),
            ]
            .into_iter()
            .map(|(p, c, kind, project)| StackFile {
                bindings: None,
                path: p.into(),
                kind,
                content: Some(c.into()),
                revision: Some(Uuid::now_v7()),
                project,
            })
            .collect(),
        );
        (
            source,
            crate::StackOperationClaim {
                registry_association: None,
                stack_id: Uuid::now_v7(),
                release_id: Uuid::now_v7(),
                platform_id: Uuid::now_v7(),
                name: "web".into(),
                project_name: "web".into(),
                platform_type: citadel_platforms::PlatformKind::Docker,
                spec,
                row_version: 1,
                actor_id: Uuid::now_v7(),
                operation: "Apply".into(),
                service_names: vec![],
            },
        )
    }
    #[test]
    fn newly_encrypted_service_inputs_require_setup_even_when_optional() {
        let (mut source, mut claim) = fixture();
        claim.spec = serde_json::from_value(serde_json::json!({
            "$type": "Git", "gitRepoId": Uuid::now_v7(), "branch": "main", "composePaths": ["compose.yml"]
        })).unwrap();
        source.files[0].content =
            b"services: {api: {image: test, env_file: [{path: optional.env, required: false}]}}"
                .to_vec();
        source.files.push(StackSourceFile {
            relative_path: "unrelated.env".into(),
            content: b"sops_version=3.13.3".to_vec(),
        });
        assert!(prepare(&mut source.clone(), &claim).is_ok());
        source.files[1].relative_path = "optional.env".into();
        assert!(prepare(&mut source, &claim).is_err());
    }

    #[test]
    fn generated_host_bindings_cannot_replace_an_optional_file_or_rewrite_live_configs() {
        let (mut source, mut claim) = fixture();
        claim.spec = serde_json::from_value(serde_json::json!({
            "$type": "Host", "projectName": "web", "envFilePath": "generated.env",
            "host": {"directory": "/srv/web", "composePaths": ["compose.yml"]}
        }))
        .unwrap();
        let StackSpec::Host { host, snapshot, .. } = &mut claim.spec else {
            unreachable!()
        };
        *snapshot = Some(crate::host::HostSnapshot {
            files: vec![crate::host::HostFile {
                path: ".env".into(),
                role: "project".into(),
                required: false,
                writable: false,
                revision: String::new(),
                content: None,
            }],
            ..Default::default()
        });
        source.host = Some(host.clone());
        source.private_environment = true;
        let yaml =
            b"services: {web: {image: nginx, configs: [app]}}\nconfigs: {app: {file: app.conf}}";
        source.files[0].content = yaml.to_vec();
        prepare(&mut source, &claim).unwrap();
        assert_eq!(source.files[0].content, yaml);
        assert!(source.private_environment);
        assert_eq!(source.generated_env_path.as_deref(), Some("generated.env"));
        claim.spec.common_mut().env_file_path = Some(".env".into());
        assert!(prepare(&mut source, &claim).is_err());
    }

    #[test]
    fn only_selected_service_env_files_can_receive_secret_links() {
        let (source, mut claim) = fixture();
        let file = &mut claim.spec.common_mut().files.as_mut().unwrap()[1];
        file.content = Some("PASSWORD=${TOKEN}".into());
        file.bindings = Some(vec![citadel_primitives::file_binding::FileBinding {
            name: "TOKEN".into(),
            binding_id: Uuid::now_v7(),
            scope: "Stack".into(),
            kind: "Secret".into(),
            secret_ref: Some(Uuid::now_v7()),
            destinations: vec!["PASSWORD".into()],
        }]);
        let mut used = std::collections::BTreeSet::new();
        claim.service_names = vec!["worker".into()];
        prepare_inputs(&mut source.clone(), &claim, &mut used).unwrap();
        assert!(used.is_empty());
        claim.service_names.clear();
        prepare_inputs(&mut source.clone(), &claim, &mut used).unwrap();
        assert_eq!(used.into_iter().collect::<Vec<_>>(), ["env/web.env"]);
        let mut nested = source.clone();
        nested.files[0].content = b"x-env: &env {env_file: [{path: ./env/web.env}]}\nx-base: &base {<<: *env, image: web}\nservices: {web: {<<: *base}}".to_vec();
        let mut used = std::collections::BTreeSet::new();
        prepare_inputs(&mut nested, &claim, &mut used).unwrap();
        assert_eq!(used.into_iter().collect::<Vec<_>>(), ["env/web.env"]);
        let mut raw = source.clone();
        raw.files[0].content =
            b"services: {web: {image: web, env_file: [{path: ./env/web.env, format: raw}]}}"
                .to_vec();
        assert!(prepare(&mut raw, &claim).is_err());
        let mut project = source.clone();
        project.env_file_paths.push("env/web.env".into());
        assert!(prepare(&mut project, &claim).is_err());
        claim.spec.common_mut().files.as_mut().unwrap()[1].project = true;
        assert!(prepare(&mut source.clone(), &claim).is_err());
    }
    #[test]
    fn config_definitions_follow_document_order_before_rewriting_mounts() {
        for base in [
            "",
            "configs: {app: {file: ./missing.conf}}",
            "configs: {app: {external: false}}",
        ] {
            let (mut source, claim) = fixture();
            source.files[0].content =
                format!("services: {{web: {{image: app, configs: [app]}}}}\n{base}").into_bytes();
            source.compose_paths.push("override.yml".into());
            source.files.push(StackSourceFile {
                relative_path: "override.yml".into(),
                content: b"configs: {app: {file: ./Caddyfile}}".to_vec(),
            });
            prepare(&mut source, &claim).unwrap();
            assert!(
                source.compose_contents().unwrap()[0].contains(&source.config_volumes["Caddyfile"])
            );
        }
    }

    #[test]
    fn reject_mixed_config_sources_before_rewriting_services() {
        let (mut source, claim) = fixture();
        let base =
            b"services: {web: {image: app, configs: [app]}}\nconfigs: {app: {file: ./Caddyfile}}";
        source.files[0].content = base.to_vec();
        source.compose_paths.push("override.yml".into());
        source.files.push(StackSourceFile {
            relative_path: "override.yml".into(),
            content: b"configs: {app: {external: true}}".to_vec(),
        });
        assert!(prepare(&mut source, &claim).is_err());
        assert_eq!(source.files[0].content, base);
        assert!(source.config_volumes.is_empty());
    }

    #[test]
    fn swarm_only_consumes_referenced_configs() {
        let (source, mut claim) = fixture();
        claim.platform_type = citadel_platforms::PlatformKind::DockerSwarm;
        let config = &mut claim.spec.common_mut().files.as_mut().unwrap()[2];
        config.content = Some("host=${HOST}".into());
        config.bindings = Some(vec![citadel_primitives::file_binding::FileBinding {
            name: "HOST".into(),
            binding_id: Uuid::now_v7(),
            scope: "Global".into(),
            kind: "Variable".into(),
            secret_ref: None,
            destinations: vec![],
        }]);
        for refs in ["[]", "[app]", "[{source: app, target: /etc/app}]"] {
            let mut input = source.clone();
            input.files[0].content = format!("services: {{web: {{image: app, configs: {refs}}}}}\nconfigs: {{app: {{file: ./Caddyfile}}}}").into_bytes();
            let mut used = std::collections::BTreeSet::new();
            prepare_inputs(&mut input, &claim, &mut used).unwrap();
            assert_eq!(used.contains("Caddyfile"), refs != "[]");
            assert_eq!(
                input.compose_contents().unwrap()[0].contains("Caddyfile"),
                refs != "[]"
            );
        }
    }

    #[test]
    fn config_rotation_uses_new_material_without_rewriting_the_template() {
        let (source, mut claim) = fixture();
        let config = &mut claim.spec.common_mut().files.as_mut().unwrap()[2];
        config.content = Some("host=${HOST}".into());
        config.bindings = Some(vec![citadel_primitives::file_binding::FileBinding {
            name: "HOST".into(),
            binding_id: Uuid::now_v7(),
            scope: "Global".into(),
            kind: "Variable".into(),
            secret_ref: None,
            destinations: vec![],
        }]);
        let mount = |value: &str, profiles: &str, selected: bool, active: bool| {
            let mut claim = claim.clone();
            if selected {
                claim.service_names.push("web".into());
            }
            let mut source = source.clone();
            source.files[0]
                .content
                .extend_from_slice(profiles.as_bytes());
            let mut used = std::collections::BTreeSet::new();
            prepare_inputs(&mut source.clone(), &claim, &mut used).unwrap();
            assert_eq!(used.contains("Caddyfile"), active);
            let entry = crate::StackBinding {
                name: "HOST".into(),
                value: value.to_owned().into(),
                secret: false,
                snapshot: crate::ResourceBindingSnapshot {
                    name: "HOST".into(),
                    scope: "Global".into(),
                    kind: "Variable".into(),
                    value: value.into(),
                    secret_id: None,
                    secret_delivery_mode: None,
                    target_path: None,
                },
            };
            let mut input = source.clone();
            crate::file_bindings::render(
                &mut input,
                &claim,
                &used,
                &crate::ResolvedStackBindings {
                    evidence: Default::default(),
                    entries: vec![entry],
                },
            )
            .unwrap();
            assert!(
                input
                    .files
                    .iter()
                    .any(|file| file.relative_path == "Caddyfile"
                        && file.content
                            == if active {
                                format!("host={value}").into_bytes()
                            } else {
                                b"host=${HOST}".to_vec()
                            })
            );
            input.config_volumes["Caddyfile"].clone()
        };
        let first = mount("one", "", false, true);
        assert_ne!(first, mount("two", "", false, true));
        assert_eq!(first, mount("one", "    profiles: []\n", false, true));
        assert_eq!(first, mount("one", "    profiles: [dev]\n", true, true));
        assert_ne!(first, mount("one", "    profiles: [dev]\n", false, false));
        assert_eq!(
            claim.spec.common().files.as_ref().unwrap()[2]
                .content
                .as_deref(),
            Some("host=${HOST}")
        );
    }
    #[test]
    fn removed_managed_bind_must_be_detached_or_replaced() {
        let (_, mut claim) = fixture();
        let saved = claim.spec.common_mut().files.take().unwrap();
        let mut renamed = saved.clone();
        renamed[2].path = "new.conf".into();
        for files in [&[][..], renamed.as_slice()] {
            assert!(
                validate_removed_configs(&saved, files, &claim.spec)
                    .unwrap_err()
                    .to_string()
                    .contains("Service web needs Caddyfile")
            );
        }
        let StackSpec::WebEditor { compose_file, .. } = &mut claim.spec else {
            unreachable!()
        };
        *compose_file = "services: {web: {volumes: [{type: bind, source: ./sub/../Caddyfile, target: /etc/caddy}]}}".into();
        assert!(validate_removed_configs(&saved, &[], &claim.spec).is_err());
        let StackSpec::WebEditor { compose_file, .. } = &mut claim.spec else {
            unreachable!()
        };
        *compose_file = "services: {web: {volumes: ['./data:/data']}}".into();
        validate_removed_configs(&saved, &[], &claim.spec).unwrap();
    }
    #[test]
    fn mount_is_versioned_and_original_is_unchanged() {
        let (mut source, claim) = fixture();
        prepare(&mut source, &claim).unwrap();
        assert_eq!(source.env_file_paths, [".env"]);
        assert_eq!(source.files[1].content, b"TAG=2-alpine\r\n");
        let rendered = source.compose_contents().unwrap();
        assert!(rendered[0].contains("subpath: content"));
        assert!(rendered[0].contains(&source.config_volumes["Caddyfile"]));
        assert!(claim.spec.compose_file().unwrap().contains("./Caddyfile:"));
        assert!(
            !claim
                .spec
                .to_storage_value()
                .unwrap()
                .to_string()
                .contains("service-only")
        );
    }
    #[test]
    fn project_variables_can_select_data_directories_without_becoming_managed_files() {
        let (mut source, claim) = fixture();
        source.files[0].content =
            b"services: {web: {image: app, env_file: .env, volumes: ['${UPLOAD_LOCATION}:/data']}}"
                .to_vec();
        prepare(&mut source, &claim).unwrap();
        assert!(source.config_volumes.is_empty());
        assert!(source.private_environment);
        let (mut source, claim) = fixture();
        source.files[0].content =
            b"services: {web: {image: app, volumes: ['./env:/data']}}".to_vec();
        assert!(prepare(&mut source, &claim).is_err());
    }
    #[test]
    fn reject_unsafe_names_and_collisions() {
        let (mut source, mut claim) = fixture();
        for path in [
            "../secret",
            ".git/config",
            "compose.yml",
            "/absolute",
            ".citadel/control",
            "env",
            "env/web.env",
        ] {
            claim.spec.common_mut().files.as_mut().unwrap()[0].path = path.into();
            assert!(attach(&mut source, &claim.spec).is_err());
        }
        let (mut source, claim) = fixture();
        source.working_directory = "apps/api".into();
        source.files.push(StackSourceFile {
            relative_path: "apps/api/.env".into(),
            content: vec![],
        });
        assert!(attach(&mut source, &claim.spec).is_err());
    }
}
