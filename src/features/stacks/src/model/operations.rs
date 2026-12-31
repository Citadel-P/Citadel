use serde::Serialize;

use crate::*;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStackBuildImageBinding {
    pub service_name: String,
    pub build_project_id: Uuid,
    pub image_reference: String,
    pub digest: Option<String>,
    pub build_run_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackProgressItem {
    pub stage: Option<&'static str>,
    pub service: Option<String>,
    pub policy_rule: Option<StackPolicyRule>,
    pub event_type: StackApplyEventType,
    pub message: Option<String>,
    pub exit_code: Option<i32>,
    pub stack_status: Option<StackReleaseStatus>,
    pub severity: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum StackApplyEventType {
    Unknown,
    StdOut,
    StdErr,
    SystemMessage,
    PolicyFinding,
    CommandCompleted,
}

impl StackProgressItem {
    /// Compose writes progress to stderr too. Only explicit error text identifies
    /// an error before the process exit status is known.
    pub fn error_detail(&self) -> Option<&str> {
        if self.event_type == StackApplyEventType::CommandCompleted {
            return None;
        }
        let message = self.message.as_deref()?.trim();
        if message.is_empty() {
            return None;
        }
        let lower = message.to_ascii_lowercase();
        for marker in ["error response from daemon:", "error:", "failed to "] {
            if let Some(start) = lower.find(marker) {
                return Some(&message[start..]);
            }
        }
        (self.severity.as_deref() == Some("error")).then_some(message)
    }

    #[must_use]
    pub fn system(message: impl Into<String>) -> Self {
        Self {
            stage: None,
            service: None,
            policy_rule: None,
            event_type: StackApplyEventType::SystemMessage,
            message: Some(message.into()),
            exit_code: None,
            stack_status: None,
            severity: None,
        }
    }

    #[must_use]
    pub fn stage(stage: &'static str, message: impl Into<String>) -> Self {
        Self {
            stage: Some(stage),
            ..Self::system(message)
        }
    }

    #[must_use]
    pub fn completed(status: StackReleaseStatus, message: impl Into<String>) -> Self {
        Self {
            stage: None,
            service: None,
            policy_rule: None,
            event_type: StackApplyEventType::CommandCompleted,
            message: Some(message.into()),
            exit_code: Some(if status == StackReleaseStatus::Healthy {
                0
            } else {
                1
            }),
            stack_status: Some(status),
            severity: Some(if status == StackReleaseStatus::Healthy {
                "success".to_owned()
            } else {
                "error".to_owned()
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackOperationClaim {
    /// Registry ID and association version captured for this dispatch only.
    pub registry_association: Option<(Uuid, i64)>,
    pub stack_id: Uuid,
    pub release_id: Uuid,
    pub platform_id: Uuid,
    pub name: String,
    pub project_name: String,
    pub platform_type: citadel_platforms::PlatformKind,
    pub spec: StackSpec,
    pub row_version: i64,
    pub actor_id: Uuid,
    pub operation: String,
    /// Empty means the whole Stack; persisted with the operation for recovery.
    pub service_names: Vec<String>,
}

/// An immutable, bounded Stack source snapshot prepared for one Apply attempt.
/// Paths are repository-relative and are validated again by each runtime
/// transport before they are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackApplySource {
    pub host: Option<crate::host::HostSelection>,
    pub config_volumes: std::collections::BTreeMap<String, String>,
    pub protected_dotenv: bool,
    pub private_environment: bool,
    pub generated_env_path: Option<String>,
    pub files: Vec<StackSourceFile>,
    pub compose_paths: Vec<String>,
    pub env_file_paths: Vec<String>,
    pub working_directory: String,
    pub labels_override_path: Option<String>,
    pub resolved_commit_sha: Option<String>,
}

impl StackApplySource {
    pub(crate) fn validate_input_size(&self, environment: &[String]) -> Result<(), StackError> {
        let files = self.files.len() + usize::from(self.generated_env_path.is_some());
        let bytes = self.files.iter().map(|f| f.content.len()).sum::<usize>()
            + environment.iter().map(String::len).sum::<usize>();
        if files > 512 || bytes > 12 * 1024 * 1024 {
            return Err(validation(
                "The combined Stack inputs exceed the file or byte limit.",
            ));
        }
        Ok(())
    }

    pub fn compose_contents(&self) -> Result<Vec<String>, StackError> {
        StackSourceFile::compose_contents(&self.files, &self.compose_paths)
    }
}

impl StackSourceFile {
    pub(crate) fn compose_contents(
        files: &[Self],
        paths: &[String],
    ) -> Result<Vec<String>, StackError> {
        paths
            .iter()
            .map(|path| {
                let file = files
                    .iter()
                    .find(|file| file.relative_path == *path)
                    .ok_or_else(|| validation(&format!("Compose file '{path}' is unavailable.")))?;
                String::from_utf8(file.content.clone())
                    .map_err(|_| validation(&format!("Compose file '{path}' is not valid UTF-8.")))
            })
            .collect()
    }
}

impl std::fmt::Debug for StackSourceFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StackSourceFile")
            .field("relative_path", &self.relative_path)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct StackSourceFile {
    pub relative_path: String,
    pub content: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackDeletionClaim {
    pub stack_id: Uuid,
    pub platform_id: Uuid,
    pub project_name: String,
    /// Offline deletion removes Citadel records without contacting the runtime.
    pub platform_offline: bool,
    pub platform_type: citadel_platforms::PlatformKind,
}

pub struct StackStateRejection<'a> {
    pub stack_id: Uuid,
    pub action: super::StackAction,
    pub reason: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackStateClaim {
    pub operation_id: Option<Uuid>,
    pub stack_id: Uuid,
    pub release_id: Uuid,
    pub platform_id: Uuid,
    pub name: String,
    pub project_name: String,
    pub platform_type: citadel_platforms::PlatformKind,
    pub previous_status: StackReleaseStatus,
    pub actor_id: Uuid,
    /// Absent only for a recovered claim recorded before the action was persisted.
    pub action: Option<super::StackAction>,
}

#[derive(Default)]
pub struct PreparedStackState {
    pub policy_revision: Option<i64>,
    pub ids: Vec<String>,
    pub findings: Vec<citadel_platforms::containers::ContainerPolicyFindings>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackRuntimeResult {
    pub status: StackReleaseStatus,
    pub messages: Vec<StackProgressItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackBinding {
    pub name: String,
    pub value: zeroize::Zeroizing<String>,
    pub secret: bool,
    pub snapshot: ResourceBindingSnapshot,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedStackBindings {
    pub evidence: citadel_primitives::environment::BindingEvidence,
    pub entries: Vec<StackBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackRuntimeService {
    pub docker_service_id: String,
    pub name: String,
    pub version_index: i64,
    pub desired_tasks: i32,
    pub running_tasks: i32,
    pub update_state: String,
    pub update_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackRuntimeContainer {
    pub docker_container_id: String,
    pub service_name: String,
    pub state: String,
    pub health: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedStackContainers {
    pub service_mounts: Vec<citadel_platforms::security::SwarmVolumeMount>,
    pub observed: Vec<String>,
    pub applied: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackRuntimeSnapshot {
    pub containers: Vec<StackRuntimeContainer>,
    pub services: Vec<StackRuntimeService>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackImportClaim {
    /// Set by Core after the reviewed revision and the Docker fingerprint match.
    pub git_source: Option<StackReleaseSource>,
    /// Previous installation owner, checked again when the import is committed.
    pub orphaned_owner_id: Option<Uuid>,
    pub platform_id: Uuid,
    pub platform_name: String,
    pub project_name: String,
    pub import_kind: StackImportKind,
    pub runtime_fingerprint: String,
    pub service_ids: Vec<String>,
    pub service_names: Vec<String>,
    pub container_ids: Vec<String>,
    pub container_names: Vec<String>,
    pub services: Vec<ComposeProjectRuntimeService>,
}

impl StackRuntimeResult {
    pub fn policy_findings(&self) -> Vec<String> {
        let mut seen = std::collections::BTreeSet::new();
        self.messages
            .iter()
            .filter_map(|item| {
                let message = item.message.as_ref()?;
                let rule = item
                    .policy_rule
                    .as_ref()
                    .map_or(message.as_str(), StackPolicyRule::id);
                (item.event_type == StackApplyEventType::PolicyFinding
                    && seen.insert((item.service.as_deref(), rule)))
                .then(|| message.clone())
            })
            .collect()
    }
}
