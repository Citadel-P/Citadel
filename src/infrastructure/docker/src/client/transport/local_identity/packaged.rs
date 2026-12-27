//! Packaged executors cannot see dockerd's PID in their PID namespace.
//! Correlate the trusted socket bind with the kernel's hostname mount, the
//! Docker inspection of this container and its PID in the host procfs.
use super::super::{ApiVersion, DockerClient, DockerEndpoint, DockerError, DockerVersion};
use super::connection::{denied, object};
use super::inventory::{Sender, get, info, rejected, vacant};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use std::io::{self, Read};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::net::UnixStream;

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Mount {
    source: PathBuf,
    destination: PathBuf,
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "RW")]
    writable: bool,
    propagation: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    running: bool,
    pid: i32,
    started_at: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Inspection {
    id: String,
    image: String,
    state: State,
    mounts: Vec<Mount>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LocalMount {
    id: u64,
    device: String,
    root: PathBuf,
    path: PathBuf,
    ro: bool,
}

fn mount_table(path: &str) -> io::Result<Vec<LocalMount>> {
    let mut table = String::new();
    const LIMIT: u64 = 4 * 1024 * 1024;
    std::fs::File::open(path)?
        .take(LIMIT)
        .read_to_string(&mut table)?;
    if table.len() as u64 >= LIMIT || !table.ends_with('\n') {
        return Err(denied());
    }
    let decode = |field: &str| {
        PathBuf::from(
            field
                .replace("\\040", " ")
                .replace("\\011", "\t")
                .replace("\\012", "\n")
                .replace("\\134", "\\"),
        )
    };
    table
        .lines()
        .map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let id = fields
                .next()
                .ok_or_else(denied)?
                .parse()
                .map_err(|_| denied())?;
            let device = fields.nth(1).ok_or_else(denied)?.to_owned();
            let root = decode(fields.next().ok_or_else(denied)?);
            let path = decode(fields.next().ok_or_else(denied)?);
            let flags = fields.next().ok_or_else(denied)?;
            // Namespace bind mounts in /run use kernel names such as
            // net:[4026532194]. Keep their mount points in the overlap check.
            // Every root used as mapping evidence must match its absolute path.
            if !path.is_absolute() || root.as_os_str().is_empty() {
                return Err(denied());
            }
            Ok(LocalMount {
                id,
                device,
                root,
                path,
                ro: flags.split(',').any(|f| f == "ro"),
            })
        })
        .collect()
}
fn one<'a>(table: &'a [LocalMount], path: &Path) -> io::Result<&'a LocalMount> {
    let mut matches = table.iter().filter(|m| m.path == path);
    let result = matches.next().ok_or_else(denied)?;
    if matches.next().is_some() {
        return Err(denied());
    }
    Ok(result)
}

// A source can live on its own filesystem (such as /home or /mnt/storage).
// A bind of a subtree, or a second name for the same filesystem, cannot
// establish that the configured path is outside protected host storage.
fn source_mount<'a>(table: &'a [LocalMount], host: &Path) -> io::Result<&'a LocalMount> {
    let mount = table
        .iter()
        .filter(|m| host.starts_with(&m.path))
        .max_by_key(|m| m.path.components().count())
        .ok_or_else(denied)?;
    if mount.root != Path::new("/")
        || table.iter().any(|other| {
            other.id != mount.id
                && (other.path == mount.path
                    || (other.device == mount.device && other.root == mount.root))
        })
    {
        return Err(denied());
    }
    Ok(mount)
}

fn verify_mount_id(file: &std::fs::File, mount: &LocalMount) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let fields = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
    if process_field(&fields, "mnt_id:").and_then(|id| id.parse().ok()) != Some(mount.id) {
        return Err(denied());
    }
    Ok(())
}
fn installed_id(table: &[LocalMount]) -> io::Result<String> {
    let mut found = None;
    for file in ["hostname", "hosts", "resolv.conf"] {
        let path = &one(table, &Path::new("/etc").join(file))?.root;
        let parent = path.parent().ok_or_else(denied)?;
        let id = parent
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(denied)?;
        if path.file_name() != Some(file.as_ref())
            || parent.parent().and_then(Path::file_name) != Some("containers".as_ref())
            || id.len() != 64
            || !id
                .bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
            || found.is_some_and(|prior| prior != id)
        {
            return Err(denied());
        }
        found = Some(id);
    }
    found.map(str::to_owned).ok_or_else(denied)
}
fn socket(path: &Path, table: &[LocalMount]) -> io::Result<(u64, u64)> {
    if path != Path::new("/var/run/docker.sock") && path != Path::new("/run/docker.sock") {
        return Err(denied());
    }
    let actual = std::fs::canonicalize(path)?;
    if !matches!(
        actual.to_str(),
        Some("/var/run/docker.sock" | "/run/docker.sock")
    ) {
        return Err(denied());
    }
    one(table, &actual)?;
    let host = Path::new("/host/run/docker.sock");
    let meta = std::fs::symlink_metadata(host)?;
    let root = one(table, Path::new("/host"))?;
    let procfs = one(table, Path::new("/host/proc"))?;
    if !root.ro
        || root.root != Path::new("/")
        || !procfs.ro
        || procfs.root != Path::new("/")
        || !meta.file_type().is_socket()
        || meta.uid() != 0
        || meta.mode() & 0o002 != 0
        || object(&actual)? != object(host)?
    {
        return Err(denied());
    }
    object(host)
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct PackagedDaemon {
    socket: (u64, u64),
    inspection: Inspection,
    version: ApiVersion,
    pub(crate) data_root: PathBuf,
    mounts: Vec<LocalMount>,
    pub(crate) project: Option<citadel_stacks::host::HostProject>,
    pub(crate) live: std::collections::BTreeMap<PathBuf, bool>,
}
impl PackagedDaemon {
    pub(crate) fn executor_id(&self) -> &str {
        &self.inspection.id
    }

    // A private bind can retain a detached disk, or hide a later overmount.
    // Compare the backing devices and roots in the two mount namespaces.
    // Mount IDs are only meaningful inside their respective namespace.
    pub(crate) fn host_tree(host: &Path, boundary: &Path, local: &Path) -> io::Result<u64> {
        let mounts = mount_table("/host/proc/1/mountinfo")?;
        let installed = mount_table("/proc/self/mountinfo")?;
        let expected = one(&installed, local)?;
        let current = one(&mounts, boundary)?;
        if !host.is_absolute()
            || !host.starts_with(boundary)
            || current.device != expected.device
            || current.root != expected.root
            || mounts.iter().any(|m| {
                (m.path != boundary && m.path.starts_with(boundary))
                    && (host.starts_with(&m.path) || m.path.starts_with(host))
            })
        {
            return Err(denied());
        }
        Ok(current.id)
    }

    pub(crate) fn verify_native_source(host: &Path, file: &std::fs::File) -> io::Result<()> {
        let mounts = mount_table("/proc/self/mountinfo")?;
        verify_mount_id(file, source_mount(&mounts, host)?)
    }

    pub(crate) fn mapping(
        &self,
        host: &Path,
        executor: &Path,
        write: bool,
        covered: &std::fs::File,
    ) -> io::Result<String> {
        // The inventory excludes this executor. Protect its other mounts
        // (including Core data) independently of the project projection.
        if self.inspection.mounts.iter().any(|m| {
            m.source.is_absolute()
                && m.destination != Path::new("/host")
                && m.destination != executor
                && (host.starts_with(&m.source) || m.source.starts_with(host))
        }) {
            return Err(denied());
        }
        let host_mounts = mount_table("/host/proc/1/mountinfo")?;
        let current = source_mount(&host_mounts, host)?;
        let boundary =
            Path::new("/host").join(current.path.strip_prefix("/").map_err(|_| denied())?);
        let root = one(&self.mounts, &boundary)?;
        verify_mount_id(covered, root)?;
        if !root.ro
            || root.device != current.device
            || root.root != current.root
            || host_mounts
                .iter()
                .any(|m| m.path != host && m.path.starts_with(host))
        {
            return Err(denied());
        }
        let mapped = Path::new("/host").join(host.strip_prefix("/").map_err(|_| denied())?);
        let mapped_mount = if executor == mapped {
            if write {
                return Err(denied());
            }
            root
        } else {
            if !executor.starts_with("/mnt/stack-roots")
                || executor.parent() != Some(Path::new("/mnt/stack-roots"))
                || !self.inspection.mounts.iter().any(|m| {
                    m.kind == "bind"
                        && m.source == host
                        && m.destination == executor
                        && m.writable == write
                        && m.propagation == "rprivate"
                })
            {
                return Err(denied());
            }
            let installed = one(&self.mounts, executor)?;
            let relative = host.strip_prefix(&current.path).map_err(|_| denied())?;
            if installed.ro == write
                || installed.device != root.device
                || installed.root != current.root.join(relative)
            {
                return Err(denied());
            }
            installed
        };
        // Conservatively reject overmounts of the source tree. An approved
        // data mount needs its own independent proof.
        if self.mounts.iter().any(|m| {
            (m.path.starts_with(&boundary)
                && m.path != boundary
                && (mapped.starts_with(&m.path) || m.path.starts_with(&mapped)))
                || (m.path != executor && m.path.starts_with(executor))
        }) || object(&mapped)? != object(executor)?
        {
            return Err(denied());
        }
        self.inspection
            .installation(current.id, root, mapped_mount, &self.data_root)
    }
}

impl Inspection {
    // Process, container and namespace-local mount IDs fence each operation
    // through the complete PackagedDaemon equality check in local_source.
    // They change on every restart. The link pins the installed image and
    // actual backing tree instead. A restart also interrupts membership
    // observations and expires reviews before the next complete scan.
    fn installation(
        &self,
        host_mount: u64,
        root: &LocalMount,
        mapped: &LocalMount,
        data_root: &Path,
    ) -> io::Result<String> {
        use base64::Engine as _;
        fn projection(m: &LocalMount) -> (&str, &Path, &Path, bool) {
            (&m.device, &m.root, &m.path, m.ro)
        }
        let host_bind = self
            .mounts
            .iter()
            .find(|m| m.destination == Path::new("/host"))
            .ok_or_else(denied)?;
        let digest = super::project::fingerprint((
            &self.image,
            data_root,
            host_mount,
            &host_bind.propagation,
            projection(root),
            projection(mapped),
        ))
        .map_err(|_| denied())?;
        Ok(format!(
            "pkg2:{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
        ))
    }
}

fn process_field<'a>(status: &'a str, field: &str) -> Option<&'a str> {
    status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .map(str::trim)
}

fn same_process_in_container(host: &str, host_pid: i32, pid: u32) -> bool {
    process_field(host, "NSpid:").is_some_and(|ids| {
        ids.split_ascii_whitespace()
            .eq([&*host_pid.to_string(), &*pid.to_string()])
    })
}

fn start_time(stat: &str) -> Option<u64> {
    stat.rsplit_once(") ")?
        .1
        .split_ascii_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

// Detached exec sessions can see the same mounts. Only accept the inspected
// init itself or the entrypoint process launched directly by packaged Tini.
fn executor_process(init: i32) -> io::Result<bool> {
    let host = std::fs::read_link("/host/proc/self")?;
    let Some(pid) = host.to_str().and_then(|v| v.parse::<i32>().ok()) else {
        return Ok(false);
    };
    if pid <= 1
        || std::fs::read_link("/proc/self/ns/mnt")?
            != std::fs::read_link(format!("/host/proc/{pid}/ns/mnt"))?
    {
        return Ok(false);
    }
    if pid == init {
        return Ok(std::process::id() == 1);
    }
    let child = std::fs::read_to_string(format!("/host/proc/{pid}/status"))?;
    let parent = std::fs::read_to_string(format!("/host/proc/{init}/status"))?;
    let inside = std::fs::read_to_string("/proc/self/status")?;
    let cmdline = std::fs::read("/proc/1/cmdline")?;
    let started = start_time(&std::fs::read_to_string("/proc/1/stat")?);
    Ok(process_field(&inside, "PPid:") == Some("1")
        && process_field(&child, "PPid:") == Some(&*init.to_string())
        && same_process_in_container(&child, pid, std::process::id())
        && same_process_in_container(&parent, init, 1)
        && started.is_some()
        && started == start_time(&std::fs::read_to_string(format!("/host/proc/{init}/stat"))?)
        && process_field(&parent, "Name:") == Some("tini")
        && matches!(
            cmdline.as_slice(),
            b"/sbin/tini\0--\0/usr/local/bin/citadel-entrypoint\0serve\0"
                | b"/sbin/tini\0--\0/app/citadel-agent\0"
        ))
}

async fn inspect(
    sender: &mut Sender,
    version: ApiVersion,
    id: &str,
) -> Result<Inspection, DockerError> {
    let value: Inspection = get(sender, &format!("/v{version}/containers/{id}/json")).await?;
    let state = &value.state;
    if value.id != id
        || !value
            .image
            .strip_prefix("sha256:")
            .is_some_and(super::project::full_id)
        || !state.running
        || state.pid <= 1
        || state.started_at.is_empty()
        || !value.mounts.iter().any(|m| {
            m.kind == "bind"
                && m.source == Path::new("/")
                && m.destination == Path::new("/host")
                && !m.writable
                && matches!(m.propagation.as_str(), "rprivate" | "rslave")
        })
        || !value.mounts.iter().any(|m| {
            m.kind == "bind"
                && matches!(
                    m.source.to_str(),
                    Some("/run/docker.sock" | "/var/run/docker.sock")
                )
                && matches!(
                    m.destination.to_str(),
                    Some("/run/docker.sock" | "/var/run/docker.sock")
                )
        })
        || !executor_process(state.pid).map_err(DockerError::ProtocolIo)?
    {
        return Err(rejected());
    }
    Ok(value)
}

impl DockerClient {
    /// A loopback-only Docker publication can present the host gateway
    /// as the socket peer. Check this executor's current bindings every time.
    pub async fn is_loopback_publication(
        &self,
        listen_port: u16,
        public_port: u16,
        peer: std::net::IpAddr,
    ) -> bool {
        let DockerEndpoint::Unix(path) = self.endpoint() else {
            return false;
        };
        let Ok(mounts) = mount_table("/proc/self/mountinfo") else {
            return false;
        };
        let Ok(id) = installed_id(&mounts) else {
            return false;
        };
        let Ok(original) = socket(path, &mounts) else {
            return false;
        };
        let Ok(container) = self.inspect_container_document(&id).await else {
            return false;
        };
        socket(path, &mounts).ok() == Some(original)
            && super::networking::matches_publication(
                &container,
                &id,
                listen_port,
                public_port,
                peer,
            )
    }
}

impl DockerEndpoint {
    pub(crate) async fn verify_packaged_daemon(
        &self,
        daemon: &str,
        project: Option<&str>,
        inspect: bool,
        effects: super::Effects<'_>,
    ) -> Result<(PackagedDaemon, bool), DockerError> {
        let Self::Unix(path) = self else {
            return Err(rejected());
        };
        tokio::time::timeout(
            Duration::from_secs(5),
            exchange(path, daemon, project, inspect, effects),
        )
        .await
        .map_err(|_| rejected())?
    }
}
async fn exchange(
    path: &Path,
    daemon: &str,
    project: Option<&str>,
    inspect: bool,
    effects: super::Effects<'_>,
) -> Result<(PackagedDaemon, bool), DockerError> {
    let mounts = mount_table("/proc/self/mountinfo").map_err(DockerError::ProtocolIo)?;
    let id = installed_id(&mounts).map_err(DockerError::ProtocolIo)?;
    let original = socket(path, &mounts).map_err(DockerError::ProtocolIo)?;
    let stream = UnixStream::connect(path)
        .await
        .map_err(DockerError::ProtocolIo)?;
    if stream.peer_cred().map_err(DockerError::ProtocolIo)?.uid() != 0 {
        return Err(rejected());
    }
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|_| rejected())?;
    let operation = async {
        let api: DockerVersion = get(&mut sender, "/version").await?;
        let version = super::super::compatible_version(&api)?;
        let root = info(&mut sender, version, daemon).await?;
        let inspection = self::inspect(&mut sender, version, &id).await?;
        let live = super::inventory::live_sources(&mut sender, version, Some(&id)).await?;
        let empty = if let Some(name) = project {
            vacant(&mut sender, version, name).await?
        } else {
            true
        };
        let project = match project {
            Some(name) if inspect => {
                Some(super::project::inspect(&mut sender, version, name, effects).await?)
            }
            _ => None,
        };
        if info(&mut sender, version, daemon).await? != root
            || mount_table("/proc/self/mountinfo").map_err(DockerError::ProtocolIo)? != mounts
            || socket(path, &mounts).map_err(DockerError::ProtocolIo)? != original
        {
            return Err(rejected());
        }
        Ok((
            PackagedDaemon {
                socket: original,
                inspection,
                version,
                data_root: root.into(),
                mounts,
                live,
                project,
            },
            empty,
        ))
    };
    tokio::select! {result=operation=>result,_=connection=>Err(rejected())}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_fences_the_reader_but_preserves_only_the_same_installation() {
        let original = Inspection {
            id: "a".repeat(64),
            image: format!("sha256:{}", "b".repeat(64)),
            state: State {
                running: true,
                pid: 42,
                started_at: "initial".into(),
            },
            mounts: vec![Mount {
                source: "/".into(),
                destination: "/host".into(),
                kind: "bind".into(),
                writable: false,
                propagation: "rprivate".into(),
            }],
        };
        let root = LocalMount {
            id: 8,
            device: "8:1".into(),
            root: "/".into(),
            path: "/host".into(),
            ro: true,
        };
        let mut mapped = LocalMount {
            id: 10,
            device: "8:1".into(),
            root: "/srv/apps".into(),
            path: "/mnt/stack-roots/apps".into(),
            ro: false,
        };
        let key = |instance: &Inspection, mapped: &LocalMount| {
            instance
                .installation(1, &root, mapped, Path::new("/var/lib/docker"))
                .unwrap()
        };
        let initial = key(&original, &mapped);
        let mut next = original.clone();
        next.id = "c".repeat(64);
        next.state.pid += 1;
        next.state.started_at = "again".into();
        mapped.id += 1;
        assert_ne!(original, next);
        assert_eq!(initial, key(&next, &mapped));
        assert_ne!(
            initial,
            next.installation(2, &root, &mapped, Path::new("/var/lib/docker"))
                .unwrap()
        );
        assert_ne!(
            initial,
            next.installation(1, &root, &mapped, Path::new("/other"))
                .unwrap()
        );
        mapped.ro = true;
        assert_ne!(initial, key(&next, &mapped));
        mapped.ro = false;
        mapped.root = "/srv/other".into();
        assert_ne!(initial, key(&next, &mapped));
        mapped.root = "/srv/apps".into();
        next.image = format!("sha256:{}", "d".repeat(64));
        assert_ne!(initial, key(&next, &mapped));
    }
}
