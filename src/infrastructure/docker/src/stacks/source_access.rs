//! Check file references before Compose opens them. Resolved service admission runs afterwards.
use super::{StackError, environment};
use serde_yaml_ng::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

fn invalid(field: &str) -> StackError {
    StackError::Validation(format!(
        "Cannot verify Stack {field}. Use files from the staged project or a Citadel binding."
    ))
}

async fn confined(
    base: &Path,
    value: &Value,
    root: &Path,
    field: &str,
) -> Result<PathBuf, StackError> {
    let source = value
        .as_str()
        .filter(|v| !v.is_empty() && !v.contains(['$', '~']) && !v.contains("://"))
        .ok_or_else(|| invalid(field))?;
    let supplied = base.join(source);
    let canonical = tokio::fs::canonicalize(&supplied)
        .await
        .map_err(|_| invalid(field))?;
    if !canonical.starts_with(root) {
        return Err(invalid(field));
    }
    // Compose cleans ".." before opening the file. Across a symlink that can
    // select a different file than the operating system's component-wise lookup.
    if supplied
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        let mut cleaned = PathBuf::new();
        for part in supplied.components() {
            if part == std::path::Component::ParentDir {
                cleaned.pop();
            } else {
                cleaned.push(part);
            }
        }
        if tokio::fs::canonicalize(&cleaned)
            .await
            .map_err(|_| invalid(field))?
            != canonical
        {
            return Err(invalid(field));
        }
        return Ok(cleaned);
    }
    Ok(supplied)
}

// Compose ignores a missing optional env file. Verify the parent even in that case,
// and reject dangling symlinks, which could resolve outside the project on a retry.
async fn check_optional_file(
    base: &Path,
    value: &Value,
    root: &Path,
    field: &str,
) -> Result<(), StackError> {
    let source = value.as_str().ok_or_else(|| invalid(field))?;
    let path = base.join(source);
    if tokio::fs::symlink_metadata(&path)
        .await
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        if source.is_empty()
            || source.contains(['$', '~'])
            || source.contains("://")
            || !path.starts_with(root)
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(invalid(field));
        }
        let mut parent = path.parent().ok_or_else(|| invalid(field))?;
        loop {
            match tokio::fs::symlink_metadata(parent).await {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    parent = parent.parent().ok_or_else(|| invalid(field))?;
                }
                Ok(_)
                    if tokio::fs::canonicalize(parent)
                        .await
                        .is_ok_and(|dir| dir.starts_with(root)) =>
                {
                    return Ok(());
                }
                _ => return Err(invalid(field)),
            }
        }
    }
    confined(base, value, root, field).await.map(|_| ())
}

fn entries(value: &Value) -> &[Value] {
    match value {
        Value::Sequence(items) => items,
        Value::Null => &[],
        single => std::slice::from_ref(single),
    }
}

// Signed Agent inputs can refer to an existing checkout; generated overrides live
// in the private run directory. Both roots are established by the source preparer.
pub(super) async fn input_paths(
    files: &[PathBuf],
    working: &Path,
    staged: &Path,
) -> Result<(), StackError> {
    let working = tokio::fs::canonicalize(working)
        .await
        .map_err(|_| invalid("working directory"))?;
    let staged = tokio::fs::canonicalize(staged)
        .await
        .map_err(|_| invalid("source directory"))?;
    for file in files {
        let path = tokio::fs::canonicalize(file)
            .await
            .map_err(|_| invalid("source file"))?;
        if !path.starts_with(&staged) && !path.starts_with(&working) {
            return Err(invalid("source file"));
        }
    }
    Ok(())
}

pub(super) fn unsupported_init(service: &str) -> StackError {
    StackError::Validation(format!(
        "Service {service} uses pre_start init containers. Citadel cannot verify their permissions. Remove pre_start before applying this Stack."
    ))
}

pub(super) async fn check(
    files: &[PathBuf],
    working: &Path,
    staged: &Path,
) -> Result<(), StackError> {
    let working = tokio::fs::canonicalize(working)
        .await
        .map_err(|_| invalid("working directory"))?;
    let staged = tokio::fs::canonicalize(staged)
        .await
        .map_err(|_| invalid("source directory"))?;
    let root = if working.starts_with(&staged) {
        &staged
    } else {
        &working
    };
    let project = files.first().and_then(|f| f.parent()).unwrap_or(&working);
    let mut pending = files
        .iter()
        .map(|f| (f.clone(), project.to_path_buf()))
        .collect::<Vec<_>>();
    let mut checked = HashSet::new();
    let mut budget = 12 * 1024 * 1024;
    while let Some((file, base)) = pending.pop() {
        let file = tokio::fs::canonicalize(file)
            .await
            .map_err(|_| invalid("Compose file"))?;
        if !file.starts_with(root) && !file.starts_with(&staged) {
            return Err(invalid("Compose file"));
        }
        if !checked.insert((file.clone(), base.clone())) {
            continue;
        }
        if checked.len() > 128 {
            return Err(invalid("include count"));
        }
        let input = environment::read_source(&file, budget).await?;
        budget -= input.len();
        let mut yaml: Value =
            serde_yaml_ng::from_slice(&input).map_err(|_| invalid("Compose YAML"))?;
        yaml.apply_merge()
            .map_err(|_| invalid("Compose YAML merge"))?;
        // Includes change the base directory for relative paths in the included project.
        for include in entries(&yaml["include"]) {
            let paths = include.get("path").unwrap_or(include);
            let mut paths = entries(paths).iter();
            let first = paths.next().ok_or_else(|| invalid("include.path"))?;
            let first_file = confined(&base, first, root, "include.path").await?;
            let project = if let Some(dir) = include.get("project_directory") {
                confined(&base, dir, root, "include.project_directory").await?
            } else {
                // Compose uses the directory of the supplied filename, even for a symlink.
                let directory = first_file.parent().ok_or_else(|| invalid("include.path"))?;
                confined(
                    directory,
                    &Value::String(".".into()),
                    root,
                    "include.project_directory",
                )
                .await?
            };
            let env_files = entries(&include["env_file"]);
            if env_files.is_empty() {
                check_optional_file(
                    &project,
                    &Value::String(".env".into()),
                    root,
                    "include.env_file",
                )
                .await?;
            } else {
                for env in env_files {
                    confined(&base, env, root, "include.env_file").await?;
                }
            }
            pending.push((first_file, project.clone()));
            for name in paths {
                pending.push((
                    confined(&base, name, root, "include.path").await?,
                    project.clone(),
                ));
            }
        }
        for kind in ["configs", "secrets"] {
            for def in yaml[kind].as_mapping().into_iter().flat_map(|m| m.values()) {
                // Docker resolves external references on the target. Admission checks
                // the referenced object and initiating actor after interpolation.
                if def.get("environment").is_some() {
                    return Err(invalid(kind));
                }
                if let Some(value) = def.get("file") {
                    // Citadel stages its own Swarm secret override inside the private run directory.
                    let allowed = if file.starts_with(&staged) {
                        &staged
                    } else {
                        root
                    };
                    confined(&base, value, allowed, kind).await?;
                }
            }
        }
        for (name, service) in yaml["services"].as_mapping().into_iter().flatten() {
            if !entries(&service["pre_start"]).is_empty() {
                return Err(unsupported_init(name.as_str().unwrap_or("unknown")));
            }
            if service.get("provider").is_some() || !service["credential_spec"].is_null() {
                return Err(invalid("service host provider"));
            }
            if let Some(source) = service["extends"].get("file") {
                pending.push((
                    confined(&base, source, root, "extends.file").await?,
                    base.clone(),
                ));
            }
            for field in ["env_file", "label_file"] {
                for entry in entries(&service[field]) {
                    let path = entry.get("path").unwrap_or(entry);
                    if field == "env_file" && entry.get("required") == Some(&Value::Bool(false)) {
                        check_optional_file(&base, path, root, field).await?;
                    } else {
                        confined(&base, path, root, field).await?;
                    }
                }
            }
            if let Some(build) = service.get("build") {
                // A Dockerfile build may use only the ordinary staged context. Privileged builders
                // and additional host inputs are outside Stack execution authority.
                if let Some(options) = build.as_mapping()
                    && options.keys().any(|k| {
                        !matches!(
                            k.as_str(),
                            Some(
                                "context"
                                    | "dockerfile"
                                    | "dockerfile_inline"
                                    | "args"
                                    | "target"
                                    | "labels"
                                    | "platforms"
                                    | "no_cache"
                                    | "pull"
                            )
                        )
                    })
                {
                    return Err(StackError::Validation("Use a Build Project for advanced build options and reference its image in this Stack.".into()));
                }
                let context = if build.is_string() {
                    confined(&base, build, root, "build.context").await?
                } else if let Some(ctx) = build.get("context") {
                    confined(&base, ctx, root, "build.context").await?
                } else {
                    base.clone()
                };
                if build.get("dockerfile_inline").is_none() {
                    let default = Value::String("Dockerfile".into());
                    confined(
                        &context,
                        build.get("dockerfile").unwrap_or(&default),
                        root,
                        "build.dockerfile",
                    )
                    .await?;
                }
            }
        }
    }
    Ok(())
}

/// A placeholder in an unrelated service can make Compose reject its entire
/// unexpanded model. Recover only literal review fields from flat definitions.
/// Includes and inheritance require Compose's own unexpanded render.
pub(super) async fn literal_review_fields(files: &[PathBuf]) -> Option<serde_json::Value> {
    use serde_json::{Value as Json, json};
    let mut result = json!({"services": {}});
    let mut ambiguous = HashSet::new();
    let mut budget = 12 * 1024 * 1024;
    for file in files {
        let input = environment::read_source(file, budget).await.ok()?;
        budget -= input.len();
        let mut yaml: Value = serde_yaml_ng::from_slice(&input).ok()?;
        yaml.apply_merge().ok()?;
        if yaml.get("include").is_some() {
            return None;
        }
        for (name, service) in yaml["services"].as_mapping().into_iter().flatten() {
            let name = name.as_str()?;
            if service.get("extends").is_some() {
                ambiguous.insert(name.to_owned());
            }
            for field in ["image", "network_mode", "devices", "volumes"] {
                let Some(raw) = service.get(field) else {
                    continue;
                };
                if !result["services"][name][field].is_null() {
                    ambiguous.insert(name.to_owned());
                }
                let mut value = serde_json::to_value(raw).ok()?;
                // A missing or interpolated mount option must never become literal evidence.
                if value.to_string().contains('$') {
                    value = Json::String("$".into());
                }
                if field == "volumes"
                    && let Some(mounts) = value.as_array_mut()
                {
                    for mount in mounts.iter_mut() {
                        if let Some(short) = mount.as_str() {
                            let parts = short.split(':').collect::<Vec<_>>();
                            *mount = match parts.as_slice() {
                                [src, dst] | [src, dst, "rw"] if src.starts_with('/') => {
                                    json!({"type":"bind", "source":src, "target":dst})
                                }
                                [src, dst, "ro"] if src.starts_with('/') => {
                                    json!({"type":"bind", "source":src, "target":dst, "read_only":true})
                                }
                                _ => Json::Null,
                            };
                        }
                    }
                }
                result["services"][name][field] = value;
            }
        }
    }
    for name in ambiguous {
        result["services"].as_object_mut()?.remove(&name);
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn include_environment_uses_the_including_directory_and_first_override_path() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("repo");
        for directory in ["child/nested", "overrides"] {
            std::fs::create_dir_all(project.join(directory)).unwrap();
        }
        let main = project.join("compose.yml");
        std::fs::write(
            project.join("child/base.yml"),
            "include: [nested/base.yml]\nservices: {}",
        )
        .unwrap();
        std::fs::write(project.join("child/nested/base.yml"), "services: {}").unwrap();
        std::fs::write(project.join("child/nested/.env"), "NESTED=yes").unwrap();
        std::fs::write(project.join("child/service.env"), "SERVICE=yes").unwrap();
        std::fs::write(
            project.join("overrides/extra.yml"),
            "services: {web: {env_file: service.env}}",
        )
        .unwrap();
        std::fs::write(project.join("fixture.env"), "MARKER=staged").unwrap();
        std::fs::write(temp.path().join("fixture.env"), "MARKER=adjacent").unwrap();
        let manifest = "include:\n  - path: [child/base.yml, overrides/extra.yml]\n    env_file: fixture.env\n";
        std::fs::write(&main, manifest).unwrap();
        check(std::slice::from_ref(&main), &project, &project)
            .await
            .unwrap();
        std::fs::write(
            &main,
            manifest.replace("env_file: fixture.env", "env_file: ../fixture.env"),
        )
        .unwrap();
        assert!(matches!(check(&[main], &project, &project).await,
            Err(StackError::Validation(message)) if message.contains("include.env_file")));
    }

    #[tokio::test]
    async fn references_stay_inside_the_staged_project_and_includes_are_checked() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("repo");
        std::fs::create_dir(&project).unwrap();
        let main = project.join("compose.yml");
        let included = project.join("included.yml");
        std::fs::write(&main, "include: [included.yml]\nservices: {}").unwrap();
        std::fs::write(project.join("app.env"), "MODE=demo").unwrap();
        std::fs::write(
            &included,
            "services: {app: {image: app, env_file: app.env}}",
        )
        .unwrap();
        check(std::slice::from_ref(&main), &project, &project)
            .await
            .unwrap();
        std::fs::write(
            &included,
            "services: {app: {image: app, env_file: [{path: optional/app.env, required: false}]}}",
        )
        .unwrap();
        check(std::slice::from_ref(&main), &project, &project)
            .await
            .unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.path(), project.join("optional")).unwrap();
            assert!(
                check(std::slice::from_ref(&main), &project, &project)
                    .await
                    .is_err()
            );
        }
        std::fs::write(root.path().join("outside.env"), "").unwrap();
        std::fs::write(
            &included,
            "services: {app: {image: app, env_file: ../outside.env}}",
        )
        .unwrap();
        assert!(check(&[main], &project, &project).await.is_err());
    }
}
