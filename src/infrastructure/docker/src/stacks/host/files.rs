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
struct Root {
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
fn roots() -> Result<Vec<Root>, StackError> {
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
fn directory(p: &Path) -> Result<File, StackError> {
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
fn physical(path: &str) -> Result<PathBuf, StackError> {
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
fn identity(dir: &File) -> Result<String, StackError> {
    let s = dir.metadata().map_err(|_| denied())?;
    Ok(format!("{}:{}", s.dev(), s.ino()))
}

pub(super) fn beneath(dir: &File, name: &str, flags: OFlags) -> std::io::Result<File> {
    if !valid_selector(name) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    open_confined(dir, name, flags)
}

fn open_confined(dir: &File, name: &str, flags: OFlags) -> std::io::Result<File> {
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
pub(crate) struct Project {
    pub dir: File,
    pub target: String,
    pub writable: bool,
}
impl Project {
    pub fn open(host: &HostSelection, daemon: &str) -> Result<Self, StackError> {
        host.validate()?;
        let base = physical(&host.directory)?;
        let mut dir = directory(&base)?;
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
        let mut writable = false;
        for root in roots()? {
            let Ok(relative) = Path::new(&host.directory).strip_prefix(&root.host_path) else {
                continue;
            };
            if root.access.as_deref() != Some("readWrite") {
                continue;
            }

            let mapped = root
                .executor_path
                .as_deref()
                .unwrap_or(Path::new(&root.host_path));
            if (base.starts_with("/host") && root.executor_path.is_none())
                || !mapped.is_absolute()
                || mapped.starts_with("/host")
                || mapped
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(denied());
            }
            if self::identity(&directory(mapped)?)?
                != self::identity(&directory(&physical(&root.host_path)?)?)?
            {
                return Err(denied());
            }
            let dest = directory(&mapped.join(relative))?;
            if self::identity(&dest)? != identity {
                return Err(denied());
            }
            writable = !rustix::fs::fstatvfs(&dest)
                .map_err(|_| denied())?
                .f_flag
                .contains(rustix::fs::StatVfsMountFlags::RDONLY);
            dir = dest;
        }
        Ok(Self {
            dir,
            target,
            writable,
        })
    }
    pub fn entry(&self, path: &str, role: &str, required: bool) -> Result<HostFile, StackError> {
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
        if matches!(role, "bind" | "secrets" | "configs") {
            file.revision = "present".into();
            return Ok(file);
        }
        let (content, revision) = read(&handle)?;
        file.writable = self.writable
            && matches!(role, "compose" | "project" | "env_file")
            && meta.mode() & 0o7200 == 0o200
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.gid() == rustix::process::getegid().as_raw();
        file.content = Some(content);
        file.revision = revision;
        Ok(file)
    }
    pub fn replace(&self, edit: &HostEdit) -> Result<(), StackError> {
        use rustix::fs::{AtFlags, RenameFlags, renameat_with, unlinkat};
        let (parent, name) = edit
            .path
            .rsplit_once('/')
            .unwrap_or(("", edit.path.as_str()));
        let dir = if parent.is_empty() {
            self.dir.try_clone()
        } else {
            beneath(&self.dir, parent, OFlags::DIRECTORY | OFlags::RDONLY)
        }
        .map_err(|_| denied())?;
        let original = beneath(&dir, name, OFlags::PATH).map_err(|_| stale())?;
        let meta = original.metadata().map_err(|_| denied())?;
        if !self.writable
            || meta.mode() & 0o7200 != 0o200
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.gid() != rustix::process::getegid().as_raw()
            || read(&original)?.1 != edit.revision
        {
            return Err(stale());
        }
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
            rustix::fs::fchmod(&temp, Mode::from_bits_truncate(meta.mode() & 0o777))
                .map_err(|_| denied())?;
            let new = temp.metadata().map_err(|_| denied())?;
            if (new.uid(), new.gid(), new.mode()) != (meta.uid(), meta.gid(), meta.mode()) {
                return Err(denied());
            }
            temp.sync_all().map_err(|_| denied())?;
            if read(&beneath(&dir, name, OFlags::PATH).map_err(|_| stale())?)?.1 != edit.revision {
                return Err(stale());
            }
            renameat_with(&dir, slot.as_str(), &dir, name, RenameFlags::EXCHANGE)
                .map_err(|_| denied())
        };
        if let Err(e) = stage() {
            let _ = unlinkat(&dir, slot.as_str(), AtFlags::empty());
            return Err(e);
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

pub(super) fn discover() -> Result<HostSnapshot, StackError> {
    let mut projects = Vec::new();
    for root in roots()? {
        let dir = directory(&physical(&root.host_path)?)?;
        for entry in rustix::fs::Dir::read_from(&dir)
            .map_err(|_| denied())?
            .take(256)
            .flatten()
        {
            let Some(name) = entry
                .file_name()
                .to_str()
                .ok()
                .filter(|n| valid_project_directory(n))
            else {
                continue;
            };
            for file in [
                "compose.yaml",
                "compose.yml",
                "docker-compose.yaml",
                "docker-compose.yml",
                "compose.override.yaml",
                "compose.override.yml",
                "docker-compose.override.yml",
                "docker-compose.override.yaml",
            ] {
                if projects.len() >= 100 {
                    break;
                }
                if beneath(&dir, &format!("{name}/{file}"), OFlags::PATH)
                    .is_ok_and(|f| f.metadata().is_ok_and(|m| m.is_file() && m.nlink() == 1))
                {
                    projects.push(format!("{}/{name}/{file}", root.host_path));
                }
            }
        }
    }
    Ok(HostSnapshot {
        projects,
        ..Default::default()
    })
}
