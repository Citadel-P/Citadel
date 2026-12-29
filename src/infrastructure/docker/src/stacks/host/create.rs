//! Inspect without creating anything. Validate new inputs with the same capture
//! and native Compose path as a linked Stack, then publish without replacement.
use super::{compose, files::*, project::capture};
use citadel_stacks::{StackError, host::*};
use rustix::fs::{Dir, Mode, OFlags, RenameFlags, mkdirat, openat, renameat_with};
use std::{collections::BTreeSet, fs::File, io::Write, os::unix::fs::MetadataExt};
use tokio_util::sync::CancellationToken;

fn conflict() -> StackError {
    StackError::Conflict("The project directory changed or is not empty. Check the files on the host before retrying.".into())
}

pub(super) fn inspect(
    path: String,
    daemon: &str,
    restricted: bool,
    roots: &[Root],
) -> Result<HostSnapshot, StackError> {
    let base = physical(&path)?;
    let dir = if restricted {
        root_for(roots, &path)?.open(&path, false)
    } else {
        directory(&base)
    };
    if let Ok(dir) = dir {
        for name in COMPOSE_NAMES {
            match beneath(&dir, name, OFlags::PATH) {
                Ok(f) if f.metadata().is_ok_and(|m| m.is_file() && m.nlink() == 1) => {
                    return Ok(HostSnapshot {
                        selection: HostSelection {
                            directory: path,
                            compose_paths: vec![name.into()],
                            ..Default::default()
                        },
                        target: format!("{daemon}:{}", identity(&dir)?),
                        ..Default::default()
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                _ => return Err(denied()),
            }
        }
        check_empty(&dir, None)?;
    }
    let (_, _, target) = destination(&path, daemon, roots, None)?;
    Ok(HostSnapshot {
        new_project: true,
        target,
        selection: HostSelection {
            directory: path,
            compose_paths: vec!["compose.yaml".into()],
            ..Default::default()
        },
        ..Default::default()
    })
}

fn check_empty(dir: &File, staging: Option<&str>) -> Result<(), StackError> {
    for entry in Dir::read_from(dir).map_err(|_| denied())? {
        let entry = entry.map_err(|_| denied())?;
        let name = entry.file_name().to_bytes();
        if !matches!(name, b"." | b"..") && staging.map(str::as_bytes) != Some(name) {
            return Err(conflict());
        }
    }
    Ok(())
}

// For a missing child pin its parent. For an empty directory pin the directory
// itself. Both states must still match Core's observation at publication time.
fn destination(
    path: &str,
    daemon: &str,
    roots: &[Root],
    staging: Option<&str>,
) -> Result<(File, String, String), StackError> {
    physical(path)?;
    let root = root_for(roots, path)?;
    let (parent, name) = path.rsplit_once('/').ok_or_else(denied)?;
    if !root.contains_child(path) || !valid_project_directory(name) {
        return Err(denied());
    }
    let parent = root.open(parent, true)?;
    let (dest, child) = match beneath(&parent, name, OFlags::RDONLY | OFlags::DIRECTORY) {
        Ok(dir) => {
            check_empty(&dir, staging)?;
            if identity(&directory(&physical(path)?)?)? != identity(&dir)? {
                return Err(denied());
            }
            (dir, String::new())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (parent, name.to_owned()),
        Err(_) => return Err(denied()),
    };
    if !writable(&dest) {
        return Err(StackError::Validation(
            "Choose a writable Host directory.".into(),
        ));
    }
    let state = if child.is_empty() { "" } else { "missing:" };
    let target = format!("{daemon}:{state}{}", identity(&dest)?);
    Ok((dest, child, target))
}

fn stage(dir: &File, edits: &[HostEdit]) -> Result<(), StackError> {
    let mut budget = 12 * 1024 * 1024_usize;
    if edits.is_empty() || edits.len() > 64 {
        return Err(denied());
    }
    for edit in edits {
        if !valid_selector(&edit.path)
            || !edit.revision.is_empty()
            || edit.content.len() > 2097152
            || edit.content.contains('\0')
        {
            return Err(denied());
        }
        budget = budget.checked_sub(edit.content.len()).ok_or_else(denied)?;
        let mut parts = edit.path.split('/');
        let name = parts.next_back().ok_or_else(denied)?;
        let mut parent = dir.try_clone().map_err(|_| denied())?;
        for component in parts {
            match mkdirat(&parent, component, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                Err(_) => return Err(denied()),
            }
            parent = beneath(&parent, component, OFlags::DIRECTORY | OFlags::RDONLY)
                .map_err(|_| denied())?;
        }
        let mut file = File::from(
            openat(
                &parent,
                name,
                OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::WRONLY | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|_| conflict())?,
        );
        file.write_all(edit.content.as_bytes())
            .map_err(|_| denied())?;
        file.sync_all().map_err(|_| denied())?;
        parent.sync_all().map_err(|_| denied())?;
    }
    dir.sync_all().map_err(|_| denied())
}

// Validation can take time. If a host process replaces the staging directory
// while Compose runs, cancellation must not recursively remove its replacement.
struct Staging {
    tmp: tempfile::TempDir,
    project: Project,
}

impl Drop for Staging {
    fn drop(&mut self) {
        let current = self.tmp.path().symlink_metadata();
        let original = self.project.dir.metadata();
        if !matches!((current, original), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
        {
            self.tmp.disable_cleanup(true);
        }
    }
}

pub(super) async fn create(
    host: HostSelection,
    project: String,
    target: String,
    edits: Vec<HostEdit>,
    daemon: &str,
    cancel: &CancellationToken,
    roots: &[Root],
) -> Result<HostSnapshot, StackError> {
    host.validate()?;
    if !host.target.is_empty() || !valid_root_id(&project) {
        return Err(denied());
    }
    let (dest, child, initial) = destination(&host.directory, daemon, roots, None)?;
    if target != initial {
        return Err(conflict());
    }
    if cancel.is_cancelled() {
        return Err(StackError::Cancelled);
    }
    // A private sibling on the same filesystem lets renameat2 publish the
    // complete tree atomically for a new project. Keep the parent fd pinned.
    use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
    let tmp = tempfile::Builder::new()
        .prefix(".citadel-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(format!("/proc/self/fd/{}", dest.as_raw_fd()))
        .map_err(|_| denied())?;
    let slot = tmp
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(denied)?
        .to_owned();
    let dir =
        open_confined(&dest, &slot, OFlags::DIRECTORY | OFlags::RDONLY).map_err(|_| denied())?;
    let mut staging = Staging {
        tmp,
        project: Project {
            target: format!("{daemon}:{}", identity(&dir)?),
            dir,
            writable: true,
        },
    };
    let staged = &staging.project;
    stage(&staged.dir, &edits)?;
    let mut data = capture(staged, &host, &project, None)?;
    if let Some(message) = data.problem {
        return Err(StackError::Validation(message));
    }
    if !host.base().is_empty()
        && beneath(&staged.dir, host.base(), OFlags::DIRECTORY | OFlags::PATH).is_err()
    {
        return Err(StackError::Validation(
            "Choose a working directory containing a project file.".into(),
        ));
    }
    for edit in &edits {
        if !data.files.iter().any(|f| {
            f.path == edit.path
                && matches!(
                    f.role.as_str(),
                    "compose" | "project" | "env_file" | "configs" | "label_file"
                )
        }) {
            return Err(StackError::Validation("Only selected Compose files and referenced environment, config and label files can be created.".into()));
        }
    }
    compose::preview(&mut data, staged, cancel).await?;
    if cancel.is_cancelled() {
        return Err(StackError::Cancelled);
    }
    let (live, _, current) = destination(
        &host.directory,
        daemon,
        roots,
        child.is_empty().then_some(slot.as_str()),
    )?;
    if current != target
        || identity(&dest)? != identity(&live)?
        || identity(&open_confined(&live, &slot, OFlags::PATH).map_err(|_| conflict())?)?
            != identity(&staged.dir)?
        || capture(staged, &host, &project, Some(&data.approved()))?.files != data.files
    {
        return Err(conflict());
    }
    if child.is_empty() {
        let first = host.compose_paths[0].split('/').next().ok_or_else(denied)?;
        let mut entries = edits
            .iter()
            .filter_map(|e| e.path.split('/').next())
            .collect::<BTreeSet<_>>();
        entries.remove(first);
        // Keep the existing directory and its metadata. Never undo published
        // entries on error, as a concurrent host edit may already own them.
        for name in entries.into_iter().chain([first]) {
            renameat_with(&staged.dir, name, &dest, name, RenameFlags::NOREPLACE)
                .map_err(|_| conflict())?;
        }
        staging.tmp.disable_cleanup(true);
        std::fs::remove_dir(staging.tmp.path()).map_err(|_| conflict())?;
    } else {
        renameat_with(&dest, slot.as_str(), &dest, &child, RenameFlags::NOREPLACE)
            .map_err(|_| conflict())?;
        staging.tmp.disable_cleanup(true);
    }
    dest.sync_all().map_err(|_| conflict())?;
    let root = root_for(roots, &host.directory)?;
    let dir = root.open(&host.directory, true)?;
    let expected = if child.is_empty() { &dest } else { &staged.dir };
    if identity(&dir)? != identity(expected)? {
        return Err(conflict());
    }
    let published = Project {
        target: format!("{daemon}:{}", identity(&dir)?),
        dir,
        writable: true,
    };
    let mut saved = capture(&published, &host, &project, Some(&data.approved()))?;
    if saved.problem.is_some() || saved.files != data.files || saved.revision != data.revision {
        return Err(conflict());
    }
    saved.services = data.services;
    Ok(saved)
}
