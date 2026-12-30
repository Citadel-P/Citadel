use citadel_stacks::{StackError, host::*};
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Root {
    id: String,
    host_path: String,
    executor_path: Option<PathBuf>,
    #[serde(default)]
    access: Option<String>,
}
pub(super) fn denied() -> StackError {
    StackError::Conflict("Host path unavailable. Verify the selected directory, file permissions and read-only /host mount.".into())
}
fn stale() -> StackError {
    StackError::Conflict("A host file changed. Compare with disk before saving again.".into())
}
pub(super) fn roots() -> Result<Vec<Root>, StackError> {
    let roots: Vec<Root> = serde_json::from_str(
        &std::env::var("CITADEL_STACK_HOST_ROOTS").unwrap_or_else(|_| "[]".into()),
    )
    .map_err(|_| denied())?;
    if roots.len() > 32
        || roots.iter().any(|r| {
            !valid_root_id(&r.id)
                || !matches!(r.access.as_deref(), None | Some("read" | "readWrite"))
        })
    {
        return Err(denied());
    }
    Ok(roots)
}
pub(super) fn directory(p: &Path) -> Result<File, StackError> {
    openat2(
        CWD,
        p,
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )
    .map(File::from)
    .map_err(|_| denied())
}
pub(super) fn physical(path: &str) -> Result<PathBuf, StackError> {
    let name = path
        .strip_prefix('/')
        .filter(|v| valid_selector(v))
        .ok_or_else(denied)?;
    if matches!(
        name,
        "home" | "var" | "var/lib" | "tmp" | "srv" | "opt" | "app" | "data"
    ) || std::env::var_os("CITADEL_DATA_ROOT").is_some_and(|root| {
        Path::new(path).starts_with(&root) || Path::new(&root).starts_with(path)
    }) || matches!(
        name.split('/').next(),
        Some(
            "proc"
                | "sys"
                | "dev"
                | "run"
                | "etc"
                | "usr"
                | "boot"
                | "host"
                | "root"
                | "bin"
                | "lib"
                | "sbin"
        )
    ) || name.split('/').any(|p| {
        p.starts_with('.')
            || matches!(
                p,
                "citadel-data" | "containerd" | "credentials" | "stack-roots"
            )
    }) || [
        "var/lib/docker",
        "var/lib/citadel",
        "app/data",
        "data/citadel",
    ]
    .iter()
    .any(|d| Path::new(name).starts_with(d))
    {
        return Err(denied());
    }
    if Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists() {
        let mount = directory(Path::new("/host"))?;
        if !rustix::fs::fstatvfs(&mount)
            .map_err(|_| denied())?
            .f_flag
            .contains(rustix::fs::StatVfsMountFlags::RDONLY)
        {
            return Err(denied());
        }
        Ok(Path::new("/host").join(name))
    } else {
        Ok(PathBuf::from(path))
    }
}
pub(super) fn identity(dir: &File) -> Result<String, StackError> {
    let s = dir.metadata().map_err(|_| denied())?;
    Ok(format!("{}:{}", s.dev(), s.ino()))
}

pub(super) fn beneath(dir: &File, name: &str, flags: OFlags) -> std::io::Result<File> {
    if !valid_selector(name) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    open_confined(dir, name, flags)
}

pub(super) fn open_confined(dir: &File, name: &str, flags: OFlags) -> std::io::Result<File> {
    openat2(
        dir,
        name,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH
            | ResolveFlags::NO_SYMLINKS
            | ResolveFlags::NO_MAGICLINKS
            | ResolveFlags::NO_XDEV,
    )
    .map(File::from)
    .map_err(Into::into)
}
// Root boundaries apply to the executor, even for paths typed directly or
// suggested by a container label. Never resolve a project through a nested mount.
pub(super) fn root_for<'a>(roots: &'a [Root], path: &str) -> Result<&'a Root, StackError> {
    let path = Path::new(path);
    let root = roots
        .iter()
        .find(|r| path.starts_with(&r.host_path))
        .ok_or(StackError::Forbidden)?;
    if roots.iter().any(|r| {
        !std::ptr::eq(r, root)
            && (r.id == root.id
                || Path::new(&r.host_path).starts_with(&root.host_path)
                || Path::new(&root.host_path).starts_with(&r.host_path))
    }) {
        return Err(StackError::Conflict(
            "Configure distinct, non-overlapping Host directories.".into(),
        ));
    }
    physical(&root.host_path)?;
    Ok(root)
}

impl Root {
    pub(super) fn contains_child(&self, path: &str) -> bool {
        Path::new(path) != Path::new(&self.host_path)
    }
    pub(super) fn open(&self, path: &str, write: bool) -> Result<File, StackError> {
        let base = physical(&self.host_path)?;
        let mut dir = directory(&base)?;
        if write {
            if self.access.as_deref() != Some("readWrite") {
                return Err(StackError::Forbidden);
            }
            let mapped = self
                .executor_path
                .as_deref()
                .unwrap_or(Path::new(&self.host_path));
            if (base.starts_with("/host") && self.executor_path.is_none())
                || !mapped.is_absolute()
                || mapped.starts_with("/host")
                || mapped
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(denied());
            }
            let dest = directory(mapped)?;
            if identity(&dest)? != identity(&dir)? {
                return Err(denied());
            }
            dir = dest;
        }
        let relative = Path::new(path)
            .strip_prefix(&self.host_path)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(denied)?;
        if relative.is_empty() {
            return Ok(dir);
        }
        let selected =
            beneath(&dir, relative, OFlags::DIRECTORY | OFlags::RDONLY).map_err(|_| denied())?;
        if write && identity(&selected)? != identity(&directory(&physical(path)?)?)? {
            return Err(denied());
        }
        Ok(selected)
    }
}

pub(super) fn writable(dir: &File) -> bool {
    use rustix::fs::{Access, AtFlags, StatVfsMountFlags, accessat, fstatvfs};
    fstatvfs(dir).is_ok_and(|s| !s.f_flag.contains(StatVfsMountFlags::RDONLY))
        && accessat(
            dir,
            ".",
            Access::WRITE_OK | Access::EXEC_OK,
            AtFlags::EACCESS,
        )
        .is_ok()
}

pub(crate) struct Project {
    pub dir: File,
    pub target: String,
    pub writable: bool,
}
impl Project {
    pub fn open(host: &HostSelection, daemon: &str) -> Result<Self, StackError> {
        Self::open_scoped(host, daemon, false, &roots()?)
    }
    pub(super) fn open_scoped(
        host: &HostSelection,
        daemon: &str,
        restricted: bool,
        roots: &[Root],
    ) -> Result<Self, StackError> {
        host.validate()?;
        let base = physical(&host.directory)?;
        let root = match root_for(roots, &host.directory) {
            Ok(root) => Some(root),
            Err(StackError::Forbidden) if !restricted => None,
            Err(error) => return Err(error),
        };
        let mut dir = match root {
            Some(root) => root.open(&host.directory, false)?,
            None => directory(&base)?,
        };
        if !host.base().is_empty() {
            beneath(&dir, host.base(), OFlags::PATH | OFlags::DIRECTORY).map_err(|_| {
                StackError::Validation(
                    "Choose an existing working directory inside the host project.".into(),
                )
            })?;
        }
        let identity = identity(&dir)?;
        let target = format!("{daemon}:{identity}");
        if !host.target.is_empty() && host.target != target {
            return Err(stale());
        }
        // A missing writable bind must not prevent reading a verified source.
        // Never use the read handle to replace files, even on a native executor.
        let mut can_write = false;
        if let Some(root) = root
            && root.access.as_deref() == Some("readWrite")
            && let Ok(dest) = root.open(&host.directory, true)
        {
            if self::identity(&dest)? != identity {
                return Err(denied());
            }
            can_write = writable(&dest);
            dir = dest;
        }
        Ok(Self {
            dir,
            target,
            writable: can_write,
        })
    }
    pub fn entry(&self, path: &str, role: &str, required: bool) -> Result<HostFile, StackError> {
        self.bounded_entry(path, role, required, usize::MAX)
    }
    pub(super) fn bounded_entry(
        &self,
        path: &str,
        role: &str,
        required: bool,
        remaining: usize,
    ) -> Result<HostFile, StackError> {
        let mut file = HostFile {
            path: path.into(),
            role: role.into(),
            required,
            writable: false,
            revision: String::new(),
            content: None,
        };
        let handle = match beneath(&self.dir, path, OFlags::PATH) {
            Ok(handle) => handle,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(file),
            Err(_) => return Err(denied()),
        };
        let meta = handle.metadata().map_err(|_| denied())?;
        if role == "bind" && meta.is_dir() {
            file.revision = "present".into();
            return Ok(file);
        }
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(denied());
        }
        file.writable = self.writable
            && meta.len() <= 2 * 1024 * 1024
            && matches!(
                role,
                "compose" | "project" | "env_file" | "configs" | "editor"
            )
            && meta.mode() & 0o7200 == 0o200
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.gid() == rustix::process::getegid().as_raw();
        if matches!(role, "bind" | "secrets" | "configs") || meta.len() > remaining as u64 {
            file.revision = "present".into();
            return Ok(file);
        }
        let (content, revision) = read(&handle)?;
        file.content = Some(content);
        file.revision = revision;
        Ok(file)
    }
    fn write_parent<'a>(&self, path: &'a str) -> Result<(File, &'a str), StackError> {
        if !self.writable || !valid_selector(path) {
            return Err(denied());
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let dir = if parent.is_empty() {
            self.dir.try_clone()
        } else {
            beneath(&self.dir, parent, OFlags::DIRECTORY | OFlags::RDONLY)
        }
        .map_err(|_| {
            StackError::Validation("Choose an existing directory inside this Host project.".into())
        })?;
        if !writable(&dir) {
            return Err(denied());
        }
        Ok((dir, name))
    }
    pub(super) fn check_new(&self, path: &str) -> Result<(), StackError> {
        let (dir, name) = self.write_parent(path)?;
        match beneath(&dir, name, OFlags::PATH) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(stale()),
        }
    }
    pub fn replace(&self, edit: &HostEdit) -> Result<(), StackError> {
        use rustix::fs::{AtFlags, RenameFlags, renameat_with, unlinkat};
        let (dir, name) = self.write_parent(&edit.path)?;
        if edit.kind.is_some() != edit.revision.is_empty() {
            return Err(denied());
        }
        let original = if edit.kind.is_some() {
            None
        } else {
            let handle = beneath(&dir, name, OFlags::PATH).map_err(|_| stale())?;
            let meta = handle.metadata().map_err(|_| denied())?;
            if meta.mode() & 0o7200 != 0o200
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.gid() != rustix::process::getegid().as_raw()
                || read(&handle)?.1 != edit.revision
            {
                return Err(stale());
            }
            Some(meta)
        };
        let slot = format!(".citadel-{}", uuid::Uuid::now_v7());
        let mut temp = File::from(
            rustix::fs::openat(
                &dir,
                slot.as_str(),
                OFlags::CREATE | OFlags::EXCL | OFlags::RDWR | OFlags::NOFOLLOW,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|_| denied())?,
        );
        let mut stage = || -> Result<(), StackError> {
            temp.write_all(edit.content.as_bytes())
                .map_err(|_| denied())?;
            if let Some(meta) = &original {
                rustix::fs::fchmod(&temp, Mode::from_bits_truncate(meta.mode() & 0o777))
                    .map_err(|_| denied())?;
                let new = temp.metadata().map_err(|_| denied())?;
                if (new.uid(), new.gid(), new.mode()) != (meta.uid(), meta.gid(), meta.mode()) {
                    return Err(denied());
                }
            }
            temp.sync_all().map_err(|_| denied())?;
            if identity(&open_confined(&dir, &slot, OFlags::PATH).map_err(|_| stale())?)?
                != identity(&temp)?
            {
                return Err(stale());
            }
            if original.is_none() {
                return renameat_with(&dir, slot.as_str(), &dir, name, RenameFlags::NOREPLACE)
                    .map_err(|_| stale());
            }
            if read(&beneath(&dir, name, OFlags::PATH).map_err(|_| stale())?)?.1 != edit.revision {
                return Err(stale());
            }
            renameat_with(&dir, slot.as_str(), &dir, name, RenameFlags::EXCHANGE)
                .map_err(|_| denied())
        };
        if let Err(e) = stage() {
            if open_confined(&dir, &slot, OFlags::PATH)
                .is_ok_and(|f| identity(&f).ok() == identity(&temp).ok())
            {
                let _ = unlinkat(&dir, slot.as_str(), AtFlags::empty());
            }
            return Err(e);
        }
        if original.is_none() {
            return dir.sync_all().map_err(|_| stale());
        }
        // The displaced file is recoverable even if a concurrent rename won the race.
        let displaced = open_confined(&dir, &slot, OFlags::PATH)
            .ok()
            .and_then(|f| read(&f).ok());
        if displaced.is_none_or(|(_, revision)| revision != edit.revision) {
            if beneath(&dir, name, OFlags::PATH)
                .is_ok_and(|f| identity(&f).ok() == identity(&temp).ok())
            {
                let _ = renameat_with(&dir, slot.as_str(), &dir, name, RenameFlags::EXCHANGE);
            }
            return Err(stale());
        }
        dir.sync_all().map_err(|_| stale())?;
        unlinkat(&dir, slot.as_str(), AtFlags::empty()).map_err(|_| stale())?;
        dir.sync_all().map_err(|_| stale())
    }
}
fn read(handle: &File) -> Result<(String, String), StackError> {
    use std::os::fd::AsRawFd;
    let meta = handle.metadata().map_err(|_| denied())?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > 2097152 {
        return Err(denied());
    }
    let mut bytes = String::new();
    File::open(format!("/proc/self/fd/{}", handle.as_raw_fd()))
        .map_err(|_| denied())?
        .take(2097153)
        .read_to_string(&mut bytes)
        .map_err(|_| denied())?;
    if bytes.len() > 2097152 || bytes.contains('\0') {
        return Err(denied());
    }
    let revision = Sha256::digest(format!(
        "{}:{}:{}:{}:{}",
        identity(handle)?,
        meta.uid(),
        meta.gid(),
        meta.mode(),
        bytes
    ))
    .iter()
    .map(|b| format!("{b:02x}"))
    .collect();
    Ok((bytes, revision))
}
pub(super) fn discovery_configured() -> bool {
    roots().is_ok_and(|roots| !roots.is_empty())
}

pub(super) const COMPOSE_NAMES: [&str; 4] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yaml",
    "docker-compose.yml",
];

pub(super) fn accessible_hint(roots: &[Root], path: &str) -> bool {
    let Some((path, file)) = path.rsplit_once('/') else {
        return false;
    };
    physical(path)
        .and_then(|_| root_for(roots, path)?.open(path, false))
        .is_ok_and(|dir| {
            beneath(&dir, file, OFlags::PATH)
                .is_ok_and(|f| f.metadata().is_ok_and(|m| m.is_file() && m.nlink() == 1))
        })
}

/// Visit shallow projects first. Keep only paths in the queue, reopening each
/// directory beneath its configured root so renames cannot redirect the walk.
pub(super) fn discover(
    roots: &[Root],
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<HostSnapshot, StackError> {
    use rustix::fs::{Dir, FileType};
    use std::collections::VecDeque;

    const MAX_DEPTH: usize = 8;
    const MAX_PROJECTS: usize = 256;
    const MAX_DIRECTORIES: usize = 4096;
    const MAX_ENTRIES: usize = 32_768;
    const OVERRIDES: [&str; 4] = [
        "compose.override.yaml",
        "compose.override.yml",
        "docker-compose.override.yml",
        "docker-compose.override.yaml",
    ];

    let mut result = HostSnapshot {
        discovery_configured: Some(!roots.is_empty()),
        ..Default::default()
    };
    let mut queue = VecDeque::new();
    let mut ordered: Vec<_> = roots.iter().collect();
    ordered.sort_by_key(|r| &r.host_path);
    for root in ordered {
        root_for(roots, &root.host_path)?;
        result.project_directories.push(root.host_path.clone());
        queue.push_back((root, root.host_path.clone(), 0));
    }
    let mut remaining = MAX_ENTRIES;
    let mut projects = 0;
    let mut directories = roots.len();
    let mut partial = false;
    while let Some((root, path, depth)) = queue.pop_front() {
        if cancel.is_cancelled() {
            return Err(StackError::Cancelled);
        }
        let Ok(dir) = root.open(&path, false) else {
            partial = true;
            continue;
        };
        // Probe the known names together, in selection order. A large data
        // directory must not consume the scan budget midway through a project.
        let mut files = Vec::new();
        for name in COMPOSE_NAMES.into_iter().chain(OVERRIDES) {
            match beneath(&dir, name, OFlags::PATH) {
                Ok(f) if f.metadata().is_ok_and(|m| m.is_file() && m.nlink() == 1) => {
                    files.push(format!("{path}/{name}"));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                _ => {
                    // Never offer a base file alone if an override was blocked.
                    partial = true;
                    files.clear();
                    break;
                }
            }
        }
        if !files.is_empty() {
            if projects == MAX_PROJECTS {
                partial = true;
                break;
            }
            projects += 1;
            result.projects.extend(files);
        }
        if remaining == 0 {
            partial = true;
            continue;
        }
        let Ok(entries) = Dir::read_from(&dir) else {
            partial = true;
            continue;
        };
        let mut children = Vec::new();
        for entry in entries {
            if cancel.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            if remaining == 0 {
                partial = true;
                // Do not select an arbitrary subset based on readdir order.
                children.clear();
                break;
            }
            remaining -= 1;
            let Ok(entry) = entry else {
                partial = true;
                break;
            };
            let Some(name) = entry
                .file_name()
                .to_str()
                .ok()
                .filter(|n| valid_project_directory(n))
            else {
                continue;
            };
            match entry.file_type() {
                FileType::Directory => (),
                FileType::Unknown
                    if beneath(&dir, name, OFlags::PATH | OFlags::DIRECTORY).is_ok() =>
                {
                    ()
                }
                _ => continue,
            }
            if depth == MAX_DEPTH {
                partial = true;
                break;
            }
            children.push(name.to_owned());
        }
        children.sort_unstable();
        for name in children {
            if directories == MAX_DIRECTORIES {
                partial = true;
                break;
            }
            let child = format!("{path}/{name}");
            if physical(&child).is_ok() {
                directories += 1;
                queue.push_back((root, child, depth + 1));
            }
        }
    }
    if partial {
        result.problem =
            Some("Some projects may be missing. Check directory access and scan limits.".into());
    }
    Ok(result)
}
