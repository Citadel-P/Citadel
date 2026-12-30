//! Host selections are project scoped. Original text never enters the public spec.
use crate::files::{FileComparison, select_file};
use crate::{StackApplySource, StackError, StackSourceFile};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub const HOST_SOURCE_LABEL: &str = "com.citadel.host-source";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostSelection {
    pub directory: String,
    #[serde(default)]
    pub target: String,
    pub compose_paths: Vec<String>,
    #[serde(default)]
    pub working_directory: Option<String>,
    #[serde(default)]
    pub env_mode: HostEnvMode,
    #[serde(default)]
    pub env_file_paths: Vec<String>,
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sops_files: Vec<crate::sops::SopsFile>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostEnvMode {
    #[default]
    Default,
    Explicit,
    None,
}

pub fn valid_root_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

pub fn valid_project_directory(name: &str) -> bool {
    !name.contains('/') && !name.starts_with('.') && valid_selector(name)
}

pub fn valid_selector(path: &str) -> bool {
    path.len() <= 1024
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 255
                && part.trim() == part
                && !part.starts_with(['-', '~'])
                && !matches!(
                    part,
                    "." | ".."
                        | ".git"
                        | ".ssh"
                        | ".docker"
                        | ".gnupg"
                        | ".aws"
                        | ".kube"
                        | ".config"
                        | ".azure"
                        | ".netrc"
                )
                && !part.starts_with(".citadel")
        })
}

impl HostSelection {
    /// Docker records the private staging directory. Identify the original
    /// selection without exposing host paths or binding it to mutable file text.
    pub fn source_fingerprint(&self, platform: Uuid, stack: Uuid, project: &str) -> Option<String> {
        if self.target.is_empty() {
            return None;
        }
        let selection = serde_json::to_string(&(platform, stack, project, self)).ok()?;
        Some(crate::compose_digest(&[selection]))
    }

    pub fn base(&self) -> &str {
        match self.working_directory.as_deref() {
            Some(".") => "",
            Some(base) => base,
            None => self
                .compose_paths
                .first()
                .and_then(|p| p.rsplit_once('/'))
                .map_or("", |(base, _)| base),
        }
    }

    pub fn project_env(&self) -> Vec<String> {
        match self.env_mode {
            HostEnvMode::Default if self.base().is_empty() => vec![".env".into()],
            HostEnvMode::Default => vec![format!("{}/.env", self.base())],
            HostEnvMode::Explicit => self.env_file_paths.clone(),
            HostEnvMode::None => Vec::new(),
        }
    }

    pub fn physical_input<'a>(&'a self, logical: &'a str) -> &'a str {
        self.sops_files
            .iter()
            .find(|f| f.logical() == logical)
            .map_or(logical, |f| &f.path)
    }
    pub fn validate(&self) -> Result<(), StackError> {
        crate::sops::SopsFile::validate(&self.sops_files)?;
        if self.sops_files.iter().any(|f| {
            f.logical() == f.path
                || self
                    .compose_paths
                    .iter()
                    .any(|p| p == &f.path || p == f.logical())
        }) {
            return Err(StackError::Forbidden);
        }
        if !self.directory.strip_prefix('/').is_some_and(valid_selector)
            || self.compose_paths.is_empty()
            || self.compose_paths.len() > 20
            || self.env_file_paths.len() > 20
            || self
                .compose_paths
                .iter()
                .any(|p| !(p.ends_with(".yaml") || p.ends_with(".yml")))
            || self
                .env_file_paths
                .iter()
                .any(|p| self.compose_paths.contains(p))
            || self
                .compose_paths
                .iter()
                .chain(&self.env_file_paths)
                .any(|p| !valid_selector(p))
            || self
                .working_directory
                .as_ref()
                .is_some_and(|p| p != "." && !valid_selector(p))
            || (self.env_mode == HostEnvMode::Explicit) == self.env_file_paths.is_empty()
            || self.profiles.len() > 32
            || self.profiles.iter().any(|p| {
                p.len() > 128
                    || !p.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                    || !p
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            })
            || self.compose_paths.iter().collect::<BTreeSet<_>>().len() != self.compose_paths.len()
        {
            return Err(StackError::Validation(
                "Choose a host project directory and valid project-relative Compose inputs.".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostFile {
    pub path: String,
    pub role: String,
    pub required: bool,
    pub writable: bool,
    pub revision: String,
    pub content: Option<String>,
}
impl std::fmt::Debug for HostFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostFile")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSnapshot {
    /// This Stack's explicitly created paths, populated only by the repository.
    /// Never take file approvals from the wire or a historical release.
    #[serde(skip)]
    pub editor_files: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_add_files: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub encrypted_paths: Vec<String>,
    pub selection: HostSelection,
    pub files: Vec<HostFile>,
    pub revision: String,
    pub target: String,
    pub project: String,
    pub services: Vec<String>,
    pub problem: Option<String>,
    pub projects: Vec<String>,
    /// Only Discover reports configured directories, in host coordinates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_directories: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_configured: Option<bool>,
    /// Only Inspect can offer a new project. Creation rechecks the target.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new_project: bool,
    #[serde(default)]
    pub saved: Vec<String>,
    /// Private pre-write bytes for confirmed edits only. Consumed by Core's audit write.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub save_originals: Vec<HostFile>,
    #[serde(default)]
    pub uncertain: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct HostEdit {
    /// Set only for exclusive file creation in a linked project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::files::FileKind>,
    pub path: String,
    pub revision: String,
    pub content: String,
}
impl HostEdit {
    pub fn editor_role(&self) -> Option<&'static str> {
        self.kind.map(|kind| match kind {
            crate::files::FileKind::Environment => "extra_env",
            crate::files::FileKind::Config => "extra_config",
        })
    }
}
#[derive(Serialize, Deserialize)]
pub enum HostRequest {
    /// An authenticated Core-only dry run. The reply never contains file contents.
    ValidateSops {
        restricted: bool,
        host: HostSelection,
        project: String,
        revision: String,
        inputs: Vec<(String, String)>,
    },
    Discover,
    Hint {
        project: String,
        restricted: bool,
    },
    Inspect {
        directory: String,
        restricted: bool,
    },
    Create {
        host: HostSelection,
        project: String,
        target: String,
        edits: Vec<HostEdit>,
    },
    /// Read for an open Stack. Unchanged inputs need only a target and revision.
    Check {
        host: HostSelection,
        project: String,
        approved: Vec<(String, String)>,
        known_revision: String,
    },
    Read {
        restricted: bool,
        #[serde(default)]
        preview_path: Option<String>,
        host: HostSelection,
        project: String,
        approved: Option<Vec<(String, String)>>,
    },
    Save {
        restricted: bool,
        host: HostSelection,
        project: String,
        target: String,
        approved: Vec<(String, String)>,
        edits: Vec<HostEdit>,
    },
}

impl HostSnapshot {
    pub fn review_revision(&self) -> String {
        crate::compose_digest(&[self.target.clone(), self.revision.clone()])
    }
    pub fn approved(&self) -> Vec<(String, String)> {
        self.files
            .iter()
            .map(|f| (f.path.clone(), f.role.clone()))
            .chain(self.editor_files.iter().filter_map(|(path, kind)| {
                let role = match kind.as_str() {
                    "extra_env" => "env_file",
                    "extra_config" => "configs",
                    _ => return None,
                };
                Some((path.clone(), role.to_owned()))
            }))
            .collect()
    }

    /// The editor can also show files not yet used by Compose.
    pub(crate) fn editor_approved(&self) -> Vec<(String, String)> {
        let mut approved = self.approved();
        approved.extend(self.editor_files.clone());
        approved
    }

    pub fn validate_edits(&self, edits: &[HostEdit]) -> Result<(), StackError> {
        if edits.is_empty() || edits.len() > 64 {
            return Err(crate::validation(
                "Save between 1 and 64 Host files at a time.",
            ));
        }
        let mut paths = BTreeSet::new();
        let mut count = self.editor_files.len();
        let mut budget = 12 * 1024 * 1024_usize;
        for edit in edits {
            if !valid_selector(&edit.path)
                || !paths.insert(&edit.path)
                || edit.kind.is_some() != edit.revision.is_empty()
                || edit.content.len() > 2 * 1024 * 1024
                || edit.content.contains('\0')
                || edit.content.len() > budget
            {
                return Err(crate::validation(
                    "Check Host file paths, sizes and revisions before saving.",
                ));
            }
            budget -= edit.content.len();
            if edit.kind == Some(crate::files::FileKind::Config)
                && edit.path.rsplit('/').next() == Some(".env")
            {
                return Err(crate::validation("Add .env as an environment file."));
            }
            if let Some(role) = edit.editor_role() {
                match self.editor_files.get(&edit.path) {
                    Some(previous) if previous != role => {
                        return Err(crate::validation(
                            "The selected file type does not match the previously created file.",
                        ));
                    }
                    None => count += 1,
                    _ => {}
                }
            }
            if crate::sops::encrypted(&edit.content) {
                if edit.kind != Some(crate::files::FileKind::Environment) {
                    return Err(crate::validation(
                        "Upload SOPS ciphertext as a new environment file.",
                    ));
                }
                citadel_primitives::sops::validate_upload(&edit.content)
                    .map_err(crate::validation)?;
            }
        }
        if count > 64 {
            return Err(crate::validation(
                "A Host Stack can track up to 64 added files.",
            ));
        }
        Ok(())
    }

    pub fn source(&self, host: &HostSelection) -> Result<StackApplySource, StackError> {
        if self.problem.is_some() || self.revision.is_empty() {
            return Err(StackError::Conflict(
                "Review the current host files before deploying.".into(),
            ));
        }
        Ok(StackApplySource {
            host: Some(host.clone()),
            config_volumes: Default::default(),
            protected_dotenv: false,
            private_environment: true,
            generated_env_path: None,
            files: self
                .files
                .iter()
                .filter(|f| {
                    matches!(
                        f.role.as_str(),
                        "compose" | "project" | "env_file" | "label_file"
                    )
                })
                .filter_map(|f| {
                    Some(StackSourceFile {
                        relative_path: f.path.clone(),
                        content: f.content.as_ref()?.as_bytes().to_vec(),
                    })
                })
                .collect(),
            compose_paths: host.compose_paths.clone(),
            env_file_paths: host
                .project_env()
                .into_iter()
                .filter(|p| {
                    self.files
                        .iter()
                        .any(|f| f.path == host.physical_input(p) && f.content.is_some())
                })
                .collect(),
            working_directory: if host.base().is_empty() {
                ".".into()
            } else {
                host.base().into()
            },
            labels_override_path: None,
            resolved_commit_sha: None,
        })
    }
}

impl HostSnapshot {
    /// Save replies already carry the full pre-write text. Use only digests
    /// for the post-write comparison so two projects never share one Agent frame.
    pub fn compact_for_comparison(&mut self) {
        for file in &mut self.files {
            if let Some(text) = &mut file.content {
                *text = crate::compose_digest(std::slice::from_ref(text));
            }
        }
    }

    pub fn changed_files(&self, before: &Self) -> Vec<String> {
        let mut paths = BTreeSet::new();
        for (a, b) in [(&self.files, &before.files), (&before.files, &self.files)] {
            for f in a {
                if matches!(f.role.as_str(), "extra_config" | "extra_env") {
                    continue;
                }
                if !b.iter().any(|old| {
                    old.path == f.path
                        && old.role == f.role
                        && old.revision.is_empty() == f.revision.is_empty()
                        && (f.role == "configs" || old.content == f.content)
                        && old.required == f.required
                }) {
                    paths.insert(f.path.clone());
                }
            }
        }
        if paths.is_empty() && self.revision != before.revision {
            paths.extend(
                self.files
                    .iter()
                    .filter(|f| f.role == "compose")
                    .map(|f| f.path.clone()),
            );
        }
        paths.into_iter().collect()
    }
}

impl crate::StackSpec {
    /// A first takeover must not inherit the Web Editor destroy default.
    pub(crate) fn link_host(&mut self, capture: HostSnapshot) -> Result<(), StackError> {
        if let Self::Host {
            common, applied, ..
        } = self
        {
            common.destroy_before_deploy = false;
            *applied = false;
        }
        self.pin_host(capture)
    }

    pub fn pin_host(&mut self, capture: HostSnapshot) -> Result<(), StackError> {
        let Self::Host {
            host,
            revision,
            snapshot,
            services,
            common,
            changed_files,
            source_problem,
            ..
        } = self
        else {
            return Err(StackError::Forbidden);
        };
        if capture.problem.is_some()
            || capture.project != common.project_name.as_deref().unwrap_or_default()
            || (!host.target.is_empty() && host.target != capture.target)
        {
            return Err(StackError::Conflict(
                "The host project changed. Reload the files.".into(),
            ));
        }
        host.target = capture.target.clone();
        *revision = capture.revision.clone();
        services.clone_from(&capture.services);
        *snapshot = Some(capture);
        changed_files.clear();
        *source_problem = None;
        Ok(())
    }
}
pub struct HostSettingsUpdate {
    pub caller: crate::StackCaller,
    pub administrator: bool,
    pub patch: crate::UpdateStack,
    pub spec: crate::StackSpec,
}

pub struct HostQuery {
    pub settings: Option<(crate::StackCaller, crate::UpdateStack)>,
    pub stack: Option<uuid::Uuid>,
    pub selection: Option<HostSelection>,
    pub project: String,
    pub path: Option<String>,
    pub edits: Vec<HostEdit>,
    pub revision: Option<String>,
    pub version: Option<i64>,
}
#[derive(Default)]
pub struct HostReview {
    pub settings_error: Option<StackError>,
    pub disk: HostSnapshot,
    pub changed: Vec<String>,
    pub original: Option<String>,
    pub containers: Vec<String>,
    pub owner: Option<uuid::Uuid>,
}

pub struct ReleaseFilesQuery {
    pub platform_id: uuid::Uuid,
    pub release_id: uuid::Uuid,
    pub base_release_id: Option<uuid::Uuid>,
    pub path: Option<String>,
}

/// Only confirmed saves enter the activity. A creation has no original text.
/// A subsequent read could already include a different writer's changes.
pub fn saved_files(disk: &HostSnapshot, edits: &[HostEdit]) -> Vec<FileComparison> {
    let mut files: Vec<_> = disk
        .save_originals
        .iter()
        .filter_map(|prior| {
            let edit = edits
                .iter()
                .find(|e| e.path == prior.path && e.revision == prior.revision)?;
            if !prior.writable
                || !matches!(
                    prior.role.as_str(),
                    "compose" | "project" | "env_file" | "configs" | "extra_env" | "extra_config"
                )
                || !disk.saved.contains(&prior.path)
                || disk.uncertain.contains(&prior.path)
                || prior.content.is_none() != edit.kind.is_some()
                || prior.content.as_ref() == Some(&edit.content)
            {
                return None;
            }
            Some(FileComparison {
                path: prior.path.clone(),
                role: match prior.role.as_str() {
                    "configs" | "extra_config" => "config".into(),
                    "extra_env" => "environment".into(),
                    _ => prior.role.clone(),
                },
                changed: true,
                original: prior.content.clone(),
                content: Some(edit.content.clone()),
            })
        })
        .collect();
    files.sort_by_key(|file| file.role != "compose");
    files
}

/// Compare only stored inputs. Never open a bind source or return a secret mount.
pub fn release_files(
    base: Option<HostSnapshot>,
    release: HostSnapshot,
    path: Option<&str>,
) -> Result<Vec<FileComparison>, StackError> {
    let comparing = base.is_some();
    select_file(snapshot_files(base, release), path, comparing)
}

pub fn snapshot_files(base: Option<HostSnapshot>, release: HostSnapshot) -> Vec<FileComparison> {
    let comparing = base.is_some();
    let mut files = std::collections::BTreeMap::new();
    let mut excluded = BTreeSet::new();
    for (original, snapshot) in [(true, base), (false, Some(release))] {
        let Some(snapshot) = snapshot else { continue };
        for file in snapshot.files {
            if !matches!(
                file.role.as_str(),
                "compose" | "project" | "env_file" | "label_file"
            ) {
                excluded.insert(file.path);
                continue;
            }
            let Some(text) = file.content else { continue };
            let entry = files
                .entry(file.path.clone())
                .or_insert_with(|| FileComparison {
                    path: file.path,
                    role: file.role,
                    changed: false,
                    original: None,
                    content: None,
                });
            if original {
                entry.original = Some(text);
            } else {
                entry.content = Some(text);
            }
            entry.changed = comparing && entry.original != entry.content;
        }
    }
    let mut files: Vec<_> = files
        .into_values()
        .filter(|f| !excluded.contains(&f.path))
        .collect();
    files.sort_by_key(|f| f.role != "compose");
    files
}

#[cfg(test)]
mod release_tests {
    use super::*;

    fn snapshot(files: &[(&str, &str, &str)]) -> HostSnapshot {
        HostSnapshot {
            files: files
                .iter()
                .map(|(path, role, text)| HostFile {
                    path: (*path).into(),
                    role: (*role).into(),
                    content: Some((*text).into()),
                    revision: String::new(),
                    required: true,
                    writable: false,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn editor_files_grant_only_matching_roles_and_do_not_change_deployment_inputs() {
        let mut baseline = snapshot(&[("compose.yml", "compose", "services: {}")]);
        baseline.revision = "initial".into();
        baseline.editor_files = BTreeMap::from([
            ("app.conf".into(), "extra_config".into()),
            ("dev.env".into(), "extra_env".into()),
        ]);
        assert_eq!(
            baseline.approved(),
            [
                ("compose.yml".into(), "compose".into()),
                ("app.conf".into(), "configs".into()),
                ("dev.env".into(), "env_file".into()),
            ]
        );
        assert_eq!(baseline.editor_approved().len(), 5);
        let mut disk = baseline.clone();
        disk.files.extend(
            snapshot(&[
                ("dev.env", "extra_env", "X=test"),
                ("app.conf", "extra_config", "port=80"),
            ])
            .files,
        );
        assert!(disk.changed_files(&baseline).is_empty());
        assert_eq!(disk.source(&disk.selection).unwrap().files.len(), 1);
        let decoded: HostSnapshot =
            serde_json::from_value(serde_json::to_value(&disk).unwrap()).unwrap();
        assert!(decoded.editor_files.is_empty());
    }

    #[test]
    fn additions_require_valid_paths_exclusive_creation_and_a_valid_sops_document() {
        use crate::files::FileKind;
        let mut baseline = HostSnapshot::default();
        let mut edit = HostEdit {
            path: "dev.env".into(),
            kind: Some(FileKind::Environment),
            revision: String::new(),
            content: "X=test".into(),
        };
        let check = |edit: &HostEdit| baseline.validate_edits(std::slice::from_ref(edit));
        check(&edit).unwrap();
        assert!(
            baseline
                .validate_edits(&[edit.clone(), edit.clone()])
                .is_err()
        );
        edit.path = "../dev.env".into();
        assert!(check(&edit).is_err());
        edit.path = "dev.env".into();
        edit.revision = "old".into();
        assert!(check(&edit).is_err());
        edit.revision.clear();
        edit.content = "sops_version=3.13.3".into();
        assert!(check(&edit).is_err());
        edit.content = "TOKEN=ENC[AES256_GCM,...]\nsops_age__list_0__map_recipient=age1fixture\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_version=3.13.3\nsops_mac=ENC[AES256_GCM,...]\n".into();
        check(&edit).unwrap();
        edit.kind = Some(FileKind::Config);
        assert!(check(&edit).is_err());
        edit.content.clear();
        baseline.editor_files = (0..64)
            .map(|i| (format!("{i}.txt"), "extra_config".into()))
            .collect();
        assert!(baseline.validate_edits(&[edit]).is_err());
    }

    #[test]
    fn compares_literal_inputs_and_only_opens_one_path() {
        let base = snapshot(&[
            ("compose.yml", "compose", "services: {}"),
            (".env", "project", "A=1"),
            ("old.env", "env_file", ""),
        ]);
        let release = snapshot(&[
            ("compose.yml", "compose", "# comment\nservices: {}"),
            (".env", "project", "A=2"),
            ("new.env", "env_file", ""),
        ]);
        let compare = |path| release_files(Some(base.clone()), release.clone(), path).unwrap();
        let files = compare(None);
        assert!(files.iter().all(|f| f.changed));
        assert_eq!(files[0].original.as_deref(), Some("services: {}"));
        assert_eq!(files[0].content.as_deref(), Some("# comment\nservices: {}"));
        assert!(
            files[1..]
                .iter()
                .all(|f| f.original.is_none() && f.content.is_none())
        );
        for (path, before, after) in [
            (".env", Some("A=1"), Some("A=2")),
            ("old.env", Some(""), None),
            ("new.env", None, Some("")),
        ] {
            let files = compare(Some(path));
            let file = files.iter().find(|f| f.path == path).unwrap();
            assert_eq!(
                (file.original.as_deref(), file.content.as_deref()),
                (before, after)
            );
        }
        let unchanged = release_files(Some(base.clone()), base, None).unwrap();
        assert!(
            unchanged
                .iter()
                .all(|f| !f.changed && f.original.is_none() && f.content.is_none())
        );
    }

    #[test]
    fn never_reveals_mounts_even_when_their_role_changes() {
        for role in ["configs", "bind", "secrets"] {
            let mount = snapshot(&[("file", role, "protected")]);
            let env = snapshot(&[("file", "env_file", "value")]);
            assert!(matches!(
                release_files(Some(mount), env, Some("file")),
                Err(StackError::NotFound)
            ));
        }
    }
}
