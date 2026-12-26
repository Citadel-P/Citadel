use citadel_stacks::{
    StackError,
    host::{Candidate, DirectoryPage, valid_root_id, valid_selector},
};
use rustix::fs::{CWD, Dir, Mode, OFlags, ResolveFlags, openat2};
use serde::Deserialize;
use std::{
    fs::File,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Access {
    Read,
    ReadWrite,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    id: String,
    host_path: PathBuf,
    executor_path: PathBuf,
    access: Access,
    #[serde(default)]
    data_sources: Vec<super::binds::DataSource>,
}

pub(crate) struct Roots(Vec<Root>);
pub(crate) struct Root {
    pub(super) dir: File,
    pub(super) mapping: String,
    pub(super) id: String,
    pub(super) path: PathBuf,
    pub(super) data_sources: Vec<super::binds::DataSource>,
}

pub(super) fn denied() -> StackError {
    StackError::Conflict(
        "Host root or project input unavailable. Check the source mapping and access.".into(),
    )
}
pub(super) fn identity(dir: &File) -> Result<String, StackError> {
    let s = dir.metadata().map_err(|_| denied())?;
    Ok(format!("{}:{}", s.dev(), s.ino()))
}

pub(super) fn beneath(dir: &File, name: &str, flags: OFlags) -> std::io::Result<File> {
    if !valid_selector(name) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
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

fn open_root(path: &Path) -> Result<File, StackError> {
    openat2(
        CWD,
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )
    .map(File::from)
    .map_err(|_| denied())
}

// Only native Linux with a verifiable local daemon is eligible. A Unix socket
// forwarded by another process or a different mount namespace is insufficient.
pub(crate) fn verify_socket(path: &Path) -> Result<String, StackError> {
    use rustix::net::{
        AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with,
    };
    let address = SocketAddrUnix::new(path).map_err(|_| denied())?;
    let socket = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )
    .map_err(|_| denied())?;
    connect(&socket, &address).map_err(|_| denied())?;
    let peer = rustix::net::sockopt::socket_peercred(&socket).map_err(|_| denied())?;
    let process = format!("/proc/{}", peer.pid.as_raw_nonzero());
    let ns = std::fs::read_link(format!("{process}/ns/mnt")).map_err(|_| denied())?;
    let exe = std::fs::read_link(format!("{process}/exe")).map_err(|_| denied())?;
    if ns != std::fs::read_link("/proc/self/ns/mnt").map_err(|_| denied())?
        || exe.file_name() != Some(std::ffi::OsStr::new("dockerd"))
    {
        return Err(denied());
    }
    let metadata = std::fs::metadata(path).map_err(|_| denied())?;
    Ok(format!(
        "{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        peer.pid.as_raw_nonzero()
    ))
}

impl Roots {
    pub(crate) fn load(docker_data: &Path) -> Result<Self, StackError> {
        let Some(value) = std::env::var_os("CITADEL_STACK_HOST_ROOTS") else {
            return Ok(Self(vec![]));
        };
        let roots = Self::parse(value.to_str().ok_or_else(denied)?)?;
        if !docker_data.is_absolute()
            || roots
                .0
                .iter()
                .any(|r| docker_data.starts_with(&r.path) || r.path.starts_with(docker_data))
        {
            return Err(denied());
        }
        Ok(roots)
    }

    fn parse(value: &str) -> Result<Self, StackError> {
        if value.len() > 16384 {
            return Err(denied());
        }
        let entries: Vec<Config> = serde_json::from_str(value).map_err(|_| denied())?;
        if entries.len() > 32 {
            return Err(denied());
        }
        let mut roots: Vec<Root> = vec![];
        for item in entries {
            let path = &item.host_path;
            // Keep the first native read scope to dedicated directories under
            // /srv. Never grant a host-wide root or map another namespace by guess.
            let name = path
                .to_str()
                .and_then(|s| s.strip_prefix("/srv/"))
                .ok_or_else(denied)?;
            if !valid_selector(name)
                || name.split('/').any(|p| {
                    p.starts_with('.') || matches!(p, "docker" | "citadel" | "containerd" | "keys")
                })
                || path.as_os_str() != item.executor_path.as_os_str()
                || !valid_root_id(&item.id)
                || roots.iter().any(|r| {
                    r.id == item.id || r.path.starts_with(path) || path.starts_with(&r.path)
                })
            {
                return Err(denied());
            }
            // Native read access only. Reject bind and nested mount aliases.
            let srv = open_root(Path::new("/srv"))?;
            let dir =
                beneath(&srv, name, OFlags::RDONLY | OFlags::DIRECTORY).map_err(|_| denied())?;
            let mut root = Root::new(item.id, dir, item.host_path)?;
            if item.access == Access::ReadWrite {
                root.mapping.push_str(":rw")
            }
            root.reserve_data(item.data_sources)?;
            roots.push(root);
        }
        Ok(Self(roots))
    }
    pub(crate) fn ids(&self) -> Vec<String> {
        self.0.iter().map(|r| r.id.clone()).collect()
    }
    pub(crate) fn get(&self, id: &str) -> Result<&Root, StackError> {
        self.0.iter().find(|r| r.id == id).ok_or_else(denied)
    }
}

impl Root {
    pub(super) fn new(id: String, dir: File, path: PathBuf) -> Result<Self, StackError> {
        let mapping = format!("v1:{}:{}:{}", id, path.display(), identity(&dir)?);
        Ok(Self {
            id,
            dir,
            mapping,
            data_sources: vec![],
            path,
        })
    }
    pub(super) fn check(&self) -> Result<(), StackError> {
        if identity(&open_root(&self.path)?)? != identity(&self.dir)? {
            return Err(denied());
        }
        Ok(())
    }
    pub(super) fn project(&self, directory: &str) -> Result<File, StackError> {
        if directory.starts_with('.') || directory.contains('/') {
            return Err(denied());
        }
        beneath(&self.dir, directory, OFlags::DIRECTORY | OFlags::PATH).map_err(|_| denied())
    }
    pub(crate) fn discover(&self) -> Result<DirectoryPage, StackError> {
        let mut result = DirectoryPage {
            candidates: vec![],
            incomplete: false,
        };
        let started = Instant::now();
        let iter = Dir::read_from(&self.dir).map_err(|_| denied())?;
        for (index, entry) in iter.enumerate() {
            if index >= 512
                || result.candidates.len() >= 100
                || started.elapsed() > Duration::from_secs(2)
            {
                result.incomplete = true;
                break;
            }
            let entry = entry.map_err(|_| denied())?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if matches!(name, "data" | "volumes" | "node_modules" | "backups") {
                continue;
            }
            let Ok(project) = self.project(name) else {
                continue;
            };
            let mut files = vec![];
            for prefix in ["compose", "docker-compose"] {
                for suffix in ["yaml", "yml"] {
                    let file = format!("{prefix}.{suffix}");
                    if self.source_allowed(name, &file) && regular(&project, &file) {
                        files.push(file)
                    }
                }
            }
            if files.is_empty() {
                continue;
            }
            for prefix in ["compose", "docker-compose"] {
                for suffix in ["yaml", "yml"] {
                    let file = format!("{prefix}.override.{suffix}");
                    if self.source_allowed(name, &file) && regular(&project, &file) {
                        files.push(file)
                    }
                }
            }
            if identity(&project)? != identity(&self.project(name)?)? {
                return Err(denied());
            }
            result.candidates.push(Candidate {
                directory: name.to_owned(),
                files,
            });
        }
        self.check()?;
        result
            .candidates
            .sort_by(|a, b| a.directory.cmp(&b.directory));
        Ok(result)
    }
}

fn regular(dir: &File, name: &str) -> bool {
    beneath(dir, name, OFlags::PATH)
        .and_then(|f| f.metadata())
        .is_ok_and(|s| s.is_file() && s.nlink() == 1 && s.len() <= 4 * 1024 * 1024)
}
