//! Exact metadata scopes are executor configuration, independent of source
//! access. A scope reserves a data path even when a document no longer uses it.
use super::roots::{Root, beneath, denied, identity};
use citadel_docker::stacks::host_mounts::Bind;
use citadel_stacks::{
    StackError,
    host::{BindEvidence, HostSpec, valid_selector},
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

fn trusted_parent(file: &File) -> Result<(), StackError> {
    let s = file.metadata().map_err(|_| denied())?;
    if !s.is_dir()
        || s.mode() & 0o022 != 0
        || (s.uid() != 0 && s.uid() != std::fs::metadata("/proc/self").map_err(|_| denied())?.uid())
    {
        return Err(denied());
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

fn local_path(base: &str, raw: &str) -> Result<String, StackError> {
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
    pub(super) fn reserve_data(&mut self, sources: Vec<DataSource>) -> Result<(), StackError> {
        if sources.len() > 128 {
            return Err(denied());
        }
        for (i, s) in sources.iter().enumerate() {
            if !valid_selector(&s.project_directory)
                || s.project_directory.starts_with('.')
                || s.project_directory.contains('/')
                || !valid_selector(&s.path)
                || s.path.split('/').any(|p| {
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

    pub(super) fn source_allowed(&self, project: &str, path: &str) -> bool {
        !self
            .data_sources
            .iter()
            .any(|data| data.project_directory == project && overlaps(&data.path, path))
    }

    pub(super) fn verify_bind(
        &self,
        project: &File,
        spec: &HostSpec,
        bind: Bind,
    ) -> Result<BindEvidence, StackError> {
        let path = local_path(spec.base(), &bind.source)?;
        let grant=self.data_sources.iter().find(|source|
            source.project_directory==spec.project_directory && source.path==path &&
            (source.access==Access::ReadWrite || bind.read_only)
        ).ok_or_else(||StackError::Validation(
            "A Host bind is outside the configured data sources or access mode. Check the Platform's dataSources configuration.".into()))?;
        let directory = grant.kind == Kind::Directory;
        let identities=self.data_identity(project,&spec.project_directory,&path,directory)
            .map_err(|_|StackError::Conflict(format!(
                "Service {} needs an existing, approved {} at {}. Verify the source, parents and backing mount, then review again.",
                bind.service, if directory {"directory"} else {"regular file"},bind.target)))?;
        Ok(BindEvidence {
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

    fn data_identity(
        &self,
        project: &File,
        name: &str,
        path: &str,
        directory: bool,
    ) -> Result<Vec<String>, StackError> {
        trusted_parent(&self.dir)?;
        trusted_parent(project)?;
        let mut ids = vec![identity(&self.dir)?, identity(project)?];
        let mut dir = project.try_clone().map_err(|_| denied())?;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let item = beneath(&dir, part, OFlags::PATH).map_err(|_| denied())?;
            if parts.peek().is_some() {
                trusted_parent(&item)?;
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
            ids.push(identity(&item)?);
            dir = item;
        }
        reject_submounts(&self.path.join(name).join(path))?;
        let current = beneath(project, path, OFlags::PATH).map_err(|_| denied())?;
        if identity(&current)? != identity(&dir)? {
            return Err(denied());
        }
        Ok(ids)
    }
}
