use super::*;
use citadel_contracts::citadel::{
    containers::v1::InspectContainerRequest, shared_models::v1::InspectContainerResponse,
};

pub(crate) fn container_metadata_request(observe_health: bool) -> ListContainersRequest {
    ListContainersRequest {
        all: Some(true),
        size: Some(false),
        metadata_only: true,
        observe_health,
        ..Default::default()
    }
}

impl AgentClient {
    pub async fn container_processes(
        &self,
        id: &str,
        cancellation: &CancellationToken,
    ) -> Result<
        citadel_contracts::citadel::containers::v1::ContainerProcessesResponse,
        RuntimeCapabilityError,
    > {
        self.retry_unary(cancellation, || async {
            let request = self.signer.sign(
                InspectContainerRequest {
                    container_id: id.into(),
                    ..Default::default()
                },
                "/citadel.containers.v1.ContainerService/Processes",
                Some(self.operation_timeout),
            )?;
            self.container_client()
                .processes(request)
                .await
                .map(|response| response.into_inner())
                .map_err(normalize_status)
        })
        .await
    }

    pub async fn inspect_container(
        &self,
        id: &str,
        cancellation: &CancellationToken,
    ) -> Result<InspectContainerResponse, RuntimeCapabilityError> {
        self.inspect_container_with_policy(id, None, cancellation)
            .await
    }
    pub async fn check_container_batch(
        &self,
        batch: &citadel_contracts::citadel::containers::v1::CheckAdmissionRequest,
        cancellation: &CancellationToken,
    ) -> Result<
        citadel_contracts::citadel::containers::v1::CheckAdmissionResponse,
        RuntimeCapabilityError,
    > {
        self.retry_unary(cancellation, || async {
            let request = self.signer.sign(
                batch.clone(),
                "/citadel.containers.v1.ContainerService/CheckAdmission",
                Some(self.operation_timeout),
            )?;
            self.container_client()
                .check_admission(request)
                .await
                .map(|r| r.into_inner())
                .map_err(normalize_status)
        })
        .await
    }
    pub async fn inspect_container_with_policy(
        &self,
        id: &str,
        policy: Option<&str>,
        cancellation: &CancellationToken,
    ) -> Result<InspectContainerResponse, RuntimeCapabilityError> {
        self.retry_unary(cancellation, || async {
            let request = self.signer.sign(
                InspectContainerRequest {
                    container_id: id.into(),
                    workload_admission_json: policy.map(str::to_owned),
                },
                "/citadel.containers.v1.ContainerService/Inspect",
                Some(self.operation_timeout),
            )?;
            self.container_client()
                .inspect(request)
                .await
                .map(|response| response.into_inner())
                .map_err(normalize_status)
        })
        .await
    }
}

impl AgentClient {
    pub(crate) async fn observe_policy(
        &self,
        request: citadel_contracts::citadel::shared_models::v1::WorkloadObservationRequest,
        template: bool,
        cancel: &CancellationToken,
    ) -> Result<
        citadel_contracts::citadel::shared_models::v1::WorkloadObservation,
        RuntimeCapabilityError,
    > {
        self.retry_unary(cancel, || async {
            let path = if template {
                "/citadel.swarm.v1.SwarmService/ObservePolicy"
            } else {
                "/citadel.containers.v1.ContainerService/ObservePolicy"
            };
            let signed = self
                .signer
                .sign(request.clone(), path, Some(self.operation_timeout))?;
            let response = if template {
                self.swarm_client().observe_policy(signed).await
            } else {
                self.container_client().observe_policy(signed).await
            };
            response.map(|r| r.into_inner()).map_err(normalize_status)
        })
        .await
    }
}
