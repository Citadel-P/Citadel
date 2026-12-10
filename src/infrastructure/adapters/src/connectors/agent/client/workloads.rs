//! Shared request construction and bounded reply handling for both Agent transports.
use super::*;

pub(crate) fn deployment_result(
    command: &RuntimeDeploymentCommand,
    response: citadel_contracts::citadel::deployments::v1::ApplyDeploymentResponse,
) -> RuntimeDeploymentResult {
    let state = match DeployedContainerState::try_from(response.deployed_container_state) {
        Ok(DeployedContainerState::Running) => RuntimeContainerState::Running,
        Ok(DeployedContainerState::Exited) => RuntimeContainerState::Exited,
        Ok(DeployedContainerState::Timeout) | Err(_) => RuntimeContainerState::Timeout,
    };
    RuntimeDeploymentResult {
        docker_container_id: response.container_id,
        docker_image_id: command.image_id.clone(),
        state,
    }
}

pub(crate) fn stack_request(
    admission: &citadel_platforms::security::WorkloadAdmission,
    claim: &citadel_stacks::StackOperationClaim,
    source: &citadel_stacks::StackApplySource,
    environment: &[String],
    registry: Option<&AgentStackRegistry>,
) -> StackApplyRequest {
    StackApplyRequest {
        workload_admission_json: serde_json::to_string(admission)
            .expect("typed workload policy serializes"),
        stack_name: claim.name.clone(),
        compose_file_content: None,
        project_name: Some(claim.project_name.clone()),
        environment_file_path: claim.spec.common().env_file_path.clone(),
        registry_auth: registry.map(|value| value.auth.to_string()),
        registry_name: registry.map(|value| value.name.clone()),
        registry_host: registry.map(|value| value.host.clone()),
        destroy_before_deploy: claim.spec.common().destroy_before_deploy
            && claim.service_names.is_empty(),
        environment_variables: environment.to_vec(),
        pre_deploy: claim
            .spec
            .common()
            .pre_deploy
            .as_ref()
            .map(|command| ProtoStackCommand {
                commands: command.commands.clone(),
                path: command.path.clone(),
            }),
        post_deploy: claim
            .spec
            .common()
            .post_deploy
            .as_ref()
            .map(|command| ProtoStackCommand {
                commands: command.commands.clone(),
                path: command.path.clone(),
            }),
        service_names: claim.service_names.clone(),
        pull_images: true,
        source_working_directory: Some(source.working_directory.clone()),
        source_compose_file_paths: source.compose_paths.clone(),
        source_env_file_paths: source.env_file_paths.clone(),
        labels_override_file_path: source.labels_override_path.clone(),
        generated_files_directory: source
            .labels_override_path
            .as_deref()
            .and_then(|path| path.rsplit_once('/').map(|(parent, _)| parent.to_owned())),
        secret_files: Vec::new(),
        secret_target_service_names: Vec::new(),
        orchestration_mode: if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm {
            ProtoStackOrchestrationMode::DockerSwarm as i32
        } else {
            ProtoStackOrchestrationMode::DockerCompose as i32
        },
        source_files: source
            .files
            .iter()
            .map(|file| ProtoStackSourceFile {
                relative_path: file.relative_path.clone(),
                content: file.content.clone(),
            })
            .collect(),
        retained_swarm_secrets: Vec::new(),
        retained_swarm_configs: Vec::new(),
        convert_compose_project_to_swarm: false,
    }
}

pub(crate) fn deployment_request(command: &RuntimeDeploymentCommand) -> ApplyDeploymentRequest {
    let spec = &command.spec;
    let life_cycle_spec = spec
        .life_cycle_spec
        .as_ref()
        .map(|life_cycle| ProtoLifeCycleSpec {
            run_as_uid: life_cycle.run_as_uid,
            read_only_root: life_cycle.read_only_root,
            stop_timeout: life_cycle.stop_timeout,
            stop_signal: life_cycle.stop_signal.map(|signal| match signal {
                StopSignal::SIGTERM => ProtoStopSignal::Sigterm as i32,
                StopSignal::SIGKILL => ProtoStopSignal::Sigkill as i32,
                StopSignal::SIGINT => ProtoStopSignal::Sigint as i32,
                StopSignal::SIGQUIT => ProtoStopSignal::Sigquit as i32,
            }),
            restart_policy: match life_cycle.restart_policy {
                ContainerRestartPolicy::No => ProtoRestartPolicy::No as i32,
                ContainerRestartPolicy::Always => ProtoRestartPolicy::Always as i32,
                ContainerRestartPolicy::OnFailure => ProtoRestartPolicy::OnFailure as i32,
                ContainerRestartPolicy::UnlessStopped => ProtoRestartPolicy::UnlessStopped as i32,
            },
        });
    let resource_spec = spec
        .resource_spec
        .as_ref()
        .map(|resource| ProtoResourceSpec {
            nano_cpus: resource.nano_cpus,
            memory_limit: resource.memory_limit,
        });
    ApplyDeploymentRequest {
        admission_deadline_ms: command.admission_deadline_ms,
        no_new_privileges: command.no_new_privileges,
        private_cgroup_namespace: command.private_cgroup_namespace,
        image_id: command.image_id.clone(),
        name: command.name.clone(),
        spec: Some(ProtoDeploymentSpec {
            image_id: command.image_id.clone(),
            life_cycle_spec,
            resource_spec,
            labels: spec
                .labels
                .clone()
                .unwrap_or_default()
                .into_iter()
                .collect(),
            ports: spec.ports.clone().unwrap_or_default(),
            env_vars: command.environment_variables.clone(),
            volumes: spec.volumes.clone().unwrap_or_default(),
            networks: spec.networks.clone().unwrap_or_default(),
            command: spec.command.clone().unwrap_or_default(),
        }),
    }
}

pub(crate) async fn consume_stack_stream<S>(
    mut stream: S,
    cancellation: &CancellationToken,
    progress: Option<&citadel_stacks::StackProgress>,
) -> Result<citadel_stacks::StackRuntimeResult, RuntimeCapabilityError>
where
    S: futures_util::Stream<
            Item = Result<citadel_contracts::citadel::stacks::v1::StackApplyResponse, Status>,
        > + Unpin,
{
    let mut status = citadel_stacks::StackReleaseStatus::Failed;
    let mut messages = Vec::new();
    let mut retained_bytes = 0usize;
    let mut retained_findings = 0usize;
    let mut retained_requests = 0;
    let mut failed = false;
    loop {
        let next = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(cancelled_error()),
            item = stream.next() => item,
        };
        let Some(item) = next else { break };
        let item = item.map_err(normalize_status)?;
        if let Some(raw) = item.host_request_json {
            if item.r#type == ProtoStackApplyEventType::PolicyFinding as i32
                && retained_requests < 64
                && raw.len() <= 4096
                && let Ok(request) = serde_json::from_str(&raw)
            {
                messages.push(citadel_stacks::StackProgressItem {
                    service: None,
                    policy_rule: None,
                    host_request: Some(request),
                    event_type: citadel_stacks::StackApplyEventType::PolicyFinding,
                    message: None,
                    severity: None,
                    stack_status: None,
                    exit_code: None,
                });
                retained_requests += 1;
            }
            continue;
        }
        // A later successful cleanup/rollback command must not erase a
        // failed Apply. Docker acceptance and rollback are not Apply success.
        failed |= item.exit_code.is_some_and(|code| code != 0)
            || item.stack_status.as_deref() == Some("Failed");
        if let Some(value) = item.stack_status.as_deref() {
            status = value
                .parse::<citadel_stacks::StackReleaseStatus>()
                .map_err(|error| {
                    RuntimeCapabilityError::new(RuntimeErrorKind::Remote, error.to_string(), false)
                })?;
        } else if item.exit_code == Some(0) {
            status = citadel_stacks::StackReleaseStatus::Healthy;
        }
        let event_type = match ProtoStackApplyEventType::try_from(item.r#type) {
            Ok(ProtoStackApplyEventType::PolicyFinding) => {
                citadel_stacks::StackApplyEventType::PolicyFinding
            }
            Ok(ProtoStackApplyEventType::StdOut) => citadel_stacks::StackApplyEventType::StdOut,
            Ok(ProtoStackApplyEventType::StdErr) => citadel_stacks::StackApplyEventType::StdErr,
            Ok(ProtoStackApplyEventType::SystemMessage) => {
                citadel_stacks::StackApplyEventType::SystemMessage
            }
            Ok(ProtoStackApplyEventType::CommandCompleted) => {
                citadel_stacks::StackApplyEventType::CommandCompleted
            }
            _ => citadel_stacks::StackApplyEventType::Unknown,
        };
        let cost = item.message.as_ref().map_or(0, |message| message.len()) + 64;
        if cost > 256 * 1024 {
            continue;
        }
        let message = citadel_stacks::StackProgressItem {
            service: item.policy_service.filter(|name| name.len() <= 255),
            policy_rule: item
                .policy_rule_json
                .as_deref()
                .filter(|value| value.len() <= 512)
                .and_then(|value| serde_json::from_str(value).ok()),
            host_request: None,
            event_type,
            message: item.message,
            exit_code: item.exit_code,
            stack_status: Some(status),
            severity: None,
        };
        if let Some(progress) = progress {
            progress.send(message.clone()).await;
        }
        if event_type == citadel_stacks::StackApplyEventType::PolicyFinding
            || (event_type == citadel_stacks::StackApplyEventType::SystemMessage
                && message.message.as_deref()
                    == Some(citadel_platforms::security::LIMIT_EXCEPTION_NOTICE))
        {
            // Conversion can evaluate both the Compose and the Swarm specification.
            // Keep admission evidence even when earlier command output filled the log.
            if retained_findings < 130 && cost <= 2048 {
                messages.push(message);
                retained_findings += 1;
            }
        } else if retained_bytes.saturating_add(cost) <= 512 * 1024 {
            retained_bytes += cost;
            messages.push(message);
        }
    }
    if failed {
        status = citadel_stacks::StackReleaseStatus::Failed;
    }
    Ok(citadel_stacks::StackRuntimeResult { status, messages })
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_contracts::citadel::stacks::v1::StackApplyResponse;

    #[tokio::test]
    async fn host_review_evidence_is_retained_without_forwarding_it_to_operator_progress() {
        let request = citadel_platforms::security::HostRequest {
            metric: citadel_platforms::security::ExceptionKind::HostNetwork,
            service: Some("monitor".into()),
            access: "Host networking".into(),
            image: format!("example@sha256:{}", "a".repeat(64)),
            fingerprint: "review-token".into(),
            checked_commit: None,
            checked_definition: None,
        };
        let cancellation = CancellationToken::new();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let progress = citadel_stacks::StackProgress::new(sender, vec![], cancellation.clone());
        let reply = StackApplyResponse {
            r#type: ProtoStackApplyEventType::PolicyFinding as i32,
            host_request_json: Some(request.evidence()),
            ..Default::default()
        };
        let result = consume_stack_stream(
            futures_util::stream::iter([Ok(reply)]),
            &cancellation,
            Some(&progress),
        )
        .await
        .unwrap();
        assert_eq!(result.messages.len(), 1);
        assert_eq!(result.messages[0].host_request.as_ref(), Some(&request));
        assert!(receiver.try_recv().is_err());
    }

    #[tokio::test]
    async fn remote_progress_arrives_before_the_remote_stream_finishes() {
        let cancellation = CancellationToken::new();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let progress = citadel_stacks::StackProgress::new(
            sender,
            vec!["secret-token".into()],
            cancellation.clone(),
        );
        let (upstream, frames) = tokio::sync::mpsc::channel(1);
        let stream = futures_util::stream::unfold(frames, |mut frames| async move {
            frames.recv().await.map(|frame| (frame, frames))
        });
        let consume = consume_stack_stream(Box::pin(stream), &cancellation, Some(&progress));
        let observe = async {
            upstream
                .send(Ok(StackApplyResponse {
                    message: Some("Pulling secret-token".into()),
                    ..Default::default()
                }))
                .await
                .unwrap();
            let item = receiver.recv().await.unwrap();
            assert!(!item.message.unwrap().contains("secret-token"));
            // Do not provide completion until the first remote frame is forwarded.
            upstream
                .send(Ok(StackApplyResponse {
                    exit_code: Some(0),
                    ..Default::default()
                }))
                .await
                .unwrap();
            drop(upstream);
            assert_eq!(receiver.recv().await.unwrap().exit_code, Some(0));
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(consume, observe)
        })
        .await
        .unwrap();
        assert_eq!(
            result.unwrap().status,
            citadel_stacks::StackReleaseStatus::Healthy
        );
    }

    // StackServiceTests: rejected Compose-to-Swarm deploy followed by a
    // successful Compose restoration must still report the Apply as failed.
    #[tokio::test]
    async fn cleanup_success_does_not_erase_apply_failure() {
        let replies = [0, 1, 0].map(|code| {
            Ok(StackApplyResponse {
                r#type: ProtoStackApplyEventType::CommandCompleted as i32,
                exit_code: Some(code),
                ..Default::default()
            })
        });
        let result = consume_stack_stream(
            futures_util::stream::iter(replies),
            &CancellationToken::new(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(result.status, citadel_stacks::StackReleaseStatus::Failed);
    }

    #[tokio::test]
    async fn output_is_bounded_but_final_failure_is_still_observed() {
        let replies = (0..1024)
            .map(|_| {
                Ok(StackApplyResponse {
                    message: Some("x".repeat(1024)),
                    ..Default::default()
                })
            })
            .chain(std::iter::once(Ok(StackApplyResponse {
                exit_code: Some(1),
                ..Default::default()
            })));
        let result = consume_stack_stream(
            futures_util::stream::iter(replies),
            &CancellationToken::new(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(result.status, citadel_stacks::StackReleaseStatus::Failed);
        assert!(result.messages.len() < 512);
        assert!(
            result
                .messages
                .iter()
                .map(|item| item.message.as_ref().map_or(0, String::len) + 64)
                .sum::<usize>()
                <= 512 * 1024
        );
    }

    #[tokio::test]
    async fn disconnected_or_cancelled_stack_does_not_report_success() {
        let replies = [
            Ok(StackApplyResponse {
                exit_code: Some(0),
                ..Default::default()
            }),
            Err(Status::unavailable("disconnected")),
        ];
        assert!(
            consume_stack_stream(
                futures_util::stream::iter(replies),
                &CancellationToken::new(),
                None,
            )
            .await
            .is_err()
        );
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        assert!(
            consume_stack_stream(futures_util::stream::pending(), &cancellation, None)
                .await
                .is_err()
        );
    }
}
