use super::{Runtime, stack_source};
use citadel_contracts::citadel::stacks::v1::{
    HostFilesError, HostFilesRequest, HostFilesResponse, StackApplyEventType, StackApplyRequest,
    StackApplyResponse, host_files_response::Result as HostResult,
    stack_service_server::StackService,
};
use citadel_docker::stacks::LocalStackApply;
use citadel_stacks::{StackCommand, StackOrchestrationMode, StackProgress, StackReleaseStatus};
use futures_util::stream::BoxStream;
use tonic::{Request, Response, Status};
#[cfg(all(test, unix))]
mod tests;
#[tonic::async_trait]
impl StackService for Runtime {
    async fn host_files(
        &self,
        request: Request<HostFilesRequest>,
    ) -> Result<Response<HostFilesResponse>, Status> {
        use citadel_stacks::StackError;
        let request = request.into_inner();
        let platform = self
            .host_platform
            .ok_or_else(|| Status::permission_denied("Host files require a Platform Agent"))?;
        if platform.is_nil() || request.platform_id.parse() != Ok(platform) {
            return Err(Status::permission_denied("Incorrect host file target"));
        }
        let _slot = self
            .mutations
            .try_acquire()
            .map_err(|_| Status::resource_exhausted("Agent operation limit reached"))?;
        let operation = serde_json::from_slice(&request.operation_json)
            .map_err(|_| Status::invalid_argument("Invalid Host file operation"))?;
        let cancel = self.shutdown.child_token();
        let _guard = cancel.clone().drop_guard();
        // Keep path names, file contents and arbitrary executor errors out of gRPC status and logs.
        let result =
            match citadel_docker::stacks::host::execute(&self.docker, operation, &cancel).await {
                Ok(snapshot) => HostResult::SnapshotJson(
                    serde_json::to_vec(&snapshot)
                        .map_err(|_| Status::internal("Cannot encode host file response"))?,
                ),
                Err(StackError::Conflict(_)) => HostResult::Error(HostFilesError::Conflict.into()),
                Err(StackError::Validation(_)) => HostResult::Error(HostFilesError::Invalid.into()),
                Err(StackError::NotFound) => HostResult::Error(HostFilesError::Missing.into()),
                Err(StackError::Forbidden) => HostResult::Error(HostFilesError::Forbidden.into()),
                Err(StackError::Cancelled) => {
                    return Err(Status::cancelled("Host file operation cancelled"));
                }
                Err(_) => return Err(Status::unavailable("Host files unavailable")),
            };
        Ok(Response::new(HostFilesResponse {
            result: Some(result),
        }))
    }

    type ApplyWithAdmissionStream = BoxStream<'static, Result<StackApplyResponse, Status>>;
    async fn apply_with_admission(
        &self,
        r: Request<StackApplyRequest>,
    ) -> Result<Response<Self::ApplyWithAdmissionStream>, Status> {
        let r = r.into_inner();
        if r.host_selection_json.is_some() && self.host_platform.is_none() {
            return Err(Status::permission_denied(
                "Host files require a Platform Agent",
            ));
        }
        let permit = self
            .mutations
            .clone()
            .try_acquire_owned()
            .map_err(|_| Status::resource_exhausted("Agent mutation limit reached"))?;
        let stack_root = self.stack_root.clone();
        let (r, prepared) = tokio::task::spawn_blocking(move || {
            let prepared = stack_source::prepare_admitted(&r, &stack_root, Some(permit))?;
            Ok::<_, Status>((r, prepared))
        })
        .await
        .map_err(|_| Status::internal("Stack preparation task failed"))??;
        let command = |v: citadel_contracts::citadel::stacks::v1::StackCommand| StackCommand {
            commands: v.commands,
            path: if v.path.trim().is_empty() {
                ".".into()
            } else {
                v.path
            },
        };
        let admission: citadel_platforms::security::WorkloadAdmission =
            serde_json::from_str(&r.workload_admission_json).map_err(|_| {
                Status::invalid_argument("A valid Platform workload policy is required.")
            })?;
        admission
            .policy
            .validate()
            .map_err(Status::invalid_argument)?;
        let runtime = LocalStackApply {
            admission,
            docker: self.docker_cli.clone(),
            client: self.docker.clone(),
            project_name: r
                .project_name
                .as_ref()
                .filter(|v| !v.is_empty())
                .unwrap_or(&r.stack_name)
                .clone(),
            orchestration: if r.orchestration_mode == 1 {
                StackOrchestrationMode::DockerSwarm
            } else {
                StackOrchestrationMode::DockerCompose
            },
            destroy_before_deploy: r.destroy_before_deploy,
            pre_deploy: r.pre_deploy.map(command),
            post_deploy: r.post_deploy.map(command),
            service_names: r.service_names,
            pull_images: r.pull_images,
        };
        let cancel = self.shutdown.child_token();
        let guard = cancel.clone().drop_guard();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let mut secrets: Vec<_> = r.secret_files.into_iter().map(|v| v.content).collect();
        secrets.extend(r.registry_auth.iter().cloned());
        secrets.extend(
            r.environment_variables
                .iter()
                .filter_map(|v| v.split_once('=').map(|(_, v)| v.to_owned())),
        );
        let progress = StackProgress::new(tx, secrets, cancel.clone());
        Ok(Response::new(Box::pin(async_stream::try_stream! {
            let _guard=guard;
            let outcome={
                let operation=runtime.apply_directory(&prepared.root,&prepared.source,&prepared.environment,r.registry_auth.as_deref().map(|auth|(r.registry_host.as_deref().filter(|v|!v.is_empty()).unwrap_or("docker.io"),auth,r.registry_namespace.as_deref())),r.convert_compose_project_to_swarm,&cancel,Some(&progress));
                tokio::pin!(operation);
                let result=loop{tokio::select!{result=&mut operation=>break result,Some(item)=rx.recv()=>yield event(item)}};
                while let Ok(item)=rx.try_recv(){yield event(item);}
                result
            };
            match outcome{
                Ok(result)=>{
                    if result.status==StackReleaseStatus::Healthy && r.orchestration_mode==0 {
                        let _retained = tokio::task::spawn_blocking(move || {
                            let mut prepared = prepared;
                            prepared.retain_secrets();
                            prepared
                        }).await.map_err(|_| Status::internal("Stack secret retention task failed"))?;
                    }
                    // Private progress omits the terminal denial. Only a rule on the
                    // completion proves rejection before rollout, never a warning.
                    let policy_rule_json = result.messages.last()
                        .filter(|item| item.event_type == citadel_stacks::StackApplyEventType::CommandCompleted)
                        .and_then(|item| item.policy_rule.as_ref())
                        .and_then(|rule| serde_json::to_string(rule).ok());
                    yield StackApplyResponse {
                        r#type: StackApplyEventType::CommandCompleted as i32,
                        policy_rule_json,
                        exit_code: Some(if result.status == StackReleaseStatus::Healthy { 0 } else { 1 }),
                        stack_status: Some(result.status.as_str().into()),
                        ..Default::default()
                    };
                }
                Err(citadel_stacks::StackError::Cancelled)=>Err(Status::cancelled("Stack apply cancelled"))?,
                Err(citadel_stacks::StackError::Validation(message)) => {
                    yield StackApplyResponse {
                        r#type: StackApplyEventType::PreflightRejected as i32,
                        message: Some(message),
                        exit_code: Some(1),
                        stack_status: Some("Failed".into()),
                        ..Default::default()
                    };
                }
                Err(error)=>{
                    yield StackApplyResponse{policy_service:None,policy_rule_json:None,r#type:2,message:Some(error.to_string()),exit_code:None,stack_status:None};
                    yield StackApplyResponse{policy_service:None,policy_rule_json:None,r#type:4,message:None,exit_code:Some(1),stack_status:Some("Failed".into())};
                }
            }
        })))
    }
}
fn event(v: citadel_stacks::StackProgressItem) -> StackApplyResponse {
    StackApplyResponse {
        r#type: match v.event_type {
            citadel_stacks::StackApplyEventType::Unknown => 0,
            citadel_stacks::StackApplyEventType::StdOut => 1,
            citadel_stacks::StackApplyEventType::StdErr => 2,
            citadel_stacks::StackApplyEventType::PolicyFinding => 5,
            citadel_stacks::StackApplyEventType::SystemMessage => 3,
            citadel_stacks::StackApplyEventType::CommandCompleted => 4,
        },
        policy_service: v.service,
        policy_rule_json: v
            .policy_rule
            .and_then(|rule| serde_json::to_string(&rule).ok()),
        message: v.message,
        exit_code: v.exit_code,
        stack_status: v.stack_status.map(|v| v.as_str().into()),
    }
}
