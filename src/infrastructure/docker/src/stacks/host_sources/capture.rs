use super::roots::{Root, beneath, denied, identity};
use crate::stacks::host_mounts::Declarations;
use citadel_stacks::{
    StackError,
    host::{Capture, HostEnvMode, HostSpec, Input, LinkIdentity, SourceState, valid_selector},
};
use rustix::fs::OFlags;
use serde_yaml_ng::Value;
use std::{
    collections::BTreeMap,
    fs::{File, Metadata},
    io::Read,
    os::unix::fs::MetadataExt,
};
use tokio_util::sync::CancellationToken;

mod preview;

const MIB: u64 = 1024 * 1024;
fn unsupported(field: &str) -> StackError {
    StackError::Validation(format!(
        "Unsupported Host Compose {field}. Check every selected document, including inactive services."
    ))
}
pub(super) fn stamp(s: &Metadata) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        s.dev(),
        s.ino(),
        s.len(),
        s.ctime(),
        s.ctime_nsec(),
        s.mtime(),
        s.mtime_nsec(),
        s.nlink()
    )
}

// The base can be independent of every selected input. An absent optional
// .env does not establish that its working directory exists and is safe.
fn check_base(project: &File, selection: &HostSpec) -> std::io::Result<()> {
    if !selection.base().is_empty() {
        beneath(project, selection.base(), OFlags::PATH | OFlags::DIRECTORY)?;
    }
    Ok(())
}

pub(super) fn read_input(
    dir: &File,
    path: &str,
    role: &str,
    optional: bool,
    budget: &mut u64,
) -> Result<Input, StackError> {
    read_checked(dir, path, role, optional, budget, None)?.ok_or_else(denied)
}

pub(super) fn document_input(
    dir: &File,
    path: &str,
    optional: bool,
    budget: &mut u64,
    private: &citadel_stacks::host::PrivateInputs,
) -> Result<Input, StackError> {
    read_checked(dir, path, "compose", optional, budget, Some(private))?.ok_or_else(denied)
}

// Only an unsupported text format or size may be skipped by the tab preview.
// Identity, access and I/O failures must still invalidate the selection.
fn read_checked(
    dir: &File,
    path: &str,
    role: &str,
    optional: bool,
    budget: &mut u64,
    private: Option<&citadel_stacks::host::PrivateInputs>,
) -> Result<Option<Input>, StackError> {
    let mut input = Input {
        optional,
        path: path.to_owned(),
        role: role.to_owned(),
        contents: None,
        identity: String::new(),
    };
    let probe = match beneath(dir, path, OFlags::PATH) {
        Ok(fd) => fd,
        Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => return Ok(Some(input)),
        Err(_) => return Err(denied()),
    };
    let s = probe.metadata().map_err(|_| denied())?;
    if !s.is_file() || s.nlink() != 1 {
        return Err(denied());
    }
    if private
        .is_some_and(|roles| !roles.allows_document(path, &format!("{}:{}", s.dev(), s.ino())))
    {
        return Err(denied());
    }
    if s.len() > *budget {
        return Ok(None);
    }
    input.identity = stamp(&s);
    // Reopen the pinned inode. Re-resolving path here could open a substituted
    // device, socket or FIFO between the type check and the read.
    use std::os::fd::AsRawFd;
    let file = File::open(format!("/proc/self/fd/{}", probe.as_raw_fd())).map_err(|_| denied())?;
    let check = |fd: &File| -> Result<(), StackError> {
        if stamp(&fd.metadata().map_err(|_| denied())?) != input.identity {
            return Err(denied());
        }
        Ok(())
    };
    check(&file)?;
    let mut text = String::new();
    let read = (&file).take(s.len() + 1).read_to_string(&mut text);
    check(&file)?;
    check(&beneath(dir, path, OFlags::PATH).map_err(|_| denied())?)?;
    match read {
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Ok(None),
        Ok(n) if n as u64 == s.len() => (),
        _ => return Err(denied()),
    }
    if text.contains('\0') {
        return Ok(None);
    }
    *budget -= s.len();
    input.contents = Some(text);
    Ok(Some(input))
}

fn dependency(base: &str, path: &str) -> Result<String, StackError> {
    if path.replace("$$", "").contains('$') || path.starts_with('/') {
        return Err(unsupported("file reference"));
    }
    let path = path.replace("$$", "$");
    let mut parts: Vec<_> = base.split('/').filter(|s| !s.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "." => (),
            ".." => {
                parts.pop().ok_or_else(denied)?;
            }
            _ if valid_selector(part) => parts.push(part),
            _ => return Err(unsupported("file reference")),
        }
    }
    let path = parts.join("/");
    if !valid_selector(&path) {
        return Err(denied());
    }
    Ok(path)
}

type Dependencies = BTreeMap<String, (&'static str, bool, bool)>;

// Compose merges env_file entries by the literal path within one service,
// before path resolution. Later entries replace the original slot. Keep
// original documents (order, format and spelling) for Compose itself.
#[derive(Default)]
struct References {
    services: std::collections::BTreeSet<String>,
    objects: super::objects::Objects,
    slots: BTreeMap<(String, String), usize>,
    entries: Vec<(String, &'static str, bool, bool)>,
}

impl References {
    fn effective(self) -> Result<Dependencies, StackError> {
        let mut files = Dependencies::new();
        for (path, role, optional, raw) in self.entries {
            let prior = files.entry(path).or_insert((role, optional, raw));
            if prior.0 != role {
                return Err(unsupported("file roles"));
            }
            prior.1 &= optional;
            // A shared file is literal only if every winning use is raw.
            prior.2 &= raw;
        }
        Ok(files)
    }
}

fn references(
    base: &str,
    service: &str,
    role: &'static str,
    files: &Value,
    dependencies: &mut References,
) -> Result<(), StackError> {
    for entry in files
        .as_sequence()
        .map_or_else(|| std::slice::from_ref(files), Vec::as_slice)
    {
        let (path, optional) = if let Some(path) = entry.as_str() {
            (path, false)
        } else if role == "env_file"
            && let Some(map) = entry.as_mapping()
        {
            if map
                .keys()
                .any(|k| !matches!(k.as_str(), Some("path" | "required" | "format")))
                || map.get("format").is_some_and(|v| v.as_str() != Some("raw"))
            {
                return Err(unsupported(role));
            }
            let required = map
                .get("required")
                .map_or(Some(true), Value::as_bool)
                .ok_or_else(|| unsupported(role))?;
            (
                entry["path"].as_str().ok_or_else(|| unsupported(role))?,
                !required,
            )
        } else {
            return Err(unsupported(role));
        };
        let raw = entry.get("format").and_then(Value::as_str) == Some("raw");
        let selector = dependency(base, path)?;
        let index = dependencies.entries.len();
        if role == "env_file" {
            let slot = *dependencies
                .slots
                .entry((service.to_owned(), path.to_owned()))
                .or_insert(index);
            if slot < index {
                dependencies.entries[slot] = (selector, role, optional, raw);
                continue;
            }
        }
        if index >= 8192 {
            return Err(unsupported("file references"));
        }
        dependencies.entries.push((selector, role, optional, raw));
    }
    Ok(())
}

fn labels(key: &str) -> Result<(), StackError> {
    let name = key
        .split('=')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if name.contains('$')
        || name.starts_with("com.docker.")
        || name.starts_with("com.citadel.")
        || name.starts_with("x-citadel")
    {
        return Err(unsupported("ownership labels"));
    }
    Ok(())
}

pub(super) fn control(name: &str) -> bool {
    name != "COMPOSE_PROJECT_NAME"
        && (matches!(name, "HOME" | "PWD" | "PATH" | "OLDPWD" | "USER" | "TMPDIR")
            || ["COMPOSE_", "DOCKER_", "BUILDX_", "BUILDKIT_"]
                .iter()
                .any(|prefix| name.starts_with(prefix)))
}

fn interpolation(text: &str) -> Result<(), StackError> {
    let mut parts = text.split("$$");
    if parts.any(|part| {
        part.split('$').skip(1).any(|s| {
            let name = s
                .trim_start_matches('{')
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            control(name)
        })
    }) {
        return Err(unsupported("executor environment reference"));
    }
    Ok(())
}

fn inspect_value(value: &Value, depth: usize, remaining: &mut usize) -> Result<(), StackError> {
    if depth > 64 || *remaining == 0 {
        return Err(unsupported("document complexity"));
    }
    *remaining -= 1;
    match value {
        Value::Mapping(map) => {
            for (key, v) in map {
                if !key.is_string() {
                    return Err(unsupported("mapping key"));
                }
                inspect_value(v, depth + 1, remaining)?;
            }
        }
        Value::Sequence(items) => {
            for v in items {
                inspect_value(v, depth + 1, remaining)?;
            }
        }
        Value::Tagged(_) => return Err(unsupported("YAML tag")),
        Value::String(s) => interpolation(s)?,
        _ => (),
    }
    Ok(())
}

fn check_environment(value: &Value) -> Result<(), StackError> {
    let valid = if let Some(map) = value.as_mapping() {
        map.iter()
            .all(|(k, v)| k.as_str().is_some_and(|s| !s.contains('$')) && !v.is_null())
    } else {
        value.as_sequence().is_some_and(|s| {
            s.iter().all(|v| {
                v.as_str()
                    .and_then(|v| v.split_once('='))
                    .is_some_and(|(k, _)| !k.contains('$'))
            })
        })
    };
    if valid {
        Ok(())
    } else {
        Err(unsupported("bare or dynamic service environment key"))
    }
}

fn check_service_input(text: &str, role: &str, raw: bool) -> Result<(), StackError> {
    let mut quoted = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if let Some(delimiter) = quoted {
            // A continuation can look like a comment or a new literal
            // assignment. Only the opening line determines interpolation.
            if delimiter == '"' {
                interpolation(line)?;
            }
            if closes_quote(line, delimiter) {
                quoted = None;
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if raw && line.contains('=') {
            continue;
        }
        if role == "label_file" {
            labels(line)?;
        }
        let Some((key, value)) = line.split_once(['=', ':']) else {
            // Bare keys can ask Compose to look up a process value.
            if control(
                line.split_whitespace()
                    .next_back()
                    .unwrap_or("")
                    .trim_matches(['\'', '"']),
            ) {
                return Err(unsupported("executor environment reference"));
            }
            interpolation(line)?;
            continue;
        };
        interpolation(key)?;
        let value = value.trim_start();
        if let Some(delimiter @ ('\'' | '"')) = value.chars().next() {
            if !closes_quote(&value[1..], delimiter) {
                quoted = Some(delimiter);
            }
            if delimiter == '\'' {
                continue;
            }
        }
        interpolation(value)?;
    }
    Ok(())
}

fn closes_quote(line: &str, delimiter: char) -> bool {
    let mut escaped = false;
    for character in line.chars() {
        if character == delimiter && !escaped {
            return true;
        }
        escaped = !escaped && character == '\\';
    }
    false
}

fn check_project_env(text: &str) -> Result<(), StackError> {
    interpolation(text)?;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim_start();
        if line.starts_with('#') {
            continue;
        }
        let key = line
            .strip_prefix("export")
            .filter(|s| s.starts_with(char::is_whitespace))
            .unwrap_or(line)
            .trim_start()
            .split(['=', ':'])
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches(['\'', '"'])
            .trim();
        if control(key) || key == "COMPOSE_PROJECT_NAME" || key.contains('$') {
            return Err(unsupported("project environment control"));
        }
    }
    Ok(())
}

// Inspect all declarations before opening any dependencies.
fn document(
    text: &str,
    base: &str,
    deps: &mut References,
    mounts: &mut Declarations,
) -> Result<usize, StackError> {
    let mut doc: Value = serde_yaml_ng::from_str(text).map_err(|_| unsupported("YAML"))?;
    inspect_value(&doc, 0, &mut 65536)?;
    doc.apply_merge().map_err(|_| unsupported("merge keys"))?;
    inspect_value(&doc, 0, &mut 65536)?;
    let map = doc.as_mapping().ok_or_else(|| unsupported("document"))?;
    for field in map.keys() {
        if !matches!(
            field.as_str(),
            Some("services" | "name" | "version" | "volumes" | "networks" | "secrets" | "configs")
        ) && !field.as_str().is_some_and(|s| s.starts_with("x-"))
        {
            return Err(unsupported("top-level field"));
        }
    }
    if let Some(networks) = map.get("networks") {
        for (name, definition) in networks
            .as_mapping()
            .ok_or_else(|| unsupported("networks"))?
        {
            if !name
                .as_str()
                .is_some_and(|s| !s.is_empty() && !s.contains('$'))
                || (!definition.is_null()
                    && definition.as_mapping().is_none_or(|m| {
                        m.iter().any(|(k, v)| match k.as_str() {
                            Some("driver") => v.as_str() != Some("bridge"),
                            Some("internal" | "attachable" | "enable_ipv6") => !v.is_bool(),
                            _ => true,
                        })
                    }))
            {
                return Err(unsupported("network configuration"));
            }
        }
    }
    deps.objects.definitions(&doc)?;
    mounts.file(map.get("volumes"))?;
    let services = doc["services"]
        .as_mapping()
        .ok_or_else(|| unsupported("services"))?;
    for (name, service) in services {
        let name = name
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 128)
            .ok_or_else(|| unsupported("service name"))?;
        deps.services.insert(name.to_owned());
        for (field, value) in service.as_mapping().ok_or_else(|| unsupported("service"))? {
            match field.as_str() {
                Some("pull_policy")
                    if matches!(
                        value.as_str(),
                        Some("never" | "missing" | "if_not_present" | "always")
                    ) => {}
                Some("network_mode") if value.as_str() == Some("none") => (),
                Some("networks")
                    if value.as_sequence().is_some_and(|v| {
                        v.iter()
                            .all(|n| n.as_str().is_some_and(|s| !s.contains('$')))
                    }) || value.as_mapping().is_some_and(|m| {
                        m.values().all(|v| {
                            v.is_null()
                                || v.as_mapping().is_some_and(|opts| {
                                    opts.keys().all(|k| k.as_str() == Some("aliases"))
                                })
                        })
                    }) => {}
                Some(section @ ("secrets" | "configs")) => {
                    deps.objects.attachments(name, section, value)?
                }
                Some("environment") => check_environment(value)?,
                Some("deploy")
                    if value.as_mapping().is_some_and(|m| {
                        m.iter().all(|(k, v)| {
                            k.as_str() == Some("replicas") && v.as_u64().is_some_and(|n| n <= 1024)
                        })
                    }) => {}
                Some(extension) if extension.starts_with("x-") => (),
                Some("env_file") => references(base, name, "env_file", value, deps)?,
                Some("label_file") => references(base, name, "label_file", value, deps)?,
                Some("labels") => {
                    if let Some(map) = value.as_mapping() {
                        for key in map.keys() {
                            labels(key.as_str().ok_or_else(|| unsupported("labels"))?)?
                        }
                    } else {
                        for key in value.as_sequence().ok_or_else(|| unsupported("labels"))? {
                            labels(key.as_str().ok_or_else(|| unsupported("labels"))?)?
                        }
                    }
                }
                Some(
                    "image" | "command" | "entrypoint" | "profiles" | "restart" | "ports"
                    | "expose" | "depends_on" | "healthcheck" | "user" | "working_dir"
                    | "read_only" | "init" | "hostname" | "stop_grace_period" | "stop_signal"
                    | "scale" | "platform",
                ) => (),
                Some("volumes") => mounts.service(name, value)?,
                Some("build") => return Err(unsupported("build")),
                _ => return Err(unsupported("service field")),
            }
        }
    }
    Ok(services.len())
}

impl Root {
    // Both checks can validate declarations without opening a new dependency.
    // Only a manual review can read those dependencies or inspect bind sources.
    fn validate_graph(
        &self,
        spec: &HostSpec,
        services: usize,
        env: &[String],
        deps: &Dependencies,
    ) -> Result<(), StackError> {
        if !(1..=512).contains(&services) {
            return Err(unsupported("service count"));
        }
        if spec.compose_paths.len() + env.len() + deps.len() > 512 {
            return Err(unsupported("file count"));
        }
        if env
            .iter()
            .chain(deps.keys())
            .any(|path| !self.source_allowed(&spec.project_directory, path))
        {
            return Err(unsupported("data and dependency overlap"));
        }
        if deps.iter().any(|(path, (role, _, _))| {
            spec.compose_paths.contains(path) || (env.contains(path) && *role != "env_file")
        }) {
            return Err(unsupported("file roles"));
        }
        Ok(())
    }

    /// Read only the original role/path pairs. A new dependency in a changed
    /// Compose document must never become an instruction for a worker to read it.
    pub(crate) fn observe(
        &self,
        baseline: &Capture,
        cancel: &CancellationToken,
    ) -> Result<SourceState, StackError> {
        let selection = &baseline.selection;
        selection.validate()?;
        if self.id != selection.root_id
            || self
                .checked_mapping(&selection.project_directory, &baseline.mapping)
                .is_err()
            || !self.base_allowed(&selection.project_directory, selection.base())
        {
            return Ok(SourceState::Unavailable);
        }
        let mut last = None;
        for _ in 0..3 {
            self.check()?;
            let dir = self.project(&selection.project_directory)?;
            if identity(&dir)? != baseline.tree {
                return Ok(SourceState::Unavailable);
            }
            if let Err(error) = check_base(&dir, selection) {
                return Ok(if error.kind() == std::io::ErrorKind::NotFound {
                    SourceState::Missing
                } else {
                    SourceState::AccessDenied
                });
            }
            let mut compose = 4 * MIB;
            let mut state = SourceState::Unchanged;
            let mut observed = vec![];
            let mut services = 0;
            let mut deps = References::default();
            let mut mounts = Declarations::default();
            let allowed = |path: &str| self.source_allowed(&selection.project_directory, path);

            // Parse the approved documents before consulting any previously
            // referenced files. A retired dependency is no longer an input.
            for approved in baseline.inputs.iter().filter(|i| i.role == "compose") {
                if cancel.is_cancelled() {
                    return Err(StackError::Cancelled);
                }
                if !allowed(&approved.path) {
                    return Ok(SourceState::AccessDenied);
                }
                let Ok(input) = document_input(
                    &dir,
                    &approved.path,
                    true,
                    &mut compose,
                    &baseline.private_inputs,
                ) else {
                    return Ok(SourceState::AccessDenied);
                };
                match input.contents.as_deref() {
                    None => state = SourceState::Missing,
                    Some(text) => match document(text, selection.base(), &mut deps, &mut mounts) {
                        Ok(count) => services += count,
                        Err(_) if state != SourceState::Missing => state = SourceState::Invalid,
                        Err(_) => (),
                    },
                }
                if input.contents != approved.contents && state == SourceState::Unchanged {
                    state = SourceState::Changed;
                }
                observed.push(input);
            }
            let deps = deps.effective();
            if deps.is_err() && state != SourceState::Missing {
                state = SourceState::Invalid;
            }
            let deps = deps.unwrap_or_default();
            let env = selection.project_env();
            if state != SourceState::Missing
                && self
                    .validate_graph(selection, services, &env, &deps)
                    .is_err()
            {
                state = SourceState::Invalid;
            }
            if matches!(state, SourceState::Unchanged | SourceState::Changed) {
                let mut budget = 8 * MIB + compose;
                for approved in baseline.inputs.iter().filter(|i| i.role != "compose") {
                    if cancel.is_cancelled() {
                        return Err(StackError::Cancelled);
                    }
                    // Intersect by role as well as path. New references are
                    // changes to the YAML, never instructions to read a file.
                    let required = if approved.role == "project" && env.contains(&approved.path) {
                        selection.env_mode == HostEnvMode::Explicit
                    } else if let Some((role, optional, _)) = deps.get(&approved.path)
                        && *role == approved.role
                    {
                        !optional
                    } else {
                        if state == SourceState::Unchanged {
                            state = SourceState::Changed;
                        }
                        continue;
                    };
                    if !allowed(&approved.path) {
                        return Ok(SourceState::AccessDenied);
                    }
                    let Ok(input) =
                        read_input(&dir, &approved.path, &approved.role, true, &mut budget)
                    else {
                        return Ok(SourceState::AccessDenied);
                    };
                    if required && input.contents.is_none() {
                        state = SourceState::Missing;
                    } else if state != SourceState::Missing
                        && input.contents.as_deref().is_some_and(|text| {
                            if approved.role == "project" {
                                check_project_env(text).is_err()
                            } else {
                                check_service_input(text, &approved.role, deps[&approved.path].2)
                                    .is_err()
                            }
                        })
                    {
                        state = SourceState::Invalid;
                    } else if state == SourceState::Unchanged && input.contents != approved.contents
                    {
                        state = SourceState::Changed;
                    }
                    observed.push(input);
                }
            }
            self.check()?;
            if identity(&self.project(&selection.project_directory)?)? != baseline.tree {
                return Ok(SourceState::Unavailable);
            }
            if last.as_ref() == Some(&observed) {
                return Ok(state);
            }
            last = Some(observed);
        }
        Ok(SourceState::Unavailable)
    }

    pub(crate) fn capture(
        &self,
        s: &HostSpec,
        link: Option<&LinkIdentity>,
        cancel: &CancellationToken,
    ) -> Result<Capture, StackError> {
        self.capture_candidate(s, link, cancel, None)
    }
    pub(super) fn capture_candidate(
        &self,
        s: &HostSpec,
        link: Option<&LinkIdentity>,
        cancel: &CancellationToken,
        proposed: Option<(&Input, &str)>,
    ) -> Result<Capture, StackError> {
        self.capture_graph(s, link, cancel, proposed, None)
    }

    pub(super) fn capture_graph(
        &self,
        s: &HostSpec,
        link: Option<&LinkIdentity>,
        cancel: &CancellationToken,
        proposed: Option<(&Input, &str)>,
        approved: Option<&Capture>,
    ) -> Result<Capture, StackError> {
        s.validate()?;
        if approved.is_some_and(|a| &a.selection != s) {
            return Err(denied());
        }
        if self.id != s.root_id {
            return Err(denied());
        }
        let private = link
            .map(|link| link.private_inputs.clone())
            .unwrap_or_default();
        let (mapping, verified_project_mapping) = match link {
            Some(link) => (
                link.mapping.clone(),
                self.checked_mapping(&s.project_directory, &link.mapping)?,
            ),
            None => (self.project_mapping(&s.project_directory)?, None),
        };
        let mut last = None;
        for _ in 0..3 {
            self.check()?;
            let dir = self.project(&s.project_directory)?;
            let tree = identity(&dir)?;
            if link.is_some_and(|link| link.tree != tree) {
                return Err(StackError::ProjectIdentityChanged);
            }
            if !self.base_allowed(&s.project_directory, s.base()) {
                return Err(unsupported("data and working directory overlap"));
            }
            check_base(&dir, s).map_err(|_| denied())?;
            let mut compose = 4 * MIB;
            let mut inputs = vec![];
            let mut deps = References::default();
            let mut mounts = Declarations::default();
            let mut services = 0;
            for path in &s.compose_paths {
                if cancel.is_cancelled() {
                    return Err(StackError::Cancelled);
                }
                if !self.source_allowed(&s.project_directory, path) {
                    return Err(unsupported("data and document overlap"));
                }
                let mut input = document_input(&dir, path, false, &mut compose, &private)?;
                if let Some((original, contents)) = proposed
                    && original.path == *path
                {
                    if &input != original {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    compose = (compose + input.contents.as_ref().map_or(0, |t| t.len() as u64))
                        .checked_sub(contents.len() as u64)
                        .ok_or_else(denied)?;
                    input.contents = Some(contents.to_string());
                }
                services += document(
                    input.contents.as_deref().ok_or_else(denied)?,
                    s.base(),
                    &mut deps,
                    &mut mounts,
                )?;
                inputs.push(input);
            }
            let objects = std::mem::take(&mut deps.objects);
            let deps = deps.effective()?;
            let env = s.project_env();
            self.validate_graph(s, services, &env, &deps)?;
            if let Some(revision) = self.preview_revision {
                let stamps = preview::input_stamps(&dir, &inputs, &env, &deps)?;
                s.verify_preview_revision(revision, stamps.iter().map(String::as_str))?;
            }
            if let Some(prior) = approved {
                let allowed = |path: &str, role: &str| {
                    prior
                        .inputs
                        .iter()
                        .any(|i| i.path == path && i.role == role)
                };
                if env.iter().any(|path| !allowed(path, "project"))
                    || deps.iter().any(|(path, (role, _, _))| !allowed(path, role))
                    || prior.inputs.len() != env.len() + deps.len() + s.compose_paths.len()
                {
                    return Err(denied());
                }
            }
            let objects = objects.verify(self, &dir, s)?;
            let mut budget = 8 * MIB + compose;
            for path in &env {
                inputs.push(read_input(
                    &dir,
                    path,
                    "project",
                    s.env_mode == HostEnvMode::Default,
                    &mut budget,
                )?);
            }
            for (path, (role, optional, raw)) in deps {
                if cancel.is_cancelled() {
                    return Err(StackError::Cancelled);
                }
                let input = read_input(&dir, &path, role, optional, &mut budget)?;
                if let Some(text) = &input.contents {
                    check_service_input(text, role, raw)?;
                }
                inputs.push(input);
            }
            // All declarations, including project env and label_file, have
            // now been checked. The first possible subprocess is below.
            for input in inputs.iter().filter(|v| v.role == "project") {
                if let Some(contents) = &input.contents {
                    check_project_env(contents)?;
                }
            }
            let mut binds = if mounts.is_empty() {
                vec![]
            } else {
                let handle = tokio::runtime::Handle::try_current().map_err(|_| denied())?;
                handle
                    .block_on(mounts.classify(cancel))?
                    .into_iter()
                    .map(|bind| self.verify_bind(&dir, s, bind))
                    .collect::<Result<Vec<_>, _>>()?
            };
            self.check()?;
            if identity(&self.project(&s.project_directory)?)? != tree {
                return Err(denied());
            }
            binds.extend(objects);
            super::objects::distinct_targets(&binds)?;
            let mut private_inputs = private.clone();
            private_inputs.remember(&inputs, &binds)?;
            let captured = Capture {
                private_inputs,
                project: None,
                model: None,
                binds,
                tree,
                mapping: mapping.clone(),
                verified_project_mapping: verified_project_mapping.clone(),
                selection: s.clone(),
                inputs,
            };
            if last.as_ref() == Some(&captured) {
                return Ok(captured);
            }
            last = Some(captured);
        }
        Err(StackError::Conflict(
            "Host inputs changed during review.".into(),
        ))
    }
}
