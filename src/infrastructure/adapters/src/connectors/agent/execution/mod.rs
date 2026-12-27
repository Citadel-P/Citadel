//! Execution operations shared by direct and inbound Agents. Both use the
//! canonical protobuf messages; Edge changes delivery, not the payload model.
mod scripts;
use crate::connectors::agent::client::AgentBinaryExecOutput;
use crate::connectors::agent::client::AgentClient;
use crate::connectors::agent::client::AgentContainerAction;
use crate::connectors::edge::EdgeError;
use crate::connectors::edge::EdgeSession;
use citadel_contracts::citadel::{
    containers::v1::{
        ContainerIds, CreateContainerRequest, CreateContainerResponse, DeleteContainerRequest,
        ExecBinaryRequest, ExecServerMessage, ListContainersRequest, OptionChain,
        exec_server_message,
    },
    edge::v1::EdgeCommandKind,
};
use citadel_platforms::{ImageInventoryPort, NetworkMutationPort};
use citadel_platforms::{RuntimeCapabilityError, RuntimeErrorKind};
use prost::Message;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) enum AgentExecutionClient {
    Direct(Arc<AgentClient>),
    Edge(Arc<EdgeSession>),
}
impl AgentExecutionClient {
    #[cfg(target_os = "linux")]
    pub(crate) async fn read_host_source(
        &self,
        target: &citadel_stacks::host::Target,
        operation: citadel_docker::stacks::host_sources::Read,
        cancel: &CancellationToken,
    ) -> Result<citadel_docker::stacks::host_sources::Reply, citadel_stacks::StackError> {
        use citadel_docker::stacks::host_sources::Reply;
        use citadel_platforms::edge_management::{EdgeTarget, IngressTransport};
        use citadel_stacks::StackError;
        let session = match self {
            Self::Direct(_) => String::new(),
            Self::Edge(session)
                if !session.is_closed()
                    && session.target == EdgeTarget::platform(target.platform)
                    && session
                        .connection
                        .as_ref()
                        .is_some_and(|c| matches!(c.transport, IngressTransport::Tls { .. })) =>
            {
                session.id.to_string()
            }
            _ => return Err(StackError::Forbidden),
        };
        let request = operation.to_request(
            target.platform,
            &target.daemon,
            &session,
            &target.directories,
        )?;
        let id = request.request_id.clone();
        let action = request.action;
        drop(operation);
        let response = match self {
            Self::Direct(client) => client.read_host_source(request, cancel).await?,
            Self::Edge(active) => {
                let response = unary(
                    active,
                    EdgeCommandKind::StackReadHostSource,
                    request,
                    cancel,
                )
                .await
                .map_err(|_| StackError::ProjectIdentityChanged)?;
                if active.is_closed() {
                    return Err(StackError::ProjectIdentityChanged);
                }
                response
            }
        };
        Reply::from_response(response, action, &id, &session)
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn mutate_host_stack(
        &self,
        target: &citadel_stacks::host::Target,
        operation: citadel_docker::stacks::host_sources::mutation::Mutation,
        job: uuid::Uuid,
        fence: uuid::Uuid,
        cancel: &CancellationToken,
    ) -> Result<
        citadel_docker::stacks::host_sources::mutation::Completion,
        citadel_stacks::StackError,
    > {
        use citadel_contracts::citadel::stacks::v1::HostMutationResponse;
        use citadel_docker::stacks::host_sources::mutation::validate_response;
        use citadel_platforms::edge_management::{EdgeTarget, IngressTransport};
        use citadel_stacks::StackError;
        if !citadel_stacks::host::HOST_INTEGRATION {
            return Err(StackError::Forbidden);
        }
        let session = match self {
            Self::Direct(_) => String::new(),
            Self::Edge(session)
                if !session.is_closed()
                    && session.target == EdgeTarget::platform(target.platform)
                    && session
                        .connection
                        .as_ref()
                        .is_some_and(|c| matches!(c.transport, IngressTransport::Tls { .. })) =>
            {
                session.id.to_string()
            }
            _ => return Err(StackError::Forbidden),
        };

        let (mut header, plan) = operation.prepare(target, job, fence, session)?;
        drop(operation);
        let mut plan = Some(plan);
        for execute in [false, true] {
            let mut request = header.clone();
            if execute {
                request.plan = plan.take().ok_or(StackError::Forbidden)?;
            }
            let response: HostMutationResponse = match self {
                Self::Direct(client) => client.mutate_host_stack(request, cancel).await?,
                Self::Edge(active) => {
                    if active.is_closed() {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    let reply = unary(
                        active,
                        EdgeCommandKind::StackMutateHostStack,
                        request,
                        cancel,
                    )
                    .await
                    .map_err(|_| StackError::ProjectIdentityChanged)?;
                    if active.is_closed() {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    reply
                }
            };
            validate_response(&header, &response)?;
            if execute {
                return serde_json::from_slice(&response.result)
                    .map_err(|_| StackError::ProjectIdentityChanged);
            }
            header.challenge = response.challenge;
        }
        Err(StackError::ProjectIdentityChanged)
    }

    pub async fn check_build_host(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<
        citadel_contracts::citadel::images::v1::CheckBuildHostResponse,
        RuntimeCapabilityError,
    > {
        match self {
            Self::Direct(client) => client.check_build_host(cancellation).await,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::ImageCheckBuildHost,
                    (),
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn reconcile_build(
        &self,
        request: citadel_contracts::citadel::images::v1::ReconcileBuildRequest,
        cancellation: &CancellationToken,
    ) -> Result<
        citadel_contracts::citadel::images::v1::ReconcileBuildResponse,
        RuntimeCapabilityError,
    > {
        match self {
            Self::Direct(client) => client.reconcile_build(request, cancellation).await,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::ImageReconcileBuild,
                    request,
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn reserve_data(
        &self,
        request: citadel_contracts::citadel::images::v1::DataOperationRequest,
        cancellation: &CancellationToken,
    ) -> Result<citadel_contracts::citadel::images::v1::DataAdmissionResponse, RuntimeCapabilityError>
    {
        match self {
            Self::Direct(client) => client.reserve_data(request, cancellation).await,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::ImageReserveData,
                    request,
                    cancellation,
                )
                .await
            }
        }
    }
    pub async fn reconcile_data(
        &self,
        request: citadel_contracts::citadel::images::v1::DataOperationRequest,
        cancellation: &CancellationToken,
    ) -> Result<
        citadel_contracts::citadel::images::v1::ReconcileBuildResponse,
        RuntimeCapabilityError,
    > {
        match self {
            Self::Direct(client) => client.reconcile_data(request, cancellation).await,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::ImageReconcileData,
                    request,
                    cancellation,
                )
                .await
            }
        }
    }
    pub async fn runtime_image(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<String, RuntimeCapabilityError> {
        let info = match self {
            Self::Direct(client) => client.platform_info(cancellation).await?,
            Self::Edge(session) => {
                unary::<_, citadel_contracts::citadel::shared_models::v1::PlatformInfoResponse>(
                    session,
                    EdgeCommandKind::PlatformGetInfo,
                    (),
                    cancellation,
                )
                .await?
            }
        };
        Ok(info.agent_runtime_image)
    }

    pub async fn verify_deployment_admission(
        &self,
        image_id: String,
        config_contents: std::collections::HashMap<String, String>,
        sources: Vec<String>,
        cancellation: &CancellationToken,
    ) -> Result<(), RuntimeCapabilityError> {
        let req = citadel_contracts::citadel::deployments::v1::VerifyDeploymentAdmissionRequest {
            sources,
            image_id,
            config_contents,
        };
        match self {
            Self::Direct(client) => client.verify_deployment_admission(req, cancellation).await,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::DeploymentVerifyAdmission,
                    req,
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn apply_deployment(
        &self,
        command: &citadel_deployments::RuntimeDeploymentCommand,
        cancellation: &CancellationToken,
    ) -> Result<citadel_deployments::RuntimeDeploymentResult, RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => client.apply_deployment(command, cancellation).await,
            Self::Edge(session) => {
                let response = unary(
                    session,
                    EdgeCommandKind::DeploymentApplyWithAdmission,
                    crate::connectors::agent::client::workloads::deployment_request(command),
                    cancellation,
                )
                .await?;
                Ok(
                    crate::connectors::agent::client::workloads::deployment_result(
                        command, response,
                    ),
                )
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn apply_stack(
        &self,
        admission: &citadel_platforms::security::WorkloadAdmission,
        claim: &citadel_stacks::StackOperationClaim,
        source: &citadel_stacks::StackApplySource,
        environment: &[String],
        registry: Option<&crate::connectors::agent::client::AgentStackRegistry>,
        cancellation: &CancellationToken,
        progress: Option<&citadel_stacks::StackProgress>,
    ) -> Result<citadel_stacks::StackRuntimeResult, citadel_stacks::StackError> {
        match self {
            Self::Direct(client) => {
                client
                    .apply_stack(
                        admission,
                        claim,
                        source,
                        environment,
                        registry,
                        cancellation,
                        progress,
                    )
                    .await
            }
            Self::Edge(session) => {
                let frames =
                    stream::<_, citadel_contracts::citadel::stacks::v1::StackApplyResponse>(
                        session,
                        EdgeCommandKind::StackApplyWithAdmissionStream,
                        crate::connectors::agent::client::workloads::stack_request(
                            admission,
                            claim,
                            source,
                            environment,
                            registry,
                        ),
                        cancellation,
                    )
                    .map_err(crate::connectors::agent::client::workloads::stack_transport_error)?;
                crate::connectors::agent::client::workloads::consume_stack_stream(
                    frames,
                    cancellation,
                    progress,
                )
                .await
            }
        }
    }

    pub async fn pull_deployment_image(
        &self,
        reference: &str,
        auth: Option<String>,
        cancellation: &CancellationToken,
    ) -> Result<(), RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => {
                client
                    .pull_deployment_image(reference, auth, cancellation)
                    .await
            }
            Self::Edge(session) => {
                use citadel_contracts::citadel::images::v1::{PullImageRequest, PullImageResponse};
                let frames = stream::<_, PullImageResponse>(
                    session,
                    EdgeCommandKind::ImagePullStream,
                    PullImageRequest {
                        from_image: reference.into(),
                        auth,
                        ..Default::default()
                    },
                    cancellation,
                )?;
                crate::connectors::agent::client::images::consume_image_pull_stream(
                    frames,
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn image_digests(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<std::collections::BTreeMap<String, Vec<String>>, RuntimeCapabilityError> {
        use citadel_contracts::citadel::images::v1::ListImagesRequest;
        let response = match self {
            Self::Direct(client) => client.image_digests(cancellation).await?,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::ImageList,
                    ListImagesRequest {
                        identity_only: true,
                    },
                    cancellation,
                )
                .await?
            }
        };
        Ok(response
            .images
            .into_iter()
            .map(|image| (image.id, image.repo_digests))
            .collect())
    }

    pub async fn list_images(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<citadel_platforms::RuntimeImageSummary>, RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => client.list_images(cancellation).await,
            Self::Edge(session) => {
                crate::connectors::edge::EdgeRuntime {
                    session: session.clone(),
                }
                .list_images(cancellation)
                .await
            }
        }
    }

    pub async fn list_containers(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<citadel_platforms::RuntimeContainerSummary>, RuntimeCapabilityError> {
        self.list_container_metadata(
            super::client::container_metadata_request(false),
            cancellation,
        )
        .await
    }

    pub async fn list_containers_by_label(
        &self,
        label: &str,
        cancellation: &CancellationToken,
    ) -> Result<Vec<citadel_platforms::RuntimeContainerSummary>, RuntimeCapabilityError> {
        self.list_containers_by_label_limit(label, None, cancellation)
            .await
    }

    pub(crate) async fn list_containers_by_label_limit(
        &self,
        label: &str,
        limit: Option<i32>,
        cancellation: &CancellationToken,
    ) -> Result<Vec<citadel_platforms::RuntimeContainerSummary>, RuntimeCapabilityError> {
        self.list_containers_filtered("label", label, limit, cancellation)
            .await
    }

    pub(crate) async fn list_containers_filtered(
        &self,
        key: &str,
        filter: &str,
        limit: Option<i32>,
        cancellation: &CancellationToken,
    ) -> Result<Vec<citadel_platforms::RuntimeContainerSummary>, RuntimeCapabilityError> {
        let mut request = super::client::container_metadata_request(false);
        request.limit = limit;
        request.filters.insert(
            key.into(),
            OptionChain {
                options: [(filter.to_owned(), true)].into(),
            },
        );
        self.list_container_metadata(request, cancellation).await
    }

    async fn list_container_metadata(
        &self,
        request: ListContainersRequest,
        cancellation: &CancellationToken,
    ) -> Result<Vec<citadel_platforms::RuntimeContainerSummary>, RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => client.list_container_metadata(request, cancellation).await,
            Self::Edge(session) => {
                crate::connectors::edge::EdgeRuntime {
                    session: session.clone(),
                }
                .list_container_metadata(request, cancellation)
                .await
            }
        }
    }

    pub async fn delete_network(
        &self,
        id: &str,
        cancellation: &CancellationToken,
    ) -> Result<(), RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => client.delete_network(id, cancellation).await,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::NetworkDelete,
                    citadel_contracts::citadel::networks::v1::DeleteNetworkRequest {
                        ids: vec![id.into()],
                    },
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn inspect_managed_swarm_service(
        &self,
        id: &str,
        cancellation: &CancellationToken,
    ) -> Result<citadel_contracts::citadel::swarm::v1::SwarmServiceMessage, RuntimeCapabilityError>
    {
        match self {
            Self::Direct(client) => client.inspect_managed_swarm_service(id, cancellation).await,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::SwarmServiceInspect,
                    citadel_contracts::citadel::swarm::v1::InspectSwarmServiceRequest {
                        service_id: id.into(),
                    },
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn prepare_or_create_swarm_service(
        &self,
        request: citadel_contracts::citadel::swarm::v1::CreateManagedSwarmServiceRequest,
        cancellation: &CancellationToken,
    ) -> Result<
        citadel_contracts::citadel::swarm::v1::SwarmServiceMutationResponse,
        RuntimeCapabilityError,
    > {
        match self {
            Self::Direct(client) => {
                client
                    .prepare_or_create_swarm_service(request, cancellation)
                    .await
            }
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::SwarmServicePrepareOrCreate,
                    request,
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn prepare_or_update_swarm_service(
        &self,
        request: citadel_contracts::citadel::swarm::v1::UpdateManagedSwarmServiceRequest,
        cancellation: &CancellationToken,
    ) -> Result<
        citadel_contracts::citadel::swarm::v1::SwarmServiceMutationResponse,
        RuntimeCapabilityError,
    > {
        match self {
            Self::Direct(client) => {
                client
                    .prepare_or_update_swarm_service(request, cancellation)
                    .await
            }
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::SwarmServicePrepareOrUpdate,
                    request,
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn delete_managed_swarm_service(
        &self,
        request: citadel_contracts::citadel::swarm::v1::DeleteManagedSwarmServiceRequest,
        cancellation: &CancellationToken,
    ) -> Result<(), RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => {
                client
                    .delete_managed_swarm_service(request, cancellation)
                    .await
            }
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::SwarmServiceDelete,
                    request,
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn create_volume(
        &self,
        input: &citadel_platforms::CreateRuntimeVolume,
        cancellation: &CancellationToken,
    ) -> Result<citadel_platforms::RuntimeVolumeSummary, RuntimeCapabilityError> {
        use citadel_platforms::VolumeMutationPort;
        match self {
            Self::Direct(client) => client.create_volume(input, cancellation).await,
            Self::Edge(session) => {
                crate::connectors::edge::EdgeRuntime {
                    session: session.clone(),
                }
                .create_volume(input, cancellation)
                .await
            }
        }
    }

    pub async fn volume_metadata(
        &self,
        name: &str,
        cancellation: &CancellationToken,
    ) -> Result<citadel_platforms::RuntimeVolumeSummary, RuntimeCapabilityError> {
        use citadel_platforms::VolumeObservationPort;
        match self {
            Self::Direct(client) => {
                client
                    .observe_volume(
                        name,
                        citadel_platforms::VolumeObservation::Metadata,
                        cancellation,
                    )
                    .await
            }
            Self::Edge(session) => {
                crate::connectors::edge::EdgeRuntime {
                    session: session.clone(),
                }
                .observe_volume(
                    name,
                    citadel_platforms::VolumeObservation::Metadata,
                    cancellation,
                )
                .await
            }
        }
    }

    pub async fn volume_exists(
        &self,
        name: &str,
        cancellation: &CancellationToken,
    ) -> Result<bool, RuntimeCapabilityError> {
        let result = match self {
            Self::Direct(client) => client.named_volume_metadata(name, cancellation).await,
            Self::Edge(_) => self.volume_metadata(name, cancellation).await,
        };
        match result {
            Ok(_) => Ok(true),
            Err(error) if error.kind == RuntimeErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
    pub(crate) async fn build_image(
        &self,
        command: crate::connectors::agent::client::AgentBuildCommand,
        cancellation: &CancellationToken,
    ) -> Result<crate::connectors::agent::client::BuildStreamSummary, RuntimeCapabilityError> {
        use citadel_contracts::citadel::images::v1::{
            BuildImageRequest, BuildImageSecret, ImageBuildResponse, PushImageRequest,
        };
        let session = match self {
            Self::Direct(client) => return client.build_image(command, cancellation).await,
            Self::Edge(session) => session,
        };
        if cancellation.is_cancelled() {
            return Err(remote("Edge Build canceled."));
        }
        let timeout = Duration::from_secs(command.timeout_seconds.max(1) as u64);
        let maximum = command.maximum_log_bytes.max(1024);
        let request = BuildImageRequest {
            admission_authority_id: command.admission_authority_id.clone(),
            admission_generation: command.admission_generation,
            run_id: command.run_id.to_string(),
            attempt_id: command.attempt_id.to_string(),
            push_to_registry: command.push_to_registry,
            context_directory: ".".into(),
            dockerfile_path: command.dockerfile_path.clone(),
            tags: command.tags.clone(),
            build_args: command.build_args,
            target: command.target,
            registry_auth: command.registry_auth.clone(),
            registry_host: command.registry_host,
            timeout_seconds: command.timeout_seconds,
            max_line_bytes: 16 * 1024,
            context_archive: command.context_archive,
            dockerfile_archive_path: Some(command.dockerfile_path),
            build_secrets: command
                .secrets
                .into_iter()
                .map(|(id, value)| BuildImageSecret { id, value })
                .collect(),
        };
        let payload = request.encode_to_vec();
        drop(request);
        let mut pending = match session.command_with_preparation(
            EdgeCommandKind::ImageBuildStream,
            payload,
            timeout,
            true,
            command.preparation,
        ) {
            Ok(pending) => pending,
            Err(error) if error.capacity_busy_not_submitted() => {
                return Ok(crate::connectors::agent::client::BuildStreamSummary {
                    not_started: true,
                    ..Default::default()
                });
            }
            Err(error) => return Err(edge_error(error)),
        };
        let frames = async_stream::stream! {
            loop {
                match pending.next(cancellation).await {
                    Ok(Some(payload)) => yield ImageBuildResponse::decode(payload.as_slice()).map_err(|_| tonic::Status::data_loss("Invalid Edge Build response.")),
                    Ok(None) => break,
                    Err(error) => { yield Err(error.status()); break; }
                }
            }
        };
        let mut output = crate::connectors::agent::client::consume_image_build_stream(
            Box::pin(frames),
            maximum,
            command.output.as_ref(),
            cancellation,
        )
        .await?;
        if output.not_started {
            return Ok(output);
        }
        for reference in command
            .tags
            .into_iter()
            .filter(|_| command.push_to_registry)
        {
            let request = PushImageRequest {
                admission_authority_id: command.admission_authority_id.clone(),
                run_id: command.run_id.to_string(),
                attempt_id: command.attempt_id.to_string(),
                image_reference: reference,
                registry_auth: command.registry_auth.clone(),
            };
            let mut pending = session
                .command(
                    EdgeCommandKind::ImagePushStream,
                    request.encode_to_vec(),
                    timeout,
                    true,
                )
                .map_err(edge_error)?;
            let frames = async_stream::stream! {
                loop {
                    match pending.next(cancellation).await {
                        Ok(Some(payload)) => yield ImageBuildResponse::decode(payload.as_slice()).map_err(|_| tonic::Status::data_loss("Invalid Edge Push response.")),
                        Ok(None) => break,
                        Err(error) => { yield Err(error.status()); break; }
                    }
                }
            };
            let pushed = crate::connectors::agent::client::consume_image_build_stream(
                Box::pin(frames),
                maximum.saturating_sub(output.log_bytes),
                command.output.as_ref(),
                cancellation,
            )
            .await?;
            if pushed.not_started {
                return Err(citadel_platforms::RuntimeCapabilityError::new(
                    citadel_platforms::RuntimeErrorKind::Remote,
                    "Agent refused a push after the build started; the build will not be replayed.",
                    false,
                ));
            }
            output.merge(pushed);
        }
        Ok(output)
    }
    pub async fn create_container(
        &self,
        request: CreateContainerRequest,
        cancellation: &CancellationToken,
    ) -> Result<String, RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => client.create_container(request, cancellation).await,
            Self::Edge(session) => {
                let response: CreateContainerResponse = unary(
                    session,
                    EdgeCommandKind::ContainerCreate,
                    request,
                    cancellation,
                )
                .await?;
                if response.container_id.is_empty() || response.container_id.len() > 256 {
                    return Err(remote("Edge Agent returned an invalid Container id."));
                }
                Ok(response.container_id)
            }
        }
    }
    pub async fn delete_container(
        &self,
        id: &str,
        cancellation: &CancellationToken,
    ) -> Result<(), RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => client.delete_container(id, cancellation).await,
            Self::Edge(session) => {
                unary(
                    session,
                    EdgeCommandKind::ContainerDelete,
                    DeleteContainerRequest {
                        ids: vec![id.into()],
                        force: Some(true),
                        v: Some(true),
                        link: Some(false),
                    },
                    cancellation,
                )
                .await
            }
        }
    }
    pub async fn change_containers_state(
        &self,
        ids: &[String],
        action: AgentContainerAction,
        cancellation: &CancellationToken,
    ) -> Result<(), RuntimeCapabilityError> {
        match self {
            Self::Direct(client) => {
                client
                    .change_containers_state(ids, action, cancellation)
                    .await
            }
            Self::Edge(session) => {
                let kind = match action {
                    AgentContainerAction::Start => EdgeCommandKind::ContainerStart,
                    AgentContainerAction::Stop => EdgeCommandKind::ContainerStop,
                    AgentContainerAction::Restart => EdgeCommandKind::ContainerRestart,
                    AgentContainerAction::Pause => EdgeCommandKind::ContainerPause,
                    AgentContainerAction::Unpause => EdgeCommandKind::ContainerUnpause,
                };
                unary(
                    session,
                    kind,
                    ContainerIds { ids: ids.to_vec() },
                    cancellation,
                )
                .await
            }
        }
    }
    pub async fn exec_binary(
        &self,
        request: ExecBinaryRequest,
        timeout: Duration,
        maximum: usize,
        cancellation: &CancellationToken,
    ) -> Result<AgentBinaryExecOutput, RuntimeCapabilityError> {
        self.exec_binary_observed(request, timeout, maximum, cancellation, None)
            .await
    }
    pub(crate) async fn exec_binary_observed(
        &self,
        request: ExecBinaryRequest,
        timeout: Duration,
        maximum: usize,
        cancellation: &CancellationToken,
        output_sender: Option<tokio::sync::mpsc::Sender<citadel_execution::ProcessChunk>>,
    ) -> Result<AgentBinaryExecOutput, RuntimeCapabilityError> {
        let Self::Edge(session) = self else {
            let Self::Direct(client) = self else {
                unreachable!()
            };
            return client
                .exec_binary_observed(request, timeout, maximum, cancellation, output_sender)
                .await;
        };
        if cancellation.is_cancelled() {
            return Err(remote("Edge execution canceled."));
        }
        let mut pending = session
            .command(
                EdgeCommandKind::ContainerExecBinary,
                request.encode_to_vec(),
                timeout,
                true,
            )
            .map_err(edge_error)?;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code = None;
        while let Some(payload) = pending.next(cancellation).await.map_err(edge_error)? {
            let message = ExecServerMessage::decode(payload.as_slice())
                .map_err(|_| remote("Invalid Edge execution response."))?;
            match message.msg {
                Some(exec_server_message::Msg::Output(output)) => {
                    if stdout
                        .len()
                        .saturating_add(stderr.len())
                        .saturating_add(output.data.len())
                        > maximum
                    {
                        return Err(remote("Edge execution exceeded the output limit."));
                    }
                    if output.stream == 1 {
                        stderr.extend_from_slice(&output.data);
                    } else {
                        stdout.extend_from_slice(&output.data);
                    }
                    if let Some(sender) = &output_sender {
                        let _ = sender
                            .send(citadel_execution::ProcessChunk {
                                stream: if output.stream == 1 {
                                    "stderr"
                                } else {
                                    "stdout"
                                },
                                bytes: output.data,
                            })
                            .await;
                    }
                }
                Some(exec_server_message::Msg::Exit(exit)) => exit_code = Some(exit.exit_code),
                Some(exec_server_message::Msg::Error(_)) => {
                    return Err(remote("Edge binary execution failed."));
                }
                None => {}
            }
        }
        Ok(AgentBinaryExecOutput {
            stdout,
            stderr,
            exit_code: exit_code
                .ok_or_else(|| remote("Edge execution ended without an exit code."))?,
        })
    }
}

pub(crate) async fn unary<T: Message, R: Message + Default + 'static>(
    session: &Arc<EdgeSession>,
    kind: EdgeCommandKind,
    request: T,
    cancellation: &CancellationToken,
) -> Result<R, RuntimeCapabilityError> {
    if cancellation.is_cancelled() {
        return Err(RuntimeCapabilityError::new(
            RuntimeErrorKind::Cancelled,
            "Edge command canceled.",
            false,
        ));
    }
    let mut command = session
        .command(
            kind,
            request.encode_to_vec(),
            Duration::from_secs(
                if matches!(
                    kind,
                    EdgeCommandKind::PlatformUpdateAgent
                        | EdgeCommandKind::PlatformAgentUpdateDrain
                ) {
                    450
                } else {
                    120
                },
            ),
            false,
        )
        .map_err(edge_error)?;
    let mut response = None;
    while let Some(bytes) = command.next(cancellation).await.map_err(edge_error)? {
        if response.is_some() {
            return Err(remote("Edge unary command returned multiple responses."));
        }
        response = Some(
            R::decode(bytes.as_slice())
                .map_err(|_| remote("Edge command returned invalid protobuf."))?,
        );
    }
    match response {
        Some(response) => Ok(response),
        None if std::any::TypeId::of::<R>() == std::any::TypeId::of::<()>() => Ok(R::default()),
        None => Err(remote(
            "Edge command completed without its required response.",
        )),
    }
}

pub(crate) fn stream<T: Message, R: Message + Default + Send + 'static>(
    session: &Arc<EdgeSession>,
    kind: EdgeCommandKind,
    request: T,
    cancellation: &CancellationToken,
) -> Result<
    futures_util::stream::BoxStream<'static, Result<R, tonic::Status>>,
    RuntimeCapabilityError,
> {
    if cancellation.is_cancelled() {
        return Err(RuntimeCapabilityError::new(
            RuntimeErrorKind::Cancelled,
            "Edge command canceled.",
            false,
        ));
    }
    let mut pending = session
        .command(
            kind,
            request.encode_to_vec(),
            Duration::from_secs(1800),
            true,
        )
        .map_err(edge_error)?;
    let cancellation = cancellation.clone();
    Ok(Box::pin(async_stream::stream! {
        loop {
            match pending.next(&cancellation).await {
                Ok(Some(payload)) => yield R::decode(payload.as_slice()).map_err(|_| tonic::Status::data_loss("Invalid Edge response.")),
                Ok(None) => break,
                // A terminal Edge failure can win the race with queued progress.
                // Never mistake that failure for a refusal to start Stack Apply.
                Err(error) if kind == EdgeCommandKind::StackApplyWithAdmissionStream
                    && pending.discarded_output
                    && matches!(error.status().code(), tonic::Code::InvalidArgument | tonic::Code::Unimplemented) => {
                    yield Err(tonic::Status::unknown("The Agent stopped reporting Stack deployment progress."));
                    break;
                }
                Err(error) => { yield Err(error.status()); break; }
            }
        }
    }))
}
fn remote(message: &str) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(RuntimeErrorKind::Remote, message, false)
}
fn edge_error(error: EdgeError) -> RuntimeCapabilityError {
    error.runtime()
}

#[cfg(test)]
mod tests;

mod updates;
