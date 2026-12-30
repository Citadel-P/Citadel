use super::files::{Project, denied};
use crate::stacks::{self, engine_access, source_access};
use citadel_stacks::{StackError, host::*};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

// A selected project base can be empty, with all captured inputs elsewhere.
// Only create its counterpart inside the private run directory.
pub(crate) async fn stage_working_directory(
    root: &Path,
    host: &HostSelection,
) -> Result<PathBuf, StackError> {
    host.validate()?;
    let working = root.join(host.base());
    tokio::fs::create_dir_all(&working)
        .await
        .map_err(|_| denied())?;
    Ok(working)
}

pub(crate) fn arguments(
    mut args: Vec<String>,
    host: &HostSelection,
    working: &Path,
) -> Vec<String> {
    let mut flags = vec!["--project-directory".into(), working.display().to_string()];
    for profile in &host.profiles {
        flags.extend(["--profile".into(), profile.clone()]);
    }
    args.splice(1..1, flags);
    args
}

pub(super) async fn preview(
    data: &mut HostSnapshot,
    project: &Project,
    cancel: &CancellationToken,
) -> Result<Value, StackError> {
    let source = data.source(&data.selection)?;
    let tmp = stacks::PrivateRun::new().map_err(|_| denied())?;
    let root = tmp.path().join("source");
    tokio::fs::create_dir(&root).await.map_err(|_| denied())?;
    stacks::stage_source(&root, &source).await?;
    let files = source
        .compose_paths
        .iter()
        .map(|p| root.join(p))
        .collect::<Vec<_>>();
    let env = source
        .env_file_paths
        .iter()
        .map(|p| root.join(p))
        .collect::<Vec<_>>();
    let working = stage_working_directory(&root, &data.selection).await?;
    source_access::check_project(&files, &working, &root, true).await?;
    let mut args = stacks::compose_args(
        &files,
        None,
        &env,
        &data.project,
        &["config", "--format", "json"],
    );
    args = arguments(args, &data.selection, &working);
    let isolated = [
        "COMPOSE_DISABLE_ENV_FILE=1".into(),
        format!("HOME={}", tmp.path().display()),
        format!("DOCKER_CONFIG={}", tmp.path().display()),
    ];
    let (_, model) = prepare(
        "docker",
        project,
        &data.selection,
        args,
        &working,
        &root,
        tmp.path(),
        &isolated,
        cancel,
        false,
        &data.files,
    )
    .await?;
    data.services = model["services"]
        .as_object()
        .ok_or_else(denied)?
        .keys()
        .cloned()
        .collect();
    Ok(model)
}

// Keep Compose responsible for interpolation, merge rules and profile selection.
// Only change the paths Docker sees and prove the resulting model is equivalent.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn prepare(
    docker: &str,
    project: &Project,
    host: &HostSelection,
    mut args: Vec<String>,
    working: &Path,
    root: &Path,
    private: &Path,
    env: &[String],
    cancel: &CancellationToken,
    pull: bool,
    preview_files: &[HostFile],
) -> Result<(Option<PathBuf>, Value), StackError> {
    let render = |args| async move {
        let output = engine_access::render(docker, args, working, env, cancel)
            .await
            .map_err(|_| denied())?;
        if !output.succeeded() || output.stdout_truncated {
            if let Some(message) = environment_error(&output.stderr, root, preview_files) {
                return Err(StackError::Validation(message));
            }
            return Err(StackError::Validation(
                "Docker Compose could not validate the selected files, environment or profiles."
                    .into(),
            ));
        }
        serde_json::from_slice::<Value>(&output.stdout).map_err(|_| denied())
    };
    let mut model = render(args.clone()).await?;
    let mut overlay = json!({});

    let mapped = |file: &mut Value, role: &str| -> Result<(), StackError> {
        let path = Path::new(file.as_str().ok_or_else(denied)?);
        let rel = path
            .strip_prefix(root)
            .or_else(|_| path.strip_prefix(&host.directory))
            .ok()
            .and_then(Path::to_str)
            .filter(|s| valid_selector(s))
            .ok_or_else(denied)?;
        if project.entry(rel, role, true)?.revision.is_empty() {
            return Err(StackError::Validation(
                "A bind, config or secret source is missing on the Docker host.".into(),
            ));
        }
        *file = json!(Path::new(&host.directory).join(rel));
        Ok(())
    };
    for (name, service) in model["services"].as_object_mut().ok_or_else(denied)? {
        if pull && service.get("pull_policy").is_none() {
            service["pull_policy"] = json!("always");
            overlay["services"][name]["pull_policy"] = json!("always");
        }
        let mut mounts = vec![];
        if let Some(volumes) = service.get_mut("volumes").and_then(Value::as_array_mut) {
            for mount in volumes.iter_mut().filter(|v| v["type"] == "bind") {
                mapped(&mut mount["source"], "bind")?;
                mounts.push(mount.clone());
            }
        }
        if !mounts.is_empty() {
            overlay["services"][name]["volumes"] = json!(mounts)
        }
    }
    if model["services"].as_object().is_none_or(|s| s.is_empty()) {
        return Err(StackError::Validation(
            "Select profiles with active services.".into(),
        ));
    }
    for kind in ["configs", "secrets"] {
        if let Some(objects) = model.get_mut(kind).and_then(Value::as_object_mut) {
            for (key, object) in objects {
                if let Some(file) = object.get_mut("file") {
                    mapped(file, "secrets")?;
                    overlay[kind][key]["file"] = file.clone();
                }
            }
        }
    }
    if overlay == json!({}) {
        return Ok((None, model));
    }
    let path = private.join("host-paths.json");
    let body = serde_json::to_string(&overlay)
        .map_err(|_| denied())?
        .replace('$', "$$");
    tokio::fs::write(&path, body).await.map_err(|_| denied())?;
    args.splice(
        args.len() - 3..args.len() - 3,
        ["-f".into(), path.display().to_string()],
    );
    if render(args).await? != model {
        return Err(StackError::Validation(
            "Docker Compose changed the effective host model during path translation.".into(),
        ));
    }
    Ok((Some(path), model))
}

// Compose may quote the entire offending line, including credentials. Report
// only the location of a known project or service environment input.
fn environment_error(stderr: &[u8], root: &Path, files: &[HostFile]) -> Option<String> {
    std::str::from_utf8(stderr).ok()?.lines().find_map(|line| {
        let (path, reason) = line.strip_prefix("failed to read ")?.split_once(": line ")?;
        let relative = Path::new(path).strip_prefix(root).ok()?.to_str()?;
        let file = files.iter().find(|f| {
            f.path == relative && matches!(f.role.as_str(), "project" | "env_file")
        })?;
        let number = reason.split_once(':')?.0.parse::<u32>().ok()?;
        Some(format!(
            "Invalid environment file {} at line {number}. Use NAME=value entries and run shell commands in a terminal.",
            file.path
        ))
    })
}
