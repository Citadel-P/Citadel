//! An editor guard pins one previously selected file. The recovery directory
//! is provisioned by the administrator and is never a source selector.
use super::{
    binds::trusted_parent,
    capture::read_input,
    roots::{Root, beneath, denied, identity},
};
use citadel_stacks::{StackError, host::*};
use rustix::fs::{
    Mode, OFlags, RenameFlags, ResolveFlags, flistxattr_query, openat2, renameat_with,
};
use std::{fs::File, io::Write, os::unix::fs::MetadataExt};
use tokio_util::sync::CancellationToken;

const MAX: u64 = 4 * 1024 * 1024;
const RECOVERY: &str = ".citadel-recovery";
fn conflict() -> StackError {
    StackError::Conflict("The selected file changed or is no longer safe to replace. Compare the current file before saving.".into())
}
fn directory(dir: &File, name: &str) -> Result<File, StackError> {
    openat2(
        dir,
        name,
        OFlags::CLOEXEC | OFlags::RDONLY | OFlags::DIRECTORY,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS
            | ResolveFlags::NO_MAGICLINKS
            | ResolveFlags::BENEATH
            | ResolveFlags::NO_XDEV,
    )
    .map(File::from)
    .map_err(|_| denied())
}
fn ordinary(file: &File) -> Result<std::fs::Metadata, StackError> {
    let s = file.metadata().map_err(|_| denied())?;
    if !s.is_file()
        || s.nlink() != 1
        || s.uid() != rustix::process::geteuid().as_raw()
        || s.gid() != rustix::process::getegid().as_raw()
        || s.mode() & 0o7133 != 0
        || s.mode() & 0o600 != 0o600
        || flistxattr_query(file).map_err(|_| denied())? != 0
    {
        return Err(denied());
    }
    Ok(s)
}
fn writable_parent(file: &File) -> Result<(), StackError> {
    trusted_parent(file, "parent directory of the selected file")?;
    if flistxattr_query(file).map_err(|_| denied())? != 0 {
        return Err(denied());
    }
    Ok(())
}
fn parent(dir: &File, path: &str) -> Result<(File, String), StackError> {
    let (parent, name) = path.rsplit_once('/').unwrap_or((".", path));
    let parent = directory(dir, parent)?;
    Ok((parent, name.to_string()))
}
fn pinned(dir: &File, name: &str) -> Result<File, StackError> {
    use std::os::fd::AsRawFd;
    let fd = beneath(dir, name, OFlags::PATH).map_err(|_| denied())?;
    let stat = fd.metadata().map_err(|_| denied())?;
    if !stat.is_file() || stat.nlink() != 1 || stat.len() > MAX {
        return Err(denied());
    }
    File::open(format!("/proc/self/fd/{}", fd.as_raw_fd())).map_err(|_| denied())
}

fn capacity(journal: &File) -> Result<(), StackError> {
    let stat = rustix::fs::fstatvfs(journal).map_err(|_| denied())?;
    if stat.f_bavail.saturating_mul(stat.f_frsize) < MAX * 3 {
        return Err(denied());
    }
    if rustix::fs::Dir::read_from(journal)
        .map_err(|_| denied())?
        .take(131)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| denied())?
        .len()
        >= 130
    {
        return Err(denied());
    }
    Ok(())
}

fn write_contents(out: &mut impl Write, contents: &str) -> Result<(), StackError> {
    out.write_all(contents.as_bytes()).map_err(|_| denied())
}

fn prepare(
    journal: &File,
    slot: &str,
    meta: &std::fs::Metadata,
    contents: &str,
) -> Result<(File, File), StackError> {
    // Check under the journal lock too. A concurrent save may have filled
    // the last available slot between review and permit.
    capacity(journal)?;
    // One directory per durable claim is also the executor replay fence.
    rustix::fs::mkdirat(journal, slot, Mode::RWXU).map_err(|_| conflict())?;
    journal.sync_all().map_err(|_| denied())?;
    let stage = directory(journal, slot)?;
    let mut candidate = File::from(
        rustix::fs::openat(
            &stage,
            "exchange",
            OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::RDWR | OFlags::NOFOLLOW,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| denied())?,
    );
    write_contents(&mut candidate, contents)?;
    rustix::fs::fchmod(&candidate, Mode::from_bits_truncate(meta.mode() & 0o777))
        .map_err(|_| denied())?;
    let created = ordinary(&candidate)?;
    if created.mode() != meta.mode() || created.uid() != meta.uid() || created.gid() != meta.gid() {
        return Err(denied());
    }
    candidate
        .sync_all()
        .and_then(|_| stage.sync_all())
        .map_err(|_| denied())?;
    Ok((stage, candidate))
}

struct Exchange<'a> {
    dir: &'a File,
    name: &'a str,
    stage: &'a File,
    old: &'a File,
    candidate: &'a File,
}

impl Exchange<'_> {
    fn install(&self) -> Result<(), StackError> {
        renameat_with(
            self.stage,
            "exchange",
            self.dir,
            self.name,
            RenameFlags::EXCHANGE,
        )
        .map_err(|_| conflict())
    }

    fn verify(&self, original: &Input, contents: &str, mode: u32) -> Result<(), StackError> {
        self.dir
            .sync_all()
            .and_then(|_| self.stage.sync_all())
            .map_err(|_| conflict())?;
        let displaced = pinned(self.stage, "exchange")?;
        let installed = pinned(self.dir, self.name)?;
        if identity(&displaced)? != identity(self.old)?
            || identity(&installed)? != identity(self.candidate)?
            || ordinary(&displaced)?.mode() != mode
            || ordinary(&installed)?.mode() != mode
        {
            return Err(conflict());
        }
        let prior = read_input(self.stage, "exchange", "compose", false, &mut { MAX })?;
        let current = read_input(self.dir, self.name, "compose", false, &mut { MAX })?;
        if DisplacedReceipt::fingerprint(&prior)? != DisplacedReceipt::fingerprint(original)?
            || current.contents.as_deref() != Some(contents)
        {
            return Err(conflict());
        }
        Ok(())
    }
}

impl Root {
    fn journal(&self) -> Result<File, StackError> {
        if !self.writable || self.live.keys().any(|m| m.starts_with(RECOVERY)) {
            return Err(denied());
        }
        writable_parent(&self.dir)?;
        let journal = directory(&self.dir, RECOVERY)?;
        writable_parent(&journal)?;
        let info = journal.metadata().map_err(|_| denied())?;
        if info.uid() != rustix::process::geteuid().as_raw() || info.mode() & 0o7777 != 0o700 {
            return Err(denied());
        }
        Ok(journal)
    }
    fn recovery(&self) -> Result<File, StackError> {
        let journal = self.journal()?;
        capacity(&journal)?;
        Ok(journal)
    }

    pub(super) fn edit(
        &self,
        request: &EditRequest,
        cancel: &CancellationToken,
    ) -> Result<EditedFile, StackError> {
        self.inspect_document(request, cancel, false)
    }

    fn inspect_document(
        &self,
        request: &EditRequest,
        cancel: &CancellationToken,
        allow_missing: bool,
    ) -> Result<EditedFile, StackError> {
        let selection = &request.selection;
        selection.validate()?;
        let path = selection
            .compose_paths
            .get(request.index)
            .ok_or_else(denied)?;
        let project = self.project(&selection.project_directory)?;
        if selection.root_id != self.id
            || request.link.tree != identity(&project)?
            || !self.source_allowed(&selection.project_directory, path)
            || self
                .checked_mapping(&selection.project_directory, &request.link.mapping)?
                .is_some()
        {
            return Err(conflict());
        }
        let (dir, name) = parent(&project, path)?;
        let input = super::capture::document_input(
            &project,
            path,
            allow_missing,
            &mut { MAX },
            &request.link.private_inputs,
        )?;
        let writable = input.contents.is_some()
            && self
                .recovery()
                .and_then(|_| writable_parent(&dir))
                .and_then(|_| ordinary(&pinned(&dir, &name)?))
                .is_ok();
        let mut original = HostFile {
            input,
            parent: identity(&dir)?,
            writable,
        };
        original.input.path.clone_from(path);
        let proposed = if let Some(contents) = request.candidate.as_deref() {
            if !writable || contents.len() as u64 > MAX || contents.contains('\0') {
                return Err(denied());
            }
            let mut candidate = self.capture_candidate(
                selection,
                Some(&request.link),
                cancel,
                Some((&original.input, contents)),
            )?;
            let host = self.host_project(&selection.project_directory);
            let handle = tokio::runtime::Handle::try_current().map_err(|_| denied())?;
            candidate.model =
                handle.block_on(super::compose::evaluate(&candidate, &host, cancel))?;
            if candidate.model.is_none() {
                return Err(denied());
            }
            Some(candidate)
        } else {
            None
        };
        self.check()?;
        if identity(&self.project(&selection.project_directory)?)? != request.link.tree
            || super::capture::document_input(
                &project,
                path,
                allow_missing,
                &mut { MAX },
                &request.link.private_inputs,
            )? != original.input
        {
            return Err(conflict());
        }
        Ok(EditedFile { original, proposed })
    }

    pub(super) fn unchanged_receipt(&self, file: &DisplacedReceipt) -> Result<bool, StackError> {
        let journal = self.journal()?;
        journal.try_lock().map_err(|_| conflict())?;
        let Ok(slot) = directory(&journal, &file.claim.simple().to_string()) else {
            return Ok(false);
        };
        let meta = slot.metadata().map_err(|_| denied())?;
        if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o7777 != 0o700 {
            return Ok(false);
        }
        let Ok(input) = read_input(&slot, "exchange", "compose", false, &mut { MAX }) else {
            return Ok(false);
        };
        Ok(DisplacedReceipt::fingerprint(&input)? == file.original)
    }

    pub(super) fn recovery_observation(
        &self,
        request: &RecoveryRequest,
        cancel: &CancellationToken,
    ) -> Result<RecoveryObservation, StackError> {
        request.selection.validate()?;
        if request.claim.is_nil()
            || request.link.generation.is_nil()
            || request.selection.root_id != self.id
            || self
                .checked_mapping(&request.selection.project_directory, &request.link.mapping)?
                .is_some()
        {
            return Err(denied());
        }
        // Recovery and exchange take the same lock. A permit must already
        // have expired before Core can request this observation.
        let journal = self.journal()?;
        journal.try_lock().map_err(|_| conflict())?;
        let read = || {
            self.check()?;
            if cancel.is_cancelled()
                || identity(&self.project(&request.selection.project_directory)?)?
                    != request.link.tree
            {
                return Err(conflict());
            }
            let current = match request.document {
                RecoveryDocument::Retired => None,
                RecoveryDocument::Selected(index) => {
                    let file = EditRequest {
                        selection: request.selection.clone(),
                        link: request.link.clone(),
                        index,
                        candidate: None,
                    };
                    Some(self.inspect_document(&file, cancel, true)?.original)
                }
            };
            let name = request.claim.simple().to_string();
            let displaced =
                match rustix::fs::statat(&journal, &name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(_) => {
                        let slot = directory(&journal, &name)?;
                        let meta = slot.metadata().map_err(|_| denied())?;
                        if meta.uid() != rustix::process::geteuid().as_raw()
                            || meta.mode() & 0o7777 != 0o700
                        {
                            return Err(denied());
                        }
                        let input = read_input(&slot, "exchange", "compose", true, &mut { MAX })?;
                        Some(input)
                    }
                    Err(rustix::io::Errno::NOENT) => None,
                    Err(_) => return Err(denied()),
                };
            Ok::<_, StackError>((current, displaced))
        };
        let original = read()?;
        if original != read()? {
            return Err(conflict());
        }
        Ok(RecoveryObservation {
            claim: request.claim,
            current: original.0,
            displaced: original.1,
        })
    }

    pub(super) fn exchange(
        &self,
        request: &EditRequest,
        expected: &EditedFile,
        permit: &SavePermit,
        cancel: &CancellationToken,
    ) -> Result<SaveStatus, StackError> {
        let original = &expected.original;
        let contents = request.candidate.as_deref().ok_or_else(denied)?;
        let authorized = || {
            !cancel.is_cancelled()
                && permit.expires > chrono::Utc::now().timestamp()
                && permit.generation == request.link.generation
                && !permit.claim.is_nil()
                && !permit.fence.is_nil()
                && !permit.permit.is_nil()
        };
        if !authorized() || !original.writable || self.edit(request, cancel)? != *expected {
            return Err(conflict());
        }
        let project = self.project(&request.selection.project_directory)?;
        let (dir, name) = parent(&project, &original.input.path)?;
        let old = pinned(&dir, &name)?;
        let meta = ordinary(&old)?;
        let journal = self.recovery()?;
        journal.try_lock().map_err(|_| conflict())?;
        if !authorized() {
            return Err(conflict());
        }
        let slot = permit.claim.simple().to_string();
        let (stage, candidate) = prepare(&journal, &slot, &meta, contents)?;
        if self.edit(request, cancel)? != *expected
            || identity(&dir)? != original.parent
            || identity(&pinned(&dir, &name)?)? != identity(&old)?
            || !authorized()
        {
            return Err(conflict());
        }
        let valid_paths = || -> Result<(), StackError> {
            let current = self.project(&request.selection.project_directory)?;
            if identity(&current)? != request.link.tree
                || identity(&parent(&current, &original.input.path)?.0)? != original.parent
                || identity(&self.journal()?)? != identity(&journal)?
                || identity(&directory(&journal, &slot)?)? != identity(&stage)?
            {
                return Err(conflict());
            }
            writable_parent(&dir)?;
            Ok(())
        };
        valid_paths()?;
        let swap = Exchange {
            dir: &dir,
            name: &name,
            stage: &stage,
            old: &old,
            candidate: &candidate,
        };
        if !authorized() {
            return Err(conflict());
        }
        swap.install()?;
        // Never undo a competing rename. Both versions remain recoverable.
        let verify = || -> Result<(), StackError> {
            valid_paths()?;
            swap.verify(&original.input, contents, meta.mode())?;
            self.check()
        };
        if verify().is_err() || verify().is_err() {
            return Ok(SaveStatus::Conflict);
        }
        Ok(SaveStatus::Saved)
    }
}

#[cfg(test)]
mod tests;
