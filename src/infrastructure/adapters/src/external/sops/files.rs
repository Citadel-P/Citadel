//! Keep the directory and executable open from inspection to use. No PATH lookup.
use super::installer::{Activation, Pin, approved, conflict};
use citadel_instance::InstanceError;
use rustix::fs::{
    AtFlags, Mode, OFlags, StatVfsMountFlags as Mount, fstatvfs, mkdirat, openat, unlinkat,
};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn hex(value: impl AsRef<[u8]>) -> String {
    value.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn data_root() -> PathBuf {
    std::env::var_os("CITADEL_DATA_ROOT").map_or_else(|| PathBuf::from("/app/data"), PathBuf::from)
}

pub(super) fn fd(file: &File) -> PathBuf {
    PathBuf::from(format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        file.as_raw_fd()
    ))
}
fn denied() -> InstanceError {
    conflict("SOPS requires a private, Core-owned tools directory on an executable volume.")
}
fn writable() -> InstanceError {
    conflict("SOPS installation requires a writable Core data volume.")
}

pub(super) struct Stage {
    path: tempfile::TempPath,
    pub file: File,
    revision: String,
}

pub(super) struct Directory(File);
impl Directory {
    pub fn open(root: &Path, create: bool) -> Result<Option<Self>, InstanceError> {
        let base = crate::external::updates::open_secure(root, true).map_err(|_| denied())?;
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY;
        if create {
            match mkdirat(&base, "tools", Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                Err(_) => return Err(writable()),
            }
        }
        let dir = match openat(&base, "tools", flags, Mode::empty()) {
            Ok(dir) => File::from(dir),
            Err(rustix::io::Errno::NOENT) if !create => {
                let mount = fstatvfs(&base).map_err(|_| denied())?;
                if mount.f_flag.intersects(Mount::RDONLY | Mount::NOEXEC) {
                    return Err(denied());
                }
                return Ok(None);
            }
            Err(_) => return Err(denied()),
        };
        let m = dir.metadata().map_err(|_| denied())?;
        let mount = fstatvfs(&dir).map_err(|_| denied())?;
        if m.uid() != rustix::process::geteuid().as_raw()
            || m.mode() & 0o7777 != 0o700
            || mount.f_flag.contains(Mount::NOEXEC)
        {
            return Err(denied());
        }
        if create && mount.f_flag.contains(Mount::RDONLY) {
            return Err(writable());
        }
        Ok(Some(Self(dir)))
    }

    pub fn lookup(&self, name: &str) -> Result<Option<File>, InstanceError> {
        // O_PATH prevents opening a special file (including a device) before inspecting it.
        let target = match openat(
            &self.0,
            name,
            OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        ) {
            Ok(v) => File::from(v),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(_) => return Err(denied()),
        };
        let m = target.metadata().map_err(|_| denied())?;
        if !m.is_file()
            || m.uid() != rustix::process::geteuid().as_raw()
            || m.nlink() != 1
            || m.mode() & 0o7077 != 0
            || (name == "sops" && m.mode() & 0o200 != 0)
        {
            return Err(denied());
        }
        File::open(fd(&target)).map(Some).map_err(|_| denied())
    }

    pub fn installed_revision(&self) -> Result<Option<String>, InstanceError> {
        self.lookup("sops")?.as_ref().map(revision).transpose()
    }

    pub fn cleanup(&self) -> Result<(), InstanceError> {
        let entries = std::fs::read_dir(fd(&self.0)).map_err(|_| denied())?;
        for entry in entries.take(64).flatten() {
            if let Some(name) = entry.file_name().to_str()
                && name.starts_with(".sops-stage-")
                && self.lookup(name).is_ok_and(|v| v.is_some())
            {
                let _ = unlinkat(&self.0, name, AtFlags::empty());
            }
        }
        Ok(())
    }

    pub fn stage(&self, bytes: &[u8], pin: Pin) -> Result<Stage, InstanceError> {
        if bytes.len() != pin.size || hex(Sha256::digest(bytes)) != pin.sha {
            return Err(InstanceError::Validation(
                "SOPS failed size or checksum verification. Choose the approved raw binary.".into(),
            ));
        }
        let mut file = tempfile::Builder::new()
            .prefix(".sops-stage-")
            .tempfile_in(fd(&self.0))
            .map_err(|_| writable())?;
        file.write_all(bytes).map_err(|_| writable())?;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o500))
            .map_err(|_| denied())?;
        // Persist both the verified bytes and the executable mode before publication.
        file.as_file().sync_all().map_err(|_| writable())?;
        let temporary = file.into_temp_path();
        let handle = self
            .lookup(
                temporary
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(denied)?,
            )?
            .ok_or_else(denied)?;
        let (_, revision) = verify(&handle)?
            .filter(|(valid, _)| valid.sha == pin.sha)
            .ok_or_else(denied)?;
        Ok(Stage {
            path: temporary,
            file: handle,
            revision,
        })
    }
}

// Availability can be requested by every signed-in user. Avoid reading 50 MiB
// per request. Execution and installation always verify the full file instead.
pub(super) fn cached_status(handle: &File) -> Result<Option<(Pin, String)>, InstanceError> {
    static CACHE: std::sync::Mutex<Option<(Pin, String)>> = std::sync::Mutex::new(None);
    let mut cached = CACHE.lock().map_err(|_| denied())?;
    if let Some((_, key)) = cached.as_ref()
        && *key == revision(handle)?
    {
        return Ok(cached.clone());
    }
    *cached = verify(handle)?;
    Ok(cached.clone())
}

fn revision(handle: &File) -> Result<String, InstanceError> {
    let m = handle.metadata().map_err(|_| denied())?;
    let stamp = format!(
        "{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mode(),
        m.ctime(),
        m.ctime_nsec()
    );
    Ok(hex(Sha256::digest(stamp)))
}

pub(super) fn verify(mut handle: &File) -> Result<Option<(Pin, String)>, InstanceError> {
    let key = revision(handle)?;
    let m = handle.metadata().map_err(|_| denied())?;
    if m.mode() & 0o7777 != 0o500 || !approved().any(|p| p.size as u64 == m.len()) {
        return Ok(None);
    }
    if fstatvfs(handle)
        .map_err(|_| denied())?
        .f_flag
        .contains(Mount::NOEXEC)
    {
        return Err(denied());
    }
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 65536];
    let mut total = 0;
    loop {
        let n = handle.read(&mut buf).map_err(|_| denied())?;
        if n == 0 {
            break;
        }
        total += n;
        if total as u64 > m.len() {
            return Ok(None);
        }
        hash.update(&buf[..n]);
    }
    let digest = hex(hash.finalize());
    if key != revision(handle)? {
        return Err(denied());
    }
    Ok(approved()
        .find(|p| p.size == total && p.sha == digest)
        .map(|p| (p, key)))
}

pub(super) fn activate(
    dir: &Directory,
    expected: Option<&str>,
    temporary: Option<Stage>,
) -> Result<Activation, InstanceError> {
    // The version check and final administrator check happen asynchronously.
    // Refuse to replace a different installation or activate modified bytes.
    if dir.installed_revision()?.as_deref() != expected {
        return Err(conflict(
            "SOPS changed. Check its current status and try again.",
        ));
    }
    if let Some(stage) = temporary {
        let original = stage.file.metadata().map_err(|_| denied())?;
        let latest = stage.path.symlink_metadata().map_err(|_| denied())?;
        if original.ino() != latest.ino()
            || original.dev() != latest.dev()
            || original.nlink() != 1
            || revision(&stage.file)? != stage.revision
        {
            return Err(denied());
        }
        stage
            .path
            .persist(fd(&dir.0).join("sops"))
            .map_err(|_| writable())?;
    } else {
        unlinkat(&dir.0, "sops", AtFlags::empty()).map_err(|_| writable())?;
    }
    // Both rename and unlink are already visible. A failed fsync means the
    // change might be lost on a crash, never that the old file is still there.
    Ok(match dir.0.sync_all() {
        Ok(()) => Activation::Synced,
        Err(_) => Activation::DirectorySyncFailed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlink_before_failed_directory_sync_is_reported_as_visible() {
        let root = tempfile::tempdir().unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let dir = Directory::open(root.path(), true).unwrap().unwrap();
        let target = root.path().join("tools/sops");
        std::fs::write(&target, b"current").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o500)).unwrap();
        // An O_PATH directory supports lookup and unlinkat but rejects fsync.
        let path = Directory(
            openat(&dir.0, ".", OFlags::PATH, Mode::empty())
                .unwrap()
                .into(),
        );
        assert_eq!(
            activate(&path, dir.installed_revision().unwrap().as_deref(), None).unwrap(),
            Activation::DirectorySyncFailed
        );
        assert!(!target.exists());
    }

    #[test]
    fn changed_installation_or_stage_is_preserved_instead_of_overwritten() {
        let root = tempfile::tempdir().unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let dir = Directory::open(root.path(), true).unwrap().unwrap();
        let target = root.path().join("tools/sops");
        std::fs::write(&target, b"current").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(activate(&dir, None, None).is_err());
        let installed = dir.installed_revision().unwrap();
        let temporary = tempfile::NamedTempFile::new_in(root.path().join("tools")).unwrap();
        let (file, path) = temporary.into_parts();
        let stage = Stage {
            revision: revision(&file).unwrap(),
            path,
            file,
        };
        std::fs::write(&stage.path, b"changed").unwrap();
        assert!(activate(&dir, installed.as_deref(), Some(stage)).is_err());
        assert_eq!(std::fs::read(target).unwrap(), b"current");
    }
}
