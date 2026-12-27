use super::{Runtime, stack_source};
use citadel_contracts::citadel::stacks::v1::{
    StackApplyEventType, StackApplyRequest, StackApplyResponse, stack_service_server::StackService,
};
use citadel_docker::stacks::LocalStackApply;
use citadel_stacks::{StackCommand, StackOrchestrationMode, StackProgress, StackReleaseStatus};
use futures_util::stream::BoxStream;
use tonic::{Request, Response, Status};
#[cfg(all(test, unix))]
mod tests;
#[tonic::async_trait]
impl StackService for Runtime {
    async fn mutate_host_stack(
        &self,
        request: Request<citadel_contracts::citadel::stacks::v1::HostMutationRequest>,
    ) -> Result<Response<citadel_contracts::citadel::stacks::v1::HostMutationResponse>, Status>
    {
        #[cfg(not(target_os = "linux"))]
        {
            drop(request);
            Err(Status::unimplemented("Host mutations require Linux"))
        }
        #[cfg(target_os = "linux")]
        {
            use citadel_docker::stacks::host_sources::HostExecutor;
            let denied = || Status::permission_denied("Host mutation unavailable");
            let (platform, session) = self.host_session.as_ref().ok_or_else(denied)?;
            if !citadel_stacks::host::HOST_INTEGRATION {
                return Err(denied());
            }
            // Edge carries the authenticated session on the wire. For Direct,
            // scope the one-use ticket to this live TLS connection, even if a
            // new socket authenticates with the same enrollment before expiry.
            let (_, extensions, mut header) = request.into_parts();
            let direct = session.is_empty();
            if direct {
                if !header.session_id.is_empty() {
                    return Err(denied());
                }
                header.session_id = super::session::host_connection(&extensions)?.to_string();
            }
            let ticket_session = if direct { &header.session_id } else { session }.clone();
            let _slot = self
                .mutations
                .clone()
                .try_acquire_owned()
                .map_err(|_| Status::resource_exhausted("Agent mutation limit reached"))?;
            let executor = HostExecutor::new(self.docker.endpoint().clone(), self.heavy.clone());
            let cancel = self.shutdown.child_token();
            let _guard = cancel.clone().drop_guard();
            let mut reply = self
                .host_admission
                .handle(&executor, header, *platform, &ticket_session, cancel)
                .await
                .map_err(|_| denied())?;
            if direct {
                reply.session_id.clear();
            }
            Ok(Response::new(reply))
        }
    }

    async fn read_host_source(
        &self,
        request: Request<citadel_contracts::citadel::stacks::v1::HostSourceRequest>,
    ) -> Result<Response<citadel_contracts::citadel::stacks::v1::HostSourceResponse>, Status> {
        #[cfg(not(target_os = "linux"))]
        {
            drop(request);
            Err(Status::unimplemented("Host sources require Linux"))
        }
        #[cfg(target_os = "linux")]
        {
            use citadel_docker::stacks::host_sources::{AGENT_READ_VERIFIED, HostExecutor, Read};
            let denied = || Status::permission_denied("Host source capability is unavailable");
            let (platform, session) = self.host_session.as_ref().ok_or_else(denied)?;
            let request = request.into_inner();
            let (operation, directories) =
                Read::from_request(&request, *platform, session).map_err(|_| denied())?;
            if !AGENT_READ_VERIFIED {
                return Err(denied());
            }
            let cancel = self.shutdown.child_token();
            let _guard = cancel.clone().drop_guard();
            let reply = HostExecutor::new(self.docker.endpoint().clone(), self.heavy.clone())
                .with_directories(directories)
                .read(&request.daemon_id, operation, cancel)
                .await
                .map_err(|_| Status::failed_precondition("Cannot verify Host source"))?;
            Ok(Response::new(
                reply.into_response(request).map_err(|_| denied())?,
            ))
        }
    }

    type ApplyWithAdmissionStream = BoxStream<'static, Result<StackApplyResponse, Status>>;
    async fn apply_with_admission(
        &self,
        r: Request<StackApplyRequest>,
    ) -> Result<Response<Self::ApplyWithAdmissionStream>, Status> {
        let r = r.into_inner();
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
