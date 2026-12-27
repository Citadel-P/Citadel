use super::{Capture, HostDirectory, HostEnvMode, HostSpec, SourceAction, valid_selector};
use crate::{StackError, StackSpecCommon, model::validation};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectGrant {
    pub path: String,
    pub directory: bool,
    pub read_only: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFile {
    pub path: String,
    pub role: String,
    pub optional: bool,
    pub present: bool,
    pub read_only: bool,
    /// Bulk previews only include original selected Compose documents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

/// One reference in a validated project. Never a path on the executor.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectInput {
    pub path: String,
    pub role: String,
}

impl ProjectInput {
    pub fn validate(&self) -> Result<(), StackError> {
        if valid_selector(&self.path)
            && matches!(
                self.role.as_str(),
                "project" | "env_file" | "label_file" | "configs"
            )
        {
            Ok(())
        } else {
            Err(StackError::Forbidden)
        }
    }

    pub fn matches(&self, files: &[ProjectFile]) -> bool {
        files
            .iter()
            .any(|f| f.path == self.path && f.role == self.role && f.present)
            && !files
                .iter()
                .any(|f| f.path == self.path && f.role == "secrets")
    }
}

impl Capture {
    /// The editor lists approved dependencies without opening mounted files.
    /// Include private Compose text only for an administrator's link preview.
    pub fn project_files(&self, include_compose: bool) -> Vec<ProjectFile> {
        let mut files: Vec<_> = self
            .inputs
            .iter()
            .filter(|input| input.role != "compose" || include_compose)
            .map(|input| ProjectFile {
                path: input.path.clone(),
                role: input.role.clone(),
                present: input.contents.is_some(),
                optional: input.optional,
                read_only: true,
                content: if input.role == "compose"
                    && self.selection.compose_paths.contains(&input.path)
                {
                    input.contents.clone()
                } else {
                    None
                },
            })
            .collect();
        for bind in &self.binds {
            let Some((role, _)) = &bind.object else {
                continue;
            };
            if !bind.effective
                || !bind.read_only
                || bind.directory
                || !valid_selector(&bind.source)
                || files
                    .iter()
                    .any(|f| f.path == bind.source && f.role == *role)
            {
                continue;
            }
            files.push(ProjectFile {
                path: bind.source.clone(),
                role: role.clone(),
                present: true,
                optional: false,
                read_only: true,
                content: None,
            });
        }
        files
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilePreview {
    pub selection: HostSpec,
    pub services: Vec<String>,
    pub files: Vec<ProjectFile>,
    pub directory: Option<HostDirectory>,
    pub can_render: bool,
    pub needs_name: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewFile {
    pub approval: Uuid,
    pub directory: String,
    pub selection: HostSpec,
    pub explicit_name: bool,
    pub include_compose: bool,
}

impl PreviewFile {
    pub fn new(
        path: String,
        name: Option<String>,
        additional: Vec<String>,
        working_directory: Option<String>,
        env_mode: HostEnvMode,
        env_file_paths: Vec<String>,
        profiles: Vec<String>,
    ) -> Result<Self, StackError> {
        let invalid = || {
            validation(
                "Enter the absolute path to a Compose YAML file in a dedicated project directory.",
            )
        };
        let relative = path
            .strip_prefix('/')
            .filter(|p| valid_selector(p))
            .ok_or_else(invalid)?;
        let (parent, file) = relative.rsplit_once('/').ok_or_else(invalid)?;
        let project = parent.rsplit('/').next().ok_or_else(invalid)?;
        let approval = Uuid::now_v7();
        let explicit_name = name.is_some();
        let selection = HostSpec {
            prebuilt: Vec::new(),
            root_id: format!("project-{}", approval.simple()),
            project_directory: project.to_owned(),
            compose_paths: std::iter::once(file.to_owned()).chain(additional).collect(),
            working_directory,
            env_mode,
            env_file_paths,
            profiles,
            common: StackSpecCommon {
                // A temporary valid name lets the reader inspect a top-level name
                // even when a directory cannot supply a valid Compose name.
                project_name: Some(name.unwrap_or_else(|| "project".into())),
                ..Default::default()
            },
        };
        selection.validate()?;
        Ok(Self {
            approval,
            directory: format!("/{parent}"),
            selection,
            explicit_name,
            include_compose: false,
        })
    }

    pub fn infer_name<'a>(&mut self, documents: impl Iterator<Item = &'a str>) -> bool {
        if self.explicit_name {
            return true;
        }
        let base = self
            .selection
            .base()
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.selection.project_directory);
        let Some(name) = super::comparison::project_hint(documents, base) else {
            return false;
        };
        self.selection.common.project_name = Some(name);
        true
    }
}

impl HostSpec {
    /// Bind the preview to the selectors and ordered filesystem metadata.
    /// Image choices are made after loading and covered by the link review.
    pub fn preview_revision<'a>(
        &self,
        stamps: impl IntoIterator<Item = &'a str>,
    ) -> Result<[u8; 32], StackError> {
        use sha2::{Digest, Sha256};
        let mut selection = self.clone();
        selection.common.registry_id = None;
        selection.prebuilt.clear();
        let data = serde_json::to_vec(&(selection, stamps.into_iter().collect::<Vec<_>>()))
            .map_err(|_| StackError::ProjectIdentityChanged)?;
        Ok(Sha256::digest(data).into())
    }

    pub fn verify_preview_revision<'a>(
        &self,
        expected: [u8; 32],
        stamps: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), StackError> {
        if self.preview_revision(stamps)? != expected {
            return Err(StackError::Conflict(
                "The project changed. Load the Compose file again before reviewing it.".into(),
            ));
        }
        Ok(())
    }

    pub fn project_approval(root_id: &str) -> Option<Uuid> {
        root_id
            .strip_prefix("project-")
            .filter(|s| s.len() == 32)
            .and_then(|id| Uuid::parse_str(id).ok())
    }

    pub fn selection_action(&self, fallback: SourceAction) -> SourceAction {
        Self::project_approval(&self.root_id).map_or(fallback, SourceAction::Project)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_file_validates_paths_and_infers_compose_name() {
        let request = |path: &str| {
            PreviewFile::new(
                path.into(),
                None,
                vec![],
                None,
                HostEnvMode::Default,
                vec![],
                vec![],
            )
        };
        for path in [
            "compose.yaml",
            "/compose.yaml",
            "/opt/../compose.yml",
            "/opt/apps/.env",
            "/var//app/file.yml",
        ] {
            assert!(request(path).is_err());
        }
        let mut file = request("/opt/My Project/compose.yaml").unwrap();
        assert_eq!(file.directory, "/opt/My Project");
        assert!(file.infer_name(["services: {}"].into_iter()));
        assert_eq!(file.selection.project_name(), "myproject");
        assert!(file.infer_name(["name: photos\nservices: {}"].into_iter()));
        assert_eq!(file.selection.project_name(), "photos");
        assert!(!file.infer_name(["name: ${PROJECT}"].into_iter()));
        assert!(
            matches!(file.selection.selection_action(SourceAction::Link), SourceAction::Project(id) if id==file.approval)
        );
    }
}
