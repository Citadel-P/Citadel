use citadel_docker::client::deployments::observed_container_state;
#[cfg(test)]
use citadel_docker::client::deployments::{parse_mount, parse_port};
use citadel_docker::diagnostics::explain_failure;
use citadel_primitives::auto_update::{ImageDigestObservation, ImageUpdateScopes};
use std::collections::BTreeMap;

use crate::connectors::registries::credentials::registry_auth;
use citadel_deployments::{
    ContainerRestartPolicy, DeploymentError, DeploymentImageInfo, DeploymentRuntime,
    PreparedDeploymentImage, RuntimeContainerState, RuntimeDeploymentCommand,
    RuntimeDeploymentResult, StopSignal,
};

use citadel_platforms::{RuntimeCapabilityError, RuntimeErrorKind, security::immutable_image};
use futures_util::{FutureExt, StreamExt, future::BoxFuture};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::connectors::agent::client::AgentClient;
use citadel_docker::client::DockerClient;
use citadel_docker::client::DockerError;

const DEPLOYMENT_LABEL: &str = "com.citadel.deployment-id";
const MANAGED_LABEL: &str = "com.citadel.managed";

#[derive(Clone)]
pub struct DeploymentRuntimeRouter {
    pool: PgPool,
    docker: DockerClient,
    runtime: super::platforms::runtime::PlatformRuntimeRouter,
    credentials: Option<std::sync::Arc<citadel_credentials::CredentialService>>,
    image_cache: std::sync::Arc<crate::connectors::registries::digest_cache::ImageDigestCache>,
}

impl DeploymentRuntimeRouter {
    #[must_use]
    pub fn new(pool: PgPool, docker: DockerClient, agent: Option<AgentClient>) -> Self {
        Self {
            runtime: super::platforms::runtime::PlatformRuntimeRouter::new(
                pool.clone(),
                docker.clone(),
                agent,
                Default::default(),
            ),
            pool,
            docker,
            credentials: None,
            image_cache: Default::default(),
        }
    }

    pub fn with_runtime_router(
        mut self,
        runtime: super::platforms::runtime::PlatformRuntimeRouter,
    ) -> Self {
        self.runtime = runtime;
        self
    }

    pub fn with_credentials(
        mut self,
        credentials: std::sync::Arc<citadel_credentials::CredentialService>,
    ) -> Self {
        self.credentials = Some(credentials);
        self
    }
    pub fn with_image_cache(
        mut self,
        cache: std::sync::Arc<crate::connectors::registries::digest_cache::ImageDigestCache>,
    ) -> Self {
        self.image_cache = cache;
        self
    }

    #[must_use]
    pub fn with_edge(mut self, edge: crate::connectors::edge::EdgeRegistry) -> Self {
        self.runtime = self.runtime.with_edge(edge);
        self
    }

    async fn platform(&self, platform_id: Uuid) -> Result<PlatformTarget, DeploymentError> {
        let target =
            crate::persistence::postgres::platforms::connection::load(&self.pool, platform_id)
                .await
                .map_err(storage)?
                .ok_or(DeploymentError::NotFound)?;
        if target.status != citadel_primitives::PlatformStatus::Online {
            return Err(DeploymentError::Runtime(
                "Platform not found or disconnected.".to_owned(),
            ));
        }
        Ok(target)
    }

    async fn agent_for(
        &self,
        target: &PlatformTarget,
        cancellation: &CancellationToken,
    ) -> Result<crate::connectors::agent::execution::AgentExecutionClient, DeploymentError> {
        self.runtime
            .execution_agent_for(target, cancellation)
            .await
            .map_err(|error| {
                if error.kind == citadel_platforms::RuntimeErrorKind::Cancelled {
                    DeploymentError::Cancelled
                } else {
                    DeploymentError::Runtime(error.message)
                }
            })
    }

    async fn prepare_local_image(
        &self,
        platform_id: Uuid,
        image_id: &str,
    ) -> Result<PreparedDeploymentImage, DeploymentError> {
        let id = Uuid::parse_str(image_id).map_err(|_| {
            DeploymentError::Validation("The selected local image is invalid.".to_owned())
        })?;
        let docker_image_id =
            crate::persistence::postgres::deployments::runtime_images::local_image(
                &self.pool,
                platform_id,
                id,
            )
            .await?;
        Ok(PreparedDeploymentImage {
            docker_image_id,
            digest: None,
            resolved_build: None,
        })
    }

    async fn prepare_build_image(
        &self,
        registry_association: Option<(Uuid, i64)>,
        platform_id: Uuid,
        build_project_id: Uuid,
        resolved_build_run_id: Option<Uuid>,
        cancellation: &CancellationToken,
    ) -> Result<PreparedDeploymentImage, DeploymentError> {
        let (registry_id, build) =
            crate::persistence::postgres::deployments::runtime_images::build_image(
                &self.pool,
                build_project_id,
                resolved_build_run_id,
            )
            .await?;
        let mut prepared = self
            .prepare_external_image(
                registry_association,
                platform_id,
                registry_id,
                &build.image_reference,
                cancellation,
            )
            .await?;
        prepared.resolved_build = Some(build);
        Ok(prepared)
    }

    async fn registry(
        &self,
        registry_association: Option<(Uuid, i64)>,
        registry_id: Uuid,
        image_tag: &str,
    ) -> Result<RegistryPull, DeploymentError> {
        let registry = crate::persistence::postgres::registries::pull_configuration::load(
            &self.pool,
            registry_id,
        )
        .await
        .map_err(storage)?
        .ok_or_else(|| {
            DeploymentError::Validation("The selected Registry was not found.".to_owned())
        })?;
        if registry_association != Some((registry_id, registry.association_version)) {
            return Err(DeploymentError::Validation(
                "Registry changed. Start a new apply.".into(),
            ));
        }
        if registry.status.eq_ignore_ascii_case("Disabled") {
            return Err(DeploymentError::Validation(
                "The selected Registry is disabled.".to_owned(),
            ));
        }
        let image = crate::connectors::registries::credentials::qualify(&registry, image_tag)
            .map_err(|e| DeploymentError::Validation(e.into()))?;
        let auth = registry_auth(&registry, self.credentials.as_deref(), &image)
            .await
            .map_err(|e| DeploymentError::Validation(e.into()))?;
        Ok(RegistryPull { image, auth })
    }

    async fn prepare_external_image(
        &self,
        registry_association: Option<(Uuid, i64)>,
        platform_id: Uuid,
        registry_id: Uuid,
        image_tag: &str,
        cancellation: &CancellationToken,
    ) -> Result<PreparedDeploymentImage, DeploymentError> {
        let target = self.platform(platform_id).await?;
        let pull = self
            .registry(registry_association, registry_id, image_tag)
            .await?;
        if target.connector == citadel_platforms::ConnectorKind::Local {
            let mut stream = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                result = self.docker.pull_image(
                    &pull.image,
                    pull.auth.as_ref().map(|auth| auth.as_str()),
                ) => result,
            }
            .map_err(runtime)?;
            while let Some(item) = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                item = stream.next() => item,
            } {
                let item = item.map_err(runtime)?;
                if let Some(message) = item
                    .error
                    .or_else(|| item.error_detail.map(|detail| detail.message))
                    .filter(|message| !message.trim().is_empty())
                {
                    return Err(DeploymentError::Runtime(explain_failure(message)));
                }
            }
            let images = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                result = self.docker.list_images() => result,
            }
            .map_err(runtime)?;
            return find_image(
                &pull.image,
                images
                    .into_iter()
                    .map(|image| (image.id, image.repo_tags, image.repo_digests)),
            );
        }
        if matches!(
            target.connector,
            citadel_platforms::ConnectorKind::Agent | citadel_platforms::ConnectorKind::EdgeAgent
        ) {
            let agent = self.agent_for(&target, cancellation).await?;
            agent
                .pull_deployment_image(
                    &pull.image,
                    pull.auth.as_ref().map(|auth| auth.as_str().to_owned()),
                    cancellation,
                )
                .await
                .map_err(agent_runtime)?;
            let images = agent
                .list_images(cancellation)
                .await
                .map_err(agent_runtime)?;
            return find_image(
                &pull.image,
                images
                    .into_iter()
                    .map(|image| (image.id, image.repo_tags, image.repo_digests)),
            );
        }
        Err(edge_unavailable())
    }

    async fn apply_local(
        &self,
        command: &RuntimeDeploymentCommand,
        cancellation: &CancellationToken,
    ) -> Result<RuntimeDeploymentResult, DeploymentError> {
        self.docker
            .apply_container_config(
                &command.name,
                &command.image_id,
                &docker_create_body(command)?,
                command.create_only,
                cancellation,
            )
            .await
    }
}

impl DeploymentRuntime for DeploymentRuntimeRouter {
    fn admit_container<'a>(
        &'a self,
        platform: Uuid,
        actor: Uuid,
        command: &'a mut RuntimeDeploymentCommand,
        cancel: &'a tokio_util::sync::CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<citadel_deployments::DeploymentAdmissionMessage>, DeploymentError>>
    {
        Box::pin(async move {
            use citadel_platforms::security::{PolicyMode, Protection};
            crate::persistence::postgres::platforms::security::wait_for_prior_policy_write(
                &self.pool, platform,
            )
            .await
            .map_err(|error| DeploymentError::Storage(error.to_string()))?;
            let security = command.spec.security_spec.unwrap_or_default();
            command.no_new_privileges = security.no_new_privileges;
            command.private_cgroup_namespace = security.private_cgroup_namespace;
            let started = chrono::Utc::now();
            let (revision, mut admission) =
                crate::persistence::postgres::platforms::security::execution_admission(
                    &self.pool,
                    platform,
                    citadel_primitives::ResourceType::Deployment,
                    command.deployment_id,
                    actor,
                )
                .await
                .map_err(|e| DeploymentError::Storage(e.to_string()))?;
            let body = docker_create_body(command)?;
            let config = &body["HostConfig"];
            let mounts = config["Mounts"].as_array().into_iter().flatten();
            let mut named = BTreeMap::new();
            for mount in mounts.clone().filter(|mount| mount["Type"] == "volume") {
                if let Some(name) = mount["Source"].as_str() {
                    let read_only = named.entry(name).or_insert(true);
                    *read_only &= mount["ReadOnly"] == true;
                }
            }
            if !named.is_empty() {
                use citadel_platforms::{VolumeObservation, VolumeObservationPort};
                let runtime = self
                    .runtime
                    .volumes(platform, None, cancel)
                    .await
                    .map_err(agent_runtime)?;
                for (name, read_only) in named {
                    match runtime.observe_volume(name,VolumeObservation::ContentProtection,cancel).await {
                        Ok(volume) if volume.name==name && volume.content_access_allowed==Some(true) => {
                            if !admission.storage.allows(read_only) {
                                return Err(DeploymentError::Forbidden);
                            }
                        }
                        Err(e) if e.kind==RuntimeErrorKind::NotFound=>{}
                        Err(e)=>return Err(agent_runtime(e)),
                        _=>return Err(DeploymentError::Validation("Volumes: this volume is protected or its backing store cannot be verified. Choose a dedicated local application volume.".into())),
                    }
                }
            }
            let binds: Vec<_> = mounts
                .clone()
                .filter(|mount| mount["Type"] == "bind")
                .map(|mount| mount["Source"].as_str().unwrap_or_default().to_owned())
                .collect();
            if !binds.is_empty() && !admission.storage.use_host_binds {
                return Err(DeploymentError::Forbidden);
            }
            let mut files = std::collections::HashMap::new();
            for f in command.spec.config_files.iter().flatten() {
                if !admission.storage.allows(true) {
                    return Err(DeploymentError::Forbidden);
                }
                let (Some(name), Some(data)) =
                    (f.volume(command.deployment_id), f.content.as_ref())
                else {
                    return Err(DeploymentError::Validation(
                        "Missing configuration revision.".into(),
                    ));
                };
                files.insert(name, data.clone());
            }
            // Verify binds and stage files only after all policy checks pass.
            let prepare = async {
                let target = self.platform(platform).await?;
                if target.connector == citadel_platforms::ConnectorKind::Local {
                    if !binds.is_empty() {
                        self.docker
                            .verify_workload_binds(&binds)
                            .await
                            .map_err(|reason| DeploymentError::Validation(reason.into()))?;
                    }
                    self.docker
                        .prepare_configs(&command.image_id, files, cancel)
                        .await?;
                } else {
                    self.agent_for(&target, cancel)
                        .await?
                        .verify_deployment_admission(command.image_id.clone(), files, binds, cancel)
                        .await
                        .map_err(agent_runtime)?;
                }
                Ok::<_, DeploymentError>(())
            };
            let policy = &admission.policy;
            command.private_cgroup_namespace |= enforces_private_cgroup(policy);
            if policy.mode == PolicyMode::Enforced {
                command.no_new_privileges |=
                    policy.protections.contains(&Protection::NoNewPrivileges);
            }
            let needs_linux = command.private_cgroup_namespace || command.no_new_privileges;
            let mut linux_target = false;
            if needs_linux || (policy.mode != PolicyMode::Disabled && policy.restrict_limits) {
                use citadel_platforms::PlatformInfoPort;
                let runtime = self
                    .runtime
                    .resolve(platform, None, false, cancel)
                    .await
                    .map_err(agent_runtime)?;
                let info = runtime.get_info(cancel).await.map_err(agent_runtime)?;
                linux_target = info.os_type.eq_ignore_ascii_case("linux");
                admission.support = info.security;
            }
            let unsupported_security = needs_linux && !linux_target;
            let linux_required = "Docker did not confirm a Linux target for these container protections. Check the target daemon and retry.";
            if unsupported_security && policy.mode != PolicyMode::Enforced {
                return Err(DeploymentError::FieldValidation {
                    field: "platformId",
                    message: linux_required.into(),
                });
            }
            if policy.mode == PolicyMode::Disabled {
                prepare.await?;
                return Ok(Vec::new());
            }
            let mut violations: Vec<_> = policy
                .limit_violations(
                    config["NanoCpus"].as_i64(),
                    config["Memory"].as_i64(),
                    &admission.support,
                )
                .into_iter()
                .map(|message| ("spec.resourceSpec", message))
                .collect();
            if unsupported_security {
                violations.push(("platformId", linux_required.into()));
            }
            if policy.protections.contains(&Protection::HostStorage)
                && mounts.clone().any(|mount| mount["Type"] == "bind")
            {
                violations.push((
                    "spec.volumes",
                    "Volumes: this Deployment requests a host bind mount. Use a named volume."
                        .into(),
                ));
            }
            if policy.protections.contains(&Protection::HostNamespaces) {
                use citadel_platforms::NetworkObservationPort;
                for network in command.spec.networks.as_deref().unwrap_or_default() {
                    if matches!(network.as_str(), "none" | "bridge") {
                        continue;
                    }
                    if network == "host" {
                        violations
                            .push(("spec.networks", "Networks: this Deployment shares the host network. Choose an isolated Docker network.".into()));
                        break;
                    }
                    let runtime = self
                        .runtime
                        .networks(platform, None, cancel)
                        .await
                        .map_err(agent_runtime)?;
                    let observed = runtime.inspect_network(network, cancel).await.ok();
                    if let Some(reason) = citadel_platforms::security::network_isolation_finding(
                        observed.as_ref().map(|network| network.driver.as_str()),
                    ) {
                        violations.push(("spec.networks", reason.into()));
                        break;
                    }
                }
            }
            if policy.protections.contains(&Protection::NonRoot) {
                use citadel_platforms::images::ImageInspectionPort;
                let verified = if let Some(user) = body["User"].as_str().filter(|s| !s.is_empty()) {
                    citadel_platforms::security::numeric_non_root(user)
                } else if citadel_platforms::security::immutable_image(&command.image_id) {
                    self.runtime
                        .images(platform, None, cancel)
                        .await
                        .map_err(agent_runtime)?
                        .inspect_image(&command.image_id, cancel)
                        .await
                        .ok()
                        .and_then(|image| image.user)
                        .is_some_and(|user| citadel_platforms::security::numeric_non_root(&user))
                } else {
                    false
                };
                if !verified {
                    violations.push((
                    "spec.lifeCycleSpec.runAsUid",
                    "Lifecycle: set Runtime user ID to a positive numeric UID so Citadel can verify non-root execution.".into(),
                ));
                }
            }
            if policy.protections.contains(&Protection::ReadOnlyRoot)
                && config["ReadonlyRootfs"] != true
            {
                violations.push((
                    "spec.lifeCycleSpec.readOnlyRoot",
                    "Lifecycle: enable Read-only root filesystem. Attach writable volumes where the application needs to store data.".into(),
                ));
            }
            let findings: Vec<String> = violations
                .iter()
                .map(|(_, reason)| reason.clone())
                .collect();
            crate::persistence::postgres::platforms::security::record_workload_check(
                &self.pool,
                platform,
                citadel_primitives::ResourceType::Deployment,
                command.deployment_id,
                revision,
                started,
                (&findings, None, None),
            )
            .await
            .map_err(|e| DeploymentError::Conflict(e.to_string()))?;
            use citadel_deployments::DeploymentAdmissionMessage;
            let mut messages: Vec<_> = findings
                .into_iter()
                .map(DeploymentAdmissionMessage::Violation)
                .collect();
            if policy.mode == PolicyMode::Evaluate
                && policy.protections.contains(&Protection::HostNamespaces)
                && !security.private_cgroup_namespace
            {
                messages.push(DeploymentAdmissionMessage::Advisory(
                    "The new container will use Docker's default cgroup namespace.".into(),
                ));
            }
            if policy.mode == PolicyMode::Evaluate
                && policy.protections.contains(&Protection::NoNewPrivileges)
                && !security.no_new_privileges
            {
                messages.push(DeploymentAdmissionMessage::Advisory(
                    citadel_platforms::security::NO_NEW_PRIVILEGES_NOTICE.into(),
                ));
            }
            if policy.mode == PolicyMode::Enforced
                && let Some((field, message)) = violations.into_iter().next()
            {
                return Err(DeploymentError::FieldValidation { field, message });
            }
            prepare.await?;
            Ok(messages)
        })
    }
    fn adopted_image_digest<'a>(
        &'a self,
        deployment: &'a citadel_deployments::Deployment,
        remote: &'a ImageDigestObservation,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, DeploymentError>> {
        use citadel_platforms::{containers::ContainerInspectionPort, images::ImageInspectionPort};
        Box::pin(async move {
            let (registry, reference, _) =
                citadel_deployments::checkable_deployment_image(deployment)?;
            let unavailable =
                || DeploymentError::Conflict("Docker could not verify the adopted image.".into());
            let id = deployment
                .adopted_container_id
                .as_deref()
                .ok_or_else(unavailable)?;
            let image_id = deployment
                .docker_image_id
                .as_deref()
                .ok_or_else(unavailable)?;
            let scope = crate::persistence::postgres::registries::pull_configuration::load_scope(
                &self.pool, registry,
            )
            .await
            .map_err(storage)?
            .filter(|s| s.revision == remote.revision)
            .ok_or_else(unavailable)?;
            let expected =
                crate::connectors::registries::credentials::scan_reference(&scope, reference)
                    .map_err(|_| unavailable())?;
            let platform = deployment.platform_id;
            let inspection = self
                .runtime
                .container_inspection(platform, None, cancel)
                .await
                .map_err(agent_runtime)?
                .inspection(id, cancel)
                .await
                .map_err(|_| unavailable())?;
            if !verified_adopted_reference(&inspection, id, image_id, &expected) {
                return Err(unavailable());
            }
            // Docker tags can move independently of the running container.
            let image = self
                .runtime
                .images(platform, None, cancel)
                .await
                .map_err(agent_runtime)?
                .image_identity(image_id, cancel)
                .await
                .map_err(|_| unavailable())?;
            if image.id != image_id {
                return Err(unavailable());
            }
            if let Some(digest) = image
                .content_digest
                .filter(|d| !d.contains('@') && immutable_image(d))
            {
                return Ok(digest);
            }
            // Classic Docker exposes only a configuration hash as the image ID.
            // Use an unambiguous RepoDigest for this repository and exact image.
            let target = self.platform(platform).await?;
            let catalog = if target.connector == citadel_platforms::ConnectorKind::Local {
                self.docker
                    .image_digest_catalog()
                    .await
                    .map_err(|_| unavailable())?
            } else {
                self.agent_for(&target, cancel)
                    .await?
                    .image_digests(cancel)
                    .await
                    .map_err(agent_runtime)?
            };
            let digests = catalog.get(image_id).ok_or_else(unavailable)?;
            adopted_repository_digest(digests, &expected).ok_or_else(unavailable)
        })
    }

    fn compare_image_content<'a>(
        &'a self,
        deployment: &'a citadel_deployments::Deployment,
        current: &'a str,
        remote: &'a ImageDigestObservation,
        deadline: tokio::time::Instant,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<citadel_primitives::auto_update::ImageContentComparison, DeploymentError>,
    > {
        Box::pin(async move {
            let (registry, reference, _) =
                citadel_deployments::checkable_deployment_image(deployment)?;
            let adapter = crate::connectors::registries::image_updates::ImageUpdateAdapter {
                credentials: self.credentials.clone(),
                pool: self.pool.clone(),
                runtime: self.runtime.clone(),
                cache: self.image_cache.clone(),
            };
            let check = crate::connectors::registries::workload_updates::WorkloadImageCheck {
                platform: deployment.platform_id,
                registry,
                reference,
                current,
                remote: &remote.digest,
                revision: &remote.revision,
            };
            let target = adapter
                .deployed_image_target(&check, deployment.docker_image_id.as_deref(), cancel)
                .await
                .map_err(agent_runtime)?;
            adapter
                .compare_and_describe(&check, &[target], remote.checked_at, deadline, cancel)
                .await
                .map_err(agent_runtime)
        })
    }
    fn cached_image_digest<'a>(
        &'a self,
        scopes: &'a mut ImageUpdateScopes,
        platform: Uuid,
        registry: Uuid,
        reference: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<ImageDigestObservation>, DeploymentError>> {
        Box::pin(async move {
            if !self.image_cache.wait_ready(cancel).await {
                return Err(DeploymentError::Cancelled);
            }
            Ok(self
                .image_cache
                .current(&self.pool, scopes, platform, registry, reference)
                .await)
        })
    }
    fn remote_image_digest<'a>(
        &'a self,
        platform: Uuid,
        registry: Uuid,
        reference: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ImageDigestObservation, DeploymentError>> {
        Box::pin(async move {
            let target = self.platform(platform).await?;
            let agent = if target.connector == citadel_platforms::ConnectorKind::Local {
                None
            } else {
                Some(self.agent_for(&target, cancel).await?)
            };
            crate::connectors::registries::digest::inspect(
                &self.pool,
                self.credentials.as_deref(),
                &self.docker,
                agent,
                registry,
                reference,
                cancel,
            )
            .await
            .map_err(|message| DeploymentError::Runtime(message.into()))
        })
    }
    fn prepare_image<'a>(
        &'a self,
        platform_id: Uuid,
        image: &'a DeploymentImageInfo,
        registry_association: Option<(Uuid, i64)>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<PreparedDeploymentImage, DeploymentError>> {
        async move {
            match image {
                DeploymentImageInfo::Local { image_id } => {
                    self.prepare_local_image(platform_id, image_id).await
                }
                DeploymentImageInfo::External {
                    registry_id,
                    image_tag,
                    ..
                } => {
                    self.prepare_external_image(
                        registry_association,
                        platform_id,
                        *registry_id,
                        image_tag,
                        cancellation,
                    )
                    .await
                }
                DeploymentImageInfo::Build {
                    build_project_id,
                    resolved_build_run_id,
                    ..
                } => {
                    self.prepare_build_image(
                        registry_association,
                        platform_id,
                        *build_project_id,
                        *resolved_build_run_id,
                        cancellation,
                    )
                    .await
                }
            }
        }
        .boxed()
    }

    fn apply_container<'a>(
        &'a self,
        platform_id: Uuid,
        command: &'a RuntimeDeploymentCommand,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeDeploymentResult, DeploymentError>> {
        async move {
            crate::connectors::routing::resource_copies::verify_destination(
                &self.pool,
                &self.runtime,
                command.deployment_id,
                platform_id,
                None,
                cancellation,
            )
            .await
            .map_err(DeploymentError::Runtime)?;
            let target = self.platform(platform_id).await?;
            if target.connector == citadel_platforms::ConnectorKind::Local {
                return self.apply_local(command, cancellation).await;
            }
            if matches!(
                target.connector,
                citadel_platforms::ConnectorKind::Agent
                    | citadel_platforms::ConnectorKind::EdgeAgent
            ) {
                let mut normalized = command.clone();
                normalize_resource_limits(&mut normalized);
                add_ownership_labels(&mut normalized);
                return self
                    .agent_for(&target, cancellation)
                    .await?
                    .apply_deployment(&normalized, cancellation)
                    .await
                    .map_err(agent_runtime);
            }
            Err(edge_unavailable())
        }
        .boxed()
    }

    fn verify_stopped_replacement<'a>(
        &'a self,
        claim: &'a citadel_deployments::ApplyClaim,
        actor: Uuid,
        container_id: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<bool, DeploymentError>> {
        use citadel_platforms::containers::ContainerInspectionPort;
        Box::pin(async move {
            // The outstanding Apply claim fences policy and override edits. Read the
            // effective protections without repeating admission's config preparation.
            let (_, admission) =
                crate::persistence::postgres::platforms::security::execution_admission(
                    &self.pool,
                    claim.platform_id,
                    citadel_primitives::ResourceType::Deployment,
                    claim.id,
                    actor,
                )
                .await
                .map_err(|error| DeploymentError::Storage(error.to_string()))?;
            let inspection = self
                .runtime
                .container_inspection(claim.platform_id, None, cancellation)
                .await
                .map_err(agent_runtime)?
                .inspection(container_id, cancellation)
                .await
                .map_err(agent_runtime)?;
            let private = claim
                .spec
                .security_spec
                .unwrap_or_default()
                .private_cgroup_namespace
                || enforces_private_cgroup(&admission.policy);
            Ok(verified_stopped_container(&inspection, private))
        })
    }

    fn observe_deployment<'a>(
        &'a self,
        platform_id: Uuid,
        deployment_id: Uuid,
        apply_version: i64,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<RuntimeDeploymentResult>, DeploymentError>> {
        async move {
            let target = self.platform(platform_id).await?;
            let deployment_id = deployment_id.to_string();
            let version = apply_version.to_string();
            if target.connector == citadel_platforms::ConnectorKind::Local {
                let containers = tokio::select! {
                    biased;
                    () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                    result = self.docker.list_containers(true) => result,
                }
                .map_err(runtime)?;
                let Some(container) = containers
                    .into_iter()
                    .filter(|container| {
                        matches_apply(
                            container.labels.get(DEPLOYMENT_LABEL),
                            container
                                .labels
                                .get(citadel_deployments::APPLY_VERSION_LABEL),
                            &deployment_id,
                            &version,
                        )
                    })
                    .max_by_key(|container| {
                        (
                            container.created,
                            container.state.eq_ignore_ascii_case("running"),
                        )
                    })
                else {
                    return Ok(None);
                };
                let inspect = tokio::select! {
                    biased;
                    () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                    result = self.docker.inspect_container(&container.id) => result,
                }
                .map_err(runtime)?;
                return Ok(Some(RuntimeDeploymentResult {
                    docker_container_id: container.id,
                    docker_image_id: container.image_id,
                    start_error: None,
                    state: if !inspect.state.running
                        && inspect.state.status.eq_ignore_ascii_case("created")
                    {
                        RuntimeContainerState::Created
                    } else {
                        observed_container_state(&inspect.state)
                            .unwrap_or(RuntimeContainerState::Timeout)
                    },
                }));
            }
            if matches!(
                target.connector,
                citadel_platforms::ConnectorKind::Agent
                    | citadel_platforms::ConnectorKind::EdgeAgent
            ) {
                let containers = self
                    .agent_for(&target, cancellation)
                    .await?
                    .list_containers(cancellation)
                    .await
                    .map_err(agent_runtime)?;
                let Some(container) = containers
                    .into_iter()
                    .filter(|container| {
                        matches_apply(
                            container.labels.get(DEPLOYMENT_LABEL),
                            container
                                .labels
                                .get(citadel_deployments::APPLY_VERSION_LABEL),
                            &deployment_id,
                            &version,
                        )
                    })
                    .max_by_key(|container| {
                        (
                            container.created,
                            container.state.eq_ignore_ascii_case("running"),
                        )
                    })
                else {
                    return Ok(None);
                };
                return Ok(Some(RuntimeDeploymentResult {
                    docker_container_id: container.id,
                    docker_image_id: container.image_id,
                    start_error: None,
                    state: container_summary_state(&container.state, &container.status),
                }));
            }
            Err(edge_unavailable())
        }
        .boxed()
    }

    fn delete_container<'a>(
        &'a self,
        platform_id: Uuid,
        docker_container_id: &'a str,
        replacement_name: Option<&'a str>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        async move {
            let target = self.platform(platform_id).await?;
            if target.connector == citadel_platforms::ConnectorKind::Local {
                if let Some(name) = replacement_name {
                    let filters = serde_json::json!({"name": [name_filter(name)]}).to_string();
                    let containers = tokio::select! {
                        biased;
                        () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                        result = self.docker.list_containers_filtered(true, Some(&filters)) => result,
                    }
                    .map_err(runtime)?;
                    verify_name_owner(docker_container_id, containers.iter().map(|c| c.id.as_str()))?;
                }
                let result = tokio::select! {
                    biased;
                    () = cancellation.cancelled() => return Err(DeploymentError::Cancelled),
                    result = self.docker.delete_container(docker_container_id, true, true) => result,
                };
                return match result {
                    Ok(())
                    | Err(DockerError::Api {
                        status: reqwest::StatusCode::NOT_FOUND,
                        ..
                    }) => Ok(()),
                    Err(error) => Err(runtime(error)),
                };
            }
            if matches!(target.connector, citadel_platforms::ConnectorKind::Agent | citadel_platforms::ConnectorKind::EdgeAgent) {
                let agent = self.agent_for(&target, cancellation).await?;
                if let Some(name) = replacement_name {
                    let containers = agent
                        .list_containers_filtered("name", &name_filter(name), None, cancellation)
                        .await
                        .map_err(agent_runtime)?;
                    verify_name_owner(docker_container_id, containers.iter().map(|c| c.id.as_str()))?;
                }
                return match agent
                    .delete_container(docker_container_id, cancellation)
                    .await
                {
                    Ok(())
                    | Err(RuntimeCapabilityError {
                        kind: RuntimeErrorKind::NotFound,
                        ..
                    }) => Ok(()),
                    Err(error) => Err(agent_runtime(error)),
                };
            }
            Err(edge_unavailable())
        }
        .boxed()
    }
}

use crate::persistence::postgres::platforms::connection::PlatformConnection as PlatformTarget;

// Docker matches names as regexes, with or without a leading slash.
// Dots are the only regex metacharacter allowed by Deployment name validation.
fn name_filter(name: &str) -> String {
    format!("^/?{}$", name.replace('.', r"\."))
}

fn verify_name_owner<'a>(
    existing_id: &str,
    mut owners: impl Iterator<Item = &'a str>,
) -> Result<(), DeploymentError> {
    if owners.any(|id| id != existing_id) {
        return Err(DeploymentError::Conflict(
            "Another container already uses this name. Choose a different name and redeploy."
                .into(),
        ));
    }
    Ok(())
}

struct RegistryPull {
    image: String,
    auth: Option<Zeroizing<String>>,
}

fn find_image<I>(requested: &str, images: I) -> Result<PreparedDeploymentImage, DeploymentError>
where
    I: IntoIterator<Item = (String, Vec<String>, Vec<String>)>,
{
    let images = images.into_iter().collect::<Vec<_>>();
    let repository = tag_repository(requested);
    for exact_only in [true, false] {
        for (id, tags, digests) in &images {
            let exact = tags.iter().any(|tag| tag == requested)
                || digests.iter().any(|digest| digest == requested);
            let same_repository = tags.iter().any(|tag| tag_repository(tag) == repository)
                || digests
                    .iter()
                    .any(|digest| tag_repository(digest) == repository);
            if (exact_only && !exact) || (!exact_only && !same_repository) {
                continue;
            }
            let digest = digests
                .iter()
                .find(|digest| tag_repository(digest) == repository);
            return Ok(PreparedDeploymentImage {
                docker_image_id: id.clone(),
                digest: digest.cloned(),
                resolved_build: None,
            });
        }
    }
    Err(DeploymentError::Runtime(format!(
        "Docker pulled '{requested}' but did not report the image afterwards."
    )))
}

fn tag_repository(reference: &str) -> &str {
    let without_digest = reference.split('@').next().unwrap_or(reference);
    let last_slash = without_digest.rfind('/');
    match without_digest.rfind(':') {
        Some(colon) if last_slash.is_none_or(|slash| colon > slash) => &without_digest[..colon],
        _ => without_digest,
    }
}

fn docker_create_body(command: &RuntimeDeploymentCommand) -> Result<Value, DeploymentError> {
    let mut command = command.clone();
    normalize_resource_limits(&mut command);
    add_ownership_labels(&mut command);
    let resource = command.spec.resource_spec.as_ref();
    let memory = resource
        .and_then(|value| value.memory_limit)
        .map(|value| value as i64)
        .unwrap_or_default();
    let nano_cpus = resource
        .and_then(|value| value.nano_cpus)
        .map(|value| value as i64)
        .unwrap_or_default();
    let lifecycle = command.spec.life_cycle_spec.as_ref();
    let restart = lifecycle.map_or(ContainerRestartPolicy::No, |value| value.restart_policy);
    citadel_docker::client::deployments::CreateConfig {
        run_as_uid: lifecycle.and_then(|v| v.run_as_uid),
        read_only_root: lifecycle.is_some_and(|v| v.read_only_root),
        no_new_privileges: command.no_new_privileges,
        private_cgroup_namespace: command.private_cgroup_namespace,
        image: &command.image_id,
        labels: command.spec.labels.unwrap_or_default(),
        command: command.spec.command.as_deref(),
        environment: Some(&command.environment_variables),
        ports: command.spec.ports.as_deref().unwrap_or_default(),
        volumes: command.spec.volumes.as_deref().unwrap_or_default(),
        networks: command.spec.networks.as_deref().unwrap_or_default(),
        memory: Some(memory),
        nano_cpus: Some(nano_cpus),
        restart: Some(restart_policy(restart)),
        stop_signal: lifecycle.and_then(|v| v.stop_signal).map(stop_signal),
        stop_timeout: lifecycle.and_then(|v| v.stop_timeout),
    }
    .body()
    .and_then(|body| {
        let targets = command
            .spec
            .config_files
            .iter()
            .flatten()
            .map(|f| {
                f.volume(command.deployment_id)
                    .map(|name| (name, f.target.clone()))
                    .ok_or_else(|| {
                        DeploymentError::Validation("Missing configuration revision.".into())
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        citadel_docker::client::deployments::with_configs(body, targets)
    })
}

fn normalize_resource_limits(command: &mut RuntimeDeploymentCommand) {
    if let Some(resource) = command.spec.resource_spec.as_mut() {
        resource.nano_cpus = resource
            .nano_cpus
            .filter(|value| *value > 0.0)
            .map(|value| value * 1_000_000_000.0);
        resource.memory_limit = resource
            .memory_limit
            .filter(|value| *value > 0.0)
            .map(|value| value * 1024.0 * 1024.0);
    }
}

fn enforces_private_cgroup(policy: &citadel_platforms::security::WorkloadPolicy) -> bool {
    use citadel_platforms::security::{PolicyMode, Protection};
    policy.mode == PolicyMode::Enforced && policy.protections.contains(&Protection::HostNamespaces)
}

fn verified_stopped_container(inspection: &Value, private: bool) -> bool {
    let state = &inspection["state"];
    state["status"] == "Created"
        && state["running"] == false
        && state["error"]
            .as_str()
            .is_none_or(|error| error.trim().is_empty())
        && (!private || inspection["hostConfig"]["cgroupnsMode"] == "private")
}

fn matches_apply(
    owner: Option<&String>,
    version: Option<&String>,
    deployment_id: &str,
    apply_version: &str,
) -> bool {
    owner.is_some_and(|id| id == deployment_id) && version.is_some_and(|v| v == apply_version)
}

fn add_ownership_labels(command: &mut RuntimeDeploymentCommand) {
    let labels = command.spec.labels.get_or_insert_with(BTreeMap::new);
    labels.insert(MANAGED_LABEL.to_owned(), "true".to_owned());
    labels.insert(
        DEPLOYMENT_LABEL.to_owned(),
        command.deployment_id.to_string(),
    );
}

const fn stop_signal(signal: StopSignal) -> &'static str {
    match signal {
        StopSignal::SIGTERM => "SIGTERM",
        StopSignal::SIGKILL => "SIGKILL",
        StopSignal::SIGINT => "SIGINT",
        StopSignal::SIGQUIT => "SIGQUIT",
    }
}

const fn restart_policy(policy: ContainerRestartPolicy) -> &'static str {
    match policy {
        ContainerRestartPolicy::No => "no",
        ContainerRestartPolicy::Always => "always",
        ContainerRestartPolicy::OnFailure => "on-failure",
        ContainerRestartPolicy::UnlessStopped => "unless-stopped",
    }
}

fn container_summary_state(state: &str, status: &str) -> RuntimeContainerState {
    if state.eq_ignore_ascii_case("running") && !status.to_ascii_lowercase().contains("unhealthy") {
        RuntimeContainerState::Running
    } else if state.eq_ignore_ascii_case("created") {
        RuntimeContainerState::Created
    } else {
        RuntimeContainerState::Exited
    }
}

fn runtime(error: DockerError) -> DeploymentError {
    DeploymentError::Runtime(explain_failure(error.to_string()))
}

fn agent_runtime(error: RuntimeCapabilityError) -> DeploymentError {
    if error.kind == RuntimeErrorKind::Cancelled {
        DeploymentError::Cancelled
    } else {
        DeploymentError::Runtime(explain_failure(error.to_string()))
    }
}

fn edge_unavailable() -> DeploymentError {
    DeploymentError::Runtime("The Edge Agent is disconnected or unavailable.".to_owned())
}

fn verified_adopted_reference(
    inspection: &Value,
    id: &str,
    image_id: &str,
    expected: &str,
) -> bool {
    use crate::connectors::containers::inspection::verified_image_reference;
    use citadel_platforms::image_reference::canonical_reference;
    verified_image_reference(inspection, id, image_id)
        .is_some_and(|original| canonical_reference(original) == expected)
}

fn adopted_repository_digest(digests: &[String], expected: &str) -> Option<String> {
    use citadel_platforms::image_reference::repository;
    let repo = repository(expected)?;
    let mut matching = digests.iter().filter_map(|value| {
        let (_, digest) = value.rsplit_once('@')?;
        (repository(value)? == repo && immutable_image(digest)).then_some(digest)
    });
    let first = matching.next()?;
    matching.all(|d| d == first).then(|| first.to_owned())
}

fn storage(error: sqlx::Error) -> DeploymentError {
    DeploymentError::Storage(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_deployments::{DeploymentImageInfo, DeploymentSpec, UpdateBehavior};
    use citadel_docker::client::deployments::observed_container_state;

    #[test]
    fn adopted_images_require_the_linked_container_and_its_original_registry_tag() {
        let inspection = json!({"id":"container","image":"image","config":{"image":"nginx"}});
        let reference = "docker.io/library/nginx:latest";
        assert!(verified_adopted_reference(
            &inspection,
            "container",
            "image",
            reference
        ));
        for (id, image, target) in [
            ("replacement", "image", reference),
            ("container", "replacement", reference),
            ("container", "image", "docker.io/library/nginx:alpine"),
            ("container", "image", "docker.io/acme/nginx:latest"),
            (
                "container",
                "image",
                "registry.example.com/library/nginx:latest",
            ),
        ] {
            assert!(!verified_adopted_reference(&inspection, id, image, target));
        }
    }

    #[test]
    fn classic_docker_requires_an_unambiguous_adopted_repository_digest() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let mut digests = vec![format!("other@{digest}"), "nginx@sha256:short".into()];
        assert!(adopted_repository_digest(&digests, "nginx:latest").is_none());
        digests.push(format!("nginx@{digest}"));
        digests.push(format!("docker.io/library/nginx@{digest}"));
        assert_eq!(
            adopted_repository_digest(&digests, "nginx:latest"),
            Some(digest)
        );
        digests.push(format!("nginx@sha256:{}", "b".repeat(64)));
        assert!(adopted_repository_digest(&digests, "nginx:latest").is_none());
    }

    #[test]
    fn stopped_recovery_checks_docker_and_agent_inspections() {
        use citadel_docker::containers::inspection::map_inspection;
        use citadel_platforms::security::{PolicyMode, WorkloadPolicy};
        use serde_json::json;

        let mut policy = WorkloadPolicy::default();
        assert!(enforces_private_cgroup(&policy));
        policy.mode = PolicyMode::Evaluate;
        assert!(!enforces_private_cgroup(&policy));
        for raw in [
            json!({"Id":"id","State":{"Status":"created","Running":false,"Error":""},"HostConfig":{"CgroupnsMode":"private"}}),
            json!({"id":"id","state":{"status":1,"running":false},"host_config":{"cgroupns_mode":"private"}}),
        ] {
            let mut inspection = map_inspection(raw, "id").unwrap();
            assert!(
                verified_stopped_container(&inspection, true),
                "{inspection}"
            );
            inspection["hostConfig"]["cgroupnsMode"] = json!("host");
            assert!(!verified_stopped_container(&inspection, true));
            assert!(verified_stopped_container(&inspection, false));
            inspection["hostConfig"] = Value::Null;
            assert!(!verified_stopped_container(&inspection, true));
            inspection["state"]["error"] = json!("start failed");
            assert!(!verified_stopped_container(&inspection, false));
            inspection["state"]["error"] = Value::Null;
            inspection["state"]["running"] = json!(true);
            assert!(!verified_stopped_container(&inspection, false));
        }
    }

    #[test]
    fn recovery_requires_both_the_deployment_and_this_apply_version() {
        let owner = String::from("deployment");
        let previous = String::from("11");
        let current = String::from("12");
        assert!(!matches_apply(Some(&owner), None, &owner, &current));
        assert!(!matches_apply(
            Some(&owner),
            Some(&previous),
            &owner,
            &current
        ));
        assert!(!matches_apply(None, Some(&current), &owner, &current));
        assert!(matches_apply(
            Some(&owner),
            Some(&current),
            &owner,
            &current
        ));
    }

    fn command() -> RuntimeDeploymentCommand {
        RuntimeDeploymentCommand {
            create_only: false,
            no_new_privileges: false,
            private_cgroup_namespace: false,
            deployment_id: Uuid::from_u128(0x1234),
            name: "web".to_owned(),
            image_id: "sha256:image".to_owned(),
            spec: DeploymentSpec {
                image: DeploymentImageInfo::Local {
                    image_id: Uuid::from_u128(0x99).to_string(),
                },
                update_behavior: UpdateBehavior::Disabled,
                life_cycle_spec: None,
                resource_spec: None,
                security_spec: None,
                labels: None,
                ports: Some(vec!["8080:80/tcp".to_owned(), "53/udp".to_owned()]),
                volumes: Some(vec!["data:/data:ro".to_owned()]),
                networks: Some(vec!["frontend".to_owned()]),
                command: Some(vec!["nginx".to_owned()]),
                config_files: None,
                sops: None,
                environment_import: Vec::new(),
                environment_variables: Some(vec!["IGNORED=source".to_owned()]),
            },
            environment_variables: vec!["ACTIVE=resolved".to_owned()],
        }
    }

    #[test]
    fn host_network_uses_docker_host_mode_and_excludes_other_networks() {
        let mut command = command();
        command.spec.networks = Some(vec!["host".into()]);
        assert_eq!(
            docker_create_body(&command).unwrap()["HostConfig"]["NetworkMode"],
            "host"
        );
        command
            .spec
            .networks
            .as_mut()
            .unwrap()
            .push("bridge".into());
        assert!(docker_create_body(&command).is_err());
    }

    #[test]
    fn deployment_body_only_pins_the_cgroup_namespace_when_required() {
        let mut command = command();
        assert!(
            docker_create_body(&command).unwrap()["HostConfig"]
                .get("CgroupnsMode")
                .is_none()
        );
        command.private_cgroup_namespace = true;
        assert_eq!(
            docker_create_body(&command).unwrap()["HostConfig"]["CgroupnsMode"],
            "private"
        );
    }

    #[test]
    fn create_body_maps_runtime_values_and_ownership_without_source_environment() {
        let body = docker_create_body(&command()).unwrap();

        assert_eq!(body["Image"], "sha256:image");
        assert_eq!(body["Env"][0], "ACTIVE=resolved");
        assert!(body.to_string().find("IGNORED=source").is_none());
        assert_eq!(body["ExposedPorts"]["80/tcp"], json!({}));
        assert_eq!(
            body["HostConfig"]["PortBindings"]["80/tcp"][0]["HostPort"],
            "8080"
        );
        assert_eq!(body["HostConfig"]["Mounts"][0]["Type"], "volume");
        assert_eq!(body["HostConfig"]["Mounts"][0]["ReadOnly"], true);
        assert_eq!(body["HostConfig"]["Memory"], 0);
        assert_eq!(body["HostConfig"]["NanoCpus"], 0);
        assert_eq!(
            body["Labels"][DEPLOYMENT_LABEL],
            Uuid::from_u128(0x1234).to_string()
        );
        assert_eq!(body["Labels"][MANAGED_LABEL], "true");
    }

    #[test]
    fn image_reference_qualification_preserves_ports_and_adds_default_tag() {
        assert_eq!(
            citadel_platforms::image_reference::qualify_reference("hub.docker.com", None, "nginx")
                .unwrap(),
            "nginx:latest"
        );
        assert_eq!(
            citadel_platforms::image_reference::qualify_reference(
                "registry.example:5000",
                None,
                "team/web"
            )
            .unwrap(),
            "registry.example:5000/team/web:latest"
        );
        assert_eq!(
            tag_repository("registry.example:5000/team/web:1.2"),
            "registry.example:5000/team/web"
        );
        let selected = find_image(
            "team/web:latest",
            [
                (
                    "sha256:old".to_owned(),
                    vec!["team/web:old".to_owned()],
                    vec!["team/web@sha256:old".to_owned()],
                ),
                (
                    "sha256:current".to_owned(),
                    vec!["team/web:latest".to_owned()],
                    vec!["team/web@sha256:current".to_owned()],
                ),
            ],
        )
        .unwrap();
        assert_eq!(selected.docker_image_id, "sha256:current");
    }

    #[test]
    fn malformed_port_and_mount_are_rejected_before_docker_is_called() {
        assert!(parse_port("abc:80").is_err());
        assert!(parse_port("80/http").is_err());
        assert!(parse_mount("data:relative").is_err());
        assert!(parse_mount("a:/data:ro:extra").is_err());
    }

    #[test]
    fn container_health_takes_precedence_over_the_running_flag() {
        let mut state = citadel_docker::client::projection::ContainerState {
            running: true,
            health: Some(citadel_docker::client::projection::ContainerHealth {
                status: "starting".to_owned(),
            }),
            ..Default::default()
        };

        assert_eq!(observed_container_state(&state), None);
        state.health.as_mut().unwrap().status = "unhealthy".to_owned();
        assert_eq!(
            observed_container_state(&state),
            Some(RuntimeContainerState::Exited)
        );
        state.health.as_mut().unwrap().status = "healthy".to_owned();
        assert_eq!(
            observed_container_state(&state),
            Some(RuntimeContainerState::Running)
        );
        assert_eq!(
            container_summary_state("running", "Up 30 seconds (unhealthy)"),
            RuntimeContainerState::Exited
        );
    }
}
