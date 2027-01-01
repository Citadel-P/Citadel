use std::collections::HashMap;

use std::ffi::OsString;

use std::path::{Path, PathBuf};

use std::sync::Arc;

use std::time::Duration;

use base64::Engine;

use base64::engine::general_purpose::STANDARD;

use citadel_builds::{
    BuildClaim, BuildExecutionResult, BuildExecutor, BuildLog, BuildRegistryCredentialResolver,
    BuildRegistryCredentials, BuildSecretResolver,
};

use citadel_execution::{OutputLimitPolicy, ProcessError, ProcessLimits, ProcessRequest};

use citadel_processes::run;

use futures_util::future::BoxFuture;

use sqlx::PgPool;

use tokio_util::sync::CancellationToken;

use crate::connectors::agent::client::AgentBuildCommand;
use crate::connectors::agent::client::AgentClient;

use crate::connectors::agent::execution::AgentExecutionClient;

use crate::connectors::edge::EdgeRegistry;
use crate::connectors::edge::EdgeTarget;

use crate::persistence::postgres::platforms::local_target::LocalDockerTargetGuard;

use citadel_docker::builds::output;
use citadel_docker::builds::runtime::{
    BuildRuntimeError as BuildFailure, DockerBuildOptions, DockerBuildSession, DockerBuildSource,
    limits, logs, normalize_registry_host, redact, redact_values,
};

pub struct LocalDockerBuildExecutor {
    local_authority: uuid::Uuid,
    admission: Arc<dyn citadel_builds::BuildAdmissionStore>,
    local_budget: citadel_runtime::IoBudget,
    endpoint: citadel_docker::client::DockerEndpoint,
    git: Arc<citadel_git::GitRepositoryExecutionService>,
    docker: OsString,
    secrets: Arc<dyn BuildSecretResolver>,
    registries: Arc<dyn BuildRegistryCredentialResolver>,
    maximum_log_bytes: usize,
    targets: LocalDockerTargetGuard,
}

pub struct PlatformBuildExecutor {
    pool: PgPool,
    local: Arc<dyn BuildExecutor>,
    agent: Option<AgentDockerBuildExecutor>,
    platforms: Arc<dyn crate::connectors::routing::platforms::runtime::PlatformAgentResolver>,
    pools: Arc<crate::connectors::routing::build_pools::BuildPoolRuntimeRegistry>,
    edge: Option<AgentDockerBuildExecutor>,
    git: Option<Arc<citadel_git::GitRepositoryExecutionService>>,
}

impl PlatformBuildExecutor {
    #[must_use]
    pub fn new(
        pool: PgPool,
        local: Arc<dyn BuildExecutor>,
        agent: Option<AgentDockerBuildExecutor>,
        platforms: Arc<dyn crate::connectors::routing::platforms::runtime::PlatformAgentResolver>,
        pools: Arc<crate::connectors::routing::build_pools::BuildPoolRuntimeRegistry>,
    ) -> Self {
        Self {
            pool,
            local,
            agent,
            platforms,
            pools,
            edge: None,
            git: None,
        }
    }

    #[must_use]
    pub fn with_edge(mut self, mut edge: AgentDockerBuildExecutor) -> Self {
        edge.git = self.git.clone();
        self.edge = Some(edge);
        self
    }

    pub fn with_git_source(mut self, git: Arc<citadel_git::GitRepositoryExecutionService>) -> Self {
        if let Some(agent) = &mut self.agent {
            agent.git = Some(git.clone());
        }
        if let Some(edge) = &mut self.edge {
            edge.git = Some(git.clone());
        }
        self.git = Some(git);
        self
    }
}

impl BuildExecutor for PlatformBuildExecutor {
    fn execute<'a>(
        &'a self,
        claim: &'a BuildClaim,
        logs: &'a dyn citadel_builds::BuildLogSink,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, BuildExecutionResult> {
        self.execute_with_preparation(claim, logs, cancellation, None)
    }

    fn execute_with_preparation<'a>(
        &'a self,
        claim: &'a BuildClaim,
        logs: &'a dyn citadel_builds::BuildLogSink,
        cancellation: &'a CancellationToken,
        preparation: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> BoxFuture<'a, BuildExecutionResult> {
        Box::pin(async move {
            if claim.project.builder_kind == "BuildAgentPool" {
                let Some(id) = claim.project.build_agent_pool_id else {
                    return failed(BuildFailure::Validation(
                        "Build has no selected Agent Pool.".into(),
                    ));
                };
                let spec = crate::persistence::postgres::builds::execution_target::pool_spec(
                    &self.pool, id,
                )
                .await;
                let target = match spec {
                    Ok(Some(spec)) => match citadel_builds::pool_target(&spec) {
                        Ok(target) => target,
                        Err(error) => return failed(BuildFailure::Validation(error.to_string())),
                    },
                    Err(error) => return failed(BuildFailure::Io(error.to_string())),
                    Ok(None) => {
                        return failed(BuildFailure::Validation(
                            "The selected Build Agent Pool is unavailable.".into(),
                        ));
                    }
                };
                return match target {
                    citadel_builds::BuildPoolTarget::Edge => match &self.edge {
                        Some(edge) => {
                            edge.execute_with_preparation(claim, logs, cancellation, preparation)
                                .await
                        }
                        None => failed(BuildFailure::Validation(
                            "Edge Build transport is unavailable.".into(),
                        )),
                    },
                    citadel_builds::BuildPoolTarget::Inbound(endpoint) => match &self.agent {
                        Some(agent) => match self
                            .pools
                            .resolve(id, &endpoint, cancellation)
                            .await
                            .map(|client| agent.with_client(client))
                        {
                            Ok(agent) => {
                                agent
                                    .execute_with_preparation(
                                        claim,
                                        logs,
                                        cancellation,
                                        preparation,
                                    )
                                    .await
                            }
                            Err(_) => {
                                waiting(claim, "Waiting for an authenticated Agent connection.")
                            }
                        },
                        None => failed(BuildFailure::Validation(
                            "Signed Agent transport is not configured.".into(),
                        )),
                    },
                };
            }
            let Some(platform_id) = claim.project.platform_id else {
                return failed(BuildFailure::Validation(
                    "Platform Build has no selected Platform.".to_owned(),
                ));
            };
            let target = crate::persistence::postgres::platforms::connection::execution_target(
                &self.pool,
                platform_id,
            )
            .await;
            let (connector, address, status) = match target {
                Ok(Some(target)) => target,
                Ok(None) => {
                    return failed(BuildFailure::Validation(
                        "Build Platform was not found.".to_owned(),
                    ));
                }
                Err(error) => return failed(BuildFailure::Io(error.to_string())),
            };
            if status != "Online" {
                return waiting(claim, "Waiting for the Build Platform to be online.");
            }
            match connector.as_str() {
                "Local" => {
                    self.local
                        .execute_with_preparation(claim, logs, cancellation, preparation)
                        .await
                }
                "Agent" => match &self.agent {
                    Some(agent) => {
                        match tokio::select! {
                            biased;
                            () = cancellation.cancelled() => return waiting(claim, "Build selection cancelled."),
                            result = self.platforms.resolve_agent(platform_id, &address) => result.map(|client| agent.with_client(client)),
                        } {
                            Ok(agent) => {
                                agent
                                    .execute_with_preparation(
                                        claim,
                                        logs,
                                        cancellation,
                                        preparation,
                                    )
                                    .await
                            }
                            Err(_) => {
                                waiting(claim, "Waiting for an authenticated Agent connection.")
                            }
                        }
                    }
                    _ => failed(BuildFailure::Validation(
                        "The configured Agent Build transport is unavailable.".to_owned(),
                    )),
                },
                "EdgeAgent" => match &self.edge {
                    Some(edge) => {
                        edge.execute_with_preparation(claim, logs, cancellation, preparation)
                            .await
                    }
                    None => failed(BuildFailure::Validation(
                        "Edge Agent Build transport is unavailable.".into(),
                    )),
                },
                _ => failed(BuildFailure::Validation(
                    "Build Platform connector is unsupported.".to_owned(),
                )),
            }
        })
    }
}

pub struct AgentDockerBuildExecutor {
    git_cache_root: PathBuf,
    git: Option<Arc<citadel_git::GitRepositoryExecutionService>>,
    client: BuildTransport,
    secrets: Arc<dyn BuildSecretResolver>,
    registries: Arc<dyn BuildRegistryCredentialResolver>,
    maximum_log_bytes: usize,
    admission: Arc<dyn citadel_builds::BuildAdmissionStore>,
}

enum BuildTransport {
    Direct(Arc<AgentClient>),
    Edge(EdgeRegistry),
}

impl AgentDockerBuildExecutor {
    fn with_client(&self, client: Arc<AgentClient>) -> Self {
        Self {
            git_cache_root: self.git_cache_root.clone(),
            git: self.git.clone(),
            client: BuildTransport::Direct(client),
            secrets: self.secrets.clone(),
            registries: self.registries.clone(),
            maximum_log_bytes: self.maximum_log_bytes,
            admission: self.admission.clone(),
        }
    }
    #[must_use]
    pub fn new(
        git_cache_root: PathBuf,
        client: AgentClient,
        secrets: Arc<dyn BuildSecretResolver>,
        registries: Arc<dyn BuildRegistryCredentialResolver>,
        maximum_log_bytes: usize,
        admission: Arc<dyn citadel_builds::BuildAdmissionStore>,
    ) -> Self {
        Self {
            git_cache_root,
            git: None,
            client: BuildTransport::Direct(Arc::new(client)),
            secrets,
            registries,
            maximum_log_bytes: maximum_log_bytes.max(1024),
            admission,
        }
    }

    pub fn new_edge(
        git_cache_root: PathBuf,
        registry: EdgeRegistry,
        secrets: Arc<dyn BuildSecretResolver>,
        registries: Arc<dyn BuildRegistryCredentialResolver>,
        maximum_log_bytes: usize,
        admission: Arc<dyn citadel_builds::BuildAdmissionStore>,
    ) -> Self {
        Self {
            git_cache_root,
            git: None,
            client: BuildTransport::Edge(registry),
            secrets,
            registries,
            maximum_log_bytes: maximum_log_bytes.max(1024),
            admission,
        }
    }
    async fn execute_inner(
        &self,
        claim: &BuildClaim,
        progress: &dyn citadel_builds::BuildLogSink,
        cancellation: &CancellationToken,
        preparation: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> Result<BuildExecutionResult, BuildFailure> {
        let client = match &self.client {
            BuildTransport::Direct(client) => AgentExecutionClient::Direct(client.clone()),
            BuildTransport::Edge(registry) => {
                let target = match claim.project.builder_kind.as_str() {
                    "Platform" => claim.project.platform_id.map(EdgeTarget::platform),
                    "BuildAgentPool" => claim
                        .project
                        .build_agent_pool_id
                        .map(EdgeTarget::build_pool),
                    _ => None,
                }
                .ok_or_else(|| {
                    BuildFailure::Validation("Build execution target is invalid.".into())
                })?;
                match registry.get(&target) {
                    Ok(session) => AgentExecutionClient::Edge(session),
                    Err(_) => return Ok(waiting(claim, "Waiting for the Edge Agent to connect.")),
                }
            }
        };
        let capacity = match client.check_build_host(cancellation).await {
            Ok(capacity) => capacity,
            Err(_) if !cancellation.is_cancelled() => {
                return Ok(waiting(claim, "Waiting for the executor to be reachable."));
            }
            Err(_) => return Err(BuildFailure::Process(ProcessError::Cancelled)),
        };
        if !capacity.available {
            return Ok(waiting(claim, "Waiting for executor Docker availability."));
        }
        let executor = citadel_builds::BuildExecutorCapacity {
            daemon_id: capacity.docker_daemon_id,
            authority_id: uuid::Uuid::parse_str(&capacity.admission_authority_id).map_err(
                |_| BuildFailure::Validation("Executor admission identity is invalid.".into()),
            )?,
            build_slots: capacity.build_capacity,
            heavy_slots: capacity.heavy_capacity,
            admission_generation: capacity.admission_generation,
        };
        let reserved = self
            .admission
            .reserve_preparation(claim, &executor)
            .await
            .map_err(|error| BuildFailure::Io(error.to_string()))?;
        if reserved != citadel_builds::BuildAdmission::Reserved {
            return Ok(waiting(
                claim,
                if reserved == citadel_builds::BuildAdmission::CleanupPending {
                    "Waiting for executor cleanup verification."
                } else {
                    "Waiting for executor build capacity."
                },
            ));
        }
        let preparation_timer =
            citadel_runtime::runtime_metrics::RuntimeWork::BuildPreparation.start();
        let prepared = match &self.git {
            Some(git) => synchronize_input(git, claim, progress, cancellation).await?,
            None => claim.clone(),
        };
        let claim = &prepared;
        let repository = tokio::fs::canonicalize(
            self.git_cache_root
                .join(claim.run.git_repository_id.to_string()),
        )
        .await
        .map_err(|error| BuildFailure::Io(format!("Git cache is unavailable: {error}")))?;
        let commit = resolve_build_commit(
            &repository,
            &claim.run.branch,
            claim.run.resolved_commit_sha.as_deref(),
            self.maximum_log_bytes,
            cancellation,
        )
        .await?;
        let references = image_references(claim, &commit)?;
        let context_archive =
            archive_build_context(&repository, &commit, &claim.run.context_path, cancellation)
                .await?;
        let dockerfile_path =
            dockerfile_in_context(&claim.run.context_path, &claim.run.dockerfile_path)?;
        let credentials = match claim.run.registry_id {
            Some(_) => self
                .registries
                .resolve(claim.run.id)
                .await
                .map_err(|error| BuildFailure::Validation(error.to_string()))?,
            None => None,
        };
        let registry_auth = credentials
            .as_ref()
            .map(|credentials| encode_registry_auth(credentials, &claim.run.registry_host))
            .transpose()?;
        let mut secrets = Vec::with_capacity(claim.project.build_secrets.len());
        let mut secret_values = Vec::with_capacity(claim.project.build_secrets.len());
        let ids = claim
            .project
            .build_secrets
            .iter()
            .map(|s| s.secret_id)
            .collect::<Vec<_>>();
        let values = self
            .secrets
            .resolve_many(&ids, claim.project.id)
            .await
            .map_err(|error| BuildFailure::Validation(error.to_string()))?;
        for (secret, value) in claim.project.build_secrets.iter().zip(values) {
            secrets.push((secret.id.clone(), value.to_string()));
            secret_values.push(value);
        }
        let build_args = claim
            .project
            .build_args
            .iter()
            .filter_map(|argument| {
                argument
                    .value
                    .as_ref()
                    .map(|value| (argument.name.clone(), value.clone()))
            })
            .collect::<HashMap<_, _>>();
        let registry_host = claim
            .run
            .registry_id
            .map(|_| normalize_registry_host(&claim.run.registry_host).map(str::to_owned))
            .transpose()?;
        // Commit the dispatch boundary before handing the request to transport.
        // Any subsequent ambiguity retains capacity until cleanup is proven.
        self.admission
            .dispatch_executor(claim, &commit)
            .await
            .map_err(|error| BuildFailure::Io(error.to_string()))?;
        let sensitive = secret_values
            .iter()
            .map(|value| value.as_str())
            .chain(credentials.as_ref().map(|value| value.password.as_str()))
            .chain(registry_auth.as_deref())
            .collect::<Vec<_>>();
        drop(preparation_timer);
        let execution_cancellation = cancellation.child_token();
        let (sender, receiver) = tokio::sync::mpsc::channel(8);
        let execution = async {
            client
                .build_image(
                    AgentBuildCommand {
                        preparation,
                        admission_authority_id: capacity.admission_authority_id.clone(),
                        admission_generation: capacity.admission_generation,
                        run_id: claim.run.id,
                        attempt_id: claim.attempt_id,
                        push_to_registry: claim.run.registry_id.is_some(),
                        context_archive,
                        dockerfile_path,
                        tags: references.clone(),
                        build_args,
                        target: claim.run.target.clone(),
                        registry_auth: registry_auth.clone(),
                        registry_host,
                        timeout_seconds: claim.run.timeout_seconds,
                        maximum_log_bytes: self.maximum_log_bytes,
                        secrets,
                        output: Some(sender),
                    },
                    &execution_cancellation,
                )
                .await
                .map_err(|error| {
                    if cancellation.is_cancelled() {
                        BuildFailure::Process(ProcessError::Cancelled)
                    } else {
                        BuildFailure::Command(redact_values(&error.to_string(), &sensitive))
                    }
                })
        };
        let output = output::capture(
            execution,
            receiver,
            progress,
            &sensitive,
            &execution_cancellation,
        )
        .await;
        if output.is_err() {
            // The execution future has ended. Independently bounded cleanup may
            // still run after cancellation, but never forces release or replay.
            let cleanup = async {
                let response = client
                    .reconcile_build(
                        citadel_contracts::citadel::images::v1::ReconcileBuildRequest {
                            run_id: claim.run.id.to_string(),
                            attempt_id: claim.attempt_id.to_string(),
                            docker_daemon_id: executor.daemon_id.clone(),
                            admission_authority_id: capacity.admission_authority_id.clone(),
                            admission_generation: capacity.admission_generation,
                        },
                        &CancellationToken::new(),
                    )
                    .await
                    .ok()?;
                if response.state == citadel_contracts::citadel::images::v1::BuildCleanupState::BuildCleanupConfirmed as i32 {
                    self.admission.record_executor_cleanup(claim, &executor).await.ok()?;
                }
                Some(())
            };
            // Failure/lost acknowledgment leaves the original reservation held.
            let _ = tokio::time::timeout(Duration::from_secs(5), cleanup).await;
        }
        let output = output?;
        if output.not_started {
            return Ok(BuildExecutionResult {
                status: citadel_builds::BuildRunStatus::Queued,
                exit_code: None,
                image_digest: None,
                resolved_commit_sha: Some(commit),
                image_references: references,
                error_code: Some("build.capacity_wait".into()),
                error_message: Some("Waiting for executor build capacity.".into()),
                logs: vec![],
            });
        }
        Ok(BuildExecutionResult {
            status: citadel_builds::BuildRunStatus::Succeeded,
            exit_code: Some(0),
            image_digest: output.digest,
            resolved_commit_sha: Some(commit),
            image_references: references,
            error_code: None,
            error_message: None,
            logs: vec![],
        })
    }
}

impl BuildExecutor for AgentDockerBuildExecutor {
    fn execute<'a>(
        &'a self,
        claim: &'a BuildClaim,
        logs: &'a dyn citadel_builds::BuildLogSink,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, BuildExecutionResult> {
        self.execute_with_preparation(claim, logs, cancellation, None)
    }

    fn execute_with_preparation<'a>(
        &'a self,
        claim: &'a BuildClaim,
        logs: &'a dyn citadel_builds::BuildLogSink,
        cancellation: &'a CancellationToken,
        preparation: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> BoxFuture<'a, BuildExecutionResult> {
        Box::pin(async move {
            self.execute_inner(claim, logs, cancellation, preparation)
                .await
                .unwrap_or_else(failed)
        })
    }
}

impl LocalDockerBuildExecutor {
    pub fn new(
        git: Arc<citadel_git::GitRepositoryExecutionService>,
        endpoint: citadel_docker::client::DockerEndpoint,
        docker: impl Into<OsString>,
        secrets: Arc<dyn BuildSecretResolver>,
        registries: Arc<dyn BuildRegistryCredentialResolver>,
        maximum_log_bytes: usize,
        pool: PgPool,
    ) -> Self {
        Self {
            local_authority: uuid::Uuid::now_v7(),
            admission: Arc::new(
                crate::persistence::postgres::builds::PostgresBuildRepository::new(pool.clone()),
            ),
            local_budget: citadel_runtime::IoBudget::new(
                2.try_into().expect("positive capacity"),
                citadel_runtime::runtime_metrics::RuntimeWork::LocalHeavyWork,
            ),
            git,
            endpoint,
            docker: docker.into(),
            secrets,
            registries,
            maximum_log_bytes: maximum_log_bytes.max(1024),
            targets: LocalDockerTargetGuard::new(pool),
        }
    }

    pub fn with_local_authority(mut self, authority: uuid::Uuid) -> Self {
        self.local_authority = authority;
        self
    }
    pub fn with_local_budget(mut self, budget: citadel_runtime::IoBudget) -> Self {
        self.local_budget = budget;
        self
    }

    async fn execute_inner(
        &self,
        claim: &BuildClaim,
        progress: &dyn citadel_builds::BuildLogSink,
        cancellation: &CancellationToken,
        preparation: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> Result<BuildExecutionResult, BuildFailure> {
        let Some(_local) = self.local_budget.try_enter() else {
            return Ok(waiting(claim, "Waiting for Core execution capacity."));
        };
        if claim.project.builder_kind != "Platform" {
            return Err(BuildFailure::Validation(
                "External Build Agent Pool execution is not configured for this worker.".to_owned(),
            ));
        }
        let platform_id = claim.project.platform_id.ok_or_else(|| {
            BuildFailure::Validation("Platform Build has no selected Platform.".to_owned())
        })?;
        self.targets
            .require_local(platform_id)
            .await
            .map_err(BuildFailure::Validation)?;
        let docker = citadel_docker::client::DockerClient::with_endpoint(
            self.endpoint.clone(),
            Duration::from_secs(10),
            "/",
        )
        .map_err(|error| BuildFailure::Io(error.to_string()))?;
        let info = match docker.info().await {
            Ok(info) => info,
            Err(_) => return Ok(waiting(claim, "Waiting for local Docker availability.")),
        };
        let executor = citadel_builds::BuildExecutorCapacity {
            daemon_id: info.id,
            authority_id: self.local_authority,
            build_slots: 2,
            heavy_slots: 2,
            admission_generation: 1,
        };
        if self
            .admission
            .reserve_preparation(claim, &executor)
            .await
            .map_err(|error| BuildFailure::Io(error.to_string()))?
            != citadel_builds::BuildAdmission::Reserved
        {
            return Ok(waiting(
                claim,
                "Waiting for local Docker capacity or cleanup verification.",
            ));
        }
        let prepared = synchronize_input(&self.git, claim, progress, cancellation).await?;
        let claim = &prepared;
        let repository = self.git.cache_path(claim.run.git_repository_id);
        let repository = tokio::fs::canonicalize(&repository)
            .await
            .map_err(|error| BuildFailure::Io(format!("Git cache is unavailable: {error}")))?;
        let revision = build_revision(&claim.run.branch, claim.run.resolved_commit_sha.as_deref())?;
        let commit_output = run(
            ProcessRequest::new("git")
                .args([
                    OsString::from("-c"),
                    OsString::from("maintenance.autoDetach=false"),
                    OsString::from("-c"),
                    OsString::from("gc.autoDetach=false"),
                    OsString::from("-C"),
                    repository.as_os_str().to_owned(),
                    OsString::from("rev-parse"),
                    OsString::from("--verify"),
                    OsString::from("--end-of-options"),
                    OsString::from(revision),
                ])
                .limits(limits(Duration::from_secs(30), self.maximum_log_bytes)),
            cancellation,
        )
        .await
        .map_err(BuildFailure::Process)?;
        if !commit_output.succeeded() {
            return Err(BuildFailure::Command(logs(
                &commit_output.stdout,
                &commit_output.stderr,
            )));
        }
        let commit = String::from_utf8_lossy(&commit_output.stdout)
            .trim()
            .to_ascii_lowercase();
        if commit.len() != 40 && commit.len() != 64 {
            return Err(BuildFailure::Command(
                "Git returned an invalid commit identifier.".to_owned(),
            ));
        }
        let workspace = self
            .materialize_workspace(
                &repository,
                claim.run.git_repository_id,
                claim.git_association_version,
                claim.run.id,
                &commit,
                cancellation,
            )
            .await?;
        drop(preparation); // Git workspace is materialized; local execution has its own budget.
        let mut dispatched = false;
        let outcome = async {
            let credentials = match claim.run.registry_id {
                Some(_) => self
                    .registries
                    .resolve(claim.run.id)
                    .await
                    .map_err(|error| BuildFailure::Validation(error.to_string()))?,
                None => None,
            };
            let context = safe_child(&workspace, &claim.run.context_path).await?;
            let dockerfile = safe_child(&workspace, &claim.run.dockerfile_path).await?;
            let references = image_references(claim, &commit)?;
            let mut secrets = Vec::new();
            let ids = claim
                .project
                .build_secrets
                .iter()
                .map(|s| s.secret_id)
                .collect::<Vec<_>>();
            let values = self
                .secrets
                .resolve_many(&ids, claim.project.id)
                .await
                .map_err(|error| BuildFailure::Validation(error.to_string()))?;
            for (secret, value) in claim.project.build_secrets.iter().zip(values) {
                secrets.push((secret.id.clone(), value));
            }
            self.admission
                .dispatch_executor(claim, &commit)
                .await
                .map_err(|error| BuildFailure::Io(error.to_string()))?;
            dispatched = true;
            let mut session = DockerBuildSession::open(
                self.docker.clone(),
                self.endpoint.clone(),
                credentials
                    .as_ref()
                    .map(|credentials| (claim.run.registry_host.as_str(), credentials)),
                Duration::from_secs(claim.run.timeout_seconds as u64),
                self.maximum_log_bytes,
                cancellation,
            )
            .await?;
            let execution = async {
                session
                    .build(
                        DockerBuildOptions {
                            source: DockerBuildSource::Directory {
                                context: &context,
                                dockerfile: &dockerfile,
                            },
                            tags: &references,
                            build_args: &claim.project.build_args,
                            target: claim.run.target.as_deref(),
                            secrets: &secrets,
                        },
                        progress,
                        cancellation,
                    )
                    .await?;
                let mut digest = None;
                if claim.run.registry_id.is_some() {
                    for reference in &references {
                        digest = digest.or(session.push(reference, progress, cancellation).await?);
                    }
                }
                Ok(BuildExecutionResult {
                    status: citadel_builds::BuildRunStatus::Succeeded,
                    exit_code: Some(0),
                    image_digest: digest,
                    resolved_commit_sha: Some(commit.clone()),
                    image_references: references,
                    error_code: None,
                    error_message: None,
                    logs: vec![],
                })
            }
            .await;
            session.cleanup()?;
            execution
        }
        .await
        .map_err(|error: BuildFailure| {
            if dispatched {
                error
            } else {
                error.not_started()
            }
        });
        match tokio::fs::remove_dir_all(&workspace).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(BuildFailure::Cleanup),
        }
        if outcome.is_ok()
            || outcome
                .as_ref()
                .is_err_and(BuildFailure::execution_finished)
        {
            self.admission
                .record_executor_cleanup(claim, &executor)
                .await
                .map_err(|error| BuildFailure::Io(error.to_string()))?;
        }
        outcome
    }

    async fn materialize_workspace(
        &self,
        repository: &Path,
        repository_id: uuid::Uuid,
        git_association_version: i64,
        run_id: uuid::Uuid,
        commit: &str,
        cancellation: &CancellationToken,
    ) -> Result<PathBuf, BuildFailure> {
        let root = std::env::temp_dir().join("citadel-build-workspaces");
        tokio::fs::create_dir_all(&root)
            .await
            .map_err(|error| BuildFailure::Io(error.to_string()))?;
        let workspace = root.join(run_id.to_string());
        remove_directory_if_present(&workspace).await;
        let cloned = run(
            ProcessRequest::new("git")
                .args([
                    OsString::from("-c"),
                    OsString::from("maintenance.autoDetach=false"),
                    OsString::from("-c"),
                    OsString::from("gc.autoDetach=false"),
                    OsString::from("clone"),
                    OsString::from("--shared"),
                    OsString::from("--no-checkout"),
                    OsString::from("--"),
                    repository.as_os_str().to_owned(),
                    workspace.as_os_str().to_owned(),
                ])
                .limits(limits(Duration::from_secs(120), self.maximum_log_bytes)),
            cancellation,
        )
        .await;
        let cloned = match cloned {
            Ok(output) => output,
            Err(error) => {
                remove_directory_if_present(&workspace).await;
                return Err(BuildFailure::Process(error));
            }
        };
        if !cloned.succeeded() {
            remove_directory_if_present(&workspace).await;
            return Err(BuildFailure::Command(logs(&cloned.stdout, &cloned.stderr)));
        }
        let checked_out = run(
            ProcessRequest::new("git")
                .args([
                    OsString::from("-c"),
                    OsString::from("maintenance.autoDetach=false"),
                    OsString::from("-c"),
                    OsString::from("gc.autoDetach=false"),
                    OsString::from("-C"),
                    workspace.as_os_str().to_owned(),
                    OsString::from("checkout"),
                    OsString::from("--detach"),
                    OsString::from("--force"),
                    OsString::from(commit),
                ])
                .limits(limits(Duration::from_secs(120), self.maximum_log_bytes)),
            cancellation,
        )
        .await;
        let checked_out = match checked_out {
            Ok(output) => output,
            Err(error) => {
                remove_directory_if_present(&workspace).await;
                return Err(BuildFailure::Process(error));
            }
        };
        if !checked_out.succeeded() {
            remove_directory_if_present(&workspace).await;
            return Err(BuildFailure::Command(logs(
                &checked_out.stdout,
                &checked_out.stderr,
            )));
        }
        if let Err(error) = self
            .git
            .initialize_submodules(
                repository_id,
                git_association_version,
                &workspace,
                cancellation,
            )
            .await
        {
            remove_directory_if_present(&workspace).await;
            return Err(match error {
                citadel_git::GitRepositoryExecutionError::Git(citadel_git::GitError::Process(
                    error,
                )) => BuildFailure::Process(error),
                error => BuildFailure::Command(format!(
                    "Build Git submodule initialization failed: {error}"
                )),
            });
        }
        Ok(workspace)
    }
}

impl BuildExecutor for LocalDockerBuildExecutor {
    fn execute<'a>(
        &'a self,
        claim: &'a BuildClaim,
        logs: &'a dyn citadel_builds::BuildLogSink,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, BuildExecutionResult> {
        self.execute_with_preparation(claim, logs, cancellation, None)
    }
    fn execute_with_preparation<'a>(
        &'a self,
        claim: &'a BuildClaim,
        logs: &'a dyn citadel_builds::BuildLogSink,
        cancellation: &'a CancellationToken,
        preparation: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> BoxFuture<'a, BuildExecutionResult> {
        Box::pin(async move {
            self.execute_inner(claim, logs, cancellation, preparation)
                .await
                .unwrap_or_else(failed)
        })
    }
}

fn failed(error: BuildFailure) -> BuildExecutionResult {
    let message = redact(&error.to_string());
    BuildExecutionResult {
        status: match error.cause() {
            BuildFailure::Process(ProcessError::Cancelled) => {
                citadel_builds::BuildRunStatus::Cancelled
            }
            BuildFailure::Process(ProcessError::Timeout(_)) => {
                citadel_builds::BuildRunStatus::TimedOut
            }
            _ => citadel_builds::BuildRunStatus::Failed,
        },
        exit_code: None,
        image_digest: None,
        resolved_commit_sha: None,
        image_references: vec![],
        error_code: Some(error.code().to_owned()),
        error_message: Some(message.clone()),
        logs: vec![BuildLog {
            stream: "stderr".to_owned(),
            message,
        }],
    }
}

async fn resolve_build_commit(
    repository: &Path,
    branch: &str,
    pinned: Option<&str>,
    maximum_log_bytes: usize,
    cancellation: &CancellationToken,
) -> Result<String, BuildFailure> {
    let revision = build_revision(branch, pinned)?;
    let output = run(
        ProcessRequest::new("git")
            .args([
                OsString::from("-c"),
                OsString::from("maintenance.autoDetach=false"),
                OsString::from("-c"),
                OsString::from("gc.autoDetach=false"),
                OsString::from("-C"),
                repository.as_os_str().to_owned(),
                OsString::from("rev-parse"),
                OsString::from("--verify"),
                OsString::from("--end-of-options"),
                OsString::from(revision),
            ])
            .limits(limits(Duration::from_secs(30), maximum_log_bytes)),
        cancellation,
    )
    .await
    .map_err(BuildFailure::Process)?;
    if !output.succeeded() {
        return Err(BuildFailure::Command(logs(&output.stdout, &output.stderr)));
    }
    let commit = String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase();
    if (commit.len() != 40 && commit.len() != 64)
        || !commit.bytes().all(|value| value.is_ascii_hexdigit())
    {
        return Err(BuildFailure::Command(
            "Git returned an invalid commit identifier.".to_owned(),
        ));
    }
    Ok(commit)
}

fn build_revision(branch: &str, pinned: Option<&str>) -> Result<String, BuildFailure> {
    match pinned {
        Some(commit)
            if matches!(commit.len(), 40 | 64)
                && commit.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            Ok(format!("{commit}^{{commit}}"))
        }
        Some(_) => Err(BuildFailure::Validation(
            "Pinned Build source must be a full commit ID.".into(),
        )),
        None => Ok(format!("refs/remotes/origin/{branch}^{{commit}}")),
    }
}

async fn archive_build_context(
    repository: &Path,
    commit: &str,
    context_path: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<u8>, BuildFailure> {
    let tree = if matches!(context_path, "." | "./") {
        commit.to_owned()
    } else {
        format!("{commit}:{}", context_path.trim_matches('/'))
    };
    let output = run(
        ProcessRequest::new("git")
            .args([
                OsString::from("-c"),
                OsString::from("maintenance.autoDetach=false"),
                OsString::from("-c"),
                OsString::from("gc.autoDetach=false"),
                OsString::from("-C"),
                repository.as_os_str().to_owned(),
                OsString::from("archive"),
                OsString::from("--format=tar"),
                OsString::from(tree),
            ])
            .limits(ProcessLimits {
                timeout: Duration::from_secs(120),
                maximum_stdout_bytes: 12 * 1024 * 1024,
                maximum_stderr_bytes: 64 * 1024,
                output_limit_policy: OutputLimitPolicy::Error,
            }),
        cancellation,
    )
    .await
    .map_err(BuildFailure::Process)?;
    if !output.succeeded() {
        return Err(BuildFailure::Command(logs(&output.stdout, &output.stderr)));
    }
    if output.stdout.is_empty() {
        return Err(BuildFailure::Validation(
            "Build context is empty.".to_owned(),
        ));
    }
    Ok(output.stdout)
}

fn dockerfile_in_context(
    context_path: &str,
    dockerfile_path: &str,
) -> Result<String, BuildFailure> {
    let context = context_path.trim_matches('/').trim_start_matches("./");
    let dockerfile = dockerfile_path.trim_matches('/').trim_start_matches("./");
    let relative = if context.is_empty() || context == "." {
        dockerfile
    } else {
        dockerfile
            .strip_prefix(context)
            .and_then(|value| value.strip_prefix('/'))
            .ok_or_else(|| {
                BuildFailure::Validation(
                    "Dockerfile must be inside the transported Build context.".to_owned(),
                )
            })?
    };
    if relative.is_empty()
        || relative
            .split('/')
            .any(|part| matches!(part, ".." | ".git"))
    {
        return Err(BuildFailure::Validation(
            "Dockerfile path is invalid.".to_owned(),
        ));
    }
    Ok(relative.to_owned())
}

fn encode_registry_auth(
    credentials: &BuildRegistryCredentials,
    registry_host: &str,
) -> Result<String, BuildFailure> {
    let payload = serde_json::to_vec(&serde_json::json!({
        "username": credentials.username,
        "password": credentials.password.as_str(),
        "serveraddress": normalize_registry_host(registry_host)?,
    }))
    .map_err(|error| BuildFailure::Validation(error.to_string()))?;
    Ok(STANDARD.encode(payload))
}

async fn safe_child(root: &Path, relative: &str) -> Result<PathBuf, BuildFailure> {
    if relative
        .split(['/', '\\'])
        .any(|part| matches!(part, ".." | ".git"))
    {
        return Err(BuildFailure::Validation(
            "Build path cannot traverse or access Git metadata.".to_owned(),
        ));
    }
    let path = tokio::fs::canonicalize(root.join(relative))
        .await
        .map_err(|error| BuildFailure::Io(error.to_string()))?;
    if !path.starts_with(root) {
        return Err(BuildFailure::Validation(
            "Build path escapes the synchronized repository.".to_owned(),
        ));
    }
    Ok(path)
}

async fn remove_directory_if_present(path: &Path) {
    match tokio::fs::remove_dir_all(path).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "Could not remove Build workspace")
        }
    }
}

fn image_references(claim: &BuildClaim, commit: &str) -> Result<Vec<String>, BuildFailure> {
    let short = &commit[..12.min(commit.len())];
    let branch = claim.run.branch.replace(['/', '\\'], "-");
    let mut references = Vec::with_capacity(claim.project.tag_templates.len());
    for template in &claim.project.tag_templates {
        let tag = template
            .replace("{branch}", &branch)
            .replace("{shortSha}", short)
            .replace("{sha}", commit);
        if tag.is_empty() || tag.contains(char::is_whitespace) {
            return Err(BuildFailure::Validation(
                "Build tag template produced an invalid tag.".to_owned(),
            ));
        }
        if claim.run.registry_id.is_some() {
            let host = normalize_registry_host(&claim.run.registry_host)?;
            references.push(format!("{host}/{}:{tag}", claim.run.image_repository));
        } else {
            references.push(format!("{}:{tag}", claim.run.image_repository));
        }
    }
    Ok(references)
}

fn waiting(claim: &BuildClaim, message: &str) -> BuildExecutionResult {
    BuildExecutionResult {
        status: citadel_builds::BuildRunStatus::Queued,
        exit_code: None,
        image_digest: None,
        resolved_commit_sha: claim.run.resolved_commit_sha.clone(),
        image_references: vec![],
        error_code: Some("build.capacity_wait".into()),
        error_message: Some(message.into()),
        logs: vec![],
    }
}

async fn synchronize_input(
    git: &citadel_git::GitRepositoryExecutionService,
    claim: &BuildClaim,
    logs: &dyn citadel_builds::BuildLogSink,
    cancellation: &CancellationToken,
) -> Result<BuildClaim, BuildFailure> {
    let check_source = || async {
        let source = git
            .source(claim.run.git_repository_id)
            .await
            .map_err(|_| BuildFailure::Validation("Git source unavailable.".into()))?;
        if source.association_version != claim.git_association_version {
            return Err(BuildFailure::Validation(
                "Git destination changed after this Build was queued.".into(),
            ));
        }
        Ok(())
    };
    check_source().await?;
    if claim.run.trigger == "Workflow" && claim.run.resolved_commit_sha.is_some() {
        logs.append(
            "system",
            "Using the Git commit pinned for this workflow build.",
        )
        .await
        .map_err(|error| BuildFailure::Io(error.to_string()))?;
        return Ok(claim.clone());
    }
    logs.append("system", "Synchronizing Build Git source...")
        .await
        .map_err(|error| BuildFailure::Io(error.to_string()))?;
    let commit = git
        .synchronize_build_commit(
            citadel_primitives::ActorId::new(claim.run.triggered_by_actor_id),
            claim.run.git_repository_id,
            &claim.run.branch,
            claim.git_association_version,
            cancellation,
        )
        .await
        .map_err(|error| match error {
            citadel_git::GitRepositoryExecutionError::Git(citadel_git::GitError::Process(
                error,
            )) => BuildFailure::Process(error),
            error => BuildFailure::Validation(error.to_string()),
        })?;
    check_source().await?;
    let mut prepared = claim.clone();
    if prepared.run.resolved_commit_sha.is_none() {
        prepared.run.resolved_commit_sha = Some(commit);
    }
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use zeroize::Zeroizing;
    #[test]
    fn digest_parser_is_strict() {
        assert_eq!(citadel_docker::builds::runtime::find_digest("digest: sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa size: 1").as_deref(),Some("sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
        assert!(citadel_docker::builds::runtime::find_digest("sha256:short").is_none());
    }
    #[test]
    fn redaction_hides_inline_credentials() {
        assert_eq!(
            redact("token=abc password=def ok"),
            "token=[redacted] password=[redacted] ok"
        );
    }
    #[test]
    fn registry_host_is_normalized_without_accepting_paths() {
        assert_eq!(
            normalize_registry_host("https://registry.example.test/").unwrap(),
            "registry.example.test"
        );
        assert!(normalize_registry_host("registry.example.test/path").is_err());
    }
    #[test]
    fn resolved_build_secrets_are_removed_from_multiline_output() {
        assert_eq!(
            redact_values("step one\nsecret-value\nstep two", &["secret-value"]),
            "step one\n[redacted]\nstep two"
        );
    }

    #[test]
    fn pinned_build_revision_does_not_follow_a_later_branch_update() {
        let commit = "a".repeat(40);
        assert_eq!(
            build_revision("main", Some(&commit)).unwrap(),
            format!("{commit}^{{commit}}")
        );
        assert_eq!(
            build_revision("main", None).unwrap(),
            "refs/remotes/origin/main^{commit}"
        );
        for invalid in ["main", "--all", "HEAD", "aaaa", "../config"] {
            assert!(build_revision("main", Some(invalid)).is_err());
        }
    }

    #[test]
    fn agent_dockerfile_is_relative_to_the_transported_context() {
        assert_eq!(
            dockerfile_in_context("apps/api", "apps/api/docker/Dockerfile").unwrap(),
            "docker/Dockerfile"
        );
        assert!(dockerfile_in_context("apps/api", "apps/web/Dockerfile").is_err());
        assert!(dockerfile_in_context(".", "../Dockerfile").is_err());
        assert!(dockerfile_in_context(".", ".git/config").is_err());
    }

    #[test]
    fn agent_registry_auth_is_docker_compatible_and_rejects_host_paths() {
        let encoded = encode_registry_auth(
            &BuildRegistryCredentials {
                username: "builder".to_owned(),
                password: Zeroizing::new("secret".to_owned()),
            },
            "https://registry.example.test/",
        )
        .unwrap();
        let decoded: Value = serde_json::from_slice(&STANDARD.decode(encoded).unwrap()).unwrap();
        assert_eq!(decoded["username"], "builder");
        assert_eq!(decoded["password"], "secret");
        assert_eq!(decoded["serveraddress"], "registry.example.test");
        assert!(
            encode_registry_auth(
                &BuildRegistryCredentials {
                    username: "builder".to_owned(),
                    password: Zeroizing::new("secret".to_owned()),
                },
                "registry.example.test/path",
            )
            .is_err()
        );
    }
}
