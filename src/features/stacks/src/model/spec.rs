use chrono::{DateTime, Utc};

use serde::{Deserialize, Serialize};

use serde_json::Value;

use crate::*;
use uuid::Uuid;

pub fn normalize_project_name(name: &str, id: Uuid) -> String {
    let value = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned();
    if value.is_empty() {
        format!("stack-{}", id.simple())
    } else {
        value
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StackSource {
    #[serde(alias = "webEditor", alias = "webeditor")]
    WebEditor,
    Host,
    #[serde(alias = "git")]
    Git,
}

impl StackSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WebEditor => "WebEditor",
            Self::Git => "Git",
            Self::Host => "Host",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StackUpdateBehavior {
    #[serde(alias = "disabled")]
    Disabled,
    #[serde(alias = "notify")]
    Notify,
    #[serde(alias = "serviceAutoDeploy", alias = "serviceautodeploy")]
    ServiceAutoDeploy,
    #[serde(alias = "stackAutoDeploy", alias = "stackautodeploy")]
    StackAutoDeploy,
}

citadel_primitives::status_enum! {
    pub enum StackReleaseStatus {
        Unknown,
        Created,
        Applying,
        Healthy,
        Pending,
        Paused,
        Degraded,
        Failed,
        Stopped,
        TimedOut,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StackOrchestrationMode {
    DockerCompose,
    DockerSwarm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StackDriftMode {
    Disabled,
    DetectOnly,
    AutoFix,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackDriftPolicy {
    pub mode: StackDriftMode,
    pub alert_on_drift: bool,
    pub mark_degraded: bool,
    pub auto_start_stopped_containers: bool,
    pub auto_resume_paused_containers: bool,
    pub remove_extra_containers: bool,
}

impl Default for StackDriftPolicy {
    fn default() -> Self {
        Self {
            mode: StackDriftMode::DetectOnly,
            alert_on_drift: true,
            mark_degraded: true,
            auto_start_stopped_containers: false,
            auto_resume_paused_containers: false,
            remove_extra_containers: false,
        }
    }
}

impl StackDriftPolicy {
    #[must_use]
    pub fn without_repairs(mut self) -> Self {
        if self.mode == StackDriftMode::AutoFix {
            self.mode = StackDriftMode::DetectOnly;
        }
        self.auto_start_stopped_containers = false;
        self.auto_resume_paused_containers = false;
        self.remove_extra_containers = false;
        self.normalized()
    }

    #[must_use]
    pub fn normalized(mut self) -> Self {
        if self.mode == StackDriftMode::Disabled {
            self.alert_on_drift = false;
            self.mark_degraded = false;
            self.auto_start_stopped_containers = false;
            self.auto_resume_paused_containers = false;
            self.remove_extra_containers = false;
        }
        self
    }

    pub fn to_storage_value(&self) -> Result<Value, StackError> {
        let mut value = serde_json::to_value(self).map_err(json_storage)?;
        rename_object_keys(&mut value, true);
        Ok(value)
    }

    pub fn from_storage_value(mut value: Value) -> Result<Self, StackError> {
        rename_object_keys(&mut value, false);
        serde_json::from_value(value).map_err(json_storage)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StackCommand {
    #[serde(default)]
    pub commands: Vec<String>,
    #[serde(default = "default_command_path")]
    pub path: String,
}

pub(crate) fn default_command_path() -> String {
    "./".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StackBuildImageBinding {
    pub service_name: String,
    pub build_project_id: Uuid,
    #[serde(default)]
    pub redeploy_on_build: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_image_reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_build_run_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_image_reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_build_run_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_at: Option<DateTime<Utc>>,
}

impl StackBuildImageBinding {
    #[must_use]
    pub fn without_provenance(mut self) -> Self {
        self.resolved_image_reference = None;
        self.resolved_digest = None;
        self.resolved_build_run_id = None;
        self.applied_image_reference = None;
        self.applied_digest = None;
        self.applied_build_run_id = None;
        self.applied_at = None;
        self
    }

    pub fn record_applied(
        &mut self,
        resolved: &ResolvedStackBuildImageBinding,
        applied_at: DateTime<Utc>,
    ) {
        self.resolved_image_reference = Some(resolved.image_reference.clone());
        self.resolved_digest = resolved.digest.clone();
        self.resolved_build_run_id = resolved.build_run_id;
        self.applied_image_reference = Some(resolved.image_reference.clone());
        self.applied_digest = resolved.digest.clone();
        self.applied_build_run_id = resolved.build_run_id;
        self.applied_at = Some(applied_at);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StackWebhookConfig {
    #[serde(flatten)]
    pub config: citadel_primitives::WebhookConfig,
    #[serde(default)]
    pub force_deploy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "$type")]
// Stack specs are request/configuration objects, not hot-path event values.
// Boxing the Git fields would add heap indirection to every parse and clone.
#[allow(clippy::large_enum_variant)]
pub enum StackSpec {
    Host {
        host: crate::host::HostSelection,
        #[serde(rename = "updateBehavior", default = "disabled_update")]
        update_behavior: StackUpdateBehavior,
        #[serde(default)]
        revision: String,
        #[serde(
            default,
            rename = "sourceProblem",
            skip_serializing_if = "Option::is_none"
        )]
        source_problem: Option<String>,
        // Live inventory observation, never part of a saved release.
        #[serde(rename = "needsContainerReview", default, skip_serializing)]
        needs_container_review: bool,
        #[serde(
            default,
            rename = "changedFiles",
            skip_serializing_if = "Vec::is_empty"
        )]
        changed_files: Vec<String>,
        #[serde(default)]
        applied: bool,
        #[serde(default)]
        services: Vec<String>,
        #[serde(skip)]
        snapshot: Option<crate::host::HostSnapshot>,
        #[serde(flatten)]
        common: StackSpecCommon,
    },
    WebEditor {
        #[serde(rename = "composeFile")]
        compose_file: String,
        #[serde(rename = "updateBehavior", default = "disabled_update")]
        update_behavior: StackUpdateBehavior,
        #[serde(flatten)]
        common: StackSpecCommon,
    },
    Git {
        #[serde(rename = "gitRepoId")]
        git_repo_id: Uuid,
        branch: String,
        #[serde(rename = "commitSha", default, skip_serializing_if = "Option::is_none")]
        commit_sha: Option<String>,
        #[serde(rename = "updateBehavior", default = "disabled_update")]
        update_behavior: StackUpdateBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        webhook: Option<StackWebhookConfig>,
        #[serde(rename = "composePaths", default)]
        compose_paths: Vec<String>,
        #[serde(
            rename = "workingDirectory",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        working_directory: Option<String>,
        #[serde(rename = "composeEnvFilesFromRepo", default)]
        compose_env_files_from_repo: Vec<String>,
        #[serde(rename = "watchPaths", default)]
        watch_paths: Vec<String>,
        #[serde(rename = "additionalEnvFileFromRepo", default)]
        additional_env_file_from_repo: Vec<String>,
        #[serde(flatten)]
        common: StackSpecCommon,
    },
}

const fn disabled_update() -> StackUpdateBehavior {
    StackUpdateBehavior::Disabled
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StackSpecCommon {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sops: Option<crate::sops::SopsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_set_id: Option<Uuid>,
    #[serde(default, skip_serializing)]
    pub files: Option<Vec<crate::files::StackFile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_deploy: Option<StackCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_deploy: Option<StackCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_id: Option<Uuid>,
    #[serde(default = "default_destroy_before_deploy")]
    pub destroy_before_deploy: bool,
    #[serde(default)]
    pub build_image_bindings: Vec<StackBuildImageBinding>,
}

const fn default_destroy_before_deploy() -> bool {
    true
}

fn is_full_commit_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

impl StackSpec {
    /// A historical branch name is not a reproducible rollback target.
    pub fn pin_rollback_source(
        &mut self,
        source: Option<&StackReleaseSource>,
    ) -> Result<(), StackError> {
        let Self::Git {
            git_repo_id,
            commit_sha,
            ..
        } = self
        else {
            return Ok(());
        };
        let Some(source) = source.filter(|s| {
            s.source_type == StackSource::Git
                && s.git_repository_id == Some(*git_repo_id)
                && is_full_commit_sha(&s.resolved_commit_sha)
        }) else {
            return Err(StackError::Validation(
                "This release has no verified Git revision. Pin a known-good commit in Config and deploy it.".into(),
            ));
        };
        *commit_sha = Some(source.resolved_commit_sha.clone());
        Ok(())
    }

    fn git_inputs_changed(&self, next: &Self) -> bool {
        fn inputs(spec: &StackSpec) -> impl PartialEq + '_ {
            match spec {
                StackSpec::WebEditor { .. } | StackSpec::Host { .. } => None,
                StackSpec::Git {
                    git_repo_id,
                    branch,
                    commit_sha,
                    compose_paths,
                    working_directory,
                    compose_env_files_from_repo,
                    additional_env_file_from_repo,
                    ..
                } => Some((
                    git_repo_id,
                    branch,
                    commit_sha,
                    compose_paths,
                    working_directory,
                    compose_env_files_from_repo,
                    additional_env_file_from_repo,
                )),
            }
        }
        inputs(self) != inputs(next)
    }

    /// Watch paths invalidate Git observations without changing the files used by Compose.
    #[must_use]
    pub fn git_tracking_changed(&self, next: &Self) -> bool {
        self.git_inputs_changed(next)
            || self.common().sops != next.common().sops
            || matches!((self, next), (Self::Git { watch_paths: old, .. }, Self::Git { watch_paths: new, .. }) if old != new)
    }

    /// Source inputs only. The credential and its file mappings are checked separately.
    #[must_use]
    pub fn sops_inputs_changed(&self, next: &Self) -> bool {
        self.git_inputs_changed(next)
            || self.compose_file() != next.compose_file()
            || self.common().env_file_path != next.common().env_file_path
            || self.common().file_set_id != next.common().file_set_id
            || next.common().files.is_some()
            || matches!((self, next), (Self::Host { host: old, .. }, Self::Host { host: new, .. }) if old != new)
    }

    #[must_use]
    pub const fn source(&self) -> StackSource {
        match self {
            Self::WebEditor { .. } => StackSource::WebEditor,
            Self::Git { .. } => StackSource::Git,
            Self::Host { .. } => StackSource::Host,
        }
    }

    #[must_use]
    pub const fn common(&self) -> &StackSpecCommon {
        match self {
            Self::Host { common, .. }
            | Self::WebEditor { common, .. }
            | Self::Git { common, .. } => common,
        }
    }

    pub fn common_mut(&mut self) -> &mut StackSpecCommon {
        match self {
            Self::Host { common, .. }
            | Self::WebEditor { common, .. }
            | Self::Git { common, .. } => common,
        }
    }

    #[must_use]
    pub fn compose_file(&self) -> Option<&str> {
        match self {
            Self::WebEditor { compose_file, .. } => Some(compose_file),
            Self::Git { .. } | Self::Host { .. } => None,
        }
    }

    pub fn has_host_commands(&self) -> bool {
        let common = self.common();
        [common.pre_deploy.as_ref(), common.post_deploy.as_ref()]
            .into_iter()
            .flatten()
            .any(|hook| hook.commands.iter().any(|line| !line.trim().is_empty()))
    }

    pub fn supports_service_auto_deploy(&self, platform: citadel_platforms::PlatformKind) -> bool {
        platform == citadel_platforms::PlatformKind::Docker
            && matches!(self, Self::WebEditor { .. })
    }

    pub fn validate_update_behavior(
        &self,
        platform: citadel_platforms::PlatformKind,
    ) -> Result<(), StackError> {
        let (Self::Host {
            update_behavior, ..
        }
        | Self::WebEditor {
            update_behavior, ..
        }
        | Self::Git {
            update_behavior, ..
        }) = self;
        if *update_behavior == StackUpdateBehavior::ServiceAutoDeploy
            && !self.supports_service_auto_deploy(platform)
        {
            return Err(validation(
                "Service-only automatic updates require a Standalone Web Editor Stack. Use Auto Deploy Stack for Swarm or Git Stacks.",
            ));
        }
        Ok(())
    }

    pub fn validate_import_files(&self) -> Result<(), StackError> {
        let common = self.common();
        if common.file_set_id.is_some()
            || common.files.as_ref().is_some_and(|files| !files.is_empty())
        {
            return Err(validation("Attach files after importing the Stack."));
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), StackError> {
        self.validate_sops()?;
        self.validate_inputs()
    }

    // Git discovery also needs these checks before a binding is complete.
    pub(crate) fn validate_inputs(&self) -> Result<(), StackError> {
        if let Some(files) = &self.common().files {
            crate::files::validate(files, self)?;
        }
        if let Some(project) = self.common().project_name.as_deref() {
            validate_project_name(project)?;
        }
        validate_relative_optional(self.common().env_file_path.as_deref(), "Environment file")?;
        for command in [
            self.common().pre_deploy.as_ref(),
            self.common().post_deploy.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            validate_relative(&command.path, "Command path")?;
            if command.commands.len() > 100
                || command.commands.iter().any(|value| value.len() > 16_384)
            {
                return Err(validation("Stack commands exceed the supported limits."));
            }
        }
        if self.common().build_image_bindings.len() > 100 {
            return Err(validation(
                "A Stack cannot contain more than 100 build bindings.",
            ));
        }
        let mut services = std::collections::HashSet::new();
        if self.common().build_image_bindings.iter().any(|binding| {
            binding.service_name.trim().is_empty()
                || binding.build_project_id.is_nil()
                || !services.insert(binding.service_name.to_ascii_lowercase())
        }) {
            return Err(validation(
                "Stack build bindings require unique Service names.",
            ));
        }
        match self {
            Self::Host {
                host,
                common,
                update_behavior,
                ..
            } => {
                host.validate()?;
                if common.file_set_id.is_some()
                    || common.files.is_some()
                    || common.project_name.is_none()
                {
                    return Err(validation(
                        "Host files require an explicit Compose project name and use files on the host.",
                    ));
                }
                if *update_behavior != StackUpdateBehavior::Disabled
                    && common.registry_id.is_none_or(|id| id.is_nil())
                {
                    return Err(validation("Select a Registry to enable image updates."));
                }
            }
            Self::WebEditor {
                compose_file,
                update_behavior,
                common,
            } => {
                if *update_behavior != StackUpdateBehavior::Disabled
                    && common.registry_id.is_none_or(|id| id.is_nil())
                {
                    return Err(validation(
                        "Select a Registry to enable image update notifications or automatic updates.",
                    ));
                }
                if compose_file.trim().is_empty() || compose_file.len() > 2 * 1024 * 1024 {
                    return Err(validation(
                        "The Compose file is required and must not exceed 2 MiB.",
                    ));
                }
            }
            Self::Git {
                git_repo_id,
                branch,
                commit_sha,
                compose_paths,
                working_directory,
                compose_env_files_from_repo,
                watch_paths,
                additional_env_file_from_repo,
                webhook,
                ..
            } => {
                if git_repo_id.is_nil() || branch.trim().is_empty() || branch.len() > 255 {
                    return Err(validation("A Git repository and branch are required."));
                }
                // The Git cache treats a short revision as a branch name.
                if commit_sha
                    .as_deref()
                    .is_some_and(|sha| !sha.is_empty() && !is_full_commit_sha(sha))
                {
                    return Err(validation(
                        "Enter a full 40- or 64-character Git commit SHA.",
                    ));
                }
                if compose_paths.is_empty() || compose_paths.len() > 20 {
                    return Err(validation("Git Stacks require 1 to 20 Compose paths."));
                }
                for path in compose_paths
                    .iter()
                    .chain(compose_env_files_from_repo)
                    .chain(watch_paths)
                    .chain(additional_env_file_from_repo)
                {
                    validate_relative(path, "Repository path")?;
                }
                validate_relative_optional(working_directory.as_deref(), "Working directory")?;
                if let Some(webhook) = webhook {
                    webhook.config.validate().map_err(validation)?;
                }
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn for_create(mut self) -> Self {
        self.common_mut().build_image_bindings = self
            .common()
            .build_image_bindings
            .clone()
            .into_iter()
            .map(StackBuildImageBinding::without_provenance)
            .collect();
        self
    }

    /// Copy saved configuration without activation hooks or inherited provenance.
    #[must_use]
    pub fn for_duplicate(self) -> Self {
        let mut copy = self.for_create();
        match &mut copy {
            Self::Host {
                update_behavior, ..
            }
            | Self::WebEditor {
                update_behavior, ..
            } => *update_behavior = StackUpdateBehavior::Disabled,
            Self::Git {
                update_behavior,
                webhook,
                ..
            } => {
                *update_behavior = StackUpdateBehavior::Disabled;
                *webhook = None;
            }
        }
        let common = copy.common_mut();
        common.files = None;
        common.sops = None;
        common.file_set_id = None;
        common.project_name = None;
        common.pre_deploy = None;
        common.post_deploy = None;
        for binding in &mut common.build_image_bindings {
            binding.redeploy_on_build = false;
        }
        copy
    }

    pub fn validate_duplicate(&self, drift: &StackDriftPolicy) -> Result<(), StackError> {
        let (Self::Host {
            update_behavior, ..
        }
        | Self::WebEditor {
            update_behavior, ..
        }
        | Self::Git {
            update_behavior, ..
        }) = self;
        let common = self.common();
        if *update_behavior != StackUpdateBehavior::Disabled
            || matches!(
                self,
                Self::Git {
                    webhook: Some(_),
                    ..
                }
            )
            || common.pre_deploy.is_some()
            || common.post_deploy.is_some()
            || common
                .build_image_bindings
                .iter()
                .any(|binding| binding.redeploy_on_build)
            || drift.mode == StackDriftMode::AutoFix
            || drift.auto_start_stopped_containers
            || drift.auto_resume_paused_containers
            || drift.remove_extra_containers
        {
            return Err(validation(
                "Configuration copies must have automatic updates, webhooks, deploy hooks, build redeployment and drift automation disabled. Enable them on the new resource after review.",
            ));
        }
        Ok(())
    }

    pub fn to_storage_value(&self) -> Result<Value, StackError> {
        let mut api = serde_json::to_value(self).map_err(json_storage)?;
        // Host request aliases are derived from sops.files, never persisted twice.
        if let Some(host) = api.get_mut("host").and_then(Value::as_object_mut) {
            host.remove("sopsFiles");
        }
        Ok(pascalize_stack_spec(api))
    }

    pub fn from_storage_value(value: Value) -> Result<Self, StackError> {
        let mut spec: Self =
            serde_json::from_value(camelize_stack_spec(value)).map_err(json_storage)?;
        spec.derive_host_mappings();
        Ok(spec)
    }
}

pub(crate) fn pascalize_stack_spec(mut value: Value) -> Value {
    rename_object_keys(&mut value, true);
    value
}

pub(crate) fn camelize_stack_spec(mut value: Value) -> Value {
    rename_object_keys(&mut value, false);
    value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "$type")]
pub enum StackUpdateState {
    WebEditor {
        #[serde(rename = "recreateStackOnNewImageState")]
        recreate_stack_on_new_image_state: RecreateStackOnNewImageState,
    },
    Git {
        #[serde(rename = "recreateStackOnNewImageState")]
        recreate_stack_on_new_image_state: RecreateStackOnNewImageState,
        #[serde(rename = "recreateStackOnNewCommitState")]
        recreate_stack_on_new_commit_state: RecreateStackOnNewCommitState,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecreateStackOnNewImageState {
    #[serde(default)]
    pub auto_update_states: Vec<ImageUpdateState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecreateStackOnNewCommitState {
    pub current_commit_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<StackGitChange>,
    pub last_checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageUpdateState {
    pub service_name: String,
    pub image_name: String,
    pub current_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_digest: Option<String>,
    pub last_checked_at: DateTime<Utc>,
    pub update_available: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_details: Vec<citadel_primitives::auto_update::ImageUpdateTarget>,
}

impl StackUpdateState {
    /// Keep the deployed revision and the independently observed image digests.
    pub fn invalidate_git_check(&mut self) {
        if let Self::Git {
            recreate_stack_on_new_commit_state: commit,
            ..
        } = self
        {
            commit.remote_commit_sha = None;
            commit.change = None;
            commit.last_checked_at = DateTime::<Utc>::MIN_UTC;
        }
    }

    #[must_use]
    pub fn new(spec: &StackSpec) -> Self {
        match spec {
            StackSpec::Host { .. } | StackSpec::WebEditor { .. } => Self::WebEditor {
                recreate_stack_on_new_image_state: RecreateStackOnNewImageState::default(),
            },
            StackSpec::Git { commit_sha, .. } => Self::Git {
                recreate_stack_on_new_image_state: RecreateStackOnNewImageState::default(),
                recreate_stack_on_new_commit_state: RecreateStackOnNewCommitState {
                    current_commit_sha: commit_sha.clone().unwrap_or_default(),
                    remote_commit_sha: None,
                    change: None,
                    last_checked_at: DateTime::<Utc>::MIN_UTC,
                },
            },
        }
    }

    pub fn to_storage_value(&self) -> Result<Value, StackError> {
        let mut value = serde_json::to_value(self).map_err(json_storage)?;
        rename_object_keys(&mut value, true);
        Ok(value)
    }

    pub fn from_storage_value(mut value: Value) -> Result<Self, StackError> {
        rename_object_keys(&mut value, false);
        serde_json::from_value(value).map_err(json_storage)
    }

    /// Record the applied revision. Only a branch lookup can clear a pending
    /// comparison when the applied SHA is unchanged.
    pub fn record_applied_commit(
        &mut self,
        resolved_commit_sha: &str,
        requested_commit_sha: Option<&str>,
        observed_at: DateTime<Utc>,
    ) -> bool {
        let Self::Git {
            recreate_stack_on_new_commit_state,
            ..
        } = self
        else {
            return false;
        };
        if requested_commit_sha.is_some_and(|sha| !sha.trim().is_empty())
            && recreate_stack_on_new_commit_state
                .current_commit_sha
                .eq_ignore_ascii_case(resolved_commit_sha)
        {
            return false;
        }
        recreate_stack_on_new_commit_state.current_commit_sha = resolved_commit_sha.to_owned();
        recreate_stack_on_new_commit_state.remote_commit_sha = None;
        recreate_stack_on_new_commit_state.change = None;
        recreate_stack_on_new_commit_state.last_checked_at = observed_at;
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceBindingSnapshot {
    pub name: String,
    pub kind: String,
    pub scope: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_delivery_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_path: Option<String>,
}

impl ResourceBindingSnapshot {
    pub fn list_to_storage_value(values: &[Self]) -> Result<Value, StackError> {
        let mut value = serde_json::to_value(values).map_err(json_storage)?;
        rename_object_keys(&mut value, true);
        Ok(value)
    }

    pub fn list_from_storage_value(mut value: Value) -> Result<Vec<Self>, StackError> {
        rename_object_keys(&mut value, false);
        serde_json::from_value(value).map_err(json_storage)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackReleaseSource {
    pub source_type: StackSource,
    pub git_repository_id: Option<Uuid>,
    pub git_repository_name: Option<String>,
    pub branch: Option<String>,
    pub requested_commit_sha: Option<String>,
    pub resolved_commit_sha: String,
    #[serde(default)]
    pub compose_paths: Vec<String>,
    #[serde(default)]
    pub env_file_paths: Vec<String>,
    pub git_repository_url: Option<String>,
    pub working_directory: Option<String>,
    pub watch_paths: Option<Vec<String>>,
    pub compose_env_files_from_repo: Option<Vec<String>>,
    pub compose_digest: Option<String>,
}

impl StackReleaseSource {
    pub fn to_storage_value(&self) -> Result<Value, StackError> {
        let mut value = serde_json::to_value(self).map_err(json_storage)?;
        rename_object_keys(&mut value, true);
        Ok(value)
    }

    pub fn from_storage_value(mut value: Value) -> Result<Self, StackError> {
        rename_object_keys(&mut value, false);
        serde_json::from_value(value).map_err(json_storage)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StackError {
    #[error("{0}")]
    Validation(String),
    #[error("Stack was not found.")]
    NotFound,
    #[error("This operation is not authorized.")]
    Forbidden,
    #[error("License capability '{0}' is unavailable.")]
    LicenseRequired(&'static str),
    #[error("{0}")]
    Conflict(String),
    // Activities and background task errors are visible beyond the initiating operator.
    #[error(
        "{resource} ownership conflict. Ask a Platform administrator to check the Docker project before retrying."
    )]
    ProjectOwnership {
        resource: &'static str,
        detail: String,
    },
    #[error(
        "The Docker project is already owned by another Stack. Choose a different project name."
    )]
    ProjectInUse,
    #[error(
        "This Stack already owns a Docker project. Keep its project name and Platform, or create a separate Stack."
    )]
    ProjectIdentityChanged,
    #[error(
        "Docker recorded Citadel’s temporary deployment paths. Confirm the original files in Add Stack."
    )]
    HostImportReviewRequired,
    #[error("Stack runtime is unavailable: {0}")]
    Runtime(String),
    #[error("Stack runtime rejected the operation: {0}")]
    RuntimeRejected(String),
    #[error("Stack state command did not complete for every container: {0}")]
    PartialState(String),
    #[error("Stack persistence failed: {0}")]
    Storage(String),
    #[error("Stack operation was cancelled.")]
    Cancelled,
}

impl StackError {
    pub fn from_sops(error: citadel_bindings::sops::SopsError) -> Self {
        use citadel_bindings::sops::SopsError;
        match error {
            SopsError::Forbidden => Self::Forbidden,
            SopsError::Conflict(message) => Self::Conflict(message),
            SopsError::Validation(message) => Self::Validation(message),
            SopsError::Storage(message) => Self::Storage(message),
            SopsError::Cancelled => Self::Cancelled,
        }
    }
}

pub(crate) fn validation(message: &str) -> StackError {
    StackError::Validation(message.to_owned())
}

pub(crate) fn json_storage(error: serde_json::Error) -> StackError {
    StackError::Storage(format!("invalid persisted Stack data: {error}"))
}

pub(crate) fn validate_project_name(value: &str) -> Result<(), StackError> {
    if value.is_empty()
        || value.len() > 63
        || !value
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
        || !value
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
    {
        return Err(validation("The Stack project name is invalid."));
    }
    Ok(())
}

pub(crate) fn validate_relative_optional(
    value: Option<&str>,
    name: &str,
) -> Result<(), StackError> {
    if let Some(value) = value {
        validate_relative(value, name)?;
    }
    Ok(())
}

pub(crate) fn validate_relative(value: &str, name: &str) -> Result<(), StackError> {
    let normalized = value.replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.split('/').any(|segment| segment == "..")
        || normalized.contains('\0')
    {
        return Err(validation(&format!(
            "{name} must stay inside the Stack source directory."
        )));
    }
    Ok(())
}

pub(crate) fn normalize_name(name: &mut String) -> Result<(), StackError> {
    *name = name.trim().to_owned();
    if name.is_empty() || name.len() > 100 {
        return Err(validation(
            "Stack name is required and must not exceed 100 characters.",
        ));
    }
    Ok(())
}

pub(crate) fn normalize_description(value: &mut Option<String>) -> Result<(), StackError> {
    *value = citadel_primitives::normalization::optional_text(value.take());
    if value.as_ref().is_some_and(|item| item.len() > 2_000) {
        return Err(validation(
            "Stack description must not exceed 2000 characters.",
        ));
    }
    Ok(())
}

citadel_primitives::status_enum! {
    pub enum StackAction {
        Start,
        Stop,
        Pause,
        Resume,
        Restart,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StackImportKind {
    ComposeProject,
    SwarmStack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProjectRuntimeService {
    pub name: String,

    pub image: Option<String>,
    pub container_count: usize,
    pub states: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackAdoptionIssue {
    pub code: String,
    pub message: String,
    pub severity: String,

    pub field_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProjectServiceComparison {
    pub name: String,
    pub runtime_container_count: usize,

    pub runtime_image: Option<String>,
    pub defined_in_source: bool,

    pub source_image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProjectImportValidation {
    pub services: Vec<ComposeProjectServiceComparison>,
    pub issues: Vec<StackAdoptionIssue>,
    pub preview_fingerprint: String,
    pub importable_sensitive_environment_names: Vec<String>,
    pub can_import_sensitive_environment_values: bool,
}

pub(crate) use citadel_primitives::merge_json;

pub(crate) fn rename_object_keys(value: &mut Value, pascal: bool) {
    use citadel_primitives::json_keys::{PropertyCase, map_property_keys};
    let case = if pascal {
        PropertyCase::Pascal
    } else {
        PropertyCase::Camel
    };
    *value = map_property_keys(value.take(), case, &[]);
}

pub(crate) fn normalize_tags(values: &[Uuid]) -> Vec<Uuid> {
    let mut values = values
        .iter()
        .copied()
        .filter(|value| !value.is_nil())
        .collect::<Vec<_>>();
    values.sort_unstable();
    values.dedup();
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_and_credential_changes_invalidate_git_without_changing_source_inputs() {
        let saved: StackSpec = serde_json::from_value(serde_json::json!({
            "$type": "Git", "gitRepoId": Uuid::now_v7(), "branch": "main",
            "composePaths": ["compose.yml"],
            "sops": {"credentialId": Uuid::now_v7(), "files": [{"path":"app.env"}]}
        }))
        .unwrap();
        let mut next = saved.clone();
        let StackSpec::Git { watch_paths, .. } = &mut next else {
            unreachable!()
        };
        watch_paths.push("docs/".into());
        assert!(saved.git_tracking_changed(&next));
        assert!(!saved.sops_inputs_changed(&next));
        let StackSpec::Git { compose_paths, .. } = &mut next else {
            unreachable!()
        };
        compose_paths.push("override.yml".into());
        assert!(saved.sops_inputs_changed(&next));
        let mut changed = saved.clone();
        changed.common_mut().env_file_path = Some("generated.env".into());
        assert!(saved.sops_inputs_changed(&changed));
        let mut disconnected = saved.clone();
        disconnected
            .common_mut()
            .sops
            .as_mut()
            .unwrap()
            .credential_id = None;
        assert!(saved.git_tracking_changed(&disconnected));
        assert!(!saved.sops_inputs_changed(&disconnected));
        disconnected.common_mut().file_set_id = Some(Uuid::now_v7());
        assert!(saved.sops_inputs_changed(&disconnected));
    }

    #[test]
    fn git_pins_require_full_object_ids_and_can_be_cleared() {
        for (sha, valid) in [
            (None, true),
            (Some(String::new()), true),
            (Some("a".repeat(40)), true),
            (Some("A".repeat(64)), true),
            (Some("deadbee".into()), false),
            (Some("z".repeat(40)), false),
        ] {
            let spec: StackSpec = serde_json::from_value(serde_json::json!({
                "$type": "Git", "gitRepoId": Uuid::from_u128(456),
                "branch": "main", "composePaths": ["compose.yml"], "commitSha": sha
            }))
            .unwrap();
            assert_eq!(spec.validate().is_ok(), valid, "{sha:?}");
        }
    }

    #[test]
    fn image_update_behaviors_require_registry_but_git_updates_do_not() {
        for kind in ["WebEditor", "Git"] {
            for behavior in ["Disabled", "Notify", "ServiceAutoDeploy", "StackAutoDeploy"] {
                for registry in [None, Some(Uuid::nil()), Some(Uuid::from_u128(123))] {
                    let spec: StackSpec = serde_json::from_value(serde_json::json!({
                        "$type": kind,
                        "composeFile": "services:\n  web:\n    image: nginx:alpine",
                        "gitRepoId": Uuid::from_u128(456),
                        "branch": "main",
                        "composePaths": ["compose.yml"],
                        "updateBehavior": behavior,
                        "registryId": registry,
                    }))
                    .unwrap();
                    let requires_registry = kind == "WebEditor" && behavior != "Disabled";
                    assert_eq!(
                        spec.validate().is_ok(),
                        !requires_registry || registry.is_some_and(|id| !id.is_nil()),
                        "{kind} {behavior} {registry:?}",
                    );
                }
            }
        }
    }

    #[test]
    fn duplicate_disables_all_activation_and_preserves_source() {
        for kind in ["Git", "WebEditor"] {
            let mut json = serde_json::json!({
                "$type": kind, "updateBehavior": "StackAutoDeploy",
                "projectName": "production", "preDeploy": {"commands": ["before"]},
                "postDeploy": {"commands": ["after"]},
                "buildImageBindings": [{"serviceName": "api", "buildProjectId": Uuid::from_u128(123),
                    "redeployOnBuild": true, "appliedDigest": "sha256:old"}]
            });
            if kind == "Git" {
                json["gitRepoId"] = serde_json::json!(Uuid::from_u128(456));
                json["branch"] = serde_json::json!("main");
                json["webhook"] = serde_json::json!({"enabled": true, "secret": "never-copy"});
            } else {
                json["composeFile"] = serde_json::json!("services:\n  api:\n    image: nginx");
            }
            let source: StackSpec = serde_json::from_value(json).unwrap();
            let drift = StackDriftPolicy {
                mode: StackDriftMode::Disabled,
                ..Default::default()
            }
            .normalized();
            let copy = source.clone().for_duplicate();
            assert!(copy.validate_duplicate(&drift).is_ok());
            assert!(source.validate_duplicate(&drift).is_err());
            assert!(copy.common().project_name.is_none());
            assert!(copy.common().pre_deploy.is_none());
            assert!(copy.common().post_deploy.is_none());
            assert!(
                copy.common().build_image_bindings[0]
                    .applied_digest
                    .is_none()
            );
            assert!(!copy.common().build_image_bindings[0].redeploy_on_build);
            assert!(source.common().pre_deploy.is_some());
            let source_drift = StackDriftPolicy {
                mode: StackDriftMode::AutoFix,
                auto_start_stopped_containers: true,
                auto_resume_paused_containers: true,
                remove_extra_containers: true,
                ..Default::default()
            };
            assert!(copy.validate_duplicate(&source_drift).is_err());
            let copy_drift = source_drift.without_repairs();
            assert_eq!(copy_drift.mode, StackDriftMode::DetectOnly);
            assert!(copy.validate_duplicate(&copy_drift).is_ok());
            let mut forged = copy.clone();
            forged.common_mut().post_deploy = source.common().post_deploy.clone();
            assert!(forged.validate_duplicate(&drift).is_err());
        }
    }

    #[test]
    fn metadata_normalization_retains_stack_specific_limits() {
        let mut name = " stack project ".to_owned();
        normalize_name(&mut name).unwrap();
        assert_eq!(name, "stack project");
        assert!(normalize_name(&mut "a".repeat(101)).is_err());
        let mut description = Some(" \t ".to_owned());
        normalize_description(&mut description).unwrap();
        assert_eq!(description, None);
        assert!(normalize_description(&mut Some("é".repeat(1_000))).is_ok());
        assert!(normalize_description(&mut Some("é".repeat(1_001))).is_err());
    }

    #[test]
    fn successful_git_apply_advances_and_clears_the_update_state() {
        let previous = Utc::now() - chrono::Duration::hours(1);
        let observed = Utc::now();
        let mut state = StackUpdateState::Git {
            recreate_stack_on_new_image_state: RecreateStackOnNewImageState::default(),
            recreate_stack_on_new_commit_state: RecreateStackOnNewCommitState {
                current_commit_sha: "old".to_owned(),
                remote_commit_sha: Some("new".to_owned()),
                change: Some(StackGitChange::Configuration),
                last_checked_at: previous,
            },
        };

        let mut stored = state.to_storage_value().unwrap();
        assert_eq!(
            StackUpdateState::from_storage_value(stored.clone()).unwrap(),
            state
        );
        stored["RecreateStackOnNewCommitState"]
            .as_object_mut()
            .unwrap()
            .remove("Change");
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state: previous_check,
            ..
        } = StackUpdateState::from_storage_value(stored).unwrap()
        else {
            unreachable!()
        };
        assert!(previous_check.change.is_none());
        assert_eq!(previous_check.remote_commit_sha.as_deref(), Some("new"));

        assert!(state.record_applied_commit("new", None, observed));
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state,
            ..
        } = state
        else {
            unreachable!();
        };
        assert_eq!(recreate_stack_on_new_commit_state.current_commit_sha, "new");
        assert!(
            recreate_stack_on_new_commit_state
                .remote_commit_sha
                .is_none()
        );
        assert_eq!(recreate_stack_on_new_commit_state.last_checked_at, observed);
        assert!(recreate_stack_on_new_commit_state.change.is_none());
    }

    #[test]
    fn web_editor_apply_does_not_create_git_update_state() {
        let mut state = StackUpdateState::WebEditor {
            recreate_stack_on_new_image_state: RecreateStackOnNewImageState::default(),
        };
        assert!(!state.record_applied_commit("commit", None, Utc::now()));
    }

    #[test]
    fn applied_build_binding_records_one_exact_artifact() {
        let project_id = Uuid::now_v7();
        let run_id = Uuid::now_v7();
        let applied_at = Utc::now();
        let mut binding = StackBuildImageBinding {
            service_name: "api".to_owned(),
            build_project_id: project_id,
            redeploy_on_build: true,
            resolved_image_reference: None,
            resolved_digest: None,
            resolved_build_run_id: None,
            applied_image_reference: None,
            applied_digest: None,
            applied_build_run_id: None,
            applied_at: None,
        };
        binding.record_applied(
            &ResolvedStackBuildImageBinding {
                service_name: "api".to_owned(),
                build_project_id: project_id,
                image_reference: "registry.test/api@sha256:abc".to_owned(),
                digest: Some("sha256:abc".to_owned()),
                build_run_id: Some(run_id),
            },
            applied_at,
        );
        assert_eq!(binding.applied_build_run_id, Some(run_id));
        assert_eq!(binding.resolved_build_run_id, Some(run_id));
        assert_eq!(binding.applied_at, Some(applied_at));
    }
}

#[cfg(test)]
mod status_tests {
    use super::StackReleaseStatus;

    #[test]
    fn release_statuses_roundtrip_and_unknown_storage_values_are_rejected() {
        for status in StackReleaseStatus::ALL {
            assert_eq!(
                status.as_str().parse::<StackReleaseStatus>().unwrap(),
                *status
            );
            assert_eq!(serde_json::to_value(status).unwrap(), status.as_str());
        }
        for invalid in ["", "healthy", "Timedout", "Stopped ", "Invalid"] {
            assert!(invalid.parse::<StackReleaseStatus>().is_err());
        }
    }
}
