use citadel_instance::{
    InstanceError,
    tools::{SopsChange, SopsStatus},
};
use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::{Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

#[cfg(target_os = "linux")]
use super::files;

// The first entry for a platform is current. Keep older pins only while approved.
#[derive(Clone, Copy)]
pub(super) struct Pin {
    pub version: &'static str,
    pub size: usize,
    pub sha: &'static str,
}

fn architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}
pub(super) fn approved() -> impl Iterator<Item = Pin> {
    include_str!("pins.txt").lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let version = fields.next()?;
        if !cfg!(target_os = "linux") || fields.next()? != architecture() {
            return None;
        }
        Some(Pin {
            version,
            size: fields.next()?.parse().ok()?,
            sha: fields.next()?,
        })
    })
}

pub(super) fn conflict(message: &str) -> InstanceError {
    InstanceError::Conflict(message.into())
}

const UNSUPPORTED: &str = "SOPS requires Linux on amd64 or arm64.";
const DENIED: &str =
    "Check Core’s data directory permissions and allow execution on the tools volume.";
const BUSY: &str = "SOPS is in use. Try again when the operation finishes.";
static USERS: RwLock<()> = RwLock::const_new(());
static INSTALLER: Mutex<()> = Mutex::const_new(());

pub struct SopsExecutable {
    path: PathBuf,
    _file: File,
    _lease: RwLockReadGuard<'static, ()>,
}
impl SopsExecutable {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(target_os = "linux")]
async fn inspect(status_only: bool) -> Result<Option<(File, Pin, String)>, InstanceError> {
    tokio::task::spawn_blocking(move || {
        let Some(directory) = files::Directory::open(&files::data_root(), false)? else {
            return Ok(None);
        };
        let Some(file) = directory.lookup("sops")? else {
            return Ok(None);
        };
        let verified = if status_only {
            files::cached_status(&file)
        } else {
            files::verify(&file)
        };
        let (pin, revision) = verified?.ok_or_else(|| {
            InstanceError::Validation("SOPS is damaged or no longer approved.".into())
        })?;
        Ok(Some((file, pin, revision)))
    })
    .await
    .map_err(|_| conflict(DENIED))?
}

#[cfg(not(target_os = "linux"))]
async fn inspect(_: bool) -> Result<Option<(File, Pin, String)>, InstanceError> {
    Err(conflict(UNSUPPORTED))
}

/// Keep this handle alive until the subprocess exits. The child opens the same
/// verified inode through Core's procfs descriptor, even if a path is replaced.
pub async fn executable() -> Result<SopsExecutable, InstanceError> {
    #[cfg(target_os = "linux")]
    {
        let lease = USERS.read().await;
        let (file, _, _) = inspect(false)
            .await?
            .ok_or_else(|| conflict("Ask an administrator to install SOPS on this Core."))?;
        Ok(SopsExecutable {
            path: files::fd(&file),
            _file: file,
            _lease: lease,
        })
    }
    #[cfg(not(target_os = "linux"))]
    Err(conflict(UNSUPPORTED))
}

/// Called under the shared Stack reference advisory lock.
pub async fn installed() -> bool {
    matches!(inspect(false).await, Ok(Some(_)))
}

pub(crate) async fn status() -> SopsStatus {
    let current = approved().next();
    let mut status = SopsStatus {
        state: "Unavailable",
        revision: String::new(),
        version: None,
        approved_version: current.map_or("", |p| p.version),
        size: current.map_or(0, |p| p.size),
        architecture: architecture(),
        message: None,
    };
    if let Some(current) = current {
        match inspect(true).await {
            Ok(Some((_, pin, revision))) => {
                status.version = Some(pin.version.into());
                status.revision = revision;
                status.state = if pin.sha == current.sha {
                    "Installed"
                } else {
                    "Update available"
                };
            }
            Ok(None) => status.state = "Not installed",
            Err(InstanceError::Validation(_)) => status.state = "Damaged",
            Err(_) => status.message = Some(DENIED),
        }
    } else {
        status.message = Some(UNSUPPORTED)
    }
    status
}

async fn download(pin: Pin) -> Result<Vec<u8>, InstanceError> {
    let fail =
        || conflict("Could not download SOPS from GitHub. Try again or choose the offline binary.");
    let url = format!(
        "https://github.com/getsops/sops/releases/download/v{0}/sops-v{0}.linux.{1}",
        pin.version,
        architecture()
    );
    let client =
        crate::external::updates::release_client(Duration::from_secs(90)).map_err(|_| fail())?;
    crate::external::updates::release_bytes(client.get(url), pin.size..=pin.size)
        .await
        .map_err(|_| fail())
}

#[cfg(target_os = "linux")]
async fn check_version(file: &File, pin: Pin) -> Result<(), InstanceError> {
    use citadel_execution::{ProcessLimits, ProcessRequest};
    let request = ProcessRequest::new(files::fd(file))
        .args(["--disable-version-check", "--version"])
        .limits(ProcessLimits {
            timeout: Duration::from_secs(5),
            maximum_stdout_bytes: 1024,
            maximum_stderr_bytes: 1024,
            ..Default::default()
        });
    let result = citadel_processes::run(request, &tokio_util::sync::CancellationToken::new())
        .await
        .map_err(|_| conflict(DENIED))?;
    if !result.succeeded()
        || String::from_utf8_lossy(&result.stdout).trim() != format!("sops {}", pin.version)
    {
        return Err(conflict(DENIED));
    }
    Ok(())
}

pub(crate) struct Prepared {
    _exclusive: RwLockWriteGuard<'static, ()>,
    #[cfg(target_os = "linux")]
    stage: Option<files::Stage>,
    #[cfg(target_os = "linux")]
    expected: Option<String>,
    #[cfg(target_os = "linux")]
    dir: files::Directory,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Activation {
    Synced,
    DirectorySyncFailed,
}

impl Prepared {
    // Hold the exclusive guard until the audit transaction commits.
    pub(crate) fn activate(&mut self) -> Result<Activation, InstanceError> {
        #[cfg(target_os = "linux")]
        return files::activate(&self.dir, self.expected.as_deref(), self.stage.take());
        #[cfg(not(target_os = "linux"))]
        Err(conflict(UNSUPPORTED))
    }
}

#[cfg(target_os = "linux")]
pub(crate) async fn prepare(
    action: SopsChange,
    before: &SopsStatus,
) -> Result<Option<Prepared>, InstanceError> {
    let pin = approved().next().ok_or_else(|| conflict(UNSUPPORTED))?;
    if before.state == "Unavailable" {
        return Err(conflict(DENIED));
    }
    let remove = matches!(action, SopsChange::Remove);
    if (remove && before.state == "Not installed") || (!remove && before.state == "Installed") {
        return Ok(None);
    }
    let bytes = match action {
        SopsChange::Install => Some(download(pin).await?),
        SopsChange::Offline(bytes) => Some(bytes),
        SopsChange::Remove => None,
    };
    let (dir, expected, stage) = tokio::task::spawn_blocking(move || {
        let dir =
            files::Directory::open(&files::data_root(), true)?.ok_or_else(|| conflict(DENIED))?;
        dir.cleanup()?;
        let expected = dir.installed_revision()?;
        let stage = bytes
            .as_deref()
            .map(|bytes| dir.stage(bytes, pin))
            .transpose()?;
        Ok::<_, InstanceError>((dir, expected, stage))
    })
    .await
    .map_err(|_| conflict(DENIED))??;
    if (before.state == "Not installed") != expected.is_none()
        || (before.version.is_some() && expected.as_deref() != Some(before.revision.as_str()))
    {
        return Err(conflict(
            "SOPS changed. Check its current status and try again.",
        ));
    }
    if let Some(stage) = &stage {
        check_version(&stage.file, pin).await?
    }
    Ok(Some(Prepared {
        _exclusive: USERS.try_write().map_err(|_| conflict(BUSY))?,
        stage,
        expected,
        dir,
    }))
}

#[cfg(not(target_os = "linux"))]
pub(crate) async fn prepare(
    _: SopsChange,
    _: &SopsStatus,
) -> Result<Option<Prepared>, InstanceError> {
    Err(conflict(UNSUPPORTED))
}

pub(crate) fn admission() -> Result<tokio::sync::MutexGuard<'static, ()>, InstanceError> {
    INSTALLER.try_lock().map_err(|_| conflict(BUSY))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use citadel_instance::tools::MAX_SOPS_BYTES;
    use files::Directory;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    fn private_root() -> tempfile::TempDir {
        let base = tempfile::tempdir().unwrap();
        fs::set_permissions(base.path(), fs::Permissions::from_mode(0o700)).unwrap();
        base
    }

    #[test]
    fn pins_cover_both_architectures_and_fit_transfer_limit() {
        let mut platforms = std::collections::BTreeMap::new();
        for row in include_str!("pins.txt").lines() {
            let fields: Vec<_> = row.split_whitespace().collect();
            let [version, arch, size, sha] = fields.as_slice() else {
                panic!("invalid pin")
            };
            assert!(
                size.parse::<usize>()
                    .is_ok_and(|s| s > 0 && s <= MAX_SOPS_BYTES)
            );
            assert_eq!(sha.len(), 64);
            assert!(sha.bytes().all(|c| c.is_ascii_hexdigit()));
            assert!(
                platforms
                    .entry(*version)
                    .or_insert_with(std::collections::BTreeSet::new)
                    .insert(*arch)
            );
        }
        assert!(!platforms.is_empty());
        for platform in platforms.values() {
            assert_eq!(
                platform.iter().copied().collect::<Vec<_>>(),
                ["amd64", "arm64"]
            )
        }
    }

    #[test]
    fn rejects_unsafe_directory_links_and_non_regular_files() {
        let base = private_root();
        assert!(Directory::open(base.path(), false).unwrap().is_none());
        let root = base.path().join("tools");
        symlink(base.path(), &root).unwrap();
        assert!(Directory::open(base.path(), true).is_err());
        fs::remove_file(&root).unwrap();
        let directory = Directory::open(base.path(), true).unwrap().unwrap();
        let target = root.join("sops");
        symlink(base.path(), &target).unwrap();
        assert!(directory.lookup("sops").is_err());
        fs::remove_file(&target).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(directory.lookup("sops").is_err());
        fs::remove_dir(&target).unwrap();
        fs::write(&target, b"unverified").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o500)).unwrap();
        let handle = directory.lookup("sops").unwrap().unwrap();
        assert!(files::verify(&handle).unwrap().is_none());
        fs::hard_link(&target, root.join("other")).unwrap();
        assert!(directory.lookup("sops").is_err());
        fs::set_permissions(root, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(Directory::open(base.path(), true).is_err());
    }

    #[test]
    fn bad_upload_never_replaces_existing_file_and_abandoned_stage_is_removed() {
        let Some(pin) = approved().next() else { return };
        let base = private_root();
        let directory = Directory::open(base.path(), true).unwrap().unwrap();
        let root = base.path().join("tools");
        let target = root.join("sops");
        let temporary = root.join(".sops-stage-old");
        fs::write(&target, b"old").unwrap();
        fs::write(&temporary, b"partial").unwrap();
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600)).unwrap();
        directory.cleanup().unwrap();
        assert!(!temporary.exists());
        assert!(directory.stage(b"invalid", pin).is_err());
        assert!(directory.stage(b"invalid", Pin { size: 7, ..pin }).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    #[tokio::test]
    #[ignore = "requires an approved raw binary in CITADEL_TEST_SOPS_BINARY"]
    async fn approved_binary_uses_verified_descriptor_after_path_replacement() {
        let bytes = fs::read(std::env::var_os("CITADEL_TEST_SOPS_BINARY").unwrap()).unwrap();
        let base = private_root();
        let directory = Directory::open(base.path(), true).unwrap().unwrap();
        let pin = approved().next().unwrap();
        let stage = directory.stage(&bytes, pin).unwrap();
        check_version(&stage.file, pin).await.unwrap();
        files::activate(&directory, None, Some(stage)).unwrap();
        let file = directory.lookup("sops").unwrap().unwrap();
        assert!(files::verify(&file).unwrap().is_some());
        files::activate(
            &directory,
            directory.installed_revision().unwrap().as_deref(),
            None,
        )
        .unwrap();
        fs::write(base.path().join("tools/sops"), b"replaced").unwrap();
        check_version(&file, pin).await.unwrap();
    }

    #[tokio::test]
    async fn busy_executable_or_mutation_blocks_changes() {
        let first = admission().unwrap();
        assert!(admission().is_err());
        let reader = USERS.read().await;
        assert!(USERS.try_write().is_err());
        drop((first, reader));
        assert!(USERS.try_write().is_ok());
    }
}
