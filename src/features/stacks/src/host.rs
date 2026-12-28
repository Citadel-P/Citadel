//! Host selections are project scoped. Original text never enters the public spec.
use crate::{StackApplySource, StackError, StackSourceFile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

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

    pub fn validate(&self) -> Result<(), StackError> {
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
    pub selection: HostSelection,
    pub files: Vec<HostFile>,
    pub revision: String,
    pub target: String,
    pub project: String,
    pub services: Vec<String>,
    pub problem: Option<String>,
    pub projects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_configured: Option<bool>,
    #[serde(default)]
    pub saved: Vec<String>,
    #[serde(default)]
    pub uncertain: Vec<String>,
}
#[derive(Serialize, Deserialize)]
pub struct HostEdit {
    pub path: String,
    pub revision: String,
    pub content: String,
}
#[derive(Serialize, Deserialize)]
pub enum HostRequest {
    Discover,
    Hint {
        project: String,
    },
    /// Read for an open Stack. Unchanged inputs need only a target and revision.
    Check {
        host: HostSelection,
        project: String,
        approved: Vec<(String, String)>,
        known_revision: String,
    },
    Read {
        #[serde(default)]
        preview_path: Option<String>,
        host: HostSelection,
        project: String,
        approved: Option<Vec<(String, String)>>,
    },
    Save {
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
            .collect()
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
                        .any(|f| f.path == *p && f.content.is_some())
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
    pub fn changed_files(&self, before: &Self) -> Vec<String> {
        let mut paths = BTreeSet::new();
        for (a, b) in [(&self.files, &before.files), (&before.files, &self.files)] {
            for f in a {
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
pub struct HostQuery {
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
    pub disk: HostSnapshot,
    pub changed: Vec<String>,
    pub original: Option<String>,
    pub containers: Vec<String>,
    pub owner: Option<uuid::Uuid>,
}
