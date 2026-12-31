//! Shared local Compose/Swarm execution with no database or Core routing dependency.
pub(crate) mod config_files;
mod engine_access;
mod environment;
pub mod host;
mod source_access;
pub use engine_access::{exposes_socket, swarm_volume_mount};
mod private_run;
pub use private_run::{PrivateRun, cleanup_private_runs};
mod protections;
mod rollout;

use crate::client::DockerEndpoint;
use citadel_stacks::{
    StackApplyEventType, StackApplySource, StackCommand, StackError, StackOrchestrationMode,
    StackProgressItem, StackReleaseStatus, StackRuntimeResult,
};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) const MAX_PROCESS_OUTPUT_BYTES: usize = 256 * 1024;
pub(crate) const MAX_STACK_MESSAGES_BYTES: usize = 512 * 1024;

struct TransientDirectory(PathBuf);
impl Drop for TransientDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
pub struct LocalStackApply {
    pub admission: citadel_platforms::security::WorkloadAdmission,
    pub docker: String,
    pub client: crate::client::DockerClient,
    pub project_name: String,
    pub orchestration: StackOrchestrationMode,
    pub destroy_before_deploy: bool,
    pub pre_deploy: Option<StackCommand>,
    pub post_deploy: Option<StackCommand>,
    pub service_names: Vec<String>,
    pub pull_images: bool,
}

impl LocalStackApply {
    fn check_worker_evidence(&self) -> Result<(), StackError> {
        let now = chrono::Utc::now();
        if self.admission.worker_volumes.iter().any(|evidence| {
            evidence.checked_at > now || now - evidence.checked_at > chrono::Duration::minutes(2)
        }) {
            return Err(StackError::Validation(
                "Swarm worker storage verification expired. Retry to recheck the owning node."
                    .into(),
            ));
        }
        Ok(())
    }

    pub async fn apply(
        &self,
        source: &StackApplySource,
        environment: &[String],
        registry: Option<(&str, &str, Option<&str>)>,
        cancellation: &CancellationToken,
        progress: Option<&citadel_stacks::StackProgress>,
    ) -> Result<StackRuntimeResult, StackError> {
        let run = source
            .protected_dotenv
            .then(PrivateRun::new)
            .transpose()
            .map_err(runtime_io)?;
        let root = run.as_ref().map_or_else(
            || temporary_run_root(Uuid::now_v7()),
            |run| run.source_directory(),
        );
        std::fs::create_dir_all(&root).map_err(runtime_io)?;
        let _cleanup = TransientDirectory(root.clone());
        set_private_directory(&root).await?;
        stage_source(&root, source).await?;
        self.apply_directory(
            &root,
            source,
            environment,
            registry,
            false,
            cancellation,
            progress,
        )
        .await
    }

    /// Execute a prepared source tree. The caller owns its lifetime, including
    /// persistent bind-mounted files that must survive a successful apply.
    #[allow(clippy::too_many_arguments)]
    pub async fn apply_directory(
        &self,
        root: &Path,
        source: &StackApplySource,
        environment: &[String],
        registry: Option<(&str, &str, Option<&str>)>,
        convert_compose_to_swarm: bool,
        cancellation: &CancellationToken,
        progress: Option<&citadel_stacks::StackProgress>,
    ) -> Result<StackRuntimeResult, StackError> {
        if cancellation.is_cancelled() {
            return Err(StackError::Cancelled);
        }
        let swarm = self.orchestration == StackOrchestrationMode::DockerSwarm;
        if swarm
            && (self.destroy_before_deploy
                || self.pre_deploy.is_some()
                || self.post_deploy.is_some()
                || !self.service_names.is_empty())
        {
            return Err(StackError::Validation("Swarm Stack deploy does not support service-scoped apply, destroy-before-deploy or pre/post commands.".into()));
        }
        if convert_compose_to_swarm && !swarm {
            return Err(StackError::Validation(
                "Compose conversion requires Swarm orchestration.".into(),
            ));
        }
        let files = source
            .env_file_paths
            .iter()
            .map(|path| resolve_source_path(root, path))
            .collect::<Result<Vec<_>, _>>()?;
        let working_directory = resolve_source_path(root, &source.working_directory)?;
        let host = source.host.as_ref();
        if host.is_some()
            && (swarm
                || convert_compose_to_swarm
                || !source.private_environment
                || !working_directory.starts_with(root))
        {
            return Err(StackError::Forbidden);
        }
        #[cfg(not(target_os = "linux"))]
        if host.is_some() {
            return Err(StackError::Forbidden);
        }
        #[cfg(target_os = "linux")]
        if let Some(selection) = host
            && host::compose::stage_working_directory(root, selection).await? != working_directory
        {
            return Err(StackError::Forbidden);
        }
        source_access::input_paths(&files, &working_directory, root).await?;
        if source.protected_dotenv
            && (!source.private_environment
                || self.pre_deploy.is_some()
                || self.post_deploy.is_some())
        {
            return Err(StackError::Forbidden);
        }
        let ordered = host.is_some() || (source.protected_dotenv && !swarm);
        let (mut contents, mut entries) = if ordered {
            (String::new(), vec![])
        } else {
            environment::repository_inputs(&files, swarm).await?
        };
        entries.extend_from_slice(environment);
        let (_, native) = environment::inputs(&entries)?;
        let bindings = environment::inputs(environment)?.0;
        if let Some(relative) = source
            .generated_env_path
            .as_deref()
            .filter(|v| !v.is_empty())
        {
            if !working_directory.starts_with(root)
                || relative
                    .split('/')
                    .any(|p| matches!(p, ".git" | ".citadel"))
            {
                return Err(StackError::Validation(
                    "Choose a generated environment path within the staged project.".into(),
                ));
            }
            let path = resolve_staged_path(&working_directory, relative)?;
            let parent = path
                .parent()
                .ok_or_else(citadel_stacks::environment::invalid)?;
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(runtime_io)?;
            if !tokio::fs::canonicalize(parent)
                .await
                .map_err(runtime_io)?
                .starts_with(tokio::fs::canonicalize(root).await.map_err(runtime_io)?)
            {
                return Err(citadel_stacks::environment::invalid());
            }
            let mut file = tokio::fs::File::create_new(&path).await.map_err(|_| {
                StackError::Validation(
                    "The generated environment path conflicts with a project file. Choose a different path.".into(),
                )
            })?;
            set_private_file(&path).await?;
            file.write_all(bindings.as_bytes())
                .await
                .map_err(runtime_io)?;
            file.flush().await.map_err(runtime_io)?;
        }
        contents.push_str(&bindings);
        let private = if source.protected_dotenv {
            tempfile::tempdir_in(root)
        } else {
            tempfile::tempdir()
        }
        .map_err(runtime_io)?;
        let mut process_env = docker_environment(self.client.endpoint(), &[])?;
        process_env.push(format!("HOME={}", private.path().display()));
        process_env.push(format!("DOCKER_CONFIG={}", private.path().display()));
        process_env.push("COMPOSE_DISABLE_ENV_FILE=1".into());
        if swarm {
            process_env.extend(native);
        }
        let hook_env = [entries.as_slice(), process_env.as_slice()].concat();
        let configured_entries = environment;
        let environment = process_env.as_slice();

        let visible_progress = progress;
        let progress = if source.private_environment {
            None
        } else {
            progress
        };
        let mut prepared = config_files::PreparedVolumes::default();
        let mut submitted = false;
        let mut rollout = rollout::Diagnostics::default();
        let outcome = async {
            let mut compose_paths = source
                .compose_paths
                .iter()
                .map(|path| resolve_source_path(root, path))
                .collect::<Result<Vec<_>, _>>()?;
            let mut labels_override = source
                .labels_override_path
                .as_deref()
                .map(|path| resolve_source_path(root, path))
                .transpose()?;
            let mut ownership = if let Some(path) = labels_override.as_ref() {
                source_access::input_paths(std::slice::from_ref(path), &working_directory, root)
                    .await?;
                let bytes = environment::read_source(path, 12 * 1024 * 1024).await?;
                Some(
                    serde_yaml_ng::from_slice::<serde_json::Value>(&bytes).map_err(|_| {
                        StackError::Validation("Invalid generated ownership labels.".into())
                    })?,
                )
            } else {
                None
            };
            let generated_env = private.path().join("environment.env");

            let prepare_login = || async {
                if let Some((host, auth, _)) = registry {
                    crate::cli_auth::stack_login(host, auth).await.map(Some)
                } else {
                    Ok(None)
                }
            };
            let mut messages = Vec::new();
            if let Some(command) = self.pre_deploy.as_ref() {
                let command_result = run_stack_commands(
                    command,
                    &working_directory,
                    &hook_env,
                    cancellation,
                    progress,
                )
                .await?;
                let status = command_result.status;
                append_messages_bounded(&mut messages, command_result.messages);
                if status != StackReleaseStatus::Healthy {
                    return Ok(StackRuntimeResult { status, messages });
                }
            }
            if self.pre_deploy.is_some() && host.is_none() {
                source_access::input_paths(&files, &working_directory, root).await?;
                let (updated, selected) = environment::repository_inputs(&files, swarm).await?;
                environment::inputs(&selected)?;
                contents = updated + &environment::inputs(configured_entries)?.0;
            }
            tokio::fs::write(&generated_env, contents)
                .await
                .map_err(runtime_io)?;
            let mut env_paths = if ordered { files.clone() } else { Vec::new() };
            env_paths.push(generated_env);
            let compose_args = |paths: &[PathBuf],
                                labels: Option<&Path>,
                                env: &[PathBuf],
                                project: &str,
                                tail: &[&str]| {
                let args = self::compose_args(paths, labels, env, project, tail);
                #[cfg(target_os = "linux")]
                if let Some(host) = host {
                    return host::compose::arguments(args, host, &working_directory);
                }
                args
            };
            let source_paths = compose_paths
                .iter()
                .chain(labels_override.iter())
                .cloned()
                .collect::<Vec<_>>();
            if host.is_none() {
                source_access::check(&source_paths, &working_directory, root).await?;
            }
            #[cfg(target_os = "linux")]
            if let Some(host) = host {
                let info = self.client.info().await.map_err(runtime_io)?;
                if info.os_type != "linux" || info.id.is_empty() || host.target.is_empty() {
                    return Err(StackError::Forbidden);
                }
                let project = host::Project::open(host, &info.id)?;
                source_access::check_project(&source_paths, &working_directory, root, true).await?;
                let args = compose_args(
                    &compose_paths,
                    None,
                    &env_paths,
                    &self.project_name,
                    &["config", "--format", "json"],
                );
                let (overlay, _) = host::compose::prepare(
                    &self.docker,
                    &project,
                    host,
                    args,
                    &working_directory,
                    root,
                    private.path(),
                    environment,
                    cancellation,
                    self.pull_images,
                    &[],
                )
                .await?;
                compose_paths.extend(overlay);
            }
            if !source.protected_dotenv {
                config_files::prepare(&mut prepared, self, source, root, cancellation).await?;
            }
            let compose_config = |labels: Option<&Path>| {
                let mut args = compose_args(
                    &compose_paths,
                    labels,
                    &env_paths,
                    &self.project_name,
                    &["config", "--format", "json"],
                );
                args.extend(self.service_names.iter().cloned());
                args
            };
            if let Some(labels) = ownership.as_mut()
                && labels.get("x-citadel-conditional-networks").is_some()
            {
                let staged;
                let args = if swarm && !convert_compose_to_swarm {
                    let mut files = Vec::new();
                    for path in &compose_paths {
                        files.push(environment::native_file(path).await?);
                    }
                    staged = files;
                    let mut args = vec!["stack".into(), "config".into()];
                    for file in &staged {
                        args.extend(["-c".into(), file.path().display().to_string()]);
                    }
                    args
                } else {
                    compose_config(None)
                };
                engine_access::resolve_network_labels(
                    &self.docker,
                    args,
                    &working_directory,
                    environment,
                    cancellation,
                    labels,
                )
                .await?;
                let path = private.path().join("ownership.yaml");
                tokio::fs::write(
                    &path,
                    serde_yaml_ng::to_string(labels).map_err(|_| {
                        StackError::Validation("Invalid generated ownership labels.".into())
                    })?,
                )
                .await
                .map_err(runtime_io)?;
                labels_override = Some(path);
            }
            if !swarm || convert_compose_to_swarm {
                let config = compose_config(labels_override.as_deref());
                let (findings, network_override) = engine_access::check_rendered(
                    self,
                    StackOrchestrationMode::DockerCompose,
                    ownership.as_ref(),
                    registry.map(|(host, _, ns)| (host, ns)),
                    config,
                    &working_directory,
                    source.private_environment.then_some(root),
                    environment,
                    cancellation,
                )
                .await?;
                if let Some(rejected) =
                    report_assessment(findings, &self.admission, &mut messages, progress).await
                {
                    return Ok(rejected);
                }
                if let Some(labels) = network_override {
                    let path = private.path().join("network-labels.json");
                    let mut file = tokio::fs::File::create_new(&path)
                        .await
                        .map_err(runtime_io)?;
                    file.write_all(&labels).await.map_err(runtime_io)?;
                    file.flush().await.map_err(runtime_io)?;
                    compose_paths.push(path);
                }
            }
            if self.orchestration == StackOrchestrationMode::DockerSwarm {
                let mut staged = Vec::new();
                for path in compose_paths.iter().chain(labels_override.iter()) {
                    staged.push(environment::native_file(path).await?);
                }
                let files = staged
                    .iter()
                    .flat_map(|file| ["-c".to_owned(), file.path().display().to_string()])
                    .collect::<Vec<_>>();
                let mut config = vec!["stack".to_owned(), "config".to_owned()];
                config.extend_from_slice(&files);

                let (findings, _) = engine_access::check_rendered(
                    self,
                    StackOrchestrationMode::DockerSwarm,
                    ownership.as_ref(),
                    registry.map(|(host, _, ns)| (host, ns)),
                    config,
                    &working_directory,
                    source.private_environment.then_some(root),
                    environment,
                    cancellation,
                )
                .await?;
                if let Some(rejected) =
                    report_assessment(findings, &self.admission, &mut messages, progress).await
                {
                    return Ok(rejected);
                }
                if source.protected_dotenv {
                    config_files::prepare(&mut prepared, self, source, root, cancellation).await?;
                }
                let docker_config = prepare_login().await?;
                let mut restore = compose_args(
                    &compose_paths,
                    labels_override.as_deref(),
                    &env_paths,
                    &self.project_name,
                    &["up", "-d", "--pull", "missing"],
                );
                prepend_docker_config(
                    &mut restore,
                    docker_config.as_ref().map(tempfile::TempDir::path),
                );
                if convert_compose_to_swarm {
                    let mut down = compose_args(
                        &compose_paths,
                        labels_override.as_deref(),
                        &env_paths,
                        &self.project_name,
                        &["down"],
                    );
                    prepend_docker_config(
                        &mut down,
                        docker_config.as_ref().map(tempfile::TempDir::path),
                    );
                    self.check_worker_evidence()?;
                    let stopped = run_process(
                        &self.docker,
                        &down,
                        &working_directory,
                        environment,
                        cancellation,
                        progress,
                    )
                    .await?;
                    let failed = stopped.status != StackReleaseStatus::Healthy;
                    append_messages_bounded(&mut messages, stopped.messages);
                    if failed {
                        self.check_worker_evidence()?;
                        let restored = run_process(
                            &self.docker,
                            &restore,
                            &working_directory,
                            environment,
                            cancellation,
                            progress,
                        )
                        .await?;
                        append_messages_bounded(&mut messages, restored.messages);
                        return Ok(StackRuntimeResult {
                            status: StackReleaseStatus::Failed,
                            messages,
                        });
                    }
                }
                self.check_worker_evidence()?;
                let mut args = vec![
                    "stack".to_owned(),
                    "deploy".to_owned(),
                    "--detach=false".to_owned(),
                    "--prune".to_owned(),
                    "--resolve-image".to_owned(),
                    if self.pull_images {
                        "always".into()
                    } else {
                        "changed".into()
                    },
                ];
                args.extend(files);
                if registry.is_some() {
                    args.push("--with-registry-auth".to_owned());
                }
                args.push(self.project_name.clone());
                prepend_docker_config(
                    &mut args,
                    docker_config.as_ref().map(tempfile::TempDir::path),
                );
                // Swarm can create some services before stack deploy fails.
                submitted = true;
                let result = rollout
                    .run(
                        process_command(&self.docker, &args, &working_directory, environment),
                        cancellation,
                        progress,
                        Some(std::time::Duration::from_secs(300)),
                    )
                    .await?;
                append_messages_bounded(&mut messages, result.messages);
                if result.status != StackReleaseStatus::Healthy && convert_compose_to_swarm {
                    if let Some(progress) = progress {
                        progress
                            .send(StackProgressItem::system(
                                "Swarm deployment failed. Restoring the Docker Compose project...",
                            ))
                            .await;
                    }
                    self.check_worker_evidence()?;
                    let restored = run_process(
                        &self.docker,
                        &restore,
                        &working_directory,
                        environment,
                        cancellation,
                        progress,
                    )
                    .await?;
                    append_messages_bounded(&mut messages, restored.messages);
                }
                Ok(StackRuntimeResult {
                    status: result.status,
                    messages,
                })
            } else {
                if source.protected_dotenv {
                    config_files::prepare(&mut prepared, self, source, root, cancellation).await?;
                }
                let docker_config = prepare_login().await?;
                if self.destroy_before_deploy && self.service_names.is_empty() {
                    // Remove the project containers while retaining networks whose
                    // ownership Compose cannot prove before a project-wide down.
                    let remove = compose_args(
                        &compose_paths,
                        labels_override.as_deref(),
                        &env_paths,
                        &self.project_name,
                        &["rm", "--stop", "--force"],
                    );
                    let mut remove = remove;
                    prepend_docker_config(
                        &mut remove,
                        docker_config.as_ref().map(tempfile::TempDir::path),
                    );
                    self.check_worker_evidence()?;
                    let remove_result = run_process(
                        &self.docker,
                        &remove,
                        &working_directory,
                        environment,
                        cancellation,
                        progress,
                    )
                    .await?;
                    let status = remove_result.status;
                    append_messages_bounded(&mut messages, remove_result.messages);
                    if status != StackReleaseStatus::Healthy {
                        return Ok(StackRuntimeResult { status, messages });
                    }
                }
                let mut up = compose_args(
                    &compose_paths,
                    labels_override.as_deref(),
                    &env_paths,
                    &self.project_name,
                    &["up", "-d"],
                );
                if host.is_none() {
                    up.extend([
                        "--pull".into(),
                        if self.pull_images {
                            "always".into()
                        } else {
                            "missing".into()
                        },
                    ]);
                }
                if self.service_names.is_empty() {
                    if host.is_none() {
                        up.push("--remove-orphans".into());
                    }
                } else {
                    up.push("--no-deps".into());
                    up.extend(self.service_names.iter().cloned());
                }
                prepend_docker_config(&mut up, docker_config.as_ref().map(tempfile::TempDir::path));
                self.check_worker_evidence()?;
                if cancellation.is_cancelled() {
                    return Err(StackError::Cancelled);
                }
                prepared.submitted();
                submitted = true;
                let mut result = rollout
                    .run(
                        process_command(&self.docker, &up, &working_directory, environment),
                        cancellation,
                        progress,
                        None,
                    )
                    .await?;
                append_messages_bounded(&mut messages, result.messages);
                drop(docker_config);
                if result.status == StackReleaseStatus::Healthy
                    && let Some(command) = self.post_deploy.as_ref()
                {
                    let command_result = run_stack_commands(
                        command,
                        &working_directory,
                        &hook_env,
                        cancellation,
                        progress,
                    )
                    .await?;
                    append_messages_bounded(&mut messages, command_result.messages);
                    result.status = command_result.status;
                }
                Ok(StackRuntimeResult {
                    status: result.status,
                    messages,
                })
            }
        }
        .await;
        prepared.discard(&self.client).await;
        if !source.private_environment {
            let mut result = outcome?;
            rollout.report(&mut result, visible_progress).await;
            return Ok(result);
        }
        // Compose diagnostics can quote arbitrary source text, including parts
        // of a multiline value. Only forward typed policy results, including
        // the empty PolicyFinding that records a completed clean assessment.
        match outcome {
            Ok(mut result) => {
                result.messages.retain(|m| match m.event_type {
                    StackApplyEventType::PolicyFinding => {
                        m.policy_rule.is_some() || (m.message.is_none() && m.service.is_none())
                    }
                    StackApplyEventType::CommandCompleted => m.policy_rule.is_some(),
                    _ => false,
                });
                for item in &mut result.messages {
                    item.message = item.policy_rule.as_ref()
                        .and_then(citadel_stacks::StackPolicyRule::remedy);
                    item.service = None;
                    if item.event_type == StackApplyEventType::PolicyFinding && let Some(progress) = visible_progress {
                        progress.send(item.clone()).await;
                    }
                }
                if !submitted && result.status != StackReleaseStatus::Healthy
                    && !result.messages.iter().any(|m| m.event_type == StackApplyEventType::CommandCompleted)
                {
                    return Err(StackError::Validation(
                        "Docker could not apply the Stack. Check the Compose document and attached environment files.".into(),
                    ));
                }
                rollout.report(&mut result, visible_progress).await;
                Ok(result)
            }
            Err(StackError::Cancelled) => Err(StackError::Cancelled),
            Err(_) if submitted => Err(StackError::Runtime(
                "Docker could not confirm the Stack Apply outcome.".into(),
            )),
            // Only fixed admission messages are safe. A rendered path may contain a secret.
            Err(StackError::Validation(reason)) if matches!(
                reason.as_str(),
                crate::client::DockerClient::HOME_BIND_DENIED | engine_access::BIND_ADMIN_REQUIRED
            ) => Err(StackError::Validation(reason)),
            Err(_) => Err(StackError::Validation(
                "Docker could not verify the Stack. Check Compose references, policy and attached files.".into(),
            )),
        }
    }
}
pub(crate) fn temporary_run_root(stack_id: Uuid) -> PathBuf {
    std::env::temp_dir().join(format!(
        "citadel-stack-run-{}-{}",
        stack_id.simple(),
        Uuid::now_v7().simple()
    ))
}

pub(crate) fn compose_args(
    compose: &[PathBuf],
    labels_override: Option<&Path>,
    env: &[PathBuf],
    project: &str,
    tail: &[&str],
) -> Vec<String> {
    let mut args = vec!["compose".to_owned(), "-p".to_owned(), project.to_owned()];
    for path in compose {
        args.extend(["-f".to_owned(), path.display().to_string()]);
    }
    if let Some(path) = labels_override {
        args.extend(["-f".to_owned(), path.display().to_string()]);
    }
    for path in env {
        args.extend(["--env-file".to_owned(), path.display().to_string()]);
    }
    args.extend(tail.iter().map(|value| (*value).to_owned()));
    args
}

pub(crate) fn prepend_docker_config(args: &mut Vec<String>, config: Option<&Path>) {
    if let Some(config) = config {
        args.splice(0..0, ["--config".to_owned(), config.display().to_string()]);
    }
}

pub(crate) async fn stage_source(root: &Path, source: &StackApplySource) -> Result<(), StackError> {
    for file in &source.files {
        let target = resolve_staged_path(root, &file.relative_path)?;
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(runtime_io)?;
        }
        tokio::fs::write(target, &file.content)
            .await
            .map_err(runtime_io)?;
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) async fn set_private_directory(path: &Path) -> Result<(), StackError> {
    use std::os::unix::fs::PermissionsExt as _;

    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .await
        .map_err(runtime_io)
}

#[cfg(not(unix))]
pub(crate) async fn set_private_directory(_path: &Path) -> Result<(), StackError> {
    Ok(())
}

#[cfg(unix)]
pub(crate) async fn set_private_file(path: &Path) -> Result<(), StackError> {
    use std::os::unix::fs::PermissionsExt as _;

    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .await
        .map_err(runtime_io)
}

#[cfg(not(unix))]
pub(crate) async fn set_private_file(_path: &Path) -> Result<(), StackError> {
    Ok(())
}

pub(crate) fn resolve_staged_path(root: &Path, relative: &str) -> Result<PathBuf, StackError> {
    use std::path::Component;

    let path = Path::new(relative);
    if relative.trim().is_empty()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(StackError::Validation(format!(
            "Stack source path '{relative}' must be relative and cannot escape its source root."
        )));
    }
    Ok(root.join(path))
}

fn docker_environment(
    endpoint: &DockerEndpoint,
    environment: &[String],
) -> Result<Vec<String>, StackError> {
    let mut environment = environment.to_vec();
    environment.retain(|entry| {
        !entry.starts_with("DOCKER_HOST=")
            && !entry.starts_with("DOCKER_CONTEXT=")
            && !entry.starts_with("DOCKER_TLS_VERIFY=")
            && !entry.starts_with("DOCKER_CERT_PATH=")
    });
    environment.push(format!(
        "DOCKER_HOST={}",
        endpoint.docker_host().map_err(runtime_io)?
    ));
    environment.push("DOCKER_CONTEXT=".into());
    environment.push("DOCKER_TLS_VERIFY=".into());
    environment.push("DOCKER_CERT_PATH=".into());
    Ok(environment)
}

pub async fn run_docker(
    endpoint: &DockerEndpoint,
    args: &[String],
    directory: &Path,
    environment: &[String],
    cancellation: &CancellationToken,
    progress: Option<&citadel_stacks::StackProgress>,
) -> Result<StackRuntimeResult, StackError> {
    run_process(
        "docker",
        args,
        directory,
        &docker_environment(endpoint, environment)?,
        cancellation,
        progress,
    )
    .await
}

pub(crate) async fn run_stack_commands(
    command: &StackCommand,
    root: &Path,
    environment: &[String],
    cancellation: &CancellationToken,
    progress: Option<&citadel_stacks::StackProgress>,
) -> Result<StackRuntimeResult, StackError> {
    let directory = resolve_staged_path(root, &command.path)?;
    if !tokio::fs::try_exists(&directory)
        .await
        .map_err(runtime_io)?
    {
        let item = StackProgressItem {
            stage: None,
            service: None,
            policy_rule: None,
            event_type: StackApplyEventType::StdErr,
            message: Some(format!("Command path '{}' does not exist.", command.path)),
            exit_code: None,
            stack_status: None,
            severity: None,
        };
        if let Some(progress) = progress {
            progress.send(item.clone()).await;
        }
        return Ok(StackRuntimeResult {
            status: StackReleaseStatus::Failed,
            messages: vec![item],
        });
    }

    let mut messages = Vec::new();
    for value in command
        .commands
        .iter()
        .filter(|value| !value.trim().is_empty())
    {
        let (program, arguments) = shell_invocation(value);
        let result = run_process(
            program,
            &arguments,
            &directory,
            environment,
            cancellation,
            progress,
        )
        .await?;
        append_messages_bounded(&mut messages, result.messages);
        if result.status != StackReleaseStatus::Healthy {
            return Ok(StackRuntimeResult {
                status: result.status,
                messages,
            });
        }
    }
    Ok(StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages,
    })
}

async fn report_assessment(
    assessment: protections::Assessment,
    admission: &citadel_platforms::security::WorkloadAdmission,
    messages: &mut Vec<StackProgressItem>,
    progress: Option<&citadel_stacks::StackProgress>,
) -> Option<StackRuntimeResult> {
    use citadel_platforms::security::PolicyMode;
    if admission.policy.mode == PolicyMode::Disabled {
        return None;
    }
    let findings = assessment.findings;
    if assessment.truncated {
        let notice = StackProgressItem::system(
            "This check exceeded the reporting limit. Up to 64 policy findings are shown.",
        );
        if let Some(progress) = progress {
            progress.send(notice.clone()).await;
        }
        messages.push(notice);
    }
    let denial = findings
        .first()
        .filter(|_| admission.policy.mode == PolicyMode::Enforced)
        .cloned();
    // An explicit successful check distinguishes a clean assessment from a hook
    // or transport failure before Compose produced a model.
    let items = if findings.is_empty() {
        vec![None]
    } else {
        findings.into_iter().map(Some).collect()
    };
    for finding in items {
        let message = finding
            .as_ref()
            .and_then(|(service, rule)| rule.message(service));
        let (service, policy_rule) = finding.unzip();
        let item = StackProgressItem {
            stage: None,
            service,
            policy_rule,
            event_type: StackApplyEventType::PolicyFinding,
            severity: message.as_ref().map(|_| "warning".to_string()),
            message,
            exit_code: None,
            stack_status: None,
        };
        if let Some(progress) = progress {
            progress.send(item.clone()).await;
        }
        messages.push(item);
    }
    if let Some((service, rule)) = denial
        && let Some(reason) = rule.message(&service)
    {
        let mut last = StackProgressItem::completed(StackReleaseStatus::Failed, reason);
        last.service = Some(service);
        last.policy_rule = Some(rule);
        if let Some(progress) = progress {
            progress.send(last.clone()).await;
        }
        messages.push(last);
        return Some(StackRuntimeResult {
            status: StackReleaseStatus::Failed,
            messages: std::mem::take(messages),
        });
    }
    None
}

pub(crate) fn append_messages_bounded(
    target: &mut Vec<StackProgressItem>,
    source: Vec<StackProgressItem>,
) {
    let mut remaining = MAX_STACK_MESSAGES_BYTES.saturating_sub(
        target
            .iter()
            .filter_map(|item| item.message.as_ref())
            .map(String::len)
            .sum::<usize>(),
    );
    for mut item in source {
        if let Some(message) = item.message.as_mut() {
            if remaining == 0 {
                continue;
            }
            if message.len() > remaining {
                message.truncate(message.floor_char_boundary(remaining));
            }
            remaining = remaining.saturating_sub(message.len());
        }
        target.push(item);
    }
}

pub(crate) fn shell_invocation(command: &str) -> (&'static str, Vec<String>) {
    if cfg!(windows) {
        (
            "cmd.exe",
            vec![
                "/D".to_owned(),
                "/S".to_owned(),
                "/C".to_owned(),
                command.to_owned(),
            ],
        )
    } else {
        ("/bin/sh", vec!["-c".to_owned(), command.to_owned()])
    }
}

pub(crate) async fn run_process(
    program: &str,
    args: &[String],
    directory: &Path,
    environment: &[String],
    cancellation: &CancellationToken,
    progress: Option<&citadel_stacks::StackProgress>,
) -> Result<StackRuntimeResult, StackError> {
    let command = process_command(program, args, directory, environment);
    collect_process(command, cancellation, progress, &mut Default::default()).await
}

fn process_command(
    program: &str,
    args: &[String],
    directory: &Path,
    environment: &[String],
) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .envs(citadel_processes::tool_environment())
        .env("HOME", directory)
        .env("DOCKER_CONFIG", directory.join(".citadel/docker"))
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for entry in environment {
        if let Some((name, value)) = entry.split_once('=') {
            command.env(name, value);
        }
    }
    command
}

async fn collect_process(
    mut command: Command,
    cancellation: &CancellationToken,
    progress: Option<&citadel_stacks::StackProgress>,
    diagnostics: &mut rollout::Diagnostics,
) -> Result<StackRuntimeResult, StackError> {
    if cancellation.is_cancelled() {
        return Err(StackError::Cancelled);
    }
    let mut child = citadel_processes::OwnedChild::spawn(&mut command).map_err(runtime_io)?;
    let stdout = child
        .take_stdout()
        .ok_or_else(|| StackError::Runtime("Process stdout was not captured.".into()))?;
    let stderr = child
        .take_stderr()
        .ok_or_else(|| StackError::Runtime("Process stderr was not captured.".into()))?;
    // Poll both pipes and process completion together. Dropping this future also
    // drops the readers and kills the child; there are no detached reader tasks.
    let result = tokio::select! {
        biased;
        () = cancellation.cancelled() => Err(StackError::Cancelled),
        result = async {
            let (stdout, stderr) = tokio::try_join!(
                read_process_output(stdout, StackApplyEventType::StdOut, progress, &mut diagnostics.stdout),
                read_process_output(stderr, StackApplyEventType::StdErr, progress, &mut diagnostics.stderr),
            )?;
            // Keep the leader unreaped while descendants can hold inherited pipes.
            let status = child.wait().await.map_err(runtime_io)?;
            Ok((stdout, stderr, status))
        } => result,
    };
    let (stdout, stderr, status) = match result {
        Ok(output) => output,
        Err(error) => {
            // Cooperative cancellation and pipe failures must reap the direct
            // child before returning, without waiting for Tokio's orphan queue.
            child.terminate().await.map_err(runtime_io)?;
            return Err(error);
        }
    };
    let mut messages = stdout;
    append_messages_bounded(&mut messages, stderr);
    let completed = StackProgressItem {
        stage: None,
        service: None,
        policy_rule: None,
        event_type: StackApplyEventType::CommandCompleted,
        message: None,
        exit_code: status.code(),
        stack_status: None,
        severity: None,
    };
    if let Some(progress) = progress {
        progress.send(completed.clone()).await;
    }
    messages.push(completed);
    Ok(StackRuntimeResult {
        status: if status.success() {
            StackReleaseStatus::Healthy
        } else {
            StackReleaseStatus::Failed
        },
        messages,
    })
}

pub(crate) async fn read_process_output(
    mut reader: impl tokio::io::AsyncRead + Unpin,
    event_type: StackApplyEventType,
    progress: Option<&citadel_stacks::StackProgress>,
    diagnostic: &mut Option<&'static str>,
) -> Result<Vec<StackProgressItem>, StackError> {
    let mut messages = Vec::new();
    let mut retained = 0usize;
    let mut pending = Vec::new();
    let mut oversized = false;
    let mut chunk = [0u8; 8192];
    loop {
        let count = reader.read(&mut chunk).await.map_err(runtime_io)?;
        for &byte in &chunk[..count] {
            if matches!(byte, b'\n' | b'\r') {
                if !oversized {
                    emit_process_line(
                        &pending,
                        event_type,
                        progress,
                        &mut messages,
                        &mut retained,
                        diagnostic,
                    )
                    .await;
                }
                pending.clear();
                oversized = false;
            } else if pending.len() < MAX_PROCESS_OUTPUT_BYTES && !oversized {
                pending.push(byte);
            } else {
                // Discard an oversized line as a whole, never expose a partial
                // secret or let an unterminated output line grow without bound.
                pending.clear();
                oversized = true;
            }
        }
        if count == 0 {
            if !oversized {
                emit_process_line(
                    &pending,
                    event_type,
                    progress,
                    &mut messages,
                    &mut retained,
                    diagnostic,
                )
                .await;
            }
            break;
        }
    }
    Ok(messages)
}

pub(crate) async fn emit_process_line(
    bytes: &[u8],
    event_type: StackApplyEventType,
    progress: Option<&citadel_stacks::StackProgress>,
    messages: &mut Vec<StackProgressItem>,
    retained: &mut usize,
    diagnostic: &mut Option<&'static str>,
) {
    let line = String::from_utf8_lossy(bytes);
    if line.trim().is_empty() {
        return;
    }
    if let Some(reason) = crate::diagnostics::workload_failure(&line) {
        *diagnostic = Some(reason);
    }
    let item = StackProgressItem {
        stage: None,
        service: None,
        policy_rule: None,
        event_type,
        message: Some(line.into_owned()),
        exit_code: None,
        stack_status: None,
        severity: None,
    };
    if let Some(progress) = progress {
        progress.send(item.clone()).await;
    }
    let cost = bytes.len() + 64;
    if retained.saturating_add(cost) <= MAX_PROCESS_OUTPUT_BYTES {
        *retained += cost;
        messages.push(item);
    }
}

pub(crate) fn runtime_io(error: impl std::fmt::Display) -> StackError {
    StackError::Runtime(error.to_string())
}

fn resolve_source_path(root: &Path, path: &str) -> Result<PathBuf, StackError> {
    if Path::new(path).is_absolute() {
        Ok(PathBuf::from(path))
    } else {
        resolve_staged_path(root, path)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod process_tests;

#[cfg(test)]
mod tests;
