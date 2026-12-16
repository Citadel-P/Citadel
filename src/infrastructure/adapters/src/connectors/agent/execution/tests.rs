use super::*;
use crate::connectors::agent::client::AgentBuildCommand;
use crate::connectors::edge::EdgeRegistry;
use crate::connectors::edge::EdgeTarget;
use citadel_contracts::citadel::{
    containers::v1::{ExecExit, ExecOutput},
    edge::v1::core_envelope,
    images::v1::{
        BuildImageRequest, ImageBuildResponse, JsonErrorReply, JsonProgressReply, PullImageRequest,
        PullImageResponse, PushImageRequest,
    },
};
use futures_util::StreamExt;
use uuid::Uuid;

#[tokio::test]
async fn deployment_preflight_fails_closed_when_an_edge_agent_does_not_recognize_admission() {
    let registry = EdgeRegistry::default();
    let (session, mut receiver) = registry
        .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
        .unwrap();
    let client = AgentExecutionClient::Edge(session.clone());
    let cancellation = CancellationToken::new();
    let (result, ()) = tokio::join!(
        client.verify_deployment_admission(
            String::new(),
            Default::default(),
            Vec::new(),
            &cancellation
        ),
        async {
            let envelope = receiver.recv().await.unwrap();
            let Some(core_envelope::Body::Command(command)) = envelope.body else {
                panic!("expected an admission preflight");
            };
            assert_eq!(
                command.kind,
                EdgeCommandKind::DeploymentVerifyAdmission as i32
            );
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            session.fail(id, "invalid_argument");
        }
    );
    assert_eq!(
        result.unwrap_err().kind,
        citadel_platforms::RuntimeErrorKind::InvalidRequest
    );
    assert!(receiver.try_recv().is_err());
}

#[tokio::test]
async fn stack_apply_only_treats_an_initial_edge_refusal_as_a_rejection() {
    use crate::connectors::agent::client::workloads::consume_stack_stream;
    use citadel_contracts::citadel::stacks::v1::{StackApplyRequest, StackApplyResponse};
    use citadel_stacks::StackError;

    let registry = EdgeRegistry::default();
    let (session, mut receiver) = registry
        .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
        .unwrap();
    let cancellation = CancellationToken::new();
    for (code, queued, rejected) in [
        ("invalid_argument", false, true),
        ("unimplemented", false, true),
        ("invalid_argument", true, false),
        ("unavailable", false, false),
        ("deadline_exceeded", false, false),
    ] {
        let frames = stream::<_, StackApplyResponse>(
            &session,
            EdgeCommandKind::StackApplyWithAdmissionStream,
            StackApplyRequest::default(),
            &cancellation,
        )
        .unwrap();
        let envelope = receiver.recv().await.unwrap();
        let id = Uuid::parse_str(&envelope.command_id).unwrap();
        if queued {
            session.output(id, StackApplyResponse::default().encode_to_vec());
        }
        session.fail(id, code);
        let error = consume_stack_stream(frames, &cancellation, None)
            .await
            .unwrap_err();
        if rejected {
            assert!(
                matches!(error, StackError::Validation(reason) if reason.contains("Administration → Updates") && reason.contains("Agent version matches Core"))
            );
        } else {
            assert!(matches!(error, StackError::Runtime(_)));
        }
        assert!(receiver.try_recv().is_err());
    }
}

#[tokio::test]
async fn edge_failures_preserve_types_for_unary_and_streaming_commands() {
    use citadel_platforms::RuntimeErrorKind::*;
    let registry = EdgeRegistry::default();
    let (session, mut receiver) = registry
        .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
        .unwrap();
    for (code, kind, grpc) in [
        ("not_found", NotFound, tonic::Code::NotFound),
        (
            "permission_denied",
            PermissionDenied,
            tonic::Code::PermissionDenied,
        ),
        (
            "unauthenticated",
            Authentication,
            tonic::Code::Unauthenticated,
        ),
        (
            "invalid_argument",
            InvalidRequest,
            tonic::Code::InvalidArgument,
        ),
        (
            "failed_precondition",
            InvalidRequest,
            tonic::Code::FailedPrecondition,
        ),
        ("out_of_range", InvalidRequest, tonic::Code::OutOfRange),
        ("already_exists", Conflict, tonic::Code::AlreadyExists),
        ("aborted", Conflict, tonic::Code::Aborted),
        (
            "resource_exhausted",
            ResourceExhausted,
            tonic::Code::ResourceExhausted,
        ),
        ("cancelled", Cancelled, tonic::Code::Cancelled),
        ("deadline_exceeded", Timeout, tonic::Code::DeadlineExceeded),
        ("unavailable", Unavailable, tonic::Code::Unavailable),
        ("unimplemented", Remote, tonic::Code::Unimplemented),
        ("data_loss", Remote, tonic::Code::DataLoss),
        ("command_failed", Remote, tonic::Code::Unknown),
        ("unknown-code-with-secret", Remote, tonic::Code::Unknown),
    ] {
        let cancellation = CancellationToken::new();
        let (result, ()) = tokio::join!(
            unary::<_, ()>(&session, EdgeCommandKind::NetworkInspect, (), &cancellation),
            async {
                let command = receiver.recv().await.unwrap();
                let id = Uuid::parse_str(&command.command_id).unwrap();
                // A buffered response cannot turn a terminal failure into success.
                session.output(id, vec![]);
                session.fail(id, code);
                session.complete(id, true);
            }
        );
        let error = result.unwrap_err();
        assert_eq!(error.kind, kind, "{code}");
        assert!(!error.to_string().contains("secret"));
        let mut stream = stream::<_, ()>(
            &session,
            EdgeCommandKind::ContainerLogsStream,
            (),
            &cancellation,
        )
        .unwrap();
        let command = receiver.recv().await.unwrap();
        session.fail(Uuid::parse_str(&command.command_id).unwrap(), code);
        assert_eq!(
            stream.next().await.unwrap().unwrap_err().code(),
            grpc,
            "{code}"
        );
        assert!(stream.next().await.is_none());
        assert_eq!(session.pending_count(), 0);
    }
}

#[tokio::test]
async fn edge_deployment_uses_the_direct_agent_request_and_result_mapping() {
    use citadel_contracts::citadel::deployments::v1::{
        ApplyDeploymentRequest, ApplyDeploymentResponse, DeployedContainerState,
    };
    let registry = EdgeRegistry::default();
    let (session, mut receiver) = registry
        .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
        .unwrap();
    let client = AgentExecutionClient::Edge(session.clone());
    for create_only in [false, true] {
        let command = citadel_deployments::RuntimeDeploymentCommand {
            create_only,
            no_new_privileges: false,
            private_cgroup_namespace: false,
            deployment_id: Uuid::now_v7(),
            name: "nginx".into(),
            image_id: "sha256:abc".into(),
            spec: serde_json::from_value(serde_json::json!({
                "image": {"$type":"External", "registryId":Uuid::nil(), "imageTag":"nginx"},
                "ports":["8080:80"], "networks":["bridge"], "labels":{"com.citadel.managed":"true"}
            }))
            .unwrap(),
            environment_variables: vec!["TOKEN=resolved-secret".into()],
        };
        let cancellation = CancellationToken::new();
        let agent = async {
            let envelope = receiver.recv().await.unwrap();
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            let Some(core_envelope::Body::Command(request)) = envelope.body else {
                panic!("expected command")
            };
            assert_eq!(
                request.kind,
                EdgeCommandKind::DeploymentApplyWithAdmission as i32
            );
            let request = ApplyDeploymentRequest::decode(request.payload.as_slice()).unwrap();
            assert_eq!(
                request,
                crate::connectors::agent::client::workloads::deployment_request(&command)
            );
            assert_eq!(request.create_only, create_only);
            assert_eq!(request.spec.unwrap().env_vars, ["TOKEN=resolved-secret"]);
            session.output(
                id,
                ApplyDeploymentResponse {
                    container_id: "container".into(),
                    deployed_container_state: DeployedContainerState::Created as i32,
                    start_error: (!create_only).then(|| "Host port 8080 is already in use.".into()),
                }
                .encode_to_vec(),
            );
            session.complete(id, true);
        };
        let (result, ()) = tokio::join!(client.apply_deployment(&command, &cancellation), agent);
        let result = result.unwrap();
        assert_eq!(result.docker_container_id, "container");
        assert_eq!(result.docker_image_id, "sha256:abc");
        assert_eq!(
            result.state,
            citadel_deployments::RuntimeContainerState::Created
        );
        assert_eq!(
            result.start_error.as_deref(),
            (!create_only).then_some("Host port 8080 is already in use.")
        );
        assert_eq!(session.pending_count(), 0);
    }
}

#[tokio::test]
async fn edge_pull_accepts_agent_progress_and_cached_image_responses() {
    for downloading in [true, false] {
        let registry = EdgeRegistry::default();
        let (session, mut receiver) = registry
            .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
            .unwrap();
        let client = AgentExecutionClient::Edge(session.clone());
        let cancellation = CancellationToken::new();
        let (result, ()) = tokio::join!(
            client.pull_deployment_image("redis:7", Some("registry-auth".into()), &cancellation),
            async {
                let envelope = receiver.recv().await.unwrap();
                let id = Uuid::parse_str(&envelope.command_id).unwrap();
                let Some(core_envelope::Body::Command(command)) = envelope.body else {
                    panic!("expected pull command")
                };
                assert_eq!(command.kind, EdgeCommandKind::ImagePullStream as i32);
                let request = PullImageRequest::decode(command.payload.as_slice()).unwrap();
                assert_eq!(request.from_image, "redis:7");
                assert_eq!(request.auth.as_deref(), Some("registry-auth"));
                if downloading {
                    session.output(
                        id,
                        PullImageResponse {
                            status: Some("Downloading".into()),
                            id: Some("layer-id".into()),
                            from: Some("redis".into()),
                            progress_message: Some("1024/2048".into()),
                            progress: Some(JsonProgressReply {
                                current: Some(1024),
                                total: Some(2048),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    );
                }
                // Pull completes through the Edge envelope, not a build receipt.
                session.output(
                    id,
                    PullImageResponse {
                        status: Some("Status: Image is up to date for redis:7".into()),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
                session.complete(id, true);
            }
        );
        result.unwrap();
        assert_eq!(session.pending_count(), 0);
        assert!(receiver.try_recv().is_err(), "pull must not be replayed");
    }
}

#[tokio::test]
async fn edge_pull_preserves_agent_error_messages() {
    for (error_message, structured) in [
        (Some("pull rejected"), false),
        (None, true),
        (Some("  "), true),
    ] {
        let registry = EdgeRegistry::default();
        let (session, mut receiver) = registry
            .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
            .unwrap();
        let client = AgentExecutionClient::Edge(session.clone());
        let cancellation = CancellationToken::new();
        let (result, ()) = tokio::join!(
            client.pull_deployment_image("redis:7", None, &cancellation),
            async {
                let envelope = receiver.recv().await.unwrap();
                let id = Uuid::parse_str(&envelope.command_id).unwrap();
                session.output(
                    id,
                    PullImageResponse {
                        error_message: error_message.map(str::to_owned),
                        error: structured.then(|| JsonErrorReply {
                            code: Some(403),
                            message: Some("pull rejected".into()),
                        }),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
                // A successful transport completion cannot hide a Docker error.
                session.complete(id, true);
            }
        );
        let error = result.unwrap_err();
        assert_eq!(error.kind, RuntimeErrorKind::Remote);
        assert!(error.to_string().contains("pull rejected"), "{error}");
        assert!(!error.retryable);
        assert_eq!(session.pending_count(), 0);
        assert!(receiver.try_recv().is_err(), "pull must not be replayed");
    }
}

#[tokio::test]
async fn edge_pull_cancellation_releases_the_pending_command() {
    for before_send in [true, false] {
        let registry = EdgeRegistry::default();
        let (session, mut receiver) = registry
            .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
            .unwrap();
        let client = AgentExecutionClient::Edge(session.clone());
        let cancellation = CancellationToken::new();
        if before_send {
            cancellation.cancel();
        }
        let (result, ()) = tokio::join!(
            client.pull_deployment_image("redis:7", None, &cancellation),
            async {
                if !before_send {
                    let envelope = receiver.recv().await.unwrap();
                    assert!(matches!(
                        envelope.body,
                        Some(core_envelope::Body::Command(_))
                    ));
                    cancellation.cancel();
                }
            }
        );
        assert_eq!(result.unwrap_err().kind, RuntimeErrorKind::Cancelled);
        assert_eq!(session.pending_count(), 0);
        if !before_send {
            let envelope = receiver.try_recv().unwrap();
            assert!(matches!(
                envelope.body,
                Some(core_envelope::Body::CancelCommand(_))
            ));
        }
        assert!(receiver.try_recv().is_err());
    }
}

#[tokio::test]
async fn edge_pull_rejects_invalid_payloads_and_failed_or_disconnected_commands() {
    for (failure, expected_kind) in [
        ("malformed", RuntimeErrorKind::Remote),
        ("failed", RuntimeErrorKind::Remote),
        ("disconnected", RuntimeErrorKind::Unavailable),
    ] {
        let registry = EdgeRegistry::default();
        let (session, mut receiver) = registry
            .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
            .unwrap();
        let client = AgentExecutionClient::Edge(session.clone());
        let cancellation = CancellationToken::new();
        let (result, ()) = tokio::join!(
            client.pull_deployment_image("redis:7", None, &cancellation),
            async {
                let envelope = receiver.recv().await.unwrap();
                let id = Uuid::parse_str(&envelope.command_id).unwrap();
                match failure {
                    "malformed" => {
                        session.output(id, vec![0xff]);
                        session.complete(id, true);
                    }
                    "failed" => session.complete(id, false),
                    _ => session.close(),
                }
            }
        );
        assert_eq!(result.unwrap_err().kind, expected_kind, "{failure}");
        assert_eq!(session.pending_count(), 0);
        while let Ok(envelope) = receiver.try_recv() {
            assert!(
                !matches!(envelope.body, Some(core_envelope::Body::Command(_))),
                "failed pull must not be replayed"
            );
        }
    }
}

// EdgeAgentConnectorTests parity: transport must retain the canonical request
// payload, completion semantics and cancellation of the regular Agent path.
#[tokio::test]
async fn edge_build_pushes_the_requested_tags_using_the_shared_contract() {
    for reject_push in [false, true] {
        let registry = EdgeRegistry::default();
        let (session, mut receiver) = registry
            .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
            .unwrap();
        let client = AgentExecutionClient::Edge(session.clone());
        let cancellation = CancellationToken::new();
        let (progress, mut progress_receiver) = tokio::sync::mpsc::channel(1);
        let command = AgentBuildCommand {
            preparation: None,
            admission_authority_id: uuid::Uuid::now_v7().to_string(),
            admission_generation: 1,
            run_id: uuid::Uuid::now_v7(),
            attempt_id: uuid::Uuid::now_v7(),
            push_to_registry: true,
            output: Some(progress),
            context_archive: vec![1, 2, 3],
            dockerfile_path: "Dockerfile".into(),
            tags: vec!["registry.test/app:test".into()],
            build_args: Default::default(),
            target: None,
            registry_auth: Some("registry-credential".into()),
            registry_host: Some("registry.test".into()),
            timeout_seconds: 5,
            maximum_log_bytes: 1024,
            secrets: vec![("token".into(), "secret-value".into())],
        };
        let agent = async {
            let envelope = receiver.recv().await.unwrap();
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            let Some(core_envelope::Body::Command(command)) = envelope.body else {
                panic!("expected command")
            };
            assert_eq!(command.kind, EdgeCommandKind::ImageBuildStream as i32);
            let request = BuildImageRequest::decode(command.payload.as_slice()).unwrap();
            assert_eq!(request.context_archive, [1, 2, 3]);
            assert!(request.push_to_registry);
            let run_id = request.run_id.clone();
            let attempt_id = request.attempt_id.clone();
            assert!(Uuid::parse_str(&run_id).is_ok());
            assert!(Uuid::parse_str(&attempt_id).is_ok());
            assert_eq!(request.build_secrets[0].value, "secret-value");
            assert_eq!(
                request.registry_auth.as_deref(),
                Some("registry-credential")
            );
            session.output(
                id,
                ImageBuildResponse {
                    stream: Some("built".into()),
                    ..Default::default()
                }
                .encode_to_vec(),
            );
            let live = progress_receiver.recv().await.unwrap();
            assert_eq!(
                live.bytes, b"built",
                "Output must arrive before Agent command completion"
            );
            session.output(
                id,
                ImageBuildResponse {
                    status: Some("completed".into()),
                    ..Default::default()
                }
                .encode_to_vec(),
            );
            session.complete(id, true);
            assert_eq!(progress_receiver.recv().await.unwrap().bytes, b"completed");
            let envelope = receiver.recv().await.unwrap();
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            let Some(core_envelope::Body::Command(command)) = envelope.body else {
                panic!("expected command")
            };
            assert_eq!(command.kind, EdgeCommandKind::ImagePushStream as i32);
            let request = PushImageRequest::decode(command.payload.as_slice()).unwrap();
            assert_eq!(request.image_reference, "registry.test/app:test");
            assert_eq!(request.run_id, run_id);
            assert_eq!(request.attempt_id, attempt_id);
            if reject_push {
                session.output(id, ImageBuildResponse {
                admission: citadel_contracts::citadel::images::v1::BuildAdmissionResult::BuildAdmissionCapacityBusyNotStarted as i32,
                ..Default::default()
            }.encode_to_vec());
                session.complete(id, true);
                return;
            }
            assert_eq!(
                request.registry_auth.as_deref(),
                Some("registry-credential")
            );
            session.output(
                id,
                ImageBuildResponse {
                    status: Some("pushed".into()),
                    ..Default::default()
                }
                .encode_to_vec(),
            );
            assert_eq!(progress_receiver.recv().await.unwrap().bytes, b"pushed");
            session.output(
                id,
                ImageBuildResponse {
                    status: Some("completed".into()),
                    ..Default::default()
                }
                .encode_to_vec(),
            );
            session.complete(id, true);
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(client.build_image(command, &cancellation), agent)
        })
        .await
        .unwrap();
        if reject_push {
            assert!(result.unwrap_err().message.contains("will not be replayed"));
        } else {
            let output = result.unwrap();
            assert!(!output.not_started);
            assert_eq!(output.log_bytes, b"builtcompletedpushedcompleted".len());
        }
        assert_eq!(session.pending_count(), 0);
    }
}

#[tokio::test]
async fn edge_binary_execution_requires_an_exit_code_and_bounds_combined_output() {
    for (size, exit, succeeds) in [(4, true, true), (4, false, false), (9, true, false)] {
        let registry = EdgeRegistry::default();
        let (session, mut receiver) = registry
            .register(
                EdgeTarget::node(Uuid::now_v7(), "worker".into()),
                Uuid::now_v7(),
            )
            .unwrap();
        let client = AgentExecutionClient::Edge(session.clone());
        let cancellation = CancellationToken::new();
        let agent = async {
            let command = receiver.recv().await.unwrap();
            let id = Uuid::parse_str(&command.command_id).unwrap();
            session.output(
                id,
                ExecServerMessage {
                    msg: Some(exec_server_message::Msg::Output(ExecOutput {
                        data: vec![b'x'; size],
                        stream: 0,
                    })),
                }
                .encode_to_vec(),
            );
            if exit {
                session.output(
                    id,
                    ExecServerMessage {
                        msg: Some(exec_server_message::Msg::Exit(ExecExit { exit_code: 0 })),
                    }
                    .encode_to_vec(),
                );
            }
            session.complete(id, true);
        };
        let (result, ()) = tokio::join!(
            client.exec_binary(
                ExecBinaryRequest::default(),
                Duration::from_secs(2),
                8,
                &cancellation
            ),
            agent
        );
        assert_eq!(result.is_ok(), succeeds);
        assert_eq!(session.pending_count(), 0);
    }
}

#[tokio::test]
async fn edge_unary_requires_a_response_and_pre_cancel_does_not_send() {
    let registry = EdgeRegistry::default();
    let (session, mut receiver) = registry
        .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
        .unwrap();
    let client = AgentExecutionClient::Edge(session.clone());
    let cancellation = CancellationToken::new();
    let (result, ()) = tokio::join!(
        client.create_container(CreateContainerRequest::default(), &cancellation),
        async {
            let command = receiver.recv().await.unwrap();
            session.complete(Uuid::parse_str(&command.command_id).unwrap(), true);
        }
    );
    assert!(result.is_err());
    cancellation.cancel();
    assert!(
        client
            .create_container(CreateContainerRequest::default(), &cancellation)
            .await
            .is_err()
    );
    assert!(receiver.try_recv().is_err());
    assert_eq!(session.pending_count(), 0);
}

#[tokio::test]
async fn edge_cleanup_preserves_attempt_fencing_and_the_agent_outcome() {
    use citadel_contracts::citadel::images::v1::{
        BuildCleanupState, ReconcileBuildRequest, ReconcileBuildResponse,
    };
    for state in [
        BuildCleanupState::BuildCleanupConfirmed,
        BuildCleanupState::BuildCleanupActive,
        BuildCleanupState::BuildCleanupUncertain,
    ] {
        let registry = EdgeRegistry::default();
        let (session, mut receiver) = registry
            .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
            .unwrap();
        let client = AgentExecutionClient::Edge(session.clone());
        let request = ReconcileBuildRequest {
            run_id: Uuid::now_v7().to_string(),
            attempt_id: Uuid::now_v7().to_string(),
            docker_daemon_id: "daemon".into(),
            admission_authority_id: Uuid::now_v7().to_string(),
            admission_generation: 7,
        };
        let cancellation = CancellationToken::new();
        let (result, ()) = tokio::join!(
            client.reconcile_build(request.clone(), &cancellation),
            async {
                let envelope = receiver.recv().await.unwrap();
                let id = Uuid::parse_str(&envelope.command_id).unwrap();
                let Some(core_envelope::Body::Command(command)) = envelope.body else {
                    panic!("expected command")
                };
                assert_eq!(command.kind, EdgeCommandKind::ImageReconcileBuild as i32);
                assert_eq!(
                    ReconcileBuildRequest::decode(command.payload.as_slice()).unwrap(),
                    request
                );
                session.output(
                    id,
                    ReconcileBuildResponse {
                        state: state as i32,
                    }
                    .encode_to_vec(),
                );
                session.complete(id, true);
            }
        );
        assert_eq!(result.unwrap().state, state as i32);
        assert_eq!(session.pending_count(), 0);
    }
}

#[tokio::test]
async fn edge_build_defers_only_proven_local_transfer_refusal() {
    let registry = EdgeRegistry::default();
    let (occupied, mut occupied_outbound) = registry
        .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
        .unwrap();
    let (session, mut outbound) = registry
        .register(EdgeTarget::platform(Uuid::now_v7()), Uuid::now_v7())
        .unwrap();
    let _held = occupied
        .command(
            EdgeCommandKind::ImageBuildStream,
            vec![0; 12 * 1024 * 1024],
            Duration::from_secs(10),
            true,
        )
        .unwrap();
    let client = AgentExecutionClient::Edge(session.clone());
    let make_command = || AgentBuildCommand {
        preparation: None,
        admission_authority_id: Uuid::now_v7().to_string(),
        admission_generation: 1,
        run_id: Uuid::now_v7(),
        attempt_id: Uuid::now_v7(),
        push_to_registry: true,
        output: None,
        context_archive: vec![0; 12 * 1024 * 1024],
        dockerfile_path: "Dockerfile".into(),
        tags: vec!["fixture:latest".into()],
        build_args: Default::default(),
        target: None,
        registry_auth: None,
        registry_host: None,
        timeout_seconds: 5,
        maximum_log_bytes: 1024,
        secrets: vec![],
    };
    let cancellation = CancellationToken::new();
    let result = client
        .build_image(make_command(), &cancellation)
        .await
        .unwrap();
    assert!(result.not_started);
    assert_eq!(session.pending_count(), 0);
    assert!(
        outbound.try_recv().is_err(),
        "neither build nor push may have been submitted"
    );
    drop(occupied_outbound.recv().await.unwrap());
    assert!(occupied_outbound.try_recv().is_err()); // encoder finished, remote work remains active
    for remote_busy in [false, true] {
        let agent = async {
            let request = outbound.recv().await.unwrap();
            let id = Uuid::parse_str(&request.command_id).unwrap();
            drop(request);
            assert!(outbound.try_recv().is_err());
            if remote_busy {
                session.fail(id, "resource_exhausted");
            } else {
                session.output(
                    id,
                    ImageBuildResponse {
                        status: Some("completed".into()),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
                session.complete(id, true);
                let request = outbound.recv().await.unwrap();
                let id = Uuid::parse_str(&request.command_id).unwrap();
                session.output(
                    id,
                    ImageBuildResponse {
                        status: Some("completed".into()),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
                session.complete(id, true);
            }
        };
        let (result, ()) = tokio::join!(client.build_image(make_command(), &cancellation), agent);
        if remote_busy {
            assert!(
                result.is_err(),
                "remote generic failures never authorize replay"
            );
        } else {
            assert!(!result.unwrap().not_started);
        }
    }
}
