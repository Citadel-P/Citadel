use super::files::{Project, denied, discover};

use crate::client::DockerClient;
use citadel_stacks::{StackError, host::*};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

pub async fn execute(
    client: &DockerClient,
    request: HostRequest,
    cancel: &CancellationToken,
) -> Result<HostSnapshot, StackError> {
    let info = client.info().await.map_err(|_| denied())?;
    if info.os_type != "linux" || info.id.is_empty() {
        return Err(denied());
    }
    let mut preview = None;
    let mut previous = None;
    let (host, name, mut approved, save, restricted) = match request {
        HostRequest::ValidateSops {
            restricted,
            host,
            project,
            revision,
            inputs,
        } => {
            let dir = Project::open_scoped(&host, &info.id, restricted, &super::files::roots()?)?;
            let mut data = capture(&dir, &host, &project, None)?;
            if data.problem.is_some()
                || host.target.is_empty()
                || data.revision != revision
                || inputs.is_empty()
                || inputs.len() != data.encrypted_paths.len()
            {
                return Err(denied());
            }
            for (path, text) in inputs {
                let file = data
                    .files
                    .iter_mut()
                    .find(|f| f.path == path)
                    .ok_or_else(denied)?;
                if !data.encrypted_paths.contains(&path)
                    || text.len() > 512 * 1024
                    || !file
                        .content
                        .as_deref()
                        .is_some_and(citadel_stacks::sops::encrypted)
                    || citadel_stacks::sops::encrypted(&text)
                {
                    return Err(denied());
                }
                file.path = host
                    .sops_files
                    .iter()
                    .find(|m| m.path == path)
                    .map_or(path, |m| m.logical().to_owned());
                file.content = Some(text);
            }
            data.selection.sops_files.clear();
            super::compose::preview(&mut data, &dir, cancel)
                .await
                .map_err(|_| {
                    StackError::Validation(
                        "Docker Compose could not validate the protected inputs or host mounts."
                            .into(),
                    )
                })?;
            return Ok(HostSnapshot {
                services: data.services,
                revision: data.revision,
                target: data.target,
                ..Default::default()
            });
        }
        HostRequest::Discover => {
            // Directory reads can block on host storage. Stop walking if the
            // request goes away, including while queued on the blocking pool.
            let stop = cancel.child_token();
            let _guard = stop.clone().drop_guard();
            return tokio::task::spawn_blocking(move || discover(&super::files::roots()?, &stop))
                .await
                .map_err(|_| denied())?;
        }
        HostRequest::Inspect {
            directory,
            restricted,
        } => {
            return super::create::inspect(
                directory,
                &info.id,
                restricted,
                &super::files::roots()?,
            );
        }
        HostRequest::Create {
            host,
            project,
            target,
            edits,
        } => {
            return super::create::create(
                host,
                project,
                target,
                edits,
                &info.id,
                cancel,
                &super::files::roots()?,
            )
            .await;
        }
        HostRequest::Hint {
            project,
            restricted,
        } => {
            // Opening the file picker must not scan directories or enumerate containers.
            let mut hints = HostSnapshot {
                discovery_configured: Some(super::files::discovery_configured()),
                ..Default::default()
            };
            if project.is_empty() || (restricted && hints.discovery_configured != Some(true)) {
                return Ok(hints);
            }
            let roots = super::files::roots()?;
            let rows = client.list_containers(true).await.map_err(|_| denied())?;
            hints.projects = rows
                .iter()
                .filter(|r| r.labels.get("com.docker.compose.project") == Some(&project))
                .find_map(|r| r.labels.get("com.docker.compose.project.config_files"))
                .into_iter()
                .flat_map(|s| s.split(','))
                .filter(|p| p.strip_prefix('/').is_some_and(valid_selector))
                .take(20)
                .filter(|p| !restricted || super::files::accessible_hint(&roots, p))
                .map(str::to_owned)
                .collect();
            return Ok(hints);
        }
        HostRequest::Check {
            host,
            project,
            approved,
            known_revision,
        } => {
            previous = Some(known_revision);
            (host, project, Some(approved), None, false)
        }
        HostRequest::Read {
            restricted,
            host,
            project,
            approved,
            preview_path,
        } => {
            preview = preview_path;
            (host, project, approved, None, restricted)
        }
        HostRequest::Save {
            restricted,
            host,
            project,
            target,
            approved,
            edits,
        } => (
            host,
            project,
            Some(approved),
            Some((target, edits)),
            restricted,
        ),
    };
    let roots = super::files::roots()?;
    let project = Project::open_scoped(&host, &info.id, restricted, &roots)?;
    let mut data = capture(&project, &host, &name, approved.as_deref())?;
    // Only the monitor can request a conditional read. Never skip validation
    // for an editor, deployment, save or the scheduled background pass.
    if previous.as_ref() == Some(&data.revision) && data.problem.is_none() {
        return Ok(HostSnapshot {
            target: data.target,
            revision: data.revision,
            ..Default::default()
        });
    }
    if let Some((target, edits)) = save {
        if target != project.target || edits.is_empty() || edits.len() > 64 {
            return Err(denied());
        }
        let approvals = approved.as_mut().ok_or_else(denied)?;
        save_batch(&project, &mut data, approvals, edits, |edit| {
            if cancel.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            let live = Project::open_scoped(&host, &info.id, restricted, &roots)?;
            if live.target != target || !live.writable {
                return Err(denied());
            }
            live.replace(edit)
        })?;
        match capture(&project, &host, &name, approved.as_deref()) {
            Ok(mut fresh) => {
                fresh.saved = data.saved;
                fresh.save_originals = data.save_originals;
                fresh.uncertain = data.uncertain;
                if !fresh.uncertain.is_empty() {
                    fresh.problem =
                        Some("Save interrupted. Reload and compare remaining drafts.".into())
                }
                data = fresh;
            }
            Err(_) => data.problem = Some("Reload to verify the updated inputs.".into()),
        }
    }
    if data.problem.is_none()
        && data.encrypted_paths.is_empty()
        && let Err(error) = super::compose::preview(&mut data, &project, cancel).await
    {
        data.problem = Some(match error {
            StackError::Validation(message) => message,
            _ => "Cannot verify host paths or render the project with Docker Compose.".into(),
        })
    }
    // A linked editor may request just the metadata (e.g. the missing .env
    // tab). Apply the same mount checks as when opening a file.
    if preview.is_some() || !data.saved.is_empty() || (previous.is_none() && approved.is_some()) {
        super::editor::view(
            &project,
            &mut data,
            approved.as_deref().unwrap_or_default(),
            preview.as_deref(),
        )?;
    }
    if !data.save_originals.is_empty() {
        data.compact_for_comparison();
    }
    Ok(data)
}

pub(super) fn relative(base: &str, value: &str) -> Result<String, StackError> {
    if value.starts_with('/') || value.contains('$') {
        return Err(denied());
    }
    let mut path = PathBuf::from(base);
    for part in Path::new(value).components() {
        match part {
            std::path::Component::CurDir => (),
            std::path::Component::Normal(s) => path.push(s),
            std::path::Component::ParentDir if path.pop() => (),
            _ => return Err(denied()),
        }
    }
    path.to_str()
        .filter(|v| valid_selector(v))
        .map(str::to_owned)
        .ok_or_else(denied)
}
pub(super) fn declarations(
    yaml: &Value,
    base: &str,
) -> Result<Vec<(String, String, bool)>, StackError> {
    let mut files = vec![];
    if yaml.get("include").is_some() {
        return Err(denied());
    }
    for service in yaml["services"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
    {
        if [
            "extends",
            "build",
            "provider",
            "develop",
            "post_start",
            "pre_stop",
            "pre_start",
        ]
        .iter()
        .any(|k| service.get(k).is_some())
        {
            return Err(denied());
        }
        for role in ["env_file", "label_file"] {
            let Some(value) = service.get(role) else {
                continue;
            };
            let list = value
                .as_array()
                .map_or_else(|| std::slice::from_ref(value), Vec::as_slice);
            for item in list {
                let raw = item
                    .as_str()
                    .or_else(|| item["path"].as_str())
                    .ok_or_else(denied)?;
                files.push((relative(base, raw)?, role.into(), item["required"] != false));
            }
        }
    }
    for role in ["configs", "secrets"] {
        for object in yaml[role].as_object().into_iter().flat_map(|m| m.values()) {
            if let Some(raw) = object.get("file") {
                files.push((
                    relative(base, raw.as_str().ok_or_else(denied)?)?,
                    role.into(),
                    true,
                ))
            }
            if object.get("environment").is_some() {
                return Err(denied());
            }
        }
    }
    Ok(files)
}

pub(super) fn parse_document(text: &str) -> Option<Value> {
    let mut doc = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(text).ok()?;
    citadel_stacks::resolve_compose_merges(&mut doc).ok()?;
    serde_json::to_value(doc).ok()
}

pub(super) fn capture(
    project: &Project,
    host: &HostSelection,
    name: &str,
    approved: Option<&[(String, String)]>,
) -> Result<HostSnapshot, StackError> {
    let mut data = HostSnapshot {
        selection: host.clone(),
        target: project.target.clone(),
        ..Default::default()
    };
    data.selection.target.clone_from(&project.target);
    let mut budget = 12 * 1024 * 1024_usize;
    let mut inputs = host
        .compose_paths
        .iter()
        .map(|p| (p.clone(), "compose".to_owned(), true))
        .collect::<Vec<_>>();
    inputs.extend(
        host.project_env()
            .into_iter()
            .map(|p| (p, "project".into(), host.env_mode == HostEnvMode::Explicit)),
    );
    let mut hint = None;
    let selected = inputs.len();
    let mut i = 0;
    while i < inputs.len() {
        if inputs.len() > 512 {
            return Err(denied());
        }
        if i == selected {
            // All Compose files have now been read. Capture text dependencies
            // before live config references, regardless of override order.
            inputs[selected..].sort_by_key(|(_, role, _)| role == "configs");
        }
        let (mut path, role, mut required) = inputs[i].clone();
        if matches!(role.as_str(), "project" | "env_file") {
            let input = host.physical_input(&path);
            if input != path {
                if !project.entry(&path, "configs", false)?.revision.is_empty() {
                    return Err(StackError::Validation(
                        "A file already exists at the SOPS destination.".into(),
                    ));
                }
                path = input.to_owned();
                required = true;
            }
        }
        i += 1;
        if let Some(other) = data.files.iter_mut().find(|f| f.path == path) {
            if role == "secrets" || other.role == "secrets" {
                return Err(denied());
            }
            if required && other.revision.is_empty() {
                data.problem = Some(format!("Required host input is missing: {path}"))
            }
            other.required |= required;
            if role != other.role
                && !matches!(
                    (role.as_str(), other.role.as_str()),
                    ("env_file", "project") | ("project", "env_file")
                )
            {
                other.writable = false;
            }
            continue;
        }
        // The Stack selection itself was checked on create or settings update.
        // An external YAML change cannot expand this set to new dependencies.
        if !matches!(role.as_str(), "compose" | "project")
            && approved.is_some_and(|p| !p.contains(&(path.clone(), role.clone())))
        {
            data.problem = Some("New input requires administrator review.".into());
            continue;
        }
        let mut file = project.entry(&path, &role, required)?;
        let mapped = host.sops_files.iter().any(|m| m.path == path);
        if matches!(role.as_str(), "env_file" | "project")
            && file
                .content
                .as_deref()
                .is_some_and(citadel_stacks::sops::encrypted)
        {
            file.writable = false;
            data.encrypted_paths.push(path.clone());
        } else if mapped {
            file.writable = false;
            data.problem = Some("The selected SOPS file is missing or unencrypted.".into());
        }
        if file.required && file.revision.is_empty() {
            data.problem = Some(format!("Required host input is missing: {path}"))
        }
        if let Some(text) = file.content.as_deref() {
            budget = budget.checked_sub(text.len()).ok_or_else(denied)?;
            if role == "compose" {
                let parsed = parse_document(text);
                match parsed {
                    Some(doc) => {
                        for (name, service) in doc["services"].as_object().into_iter().flatten() {
                            let active = service["profiles"].as_array().is_none_or(|profiles| {
                                profiles.is_empty()
                                    || profiles.iter().any(|p| {
                                        host.profiles
                                            .iter()
                                            .any(|profile| profile == "*" || p == profile)
                                    })
                            });
                            if active && !data.services.contains(name) {
                                data.services.push(name.clone())
                            }
                        }
                        if let Some(n) = doc["name"].as_str() {
                            hint = Some(n.to_owned())
                        }
                        match declarations(&doc, host.base()) {
                            Ok(mut deps) => inputs.append(&mut deps),
                            Err(_) => {
                                data.problem =
                                    Some("Unsupported or unsafe Compose file reference.".into())
                            }
                        }
                    }
                    None => {
                        data.problem =
                            Some("Invalid Compose YAML. Correct the document and reload.".into())
                    }
                }
            }
            if role == "project" && citadel_stacks::environment::has_cli_settings(text) {
                data.problem = Some("Reserved CLI variable in project environment.".into())
            }
        }
        data.files.push(file);
    }
    data.project = if name.is_empty() {
        hint.unwrap_or_else(|| {
            (if host.base().is_empty() {
                host.directory.as_str()
            } else {
                host.base()
            })
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
        })
    } else {
        name.into()
    };
    if data.project.is_empty() || !valid_root_id(&data.project) {
        data.problem = Some("Choose an explicit Compose project name.".into())
    }
    let mut hash = Sha256::new();
    let mut selection = host.clone();
    selection.target.clear();
    hash.update(serde_json::to_vec(&(&selection, &data.project, &inputs)).map_err(|_| denied())?);
    for f in &data.files {
        hash.update(
            serde_json::to_vec(&(&f.path, &f.role, !f.revision.is_empty(), &f.content))
                .map_err(|_| denied())?,
        )
    }
    data.revision = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(data)
}

// Decide the whole write set before replacing the first file. Each replacement
// checks identity again. Only the caller can reconcile an interrupted batch.
pub(super) fn save_batch(
    project: &Project,
    data: &mut HostSnapshot,
    approved: &mut Vec<(String, String)>,
    edits: Vec<HostEdit>,
    mut replace: impl FnMut(&HostEdit) -> Result<(), StackError>,
) -> Result<(), StackError> {
    super::editor::prepare(project, data, approved, &edits)?;
    let mut dirty = Vec::new();
    for edit in edits {
        let file = data
            .files
            .iter()
            .find(|f| f.path == edit.path)
            .filter(|f| f.writable && f.revision == edit.revision)
            .ok_or_else(denied)?;
        if file.content.as_ref() == Some(&edit.content) {
            data.saved.push(edit.path);
        } else {
            dirty.push(edit)
        }
    }

    // Publish dependencies before a Compose edit that may start using them.
    dirty.sort_by_key(|edit| edit.kind.is_none());
    for edit in dirty {
        if replace(&edit).is_err() {
            if data.saved.is_empty() {
                return Err(StackError::Conflict(
                    "File changed or save interrupted. Reload and compare with disk.".into(),
                ));
            }
            data.uncertain.push(edit.path);
            break;
        }
        // Permit same-batch Compose references only after exclusive creation.
        if let Some(extra) = edit.editor_role()
            && !data.editor_files.contains_key(&edit.path)
        {
            let role = if extra == "extra_env" {
                "env_file"
            } else {
                "configs"
            };
            approved.push((edit.path.clone(), role.to_owned()));
            approved.push((edit.path.clone(), extra.to_owned()));
        }
        // These are the exact bytes whose revision was checked before replacement.
        if let Some(file) = data.files.iter().find(|f| f.path == edit.path) {
            data.save_originals.push(file.clone());
        }
        data.saved.push(edit.path);
    }
    Ok(())
}
