//! Exact metadata scopes are executor configuration, independent of source
//! access. A scope reserves a data path even when a document no longer uses it.
use super::roots::{Root, beneath, denied, identity};
use crate::stacks::host_mounts::Bind;
use citadel_stacks::{
    StackError,
    host::{BindEvidence, HostSpec, valid_project_directory, valid_selector},
};
use rustix::fs::OFlags;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DataSource {
    project_directory: String,
    path: String,
    kind: Kind,
    access: Access,
    // Optional independent disk mounted at /srv/citadel-data. Omit from
    // serialized mappings to preserve fingerprints for existing scopes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    storage_identity: Option<String>,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Directory,
    File,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Access {
    Read,
    ReadWrite,
}

fn overlaps(a: &str, b: &str) -> bool {
    Path::new(a).starts_with(b) || Path::new(b).starts_with(a)
}

pub(super) fn trusted_parent(file: &File, role: &'static str) -> Result<(), StackError> {
    let s = file.metadata().map_err(|_| denied())?;
    if !s.is_dir() {
        return Err(denied());
    }
    if s.mode() & 0o022 != 0 {
        return Err(StackError::Validation(format!(
            "The {role} is writable by its group or other users. Remove group and other write access from that directory, then try again."
        )));
    }
    if s.uid() != 0 && s.uid() != std::fs::metadata("/proc/self").map_err(|_| denied())?.uid() {
        return Err(StackError::Validation(format!(
            "The {role} must be owned by root or the account running Core or the Agent."
        )));
    }
    Ok(())
}

fn reject_submounts(path: &Path) -> Result<(), StackError> {
    let mut mounts = String::new();
    File::open("/proc/self/mountinfo")
        .map_err(|_| denied())?
        .take(4 * 1024 * 1024)
        .read_to_string(&mut mounts)
        .map_err(|_| denied())?;
    if mounts.is_empty() || mounts.len() >= 4 * 1024 * 1024 {
        return Err(denied());
    }
    for line in mounts.lines() {
        let mount = line
            .split_ascii_whitespace()
            .nth(4)
            .ok_or_else(denied)?
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        if Path::new(&mount).starts_with(path) {
            return Err(denied());
        }
    }
    Ok(())
}

pub(super) fn local_path(base: &str, raw: &str) -> Result<String, StackError> {
    if !raw.starts_with("./") && !raw.starts_with("../") {
        return Err(denied());
    }
    let mut parts: Vec<_> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in raw.split('/') {
        match part {
            "." => (),
            ".." => {
                parts.pop().ok_or_else(denied)?;
            }
            p if valid_selector(p) => parts.push(p),
            _ => return Err(denied()),
        }
    }
    let value = parts.join("/");
    if !valid_selector(&value) {
        return Err(denied());
    }
    Ok(value)
}

impl Root {
    pub(super) fn approved_data_paths<'a>(
        &'a self,
        capture: &'a citadel_stacks::host::Capture,
    ) -> impl Iterator<Item = std::path::PathBuf> + 'a {
        let project = &capture.selection.project_directory;
        self.data_sources
            .iter()
            .filter(move |grant| {
                &grant.project_directory == project
                    && !grant.path.starts_with('/')
                    && capture.binds.iter().any(|bind| {
                        bind.effective
                            && bind.source == grant.path
                            && (bind.read_only || grant.access == Access::ReadWrite)
                            && bind.directory == (grant.kind == Kind::Directory)
                    })
            })
            .map(move |grant| self.host_project(project).join(&grant.path))
    }

    pub(super) fn data_overlaps(&self, docker: &Path) -> bool {
        self.data_sources.iter().any(|d| {
            d.path.starts_with('/')
                && (docker.starts_with(&d.path) || Path::new(&d.path).starts_with(docker))
        })
    }

    fn absolute_suffix<'a>(&self, project: &str, path: &'a str) -> Result<&'a str, StackError> {
        path.strip_prefix(&format!("/srv/citadel-data/{}/{project}/", self.id))
            .filter(|s| valid_selector(s))
            .ok_or_else(denied)
    }

    pub(super) fn reserve_project_data(
        &mut self,
        project: &str,
        grants: &[citadel_stacks::host::ProjectGrant],
    ) -> Result<(), StackError> {
        if grants.iter().any(|grant| grant.path.starts_with('/')) {
            return Err(denied());
        }
        self.reserve_data(
            grants
                .iter()
                .map(|grant| DataSource {
                    project_directory: project.into(),
                    path: grant.path.clone(),
                    kind: if grant.directory {
                        Kind::Directory
                    } else {
                        Kind::File
                    },
                    access: if grant.read_only {
                        Access::Read
                    } else {
                        Access::ReadWrite
                    },
                    storage_identity: None,
                })
                .collect(),
        )
    }

    pub(super) fn reserve_data(&mut self, sources: Vec<DataSource>) -> Result<(), StackError> {
        if sources.len() > 128 {
            return Err(denied());
        }
        for (i, s) in sources.iter().enumerate() {
            let suffix = if s.path.starts_with('/') {
                if let Some(id) = &s.storage_identity
                    && !id.split_once(':').is_some_and(|(dev, ino)| {
                        dev.parse::<u64>().is_ok() && ino.parse::<u64>().is_ok()
                    })
                {
                    return Err(denied());
                }
                self.absolute_suffix(&s.project_directory, &s.path)?
            } else {
                if s.storage_identity.is_some() {
                    return Err(denied());
                }
                &s.path
            };
            if !valid_project_directory(&s.project_directory)
                || !valid_selector(suffix)
                || suffix.split('/').any(|p| {
                    p.starts_with('.')
                        || matches!(
                            p,
                            "keys"
                                | "citadel"
                                | "credentials"
                                | "secrets"
                                | "docker"
                                | "docker.sock"
                                | "containerd"
                                | "backups"
                                | "recovery"
                                | "staging"
                        )
                })
                || sources[..i].iter().any(|other| {
                    other.project_directory == s.project_directory && overlaps(&s.path, &other.path)
                })
            {
                return Err(denied());
            }
        }
        self.data_sources = sources;
        Ok(())
    }

    /// The common prefix pins the root, directory identity and access. Include
    /// every reservation of this project, even when no current bind uses it.
    pub(super) fn project_mapping(&self, project: &str) -> Result<String, StackError> {
        let mut sources: Vec<_> = self
            .data_sources
            .iter()
            .filter(|s| s.project_directory == project)
            .collect();
        // Duplicate and overlapping paths were rejected when loading the root.
        sources.sort_unstable_by_key(|s| &s.path);
        self.mapping_with(&sources)
    }

    fn mapping_with(&self, sources: &[impl Serialize]) -> Result<String, StackError> {
        use base64::Engine as _;
        if sources.is_empty() {
            return Ok(self.mapping.clone());
        }
        let revision = Sha256::digest(serde_json::to_vec(sources).map_err(|_| denied())?);
        Ok(format!(
            "{}:{}",
            self.mapping,
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(revision)
        ))
    }

    pub(super) fn checked_mapping(
        &self,
        project: &str,
        expected: &str,
    ) -> Result<Option<String>, StackError> {
        let current = self.project_mapping(project)?;
        if current == expected {
            return Ok(None);
        }
        // Some baselines sealed the whole ordered root. Only the exact old
        // fingerprint proves the current project policy in that case.
        if self.mapping_with(&self.data_sources)? != expected {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(Some(current))
    }

    pub(super) fn base_allowed(&self, project: &str, base: &str) -> bool {
        !self.data_sources.iter().any(|data| {
            data.project_directory == project && Path::new(base).starts_with(&data.path)
        })
    }

    pub(super) fn live_overlap(&self, project: &str, path: &str, config: bool) -> bool {
        let candidate = if self.single_project {
            Path::new(path).to_owned()
        } else {
            Path::new(project).join(path)
        };
        self.live.iter().any(|(mounted, read_only)| {
            if config && mounted == &candidate && *read_only {
                return false;
            }
            candidate.starts_with(mounted) || mounted.starts_with(&candidate)
        })
    }

    pub(super) fn source_allowed(&self, project: &str, path: &str) -> bool {
        !self.live_overlap(project, path, false)
            && !self
                .data_sources
                .iter()
                .any(|data| data.project_directory == project && overlaps(&data.path, path))
    }

    pub(super) fn read_only_file(&self, project: &str, path: &str) -> bool {
        self.data_sources.iter().any(|s| {
            s.project_directory == project
                && s.path == path
                && s.kind == Kind::File
                && s.access == Access::Read
        })
    }

    fn data_grant(
        &self,
        project: &str,
        path: &str,
        read_only: bool,
    ) -> Result<&DataSource, StackError> {
        self.data_sources
            .iter()
            .find(|source| {
                source.project_directory == project
                    && source.path == path
                    && (source.access == Access::ReadWrite || read_only)
            })
            .ok_or_else(|| {
                let message = if self.single_project {
                    "This bind mount falls outside the paths or access modes approved for this Stack. Review the project's bind mounts."
                } else {
                    "This bind mount falls outside the configured paths or access modes. Check dataSources in CITADEL_STACK_HOST_ROOTS on the Core or Agent that reads the files."
                };
                StackError::Validation(message.into())
            })
    }

    pub(super) fn preview_mount(
        &self,
        dir: &File,
        project: &str,
        path: &str,
        read_only: bool,
        object: bool,
    ) -> Result<bool, StackError> {
        let grant = self.data_grant(project, path, read_only)?;
        if object && !self.read_only_file(project, path) {
            return Err(StackError::Validation(
                "Host configs and secrets need a read-only file grant.".into(),
            ));
        }
        match self.data_identity(dir, project, path, grant.kind == Kind::Directory) {
            Ok(_) => Ok(true),
            Err(error @ StackError::Validation(_)) => Err(error),
            Err(_) => Ok(false),
        }
    }

    pub(super) fn verify_bind(
        &self,
        project: &File,
        spec: &HostSpec,
        bind: Bind,
    ) -> Result<BindEvidence, StackError> {
        let path = if bind.source.starts_with('/') {
            self.absolute_suffix(&spec.project_directory, &bind.source)?;
            bind.source
        } else {
            local_path(spec.base(), &bind.source)?
        };
        let grant = self.data_grant(&spec.project_directory, &path, bind.read_only)?;
        let directory = grant.kind == Kind::Directory;
        let identities = self
            .data_identity(project, &spec.project_directory, &path, directory)
            .map_err(|error| match error {
                StackError::Validation(_) => error,
                _ => StackError::Conflict(format!(
                    "Service {} needs an existing host {} to mount at {} inside the container. Check the source path, type and backing mount.",
                    bind.service, if directory { "directory" } else { "regular file" }, bind.target
                )),
            })?;
        Ok(BindEvidence {
            object: None,
            service: bind.service,
            target: bind.target,
            source: path,
            directory,
            read_only: bind.read_only,
            creation: bind.creation,
            effective: bind.effective,
            identities,
        })
    }

    pub(super) fn stable_binds(
        &self,
        source: &citadel_stacks::host::Capture,
    ) -> Result<bool, StackError> {
        let directory = &source.selection.project_directory;
        let dir = self.project(directory)?;
        if self.checked_mapping(directory, &source.mapping)?.is_some()
            || identity(&dir)? != source.tree
        {
            return Ok(false);
        }
        Ok(self.changed_mounts(&dir, source).is_empty())
    }

    pub(super) fn changed_mounts(
        &self,
        dir: &File,
        source: &citadel_stacks::host::Capture,
    ) -> std::collections::BTreeSet<String> {
        let directory = &source.selection.project_directory;
        let mut affected = std::collections::BTreeSet::new();
        for bind in source.binds.iter().filter(|b| b.effective) {
            if bind.object.is_some()
                && (!bind.read_only
                    || bind.directory
                    || bind.creation != Some(false)
                    || !self.data_sources.iter().any(|s| {
                        &s.project_directory == directory
                            && s.path == bind.source
                            && s.access == Access::Read
                    }))
            {
                affected.insert(bind.service.clone());
                continue;
            }
            if !self.data_sources.iter().any(|s| {
                &s.project_directory == directory
                    && s.path == bind.source
                    && (s.access == Access::ReadWrite || bind.read_only)
                    && (s.kind == Kind::Directory) == bind.directory
            }) || self
                .data_identity(dir, directory, &bind.source, bind.directory)
                .ok()
                .as_ref()
                != Some(&bind.identities)
            {
                affected.insert(bind.service.clone());
            }
        }
        affected
    }

    fn data_identity(
        &self,
        project: &File,
        name: &str,
        path: &str,
        directory: bool,
    ) -> Result<Vec<String>, StackError> {
        if !self.single_project {
            trusted_parent(&self.dir, "shared Compose directory")?;
        }
        trusted_parent(project, "project directory")?;
        let mut ids = vec![identity(&self.dir)?, identity(project)?];
        // This is a separate, metadata-only namespace. Establish the exact
        // grant before inspecting even its parent. Never treat this absolute
        // daemon path as a selector in the project or the staging directory.
        let (anchor, local, relative) = if path.starts_with('/') {
            let suffix = self.absolute_suffix(name, path)?;
            let grant = self
                .data_sources
                .iter()
                .find(|s| s.project_directory == name && s.path == path)
                .ok_or_else(denied)?;
            let packaged = self.host_path != self.path;
            let srv = Path::new(if packaged { "/host/srv" } else { "/srv" });
            let local = srv.join("citadel-data");
            if packaged {
                let (boundary, projection) = if grant.storage_identity.is_some() {
                    (Path::new("/srv/citadel-data"), local.as_path())
                } else {
                    (Path::new("/"), Path::new("/host"))
                };
                let mount =
                    crate::client::PackagedDaemon::host_tree(Path::new(path), boundary, projection)
                        .map_err(|_| denied())?;
                ids.push(format!("host-mount:{mount}"));
            }
            let parent = super::roots::open_root(srv)?;
            trusted_parent(&parent, "parent directory of the data root")?;
            let boundary = if let Some(expected) = &grant.storage_identity {
                let storage = super::roots::open_root(&local)?;
                if identity(&storage)? != *expected
                    || storage.metadata().map_err(|_| denied())?.dev()
                        == parent.metadata().map_err(|_| denied())?.dev()
                {
                    return Err(denied());
                }
                storage
            } else {
                beneath(&parent, "citadel-data", OFlags::PATH | OFlags::DIRECTORY)
                    .map_err(|_| denied())?
            };
            trusted_parent(&boundary, "data root directory")?;
            ids.extend([identity(&parent)?, identity(&boundary)?]);
            (boundary, local, format!("{}/{name}/{suffix}", self.id))
        } else {
            (
                project.try_clone().map_err(|_| denied())?,
                if self.single_project {
                    self.path.clone()
                } else {
                    self.path.join(name)
                },
                path.to_owned(),
            )
        };
        let mut dir = anchor.try_clone().map_err(|_| denied())?;
        let mut parts = relative.split('/').peekable();
        while let Some(part) = parts.next() {
            let item = beneath(&dir, part, OFlags::PATH).map_err(|_| denied())?;
            if parts.peek().is_some() {
                trusted_parent(&item, "parent directory of a mount source")?;
            } else {
                let info = item.metadata().map_err(|_| denied())?;
                if !(if directory {
                    info.is_dir()
                } else {
                    info.is_file() && info.nlink() == 1
                }) {
                    return Err(denied());
                }
            }
            // In-place changes to a live file matter even when the path,
            // inode and mtime are unchanged. Metadata only, never read it.
            if !directory && parts.peek().is_none() {
                ids.push(super::capture::stamp(
                    &item.metadata().map_err(|_| denied())?,
                ));
            }
            ids.push(identity(&item)?);
            dir = item;
        }
        reject_submounts(&local.join(&relative))?;
        let current = beneath(&anchor, &relative, OFlags::PATH).map_err(|_| denied())?;
        if identity(&super::roots::open_root(&local)?)? != identity(&anchor)? {
            return Err(denied());
        }
        if identity(&current)? != identity(&dir)? {
            return Err(denied());
        }
        Ok(ids)
    }
}
