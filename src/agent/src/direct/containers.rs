use super::{Runtime, container_mapping as mapping, docker_error, runtime_error};
use citadel_contracts::citadel::{
    containers::v1::*,
    shared_models::v1::{ContainerMessage, ContainerStatMessage, InspectContainerResponse},
};
use citadel_docker::client::DockerExecError;
use citadel_docker::client::DockerExecEvent;
use citadel_docker::client::container_summary;
use citadel_platforms::{
    containers::ContainerAction,
    terminal::{TerminalInput, TerminalOutput},
};
use futures_util::{StreamExt, stream::BoxStream};
use tonic::{Request, Response, Status};

impl Runtime {
    async fn change(
        &self,
        ids: ContainerIds,
        action: ContainerAction,
    ) -> Result<Response<()>, Status> {
        if ids.ids.iter().any(|id| id.trim().is_empty()) {
            return Err(Status::invalid_argument("Container ids must not be empty"));
        }
        let count = ids.ids.len();
        let results = futures_util::stream::iter(ids.ids.into_iter().map(|id| {
            let docker = self.docker.clone();
            let runtime = self.clone();
            let deadline = ids.grant_deadlines_ms.get(&id).copied().map(citadel_docker::client::ContainerGrantDeadline::from_unix_ms);
            async move {
                let _data = if action == ContainerAction::Start { runtime.data_command(&id).await.map_err(|error| (id.clone(), error))? } else { None };
                let _permit = tokio::select! {
                    () = self.shutdown.cancelled() => return Err((id, Status::cancelled("Agent shutting down"))),
                    permit = self.mutations.acquire() => permit.map_err(|_| (id.clone(), Status::cancelled("Agent shutting down")))?,
                };
                docker
                    .change_container_state_before(&id, action, deadline)
                    .await
                    .map_err(|e| (id, docker_error(e)))
            }
        }))
        .buffer_unordered(8)
        .collect::<Vec<_>>()
        .await;
        self.samples.invalidate();
        let failures: Vec<_> = results.into_iter().filter_map(Result::err).collect();
        if !failures.is_empty() {
            let details = failures
                .iter()
                .take(8)
                .map(|(id, e)| format!("{}: {}", id, e.message()))
                .collect::<Vec<_>>()
                .join(" | ");
            let message = format!("Failed ({}/{}): {details}", failures.len(), count);
            // A lost Docker response leaves that member's outcome unknown, even
            // when a sibling returned a definitive refusal.
            if failures.iter().any(|(_, error)| {
                !matches!(
                    error.code(),
                    tonic::Code::Aborted
                        | tonic::Code::InvalidArgument
                        | tonic::Code::FailedPrecondition
                        | tonic::Code::NotFound
                        | tonic::Code::PermissionDenied
                )
            }) {
                return Err(runtime_error(
                    citadel_platforms::RuntimeCapabilityError::new(
                        citadel_platforms::RuntimeErrorKind::Unavailable,
                        message,
                        false,
                    ),
                ));
            }
            if failures.len() == count {
                return Err(Status::aborted(message));
            }
            return Err(Status::failed_precondition(message));
        }
        Ok(Response::new(()))
    }
}

#[tonic::async_trait]
impl container_service_server::ContainerService for Runtime {
    async fn list(
        &self,
        request: Request<ListContainersRequest>,
    ) -> Result<Response<ListContainersResponse>, Status> {
        let r = request.into_inner();
        let metadata_only = r.metadata_only;
        let observe_health = r.observe_health;
        let filter = serde_json::to_string(
            &r.filters
                .into_iter()
                .map(|(k, v)| (k, v.options))
                .collect::<std::collections::HashMap<_, _>>(),
        )
        .expect("string filters");
        let generation = self.docker.daemon_generation();
        let models = self
            .docker
            .list_container_models(r.all, r.limit, r.size, Some(&filter))
            .await
            .map_err(docker_error)?;
        if metadata_only && generation != self.docker.daemon_generation() {
            return Err(Status::unavailable(
                "Docker daemon changed during container observation",
            ));
        }
        let cached = if metadata_only {
            Default::default()
        } else {
            self.samples.cached_stats().await
        };
        let values = futures_util::stream::iter(models.into_iter().map(|model| async {
            let mut c = summary(model)?;
            if observe_health {
                let document = tokio::select! {
                    biased; () = self.shutdown.cancelled() => return Err(Status::cancelled("Agent shutting down")),
                    result = self.docker.inspect_container_health(&c.id) => result.ok()
                        .filter(|doc| doc.id.as_deref() == Some(c.id.as_str())),
                };
                if let Some(doc) = document {
                    c.state = super::container_mapping::state(&doc.state);
                    c.health_observation = Some(citadel_docker::container_health_wire::to_wire(doc.health));
                }
            }
            if metadata_only {
                c.container_stat_message = None;
            }
            if c.state == 2 && !metadata_only {
                c.container_stat_message = match cached.get(&c.id).cloned() {
                    Some(value) => Some(stat(value)),
                    None => self
                        .docker
                        .sample_container_stats(&c.id, &self.shutdown)
                        .await
                        .ok().map(stat),
                };
            }
            Ok::<_, Status>((c.id.clone(), c))
        }))
        .buffer_unordered(8)
        .collect::<Vec<_>>()
        .await;
        let containers = values.into_iter().collect::<Result<_, _>>()?;
        Ok(Response::new(ListContainersResponse { containers }))
    }
    async fn start(&self, r: Request<ContainerIds>) -> Result<Response<()>, Status> {
        self.change(r.into_inner(), ContainerAction::Start).await
    }
    async fn stop(&self, r: Request<ContainerIds>) -> Result<Response<()>, Status> {
        self.change(r.into_inner(), ContainerAction::Stop).await
    }
    async fn pause(&self, r: Request<ContainerIds>) -> Result<Response<()>, Status> {
        self.change(r.into_inner(), ContainerAction::Pause).await
    }
    async fn unpause(&self, r: Request<ContainerIds>) -> Result<Response<()>, Status> {
        self.change(r.into_inner(), ContainerAction::Unpause).await
    }
    async fn restart(&self, r: Request<ContainerIds>) -> Result<Response<()>, Status> {
        self.change(r.into_inner(), ContainerAction::Restart).await
    }
    async fn delete(&self, r: Request<DeleteContainerRequest>) -> Result<Response<()>, Status> {
        let r = r.into_inner();
        if r.ids.iter().any(|id| id.trim().is_empty()) {
            return Err(Status::invalid_argument("Container ids must not be empty"));
        }
        self.samples.invalidate();
        for id in r.ids {
            let result = self
                .docker
                .delete_container_with_options(
                    &id,
                    r.v.unwrap_or(false),
                    r.force.unwrap_or(false),
                    r.link.unwrap_or(false),
                )
                .await;
            self.samples.invalidate();
            result.map_err(docker_error)?;
        }
        Ok(Response::new(()))
    }
    async fn processes(
        &self,
        r: Request<InspectContainerRequest>,
    ) -> Result<Response<ContainerProcessesResponse>, Status> {
        let value = self
            .docker
            .container_processes(&r.into_inner().container_id)
            .await
            .map_err(docker_error)?;
        Ok(Response::new(ContainerProcessesResponse {
            titles: value.titles,
            processes: value
                .processes
                .into_iter()
                .map(|values| ContainerProcessRow { values })
                .collect(),
            truncated: value.truncated,
        }))
    }
    async fn observe_policy(
        &self,
        request: Request<citadel_contracts::citadel::shared_models::v1::WorkloadObservationRequest>,
    ) -> Result<Response<citadel_contracts::citadel::shared_models::v1::WorkloadObservation>, Status>
    {
        self.docker
            .observe_container_policy(&request.into_inner())
            .await
            .map(Response::new)
            .map_err(runtime_error)
    }
    async fn check_admission(
        &self,
        r: Request<CheckAdmissionRequest>,
    ) -> Result<Response<CheckAdmissionResponse>, Status> {
        let targets = r.into_inner().targets;
        if targets.is_empty() || targets.len() > citadel_platforms::containers::MAX_CONTAINER_BATCH
        {
            return Err(Status::invalid_argument("Invalid admission batch size."));
        }
        let targets = targets
            .into_iter()
            .map(|t| serde_json::from_str(&t.policy_json).map(|p| (t.id, p)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Status::invalid_argument("Invalid Platform protections."))?;
        let decisions = self
            .docker
            .check_container_admission_batch(&targets)
            .await
            .map_err(runtime_error)?;
        Ok(Response::new(CheckAdmissionResponse { decisions }))
    }
    async fn inspect(
        &self,
        r: Request<InspectContainerRequest>,
    ) -> Result<Response<InspectContainerResponse>, Status> {
        let request = r.into_inner();
        if let Some(policy) = request.workload_admission_json {
            let admission = serde_json::from_str(&policy)
                .map_err(|_| Status::invalid_argument("Invalid Platform protections."))?;
            let findings = self
                .docker
                .check_existing_container(&request.container_id, &admission)
                .await
                .map_err(runtime_error)?;
            return Ok(Response::new(InspectContainerResponse {
                id: request.container_id,
                admission_evaluated: true,
                admission_findings: findings,
                ..Default::default()
            }));
        }
        let doc = self
            .docker
            .inspect_container_document(&request.container_id)
            .await
            .map_err(docker_error)?;
        Ok(Response::new(mapping::inspect_container_response(&doc)))
    }
    async fn create(
        &self,
        r: Request<CreateContainerRequest>,
    ) -> Result<Response<CreateContainerResponse>, Status> {
        let r = r.into_inner();
        let body = super::container_config::create(&r)?;
        let _data = match r.labels.get(super::data_admission::OPERATION) {
            Some(operation) => Some(
                self.data.command(
                    operation,
                    r.labels
                        .get(super::data_admission::AUTHORITY)
                        .map(String::as_str)
                        .unwrap_or_default(),
                    Some(&r.name),
                )?,
            ),
            None => None,
        };
        let created = self.docker.create_container(&r.name, &body).await;
        if (created.is_ok()
            || matches!(&created, Err(citadel_docker::client::DockerError::Api { status, .. }) if status.is_client_error()))
            && let Some(guard) = &_data
        {
            guard.created();
        }
        Ok(Response::new(CreateContainerResponse {
            container_id: created.map_err(docker_error)?,
        }))
    }

    type ExecBinaryStream = BoxStream<'static, Result<ExecServerMessage, Status>>;
    async fn exec_binary(
        &self,
        r: Request<ExecBinaryRequest>,
    ) -> Result<Response<Self::ExecBinaryStream>, Status> {
        let r = r.into_inner();
        if r.container_id.trim().is_empty() || r.cmd.is_empty() {
            return Err(Status::invalid_argument(
                "Container ID and command are required",
            ));
        }
        let data_guard = self.data_command(&r.container_id).await?;
        let cancel = self.shutdown.child_token();
        let guard = cancel.clone().drop_guard();
        let mut output = self
            .docker
            .execute_binary(
                &r.container_id,
                citadel_docker_api::models::ExecConfig {
                    cmd: Some(r.cmd),
                    env: Some(
                        r.env
                            .into_iter()
                            .map(|(key, value)| format!("{key}={value}"))
                            .collect(),
                    ),
                    attach_stdout: Some(r.attach_stdout.unwrap_or(true)),
                    attach_stderr: Some(r.attach_stderr.unwrap_or(true)),
                    tty: Some(r.tty),
                    ..Default::default()
                },
                &cancel,
            )
            .await
            .map_err(runtime_error)?;
        Ok(Response::new(Box::pin(async_stream::try_stream! {
            let _guard=guard;
            let _data_guard=data_guard;
            while let Some(event)=output.next().await {
                let event=event.map_err(|e|match e {
                    DockerExecError::Cancelled=>Status::cancelled(e.to_string()),DockerExecError::InvalidFrame(_)=>Status::data_loss(e.to_string()),
                    DockerExecError::FrameTooLarge=>Status::resource_exhausted(e.to_string()),DockerExecError::Transport(_)=>Status::unavailable(e.to_string()),
                })?;
                yield ExecServerMessage {msg:Some(match event {
                    DockerExecEvent::Output{data,stderr}=>exec_server_message::Msg::Output(ExecOutput {data,stream:i32::from(stderr)}),
                    DockerExecEvent::Exit(exit_code)=>exec_server_message::Msg::Exit(ExecExit{exit_code}),
                })};
            }
        })))
    }

    type ExecStream = BoxStream<'static, Result<ExecServerMessage, Status>>;
    async fn exec(
        &self,
        r: Request<tonic::Streaming<ExecClientMessage>>,
    ) -> Result<Response<Self::ExecStream>, Status> {
        self.exec_messages(Box::pin(r.into_inner())).await
    }

    type StreamContainerLogsStream = BoxStream<'static, Result<ContainerLogResponse, Status>>;
    async fn stream_container_logs(
        &self,
        r: Request<ContainerLogRequest>,
    ) -> Result<Response<Self::StreamContainerLogsStream>, Status> {
        let r = r.into_inner();
        let cancel = self.shutdown.child_token();
        let guard = cancel.clone().drop_guard();
        let tail = if r.tail <= 0 {
            100
        } else {
            r.tail.min(u16::MAX as i32) as u16
        };
        let mut logs = self
            .docker
            .open_resource_logs(
                citadel_platforms::logs::LogResource::Container(&r.container_id),
                r.follow.unwrap_or(true),
                tail,
                &cancel,
            )
            .await
            .map_err(|error| {
                if citadel_docker::containers::logs::is_container_log_removal_conflict(&error) {
                    Status::not_found("The container was removed or is being removed.")
                } else {
                    docker_error(error)
                }
            })?;
        Ok(Response::new(Box::pin(async_stream::try_stream! {
            let _guard=guard;
            while let Some(log)=logs.next().await {yield ContainerLogResponse {log:log.map_err(runtime_error)?};}
        })))
    }
    type StreamContainersStatsStream = BoxStream<'static, Result<ContainersStatsResponse, Status>>;
    async fn stream_containers_stats(
        &self,
        r: Request<StreamContainersStatsRequest>,
    ) -> Result<Response<Self::StreamContainersStatsStream>, Status> {
        let interval = super::interval(r.into_inner().fetch_interval_ms);
        let sampler = self.samples.clone();
        let cancel = self.shutdown.child_token();
        let guard = cancel.clone().drop_guard();
        Ok(Response::new(Box::pin(async_stream::try_stream! {
            let _guard=guard;
            loop {
                let sample=tokio::select! { ()=cancel.cancelled()=>break, value=sampler.sample(interval, &cancel)=>value.map_err(runtime_error) }?;
                yield ContainersStatsResponse { captured_at: Some(sample.captured_at), containers:sample.containers.stats.into_iter().map(|s|(s.docker_container_id.clone(),stat(s))).collect()};
                tokio::select! { ()=cancel.cancelled()=>break,()=tokio::time::sleep(interval)=>{} }
            }
        })))
    }
    type StreamContainerStatsStream = BoxStream<'static, Result<ContainerMessage, Status>>;
    async fn stream_container_stats(
        &self,
        r: Request<StreamContainerStatsRequest>,
    ) -> Result<Response<Self::StreamContainerStatsStream>, Status> {
        let r = r.into_inner();
        let interval = super::interval(r.fetch_interval_ms);
        let docker = self.docker.clone();
        let cancel = self.shutdown.child_token();
        let guard = cancel.clone().drop_guard();
        Ok(Response::new(Box::pin(async_stream::try_stream! {
            let _guard=guard;
            let filter=serde_json::json!({"id":[r.container_id]}).to_string();
            loop {
                let mut models=docker.list_container_models(Some(true),None,None,Some(&filter)).await.map_err(docker_error)?;
                let model=models.pop().ok_or_else(||Status::not_found("Container not found"))?;
                let mut c=summary(model)?;
                c.container_stat_message=Some(if c.state==2 {docker.sample_container_stats(&c.id,&cancel).await.map(stat).unwrap_or_default()}else{ContainerStatMessage::default()});
                yield c;
                tokio::select! { ()=cancel.cancelled()=>break,()=tokio::time::sleep(interval)=>{} }
            }
        })))
    }
}

impl Runtime {
    /// Shared duplex boundary for Direct gRPC input and Edge StreamInput messages.
    pub(crate) async fn exec_messages(
        &self,
        mut incoming: BoxStream<'static, Result<ExecClientMessage, Status>>,
    ) -> Result<Response<BoxStream<'static, Result<ExecServerMessage, Status>>>, Status> {
        let opening = incoming
            .next()
            .await
            .transpose()?
            .ok_or_else(|| Status::invalid_argument("Missing Open message"))?;
        let Some(exec_client_message::Msg::Open(open)) = opening.msg else {
            return Err(Status::invalid_argument("The first message must be Open"));
        };
        let cancel = self.shutdown.child_token();
        let guard = cancel.clone().drop_guard();
        if open.container_id.trim().is_empty() || open.cmd.is_empty() {
            return Err(Status::invalid_argument(
                "Container ID and command are required",
            ));
        }
        let session = self
            .docker
            .execute_terminal(&open.container_id, &open.cmd, &cancel)
            .await
            .map_err(docker_error)?;
        let mut input = Some(session.input);
        let mut output = session.output;
        Ok(Response::new(Box::pin(async_stream::try_stream! {
            let _guard=guard;
            loop {
                let event=tokio::select! {
                    ()=cancel.cancelled()=>break,
                    value=incoming.next(), if input.is_some()=>Ok(value),
                    value=output.next()=>Err(value),
                };
                match event {
                    Ok(value)=>match value.transpose()? {
                        None=>{input.take();},
                        Some(message)=>{
                            let message=match message.msg {
                                Some(exec_client_message::Msg::Stdin(value))=>TerminalInput::Stdin(value.data),
                                Some(exec_client_message::Msg::Resize(value))=>TerminalInput::Resize {
                                    cols:value.cols.try_into().map_err(|_|Status::invalid_argument("Invalid terminal columns"))?,
                                    rows:value.rows.try_into().map_err(|_|Status::invalid_argument("Invalid terminal rows"))?,
                                },
                                _=>Err(Status::invalid_argument("Expected terminal input or resize"))?,
                            };
                            input.as_ref().expect("input is open").try_send(message).map_err(runtime_error)?;
                        }
                    },
                    Err(None)=>break,
                    Err(Some(value))=>yield ExecServerMessage {msg:Some(match value.map_err(runtime_error)? {
                        TerminalOutput::Data(data)=>exec_server_message::Msg::Output(ExecOutput {data,stream:0}),
                        TerminalOutput::Exit(exit_code)=>exec_server_message::Msg::Exit(ExecExit {exit_code}),
                    })},
                }
            }
        })))
    }
}

pub(super) fn summary(
    mut model: citadel_docker_api::models::ContainerSummary,
) -> Result<ContainerMessage, Status> {
    let command = model.command.take().unwrap_or_default();
    let size_rw = model.size_rw.flatten().unwrap_or_default();
    let size_root_fs = model.size_root_fs.flatten().unwrap_or_default();
    let c = container_summary(model.try_into().map_err(docker_error)?);
    Ok(ContainerMessage {
        health_observation: None,
        mounts_observed: c.mounts.is_some(),
        network_ids: c.network_ids,
        mounts: c
            .mounts
            .as_ref()
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .map(mapping::mount_point)
            .collect(),
        id: c.id,
        image: c.image,
        image_id: c.image_id,
        command,
        created: c.created,
        size_rw,
        size_root_fs,
        status: c.status,
        state: mapping::state(&c.state),
        name: c.name,
        ports: c
            .ports
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, v)| (key.clone(), mapping::host_port_binding_list(v)))
            .collect(),
        container_stat_message: Some(ContainerStatMessage::default()),
        stack: Some(c.stack.unwrap_or_default()),
        stack_id: c
            .labels
            .get("com.citadel.stack-id")
            .cloned()
            .unwrap_or_default(),
        is_system: c.is_system,
        system_role: Some(c.system_role.unwrap_or_default()),
        has_citadel_ownership_labels: c.has_citadel_ownership_labels,
        is_swarm_task: c.is_swarm_task,
        labels: c.labels.into_iter().collect(),
    })
}
fn stat(s: citadel_platforms::RuntimeContainerStat) -> ContainerStatMessage {
    ContainerStatMessage {
        memory_active: s.memory_active,
        memory_cache: s.memory_cache,
        memory_active_cache: s.memory_active_cache,
        cpu_usage: s.cpu_usage,
        memory_limit: s.memory_limit,
        rx_bytes: s.rx_bytes,
        tx_bytes: s.tx_bytes,
        block_read_bytes: s.block_read_bytes,
        block_write_bytes: s.block_write_bytes,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn memory_breakdown_preserves_unknown_and_zero_in_agent_responses() {
        for active_cache in [None, Some(0.), Some(30.)] {
            let message = super::stat(citadel_platforms::RuntimeContainerStat {
                docker_container_id: "memory".into(),
                created: 1,
                memory_active: 100.,
                memory_cache: 20.,
                memory_active_cache: active_cache,
                cpu_usage: 0.,
                memory_limit: 1000.,
                rx_bytes: 0.,
                tx_bytes: 0.,
                block_read_bytes: None,
                block_write_bytes: None,
            });
            assert_eq!(message.memory_active_cache, active_cache);
            assert_eq!(message.memory_active, 100.);
        }
    }

    #[test]
    fn container_summary_preserves_compose_identity_and_stopped_state() {
        let labels: std::collections::HashMap<String, String> = [
            (
                "com.docker.compose.project".to_owned(),
                "monitoring".to_owned(),
            ),
            (
                "com.docker.compose.service".to_owned(),
                "demo-app-agent".to_owned(),
            ),
            ("com.docker.compose.oneoff".to_owned(), "False".to_owned()),
        ]
        .into_iter()
        .collect();
        let model = serde_json::from_value(serde_json::json!({
            "Id": "agent-container", "Names": ["/custom-agent-name"],
            "State": "exited", "Labels": labels,
            "Mounts": [{"Type":"bind","Source":"/srv/app","Destination":"/data"},{"Type":"volume","Name":"anonymous-id","Destination":"/cache"}],
        }))
        .unwrap();
        let wire = super::summary(model).unwrap();
        assert!(wire.mounts_observed);
        assert_eq!(wire.mounts[0].source.as_deref(), Some("/srv/app"));
        assert_eq!(wire.mounts[1].name.as_deref(), Some("anonymous-id"));
        assert_eq!(wire.labels, labels);
        assert_eq!(wire.stack.as_deref(), Some("monitoring"));
        assert_eq!(
            wire.state(),
            citadel_contracts::citadel::shared_models::v1::ContainerStateType::Exited
        );
    }
}
