//! Only a verified executor creates these workspaces. A dead parent alone
//! is insufficient proof that its Compose child has stopped reading files.
use super::roots::denied;
use citadel_stacks::StackError;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) struct Stage {
    owner: PathBuf,
    files: PathBuf,
    lease: Option<File>,
    inputs: BTreeMap<PathBuf, (String, [u8; 32])>,
    base: Option<PathBuf>,
}

fn owned(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| {
        m.is_dir() && m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o7777 == 0o700
    })
}

fn claim(owner: &Path) -> Option<File> {
    if !owned(owner) {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(owner.join("lease"))
        .ok()?;
    let info = file.metadata().ok()?;
    if !info.is_file()
        || info.uid() != rustix::process::geteuid().as_raw()
        || info.len() != 0
        || info.nlink() != 1
    {
        return None;
    }
    file.try_lock().ok()?;
    Some(file)
}

fn reap(owner: &Path) {
    if let Some(_exclusive) = claim(owner) {
        // Only UUID-named private jobs in the executor's own namespace.
        let _ = fs::remove_dir_all(owner);
    }
}

impl Stage {
    pub(crate) fn new() -> Result<Self, StackError> {
        let root = Path::new("/tmp").join(format!(
            ".citadel-compose-{}",
            rustix::process::geteuid().as_raw()
        ));
        Self::create(&root)
    }
    fn create(root: &Path) -> Result<Self, StackError> {
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(root)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(denied());
        }
        if !owned(root) {
            return Err(denied());
        }
        for entry in fs::read_dir(root)
            .map_err(|_| denied())?
            .take(256)
            .flatten()
        {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|s| Uuid::parse_str(s).is_ok())
            {
                reap(&entry.path());
            }
        }
        let fresh = tempfile::Builder::new()
            .prefix("creating-")
            .permissions(<fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700))
            .tempdir_in(root)
            .map_err(|_| denied())?;
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o400)
            .open(fresh.path().join("lease"))
            .map_err(|_| denied())?;
        let lease = claim(fresh.path()).ok_or_else(denied)?;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(fresh.path().join("files"))
            .map_err(|_| denied())?;
        let owner = root.join(Uuid::now_v7().to_string());
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            fresh.path(),
            rustix::fs::CWD,
            &owner,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .map_err(|_| denied())?;
        let _ = fresh.keep();
        Ok(Self {
            files: owner.join("files"),
            owner,
            lease: Some(lease),
            inputs: BTreeMap::new(),
            base: None,
        })
    }
    pub(crate) fn path(&self) -> &Path {
        &self.files
    }
    pub(super) fn working_directory(&mut self, base: &Path) -> Result<(), StackError> {
        if !base.starts_with(&self.files) {
            return Err(denied());
        }
        fs::create_dir_all(base).map_err(|_| denied())?;
        self.base = Some(base.into());
        Ok(())
    }
    pub(super) fn credentials(&self) -> Result<PathBuf, StackError> {
        let path = self.owner.join("credentials");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|_| denied())?;
        Ok(path)
    }
    pub(crate) fn write(&mut self, path: &Path, bytes: &[u8]) -> Result<(), StackError> {
        if !path.starts_with(&self.files) {
            return Err(denied());
        }
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|_| denied())?;
        file.write_all(bytes).map_err(|_| denied())?;
        self.inputs.insert(
            path.into(),
            (
                super::capture::stamp(&file.metadata().map_err(|_| denied())?),
                Sha256::digest(bytes).into(),
            ),
        );
        Ok(())
    }
    pub(super) fn remove(&mut self, path: &Path) -> Result<(), StackError> {
        self.inputs.remove(path).ok_or_else(denied)?;
        fs::remove_file(path).map_err(|_| denied())
    }
    // Revalidate all staged files, including optional absence and generated
    // overlays, before each invocation. Never traverse a substituted link.
    pub(crate) fn checked_lease(&self) -> Result<File, StackError> {
        if !owned(&self.owner) || !owned(&self.files) {
            return Err(denied());
        }
        let mut pending = vec![self.files.clone()];
        let mut count = 0;
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir).map_err(|_| denied())? {
                let path = entry.map_err(|_| denied())?.path();
                let meta = path.symlink_metadata().map_err(|_| denied())?;
                if meta.is_dir()
                    && (self.inputs.keys().any(|key| key.starts_with(&path))
                        || self
                            .base
                            .as_ref()
                            .is_some_and(|base| base.starts_with(&path)))
                {
                    pending.push(path);
                    continue;
                }
                let (stamp, digest) = self.inputs.get(&path).ok_or_else(denied)?;
                if !meta.is_file() || meta.nlink() != 1 || super::capture::stamp(&meta) != *stamp {
                    return Err(denied());
                }
                let mut bytes = Zeroizing::new(Vec::new());
                File::open(&path)
                    .map_err(|_| denied())?
                    .take(meta.len() + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| denied())?;
                if <[u8; 32]>::from(Sha256::digest(&*bytes)) != *digest {
                    return Err(denied());
                }
                count += 1;
            }
        }
        if count != self.inputs.len() {
            return Err(denied());
        }
        self.lease
            .as_ref()
            .ok_or_else(denied)?
            .try_clone()
            .map_err(|_| denied())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        drop(self.lease.take());
        reap(&self.owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn surviving_reader_protects_only_its_job_and_changed_input_blocks_launch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let mut current = Stage::create(&root).unwrap();
        let file = current.path().join("compose.yml");
        current.write(&file, b"reviewed").unwrap();
        let child = current.checked_lease().unwrap();
        let prior = current.owner.clone();
        drop(current);
        let mut active = Stage::create(&root).unwrap();
        assert!(prior.exists());
        drop(child);
        let _other = Stage::create(&root).unwrap();
        assert!(!prior.exists());
        let next = active.path().join("compose.yml");
        active.write(&next, b"current").unwrap();
        fs::write(active.path().join(".env"), b"unexpected").unwrap();
        assert!(active.checked_lease().is_err());
        fs::remove_file(active.path().join(".env")).unwrap();
        assert!(active.checked_lease().is_ok());
        fs::write(&next, b"changed").unwrap();
        assert!(active.checked_lease().is_err());
    }
}
