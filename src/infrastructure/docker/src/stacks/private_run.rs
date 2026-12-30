//! Protected inputs live only in a private temporary directory. The kernel
//! releases the lease on exit, including when a process is killed mid-Apply.
use std::{fs::File, io, path::Path};
use tempfile::TempDir;

const PREFIX: &str = "citadel-private-stack-";
const LEASE: &str = ".citadel-run-lock";

pub struct PrivateRun {
    directory: TempDir,
    _lease: File,
}

impl PrivateRun {
    pub fn new() -> io::Result<Self> {
        Self::create(&std::env::temp_dir())
    }

    fn create(parent: &Path) -> io::Result<Self> {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let directory = builder.prefix(PREFIX).tempdir_in(parent)?;
        let lease = File::create_new(directory.path().join(LEASE))?;
        lease.try_lock()?;
        Ok(Self {
            directory,
            _lease: lease,
        })
    }

    pub(super) fn path(&self) -> &Path {
        self.directory.path()
    }

    /// Keep the runs/<uuid> layout recognized by detached Host project import.
    pub fn source_directory(&self) -> std::path::PathBuf {
        self.path()
            .join("runs")
            .join(uuid::Uuid::now_v7().to_string())
    }
}

pub fn cleanup_private_runs() {
    #[cfg(target_os = "linux")]
    cleanup(&std::env::temp_dir());
}

#[cfg(target_os = "linux")]
fn cleanup(parent: &Path) {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let Ok(items) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in items.flatten() {
        if !entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(PREFIX.as_bytes())
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_dir()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o077 != 0
        {
            continue;
        }
        let path = entry.path();
        let Ok(lease) = File::options()
            .write(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(path.join(LEASE))
        else {
            continue;
        };
        if lease.metadata().is_ok_and(|m| m.is_file() && m.len() == 0) && lease.try_lock().is_ok() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn restart_reclaims_only_abandoned_private_runs() {
    let parent = tempfile::tempdir().unwrap();
    let live = PrivateRun::create(parent.path()).unwrap();
    let abandoned = PrivateRun::create(parent.path()).unwrap();
    let path = abandoned.directory.keep();
    drop(abandoned._lease);
    let unrelated = tempfile::Builder::new()
        .prefix(PREFIX)
        .tempdir_in(parent.path())
        .unwrap();
    cleanup(parent.path());
    assert!(live.path().exists() && unrelated.path().exists());
    assert!(!path.exists());
}
