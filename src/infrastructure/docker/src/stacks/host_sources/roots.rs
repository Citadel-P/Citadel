use citadel_stacks::{
    StackError,
    host::{
        Candidate, DirectoryPage, HostDirectory, HostSpec, valid_project_directory, valid_root_id,
        valid_selector,
    },
};
use rustix::fs::{CWD, Dir, Mode, OFlags, ResolveFlags, openat2};
use serde::Deserialize;
use std::{
    fs::File,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Access {
    #[default]
    Read,
    ReadWrite,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    id: String,
    host_path: PathBuf,
    executor_path: Option<PathBuf>,
    #[serde(default)]
    access: Access,
    #[serde(default)]
    data_sources: Vec<super::binds::DataSource>,
}

impl Config {
    // The marker only selects which verification to run. Neither verifier
    // falls back to the other when it cannot prove the mapping.
    fn packaged(entries: &[Self], marker: &Path) -> Result<bool, StackError> {
        let mut automatic = false;
        for entry in entries {
            match &entry.executor_path {
                Some(path) if path != &entry.host_path => return Ok(true),
                None => automatic = true,
                _ => {}
            }
        }
        Ok(automatic && marker.try_exists().map_err(|_| denied())?)
    }

    fn paths(&self, packaged: bool) -> Result<(&str, PathBuf), StackError> {
        let name = source_path(&self.host_path)?;
        let path = match &self.executor_path {
            Some(path) => path.clone(),
            None if self.access == Access::ReadWrite => return Err(denied()),
            None if packaged => Path::new("/host").join(name),
            None => self.host_path.clone(),
        };
        Ok((name, path))
    }
}

pub(crate) struct Roots(Vec<Root>);
pub(crate) struct Root {
    pub(super) dir: File,
    pub(super) mapping: String,
    pub(super) id: String,
    pub(super) path: PathBuf,
    pub(super) host_path: PathBuf,
    executor_id: Option<String>,
    pub(super) single_project: bool,
    pub(super) preview_revision: Option<[u8; 32]>,
    pub(super) writable: bool,
    pub(super) live: std::collections::BTreeMap<PathBuf, bool>,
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

pub(super) fn open_root(path: &Path) -> Result<File, StackError> {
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

// Installed roots and private project paths pass the same checks.
// Ordinary project selections can only use an ID and relative paths.
fn source_path(path: &Path) -> Result<&str, StackError> {
    let raw = path.to_str().ok_or_else(denied)?;
    let name = raw.strip_prefix('/').ok_or_else(denied)?;
    let mut parts = name.split('/');
    let base = parts.next().ok_or_else(denied)?;
    if !valid_selector(name)
        || matches!(
            base,
            "bin"
                | "boot"
                | "dev"
                | "etc"
                | "host"
                | "lib"
                | "lib32"
                | "lib64"
                | "proc"
                | "root"
                | "run"
                | "sbin"
                | "sys"
                | "tmp"
                | "usr"
                | "var"
                | "snap"
                | "lost+found"
        )
        || matches!(
            name,
            "srv" | "opt" | "mnt" | "media" | "home" | "docker" | "data" | "app"
        )
        || (base == "home" && parts.count() < 2)
        || path.starts_with("/mnt/stack-roots")
        || path.starts_with("/app/data")
        || name.split('/').any(|p| {
            p.starts_with('.')
                || matches!(
                    p,
                    "citadel" | "citadel-data" | "containerd" | "keys" | "credentials" | "secrets"
                )
        })
    {
        return Err(denied());
    }
    Ok(name)
}

impl Roots {
    fn installed() -> Result<Vec<Config>, StackError> {
        let Some(value) = std::env::var_os("CITADEL_STACK_HOST_ROOTS") else {
            return Ok(vec![]);
        };
        Self::parse_installed(value.to_str().ok_or_else(denied)?)
    }

    fn parse_installed(value: &str) -> Result<Vec<Config>, StackError> {
        if value.len() > 16384 {
            return Err(denied());
        }
        let entries: Vec<Config> = serde_json::from_str(value).map_err(|_| denied())?;
        if entries
            .iter()
            .any(|entry| HostSpec::project_approval(&entry.id).is_some())
        {
            return Err(StackError::Conflict(
                "Choose a different ID in CITADEL_STACK_HOST_ROOTS. IDs matching project- followed by 32 hexadecimal digits are reserved for private projects.".into(),
            ));
        }
        Ok(entries)
    }

    pub(super) fn packaged(managed: bool) -> Result<bool, StackError> {
        let installed = Self::installed()?;
        let marker = Path::new("/.dockerenv");
        Ok(Config::packaged(&installed, marker)?
            || (managed && marker.try_exists().map_err(|_| denied())?))
    }

    pub(super) fn load(
        docker_data: &Path,
        live: std::collections::BTreeMap<PathBuf, bool>,
        package: Option<&crate::client::PackagedDaemon>,
        directories: &[HostDirectory],
    ) -> Result<Self, StackError> {
        let mut roots = Self::parse(Self::installed()?, package, docker_data)?;
        if directories.len() > 1 {
            return Err(denied());
        }
        for entry in directories {
            let path = Path::new(&entry.path);
            if entry.approval.is_nil()
                || entry.id != format!("project-{}", entry.approval.simple())
                || roots.0.iter().any(|r| r.id == entry.id)
            {
                return Err(denied());
            }
            // An installed root remains authoritative when loading a file under it.
            if live.keys().any(|p| path.starts_with(p))
                || roots
                    .0
                    .iter()
                    .any(|r| r.host_path.starts_with(path) || path.starts_with(&r.host_path))
            {
                continue;
            }
            let config = Config {
                id: entry.id.clone(),
                host_path: path.into(),
                access: Access::Read,
                executor_path: None,
                data_sources: vec![],
            };
            let Ok(mut checked) = Self::parse(vec![config], package, docker_data) else {
                continue;
            };
            let mut root = checked.0.pop().ok_or_else(denied)?;
            let current = identity(&root.dir)?;
            if entry
                .identity
                .as_ref()
                .is_some_and(|expected| *expected != current)
            {
                continue;
            }
            root.single_project = true;
            root.preview_revision = entry.preview_revision;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(denied)?;
            root.reserve_project_data(name, &entry.project)?;
            root.mapping
                .push_str(&format!(":approval:{}", entry.approval));
            roots.0.push(root);
        }
        for root in &mut roots.0 {
            if live.keys().any(|p| root.host_path.starts_with(p)) {
                return Err(denied());
            }
            root.live = live
                .iter()
                .filter_map(|(p, read_only)| {
                    p.strip_prefix(&root.host_path)
                        .ok()
                        .map(|path| (path.to_owned(), *read_only))
                })
                .collect();
        }
        Ok(roots)
    }

    fn parse(
        entries: Vec<Config>,
        package: Option<&crate::client::PackagedDaemon>,
        docker_data: &Path,
    ) -> Result<Self, StackError> {
        if !docker_data.is_absolute() || entries.len() > 32 {
            return Err(denied());
        }
        let native_data = if package.is_none() {
            std::env::var_os("CITADEL_DATA_ROOT")
                .map(std::fs::canonicalize)
                .transpose()
                .map_err(|_| denied())?
        } else {
            None
        };
        let mut roots: Vec<Root> = vec![];
        for item in entries {
            let path = &item.host_path;
            let (name, executor_path) = item.paths(package.is_some())?;
            let overlaps = |other: &Path| path.starts_with(other) || other.starts_with(path);
            if overlaps(docker_data)
                || native_data.as_deref().is_some_and(overlaps)
                || (package.is_none() && path.as_os_str() != executor_path.as_os_str())
                || !valid_root_id(&item.id)
                || roots.iter().any(|r| {
                    r.id == item.id
                        || r.host_path.starts_with(path)
                        || path.starts_with(&r.host_path)
                        || r.path.starts_with(&executor_path)
                        || executor_path.starts_with(&r.path)
                })
            {
                return Err(denied());
            }
            let mut root = if let Some(installed) = package {
                let covered = open_root(&Path::new("/host").join(name))?;
                let proof = installed
                    .mapping(
                        path,
                        &executor_path,
                        item.access == Access::ReadWrite,
                        &covered,
                    )
                    .map_err(|_| denied())?;
                let dir = open_root(&executor_path)?;
                if identity(&dir)? != identity(&covered)? {
                    return Err(denied());
                }
                let mut root = Root::new(item.id, dir, executor_path)?;
                root.mapping
                    .push_str(&format!(":{proof}:{}", path.display()));
                root.host_path = item.host_path;
                root.executor_id = Some(installed.executor_id().to_owned());
                root
            } else {
                let dir = open_root(path)?;
                crate::client::PackagedDaemon::verify_native_source(path, &dir)
                    .map_err(|_| denied())?;
                Root::new(item.id, dir, item.host_path)?
            };
            if item.access == Access::ReadWrite {
                root.writable = rustix::fs::fstatvfs(&root.dir)
                    .is_ok_and(|s| !s.f_flag.contains(rustix::fs::StatVfsMountFlags::RDONLY));
                root.mapping.push_str(":rw")
            }
            root.reserve_data(item.data_sources)?;
            if root.data_overlaps(docker_data) {
                return Err(denied());
            }
            roots.push(root);
        }
        Ok(Self(roots))
    }
    pub(crate) fn details(
        &self,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Vec<citadel_stacks::host::HostRoot> {
        let can_render = !self.0.is_empty()
            && tokio::runtime::Handle::try_current().is_ok_and(|runtime| {
                runtime
                    .block_on(super::compose::probe(cancel))
                    .unwrap_or(false)
            });
        self.0
            .iter()
            .filter(|root| !root.single_project)
            .map(|r| citadel_stacks::host::HostRoot {
                id: r.id.clone(),
                can_render,
                writable: r.writable,
            })
            .collect()
    }
    pub(super) fn for_file(&mut self, directory: &Path) -> Result<&mut Root, StackError> {
        let root = self.0.iter_mut().find(|r| {
            if r.single_project {
                r.host_path == directory
            } else {
                directory.parent() == Some(&r.host_path)
            }
        });
        root.ok_or_else(|| StackError::Validation(
            "Choose a readable project directory outside protected storage. Check its path and host permissions.".into()
        ))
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
            writable: false,
            data_sources: vec![],
            live: Default::default(),
            executor_id: None,
            single_project: false,
            preview_revision: None,
            host_path: path.clone(),
            path,
        })
    }
    /// Only this verified executor's exact project projection can contain
    /// approved data sources. Other system mounts remain protected.
    pub(super) fn storage(
        &self,
        endpoint: &crate::client::DockerEndpoint,
        capture: &citadel_stacks::host::Capture,
    ) -> Result<(crate::client::DockerClient, crate::client::OperationMounts), StackError> {
        let crate::client::DockerEndpoint::Unix(path) = endpoint else {
            return Err(denied());
        };
        let host = if self.executor_id.is_some() {
            "/host"
        } else {
            "/"
        };
        let client = crate::client::DockerClient::with_host_root(
            path,
            std::time::Duration::from_secs(5),
            host,
        )
        .map_err(|_| denied())?;
        let mounts = match self.executor_id.as_ref() {
            Some(id) if self.path.parent() == Some(Path::new("/mnt/stack-roots")) => {
                crate::client::OperationMounts::host_project(
                    id.clone(),
                    self.host_path.clone(),
                    self.path.clone(),
                    self.writable,
                )
            }
            _ => Default::default(),
        };
        Ok((
            client,
            mounts.with_host_data(self.approved_data_paths(capture)),
        ))
    }
    pub(super) fn check(&self) -> Result<(), StackError> {
        if identity(&open_root(&self.path)?)? != identity(&self.dir)? {
            return Err(denied());
        }
        Ok(())
    }
    pub(super) fn host_project(&self, name: &str) -> PathBuf {
        if self.single_project {
            self.host_path.clone()
        } else {
            self.host_path.join(name)
        }
    }
    pub(super) fn project(&self, directory: &str) -> Result<File, StackError> {
        if !valid_project_directory(directory) {
            return Err(denied());
        }
        if self.single_project {
            if self.host_path.file_name().and_then(|name| name.to_str()) != Some(directory) {
                return Err(denied());
            }
            return self.dir.try_clone().map_err(|_| denied());
        }
        if self
            .live
            .keys()
            .any(|p| Path::new(directory).starts_with(p))
        {
            return Err(denied());
        }
        beneath(&self.dir, directory, OFlags::DIRECTORY | OFlags::PATH).map_err(|_| denied())
    }
    pub(crate) fn discover(&self) -> Result<DirectoryPage, StackError> {
        if self.single_project {
            return Err(StackError::Forbidden);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_directory_ids_cannot_be_private_project_approvals() {
        let config = |id: &str| format!(r#"[{{"id":"{id}","hostPath":"/opt/stacks"}}]"#);
        assert!(Roots::parse_installed(&config("project-photos")).is_ok());
        let reserved = config("project-0123456789abcdef0123456789ABCDEF");
        assert!(matches!(
            Roots::parse_installed(&reserved),
            Err(StackError::Conflict(_))
        ));
    }

    #[test]
    fn a_read_only_directory_uses_the_verified_installation() {
        let temp = tempfile::tempdir().unwrap();
        let marker = temp.path().join(".dockerenv");
        let config: Config =
            serde_json::from_str(r#"{"id":"apps","hostPath":"/home/alex/my stacks"}"#).unwrap();
        assert!(config.access == Access::Read);
        assert!(!Config::packaged(std::slice::from_ref(&config), &marker).unwrap());
        assert_eq!(
            config.paths(false).unwrap().1,
            Path::new("/home/alex/my stacks")
        );
        File::create(&marker).unwrap();
        assert!(Config::packaged(std::slice::from_ref(&config), &marker).unwrap());
        assert_eq!(
            config.paths(true).unwrap().1,
            Path::new("/host/home/alex/my stacks")
        );
        let writable = Config {
            access: Access::ReadWrite,
            ..config
        };
        assert!(writable.paths(false).is_err());
        assert!(writable.paths(true).is_err());
        let explicit = Config {
            executor_path: Some("/mnt/stack-roots/apps".into()),
            ..writable
        };
        assert_eq!(
            explicit.paths(true).unwrap().1,
            Path::new("/mnt/stack-roots/apps")
        );
    }

    #[test]
    fn omitting_access_never_enables_writes() {
        let config: Config = serde_json::from_str(
            r#"{"id":"apps","hostPath":"/opt/stacks","executorPath":"/host/opt/stacks"}"#,
        )
        .unwrap();
        assert!(config.access == Access::Read);
    }

    #[test]
    fn only_dedicated_normalized_source_directories_are_eligible() {
        for path in [
            "/srv/compose",
            "/opt/stacks",
            "/home/alex/docker",
            "/mnt/storage/compose",
            "/data/team projects",
        ] {
            assert_eq!(source_path(Path::new(path)).unwrap(), &path[1..]);
        }
        for path in [
            "/",
            "/srv",
            "/opt",
            "/mnt",
            "/home",
            "/home/alex",
            "/etc/apps",
            "/proc/1/root",
            "/sys/apps",
            "/dev/shm/stacks",
            "/root/apps",
            "/usr/bin",
            "/tmp/compose",
            "/run/compose",
            "/var/lib/docker",
            "/app/data/stacks",
            "/mnt/stack-roots/apps",
            "/srv/citadel-data/apps",
            "/home/alex/.ssh",
            "/home/alex/.local/share",
            "/opt/keys",
            "/opt/citadel/data",
            "/opt/../etc",
            "//opt/stacks",
            "/opt//stacks",
            "/opt/stacks/",
            "opt/apps",
        ] {
            assert!(source_path(Path::new(path)).is_err(), "{path}");
        }
    }
}
