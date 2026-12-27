//! Direct transport and protobuf boundaries over the shared local runtime.
mod auth;
mod build_admission;
mod container_config;
mod container_mapping;
mod containers;
mod data_admission;
mod deployments;
#[cfg(test)]
mod fleet_test;
mod image_builds;
mod images;
mod networks;
#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/support/performance/mod.rs"]
mod performance_test;
mod platforms;
mod sampling;
mod scripts;
pub(crate) mod session;
mod stack_source;
mod stacks;
mod swarm;
mod swarm_mapping;
mod swarm_spec;
#[cfg(test)]
#[path = "../../tests/support/tls.rs"]
mod test_tls;
mod updates;
mod volumes;

use axum::{Router, middleware};
use citadel_agent_auth::VerifyingKey;
use citadel_contracts::citadel::{
    networks::v1::network_service_server::NetworkServiceServer,
    volumes::v1::volume_service_server::VolumeServiceServer,
};
use citadel_docker::client::DockerClient;
use citadel_docker::client::DockerError;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tonic::Status;

pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct Runtime {
    docker: DockerClient,
    samples: Arc<sampling::SharedSampler>,
    mutations: Arc<tokio::sync::Semaphore>,
    builds: build_admission::BuildAdmission,
    data: data_admission::DataAdmission,
    scripts: scripts::Admission,
    script_root: std::path::PathBuf,
    deno_path: std::ffi::OsString,
    tasks: citadel_runtime::DynamicTasks,
    heavy: Arc<tokio::sync::Semaphore>,
    heavy_capacity: usize,
    docker_cli: String,
    stack_root: std::path::PathBuf,
    shutdown: CancellationToken,
    runtime_container: Option<String>,
    #[cfg(target_os = "linux")]
    host_admission: Arc<citadel_docker::stacks::host_sources::mutation::Admission>,
    host_session: Option<(uuid::Uuid, String)>,
    update_gate: updates::Gate,
}

impl Runtime {
    pub(crate) fn new(
        docker: DockerClient,
        shutdown: CancellationToken,
        runtime_container: Option<String>,
    ) -> Self {
        let heavy = Arc::new(tokio::sync::Semaphore::new(2));
        Self {
            scripts: scripts::Admission::new(4, heavy.clone()),
            script_root: "/app/data/scripts".into(),
            deno_path: "deno".into(),
            tasks: citadel_runtime::DynamicTasks::new(shutdown.clone()),
            builds: build_admission::BuildAdmission::with_heavy(2, heavy.clone()),
            data: data_admission::DataAdmission::new(2, heavy.clone()),
            heavy,
            heavy_capacity: 2,
            mutations: Arc::new(tokio::sync::Semaphore::new(8)),
            samples: Arc::new(sampling::SharedSampler::new(docker.clone())),
            docker,
            docker_cli: "docker".into(),
            stack_root: "/app/data/stacks".into(),
            shutdown,
            runtime_container,
            #[cfg(target_os = "linux")]
            host_admission: Default::default(),
            host_session: None,
            update_gate: updates::Gate::default(),
        }
    }
    /// Command cancellation is scoped; daemon admission and sampling are shared
    /// for the Agent lifetime, including Edge session replacement.
    pub(crate) fn for_command(&self, shutdown: CancellationToken) -> Self {
        Self {
            shutdown,
            ..self.clone()
        }
    }

    pub(crate) fn with_execution_capacity(
        mut self,
        build: usize,
        data: usize,
        heavy: usize,
    ) -> Self {
        self.heavy = Arc::new(tokio::sync::Semaphore::new(heavy));
        self.heavy_capacity = heavy;
        self.builds = build_admission::BuildAdmission::with_heavy(build, self.heavy.clone());
        self.data = data_admission::DataAdmission::new(data, self.heavy.clone());
        self.scripts = scripts::Admission::new(self.scripts.limit(), self.heavy.clone());
        self
    }

    pub(crate) fn with_scripts(
        mut self,
        slots: usize,
        tasks: citadel_runtime::DynamicTasks,
    ) -> Self {
        self.scripts = scripts::Admission::new(slots, self.heavy.clone());
        self.tasks = tasks;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_build_capacity(mut self, capacity: usize) -> Self {
        self.builds = build_admission::BuildAdmission::with_heavy(capacity, self.heavy.clone());
        self
    }

    #[cfg(test)]
    pub(crate) fn with_docker_cli(mut self, executable: String) -> Self {
        self.docker_cli = executable;
        self
    }

    pub(crate) fn docker(&self) -> &DockerClient {
        &self.docker
    }

    pub(crate) fn with_host_session(mut self, platform: uuid::Uuid, session: String) -> Self {
        self.host_session = Some((platform, session));
        self
    }

    pub(crate) fn with_runtime_container(mut self, container: Option<String>) -> Self {
        self.runtime_container = container;
        self
    }
}

pub(crate) fn router(runtime: Runtime, key: VerifyingKey, audience: &str) -> Router {
    let gate = runtime.update_gate.clone();
    let verifier = auth::Verifier::new(key, audience).with_shutdown(runtime.shutdown.clone());
    tonic::service::Routes::new(citadel_contracts::citadel::containers::v1::container_service_server::ContainerServiceServer::new(runtime.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .add_service(citadel_contracts::citadel::scripts::v1::script_service_server::ScriptServiceServer::new(runtime.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .add_service(citadel_contracts::citadel::platforms::v1::platform_service_server::PlatformServiceServer::new(runtime.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .add_service(citadel_contracts::citadel::deployments::v1::deployment_service_server::DeploymentServiceServer::new(runtime.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .add_service(citadel_contracts::citadel::images::v1::image_service_server::ImageServiceServer::new(runtime.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .add_service(citadel_contracts::citadel::swarm::v1::swarm_service_server::SwarmServiceServer::new(runtime.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .add_service(citadel_contracts::citadel::stacks::v1::stack_service_server::StackServiceServer::new(runtime.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .add_service(VolumeServiceServer::new(runtime.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .add_service(NetworkServiceServer::new(runtime)
            .max_decoding_message_size(MAX_MESSAGE_BYTES).max_encoding_message_size(MAX_MESSAGE_BYTES))
        .into_axum_router()
        .layer(middleware::from_fn_with_state(gate, updates::admission))
        .layer(middleware::from_fn_with_state(Arc::new(verifier), auth::authenticate))
}

fn docker_error(error: DockerError) -> Status {
    runtime_error(citadel_docker::client::runtime::normalize_docker_error(
        error,
    ))
}

fn filters<const N: usize>(values: [(&str, Option<String>); N]) -> Option<String> {
    let values: std::collections::BTreeMap<_, _> = values
        .into_iter()
        .filter_map(|(key, value)| value.map(|value| (key, vec![value])))
        .collect();
    (!values.is_empty()).then(|| serde_json::to_string(&values).expect("string filters"))
}

fn text(value: &serde_json::Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}
fn strings(value: &serde_json::Value) -> std::collections::HashMap<String, String> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| {
            (
                key.clone(),
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            )
        })
        .collect()
}

fn runtime_error(error: citadel_platforms::RuntimeCapabilityError) -> Status {
    use citadel_platforms::RuntimeErrorKind::*;
    let code = match error.kind {
        Cancelled => tonic::Code::Cancelled,
        Timeout => tonic::Code::DeadlineExceeded,
        Authentication => tonic::Code::Unauthenticated,
        PermissionDenied => tonic::Code::PermissionDenied,
        InvalidRequest => tonic::Code::InvalidArgument,
        NotFound => tonic::Code::NotFound,
        Conflict => tonic::Code::Aborted,
        ResourceExhausted => tonic::Code::ResourceExhausted,
        Unavailable => tonic::Code::Unavailable,
        Remote => tonic::Code::DataLoss,
    };
    let mut status = Status::new(code, error.message);
    status.metadata_mut().insert(
        citadel_contracts::RUNTIME_RETRYABLE,
        if error.retryable { "true" } else { "false" }
            .parse()
            .unwrap(),
    );
    status
}
fn interval(milliseconds: i32) -> std::time::Duration {
    std::time::Duration::from_millis(if milliseconds <= 0 {
        1000
    } else {
        milliseconds.max(100) as u64
    })
}
fn version() -> String {
    crate::VERSION.to_owned()
}

#[cfg(test)]
mod runtime_audit_tests;
