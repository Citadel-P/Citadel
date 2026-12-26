use super::roots::{Root, beneath, denied, identity};
use citadel_docker::stacks::host_mounts::Declarations;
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

const MIB: u64 = 1024 * 1024;
fn unsupported(field: &str) -> StackError {
    StackError::Validation(format!(
        "Unsupported Host Compose {field}. Check every selected document, including inactive services."
    ))
}
fn stamp(s: &Metadata) -> String {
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

fn read_input(
    dir: &File,
    path: &str,
    role: &str,
    optional: bool,
    budget: &mut u64,
) -> Result<Input, StackError> {
    let mut input = Input {
        optional,
        path: path.to_owned(),
        role: role.to_owned(),
        contents: None,
        identity: String::new(),
    };
    let probe = match beneath(dir, path, OFlags::PATH) {
        Ok(fd) => fd,
        Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => return Ok(input),
        Err(_) => return Err(denied()),
    };
    let s = probe.metadata().map_err(|_| denied())?;
    if !s.is_file() || s.nlink() != 1 || s.len() > *budget {
        return Err(denied());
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
    (&file)
        .take(s.len() + 1)
        .read_to_string(&mut text)
        .map_err(|_| denied())?;
    if text.len() as u64 != s.len() || text.contains('\0') {
        return Err(denied());
    }
    check(&file)?;
    check(&beneath(dir, path, OFlags::PATH).map_err(|_| denied())?)?;
    *budget -= s.len();
    input.contents = Some(text);
    Ok(input)
}

fn dependency(base: &str, path: &str) -> Result<String, StackError> {
    if path.contains('$') || path.starts_with('/') {
        return Err(unsupported("file reference"));
    }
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

type Dependencies = BTreeMap<String, (&'static str, bool)>;
fn references(
    base: &str,
    role: &'static str,
    files: &Value,
    dependencies: &mut Dependencies,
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
        let selector = dependency(base, path)?;
        let prior = dependencies.entry(selector).or_insert((role, optional));
        if prior.0 != role || dependencies.len() > 512 {
            return Err(unsupported("file roles"));
        }
        if !optional {
            dependencies.insert(dependency(base, path)?, (role, false));
        }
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
    if name.contains('$') || name.starts_with("com.docker.") || name.starts_with("com.citadel.") {
        return Err(unsupported("ownership labels"));
    }
    Ok(())
}

// Inspect all declarations before opening any dependencies.
fn document(
    text: &str,
    base: &str,
    deps: &mut Dependencies,
    mounts: &mut Declarations,
) -> Result<usize, StackError> {
    let doc: Value = serde_yaml_ng::from_str(text).map_err(|_| unsupported("YAML"))?;
    let map = doc.as_mapping().ok_or_else(|| unsupported("document"))?;
    for field in map.keys() {
        if !matches!(
            field.as_str(),
            Some("services" | "name" | "version" | "volumes")
        ) {
            return Err(unsupported("top-level field"));
        }
    }
    mounts.file(map.get("volumes"))?;
    let services = doc["services"]
        .as_mapping()
        .ok_or_else(|| unsupported("services"))?;
    for (name, service) in services {
        if name.as_str().is_none_or(|v| v.is_empty()) {
            return Err(unsupported("service name"));
        }
        for (field, value) in service.as_mapping().ok_or_else(|| unsupported("service"))? {
            match field.as_str() {
                Some("env_file") => references(base, "env_file", value, deps)?,
                Some("label_file") => references(base, "label_file", value, deps)?,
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
                    "image" | "command" | "entrypoint" | "environment" | "profiles" | "restart"
                    | "ports" | "expose" | "depends_on" | "healthcheck" | "user" | "working_dir"
                    | "read_only" | "init" | "hostname" | "stop_grace_period" | "stop_signal"
                    | "scale" | "platform",
                ) => (),
                Some("volumes") => mounts.service(name.as_str().ok_or_else(denied)?, value)?,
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
        if deps.iter().any(|(path, (role, _))| {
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
            let mut deps = Dependencies::new();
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
                let Ok(input) = read_input(&dir, &approved.path, "compose", true, &mut compose)
                else {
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
                    } else if let Some((role, optional)) = deps.get(&approved.path)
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
                        && approved.role == "label_file"
                        && input
                            .contents
                            .as_deref()
                            .is_some_and(|text| text.lines().any(|line| labels(line).is_err()))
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
        s.validate()?;
        if self.id != s.root_id {
            return Err(denied());
        }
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
            let mut deps = Dependencies::new();
            let mut mounts = Declarations::default();
            let mut services = 0;
            for path in &s.compose_paths {
                if cancel.is_cancelled() {
                    return Err(StackError::Cancelled);
                }
                if !self.source_allowed(&s.project_directory, path) {
                    return Err(unsupported("data and document overlap"));
                }
                let input = read_input(&dir, path, "compose", false, &mut compose)?;
                services += document(
                    input.contents.as_deref().ok_or_else(denied)?,
                    s.base(),
                    &mut deps,
                    &mut mounts,
                )?;
                inputs.push(input);
            }
            let env = s.project_env();
            self.validate_graph(s, services, &env, &deps)?;
            // This descriptor walk runs in the router's bounded blocking pool.
            // Compose sees only isolated mount declarations and no source tree.
            let binds = if mounts.is_empty() {
                vec![]
            } else {
                let handle = tokio::runtime::Handle::try_current().map_err(|_| denied())?;
                handle
                    .block_on(mounts.classify(cancel))?
                    .into_iter()
                    .map(|bind| self.verify_bind(&dir, s, bind))
                    .collect::<Result<Vec<_>, _>>()?
            };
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
            for (path, (role, optional)) in deps {
                if cancel.is_cancelled() {
                    return Err(StackError::Cancelled);
                }
                let input = read_input(&dir, &path, role, optional, &mut budget)?;
                if role == "label_file"
                    && let Some(text) = &input.contents
                {
                    for line in text.lines() {
                        labels(line)?
                    }
                }
                inputs.push(input);
            }
            self.check()?;
            if identity(&self.project(&s.project_directory)?)? != tree {
                return Err(denied());
            }
            let captured = Capture {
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
