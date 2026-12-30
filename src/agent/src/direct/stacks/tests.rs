use super::*;
use citadel_contracts::citadel::stacks::v1::{StackCommand, StackSecretFile};
use citadel_docker::client::DockerClient;
use futures_util::StreamExt;
use std::{os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};
use tokio_util::sync::CancellationToken;

struct Fixture {
    runtime: Runtime,
    root: PathBuf,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.runtime.shutdown.cancel();
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    async fn new(health: &'static str) -> Self {
        use axum::{Json, Router};
        use serde_json::json;
        let root =
            std::env::temp_dir().join(format!("citadel-stack-apply-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&root).unwrap();
        let cli = root.join("docker");
        std::fs::write(
            &cli,
            r#"#!/bin/sh
case " $* " in
  *' config --format json '*)
    if [ -f "$(dirname "$0")/rendered.json" ]; then
      cat "$(dirname "$0")/rendered.json"
    else
      echo '{"services":{}}'
    fi ;;
  *' up -d '*)
    if [ -f "$(dirname "$0")/fail-up" ]; then cat "$(dirname "$0")/fail-up" >&2; exit 7; fi
    echo 'Container counter-1 Started' ;;
  *) exit 99 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let docker = DockerClient::with_endpoint(
            format!("http://{}", listener.local_addr().unwrap())
                .parse()
                .unwrap(),
            Duration::from_secs(3),
            "/host",
        )
        .unwrap();
        let router = Router::new().fallback(move |request: axum::extract::Request| async move {
            Json(match request.uri().path() {
                "/version" => json!({"Version":"28", "ApiVersion":"1.49", "MinAPIVersion":"1.41"}),
                "/v1.49/info" => json!({"ID":"stack-fixture","OSType":"linux"}),
                "/v1.49/containers/json" => json!([{"Id":"counter", "State":"running"}]),
                "/v1.49/containers/counter/json" => json!({"Id":"counter", "State":{"Status":"running", "Running":true, "Health":{"Status":health}}}),
                path => panic!("Unexpected Docker request {path}"),
            })
        });
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut runtime = Runtime::new(docker, CancellationToken::new(), None)
            .with_docker_cli(cli.display().to_string());
        runtime.stack_root = root.join("stacks");
        Self {
            runtime,
            root,
            server,
        }
    }

    fn request(&self) -> StackApplyRequest {
        StackApplyRequest {
            workload_admission_json: serde_json::to_string(
                &citadel_platforms::security::WorkloadAdmission {
                    policy: citadel_platforms::security::WorkloadPolicy {
                        mode: citadel_platforms::security::PolicyMode::Evaluate,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )
            .unwrap(),
            stack_name: "counter".into(),
            compose_file_content: Some(
                "services:\n  counter:\n    image: python:3.13-alpine\n".into(),
            ),
            generated_files_directory: Some(self.root.join("mounted").display().to_string()),
            secret_files: vec![StackSecretFile {
                name: "token".into(),
                target_path: "/run/secrets/token".into(),
                content: "fixture-secret".into(),
            }],
            secret_target_service_names: vec!["counter".into()],
            ..Default::default()
        }
    }

    async fn apply(&self, request: StackApplyRequest) -> Vec<Result<StackApplyResponse, Status>> {
        tokio::time::timeout(Duration::from_secs(10), async {
            self.runtime
                .apply_with_admission(Request::new(request))
                .await
                .unwrap()
                .into_inner()
                .collect()
                .await
        })
        .await
        .expect("Stack apply must terminate")
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn host_hint_reports_discovery_without_listing_paths() {
    use citadel_stacks::host::{HostRequest, HostSnapshot};
    let mut fixture = Fixture::new("healthy").await;
    let platform = uuid::Uuid::now_v7();
    fixture.runtime.host_platform = Some(platform);
    let operation = HostRequest::Hint {
        restricted: true,
        project: String::new(),
    };
    let result = fixture
        .runtime
        .host_files(Request::new(HostFilesRequest {
            platform_id: platform.to_string(),
            operation_json: serde_json::to_vec(&operation).unwrap(),
        }))
        .await
        .unwrap()
        .into_inner();
    let Some(HostResult::SnapshotJson(bytes)) = result.result else {
        panic!("expected host hints")
    };
    let hints: HostSnapshot = serde_json::from_slice(&bytes).unwrap();
    assert!(hints.discovery_configured.is_some());
    assert!(hints.project_directories.is_empty());
    assert!(hints.projects.is_empty() && hints.files.is_empty());
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires Docker Compose for a private Host render"]
async fn sops_direct_validates_the_captured_revision_and_returns_only_services() {
    use citadel_stacks::host::{HostRequest, HostSelection, HostSnapshot};
    let mut fixture = Fixture::new("healthy").await;
    let platform = uuid::Uuid::now_v7();
    fixture.runtime.host_platform = Some(platform);
    std::fs::write(
        fixture.root.join("compose.yaml"),
        "services: {api: {image: nginx, environment: {TOKEN: '${TOKEN:?required}'}}}",
    )
    .unwrap();
    std::fs::write(fixture.root.join(".env"), "sops_version=3.13.3").unwrap();
    let run = async |operation: HostRequest| {
        fixture
            .runtime
            .host_files(Request::new(HostFilesRequest {
                platform_id: platform.to_string(),
                operation_json: serde_json::to_vec(&operation).unwrap(),
            }))
            .await
            .unwrap()
            .into_inner()
            .result
            .unwrap()
    };
    let HostResult::SnapshotJson(bytes) = run(HostRequest::Read {
        restricted: false,
        host: HostSelection {
            directory: fixture.root.display().to_string(),
            compose_paths: vec!["compose.yaml".into()],
            ..Default::default()
        },
        project: "fixture".into(),
        approved: None,
        preview_path: None,
    })
    .await
    else {
        panic!("expected a snapshot")
    };
    let disk: HostSnapshot = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(disk.encrypted_paths, [".env"]);
    let validate = || HostRequest::ValidateSops {
        restricted: false,
        host: disk.selection.clone(),
        project: disk.project.clone(),
        revision: disk.revision.clone(),
        inputs: vec![(".env".into(), "TOKEN=synthetic-direct".into())],
    };
    let HostResult::SnapshotJson(bytes) = run(validate()).await else {
        panic!("expected a private validation")
    };
    assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-direct"));
    let result: HostSnapshot = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(result.services, ["api"]);
    assert!(result.files.is_empty());
    std::fs::write(fixture.root.join(".env"), "sops_version=changed").unwrap();
    assert!(matches!(run(validate()).await, HostResult::Error(_)));
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "uses native host paths, a mock Docker endpoint and the installed Docker Compose CLI"]
async fn conditional_host_check_only_returns_files_on_change() {
    use citadel_stacks::host::{HostRequest, HostSelection, HostSnapshot};
    let mut fixture = Fixture::new("healthy").await;
    let platform = uuid::Uuid::now_v7();
    fixture.runtime.host_platform = Some(platform);
    let yaml = fixture.root.join("compose.yaml");
    std::fs::write(&yaml, "services: {web: {image: nginx}}").unwrap();
    let host = HostSelection {
        directory: fixture.root.display().to_string(),
        compose_paths: vec!["compose.yaml".into()],
        ..Default::default()
    };
    // A linked observation stays readable. A delegated fresh selection of the
    // same directory still requires a configured root.
    if std::env::var_os("CITADEL_STACK_HOST_ROOTS").is_none() {
        let request = HostRequest::Inspect {
            directory: host.directory.clone(),
            restricted: true,
        };
        let response = fixture
            .runtime
            .host_files(Request::new(HostFilesRequest {
                platform_id: platform.to_string(),
                operation_json: serde_json::to_vec(&request).unwrap(),
            }))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(
            response.result,
            Some(HostResult::Error(HostFilesError::Forbidden.into()))
        );
    }
    let check = |known_revision: String| {
        let operation = HostRequest::Check {
            host: host.clone(),
            project: "fixture".into(),
            approved: vec![],
            known_revision,
        };
        let result = fixture.runtime.host_files(Request::new(HostFilesRequest {
            platform_id: platform.to_string(),
            operation_json: serde_json::to_vec(&operation).unwrap(),
        }));
        async move {
            let Some(HostResult::SnapshotJson(bytes)) = result.await.unwrap().into_inner().result
            else {
                panic!("expected a host observation")
            };
            serde_json::from_slice::<HostSnapshot>(&bytes).unwrap()
        }
    };
    let first = check(String::new()).await;
    assert!(first.problem.is_none(), "{:?}", first.problem);
    assert!(!first.files.is_empty());
    let unchanged = check(first.revision.clone()).await;
    assert_eq!(unchanged.target, first.target);
    assert_eq!(unchanged.revision, first.revision);
    assert!(unchanged.files.is_empty());
    std::fs::write(yaml, "services: {web: {image: nginx:alpine}}").unwrap();
    let edited = check(first.revision.clone()).await;
    assert_eq!(edited.changed_files(&first), ["compose.yaml"]);
    assert_eq!(edited.services, ["web"]);
}

#[tokio::test]
async fn compose_completion_is_independent_of_startup_health_and_retains_mounts() {
    for health in ["starting", "unhealthy"] {
        let fixture = Fixture::new(health).await;
        let responses = fixture.apply(fixture.request()).await;
        assert!(responses.iter().all(Result::is_ok));
        let completed = responses.last().unwrap().as_ref().unwrap();
        assert_eq!(completed.exit_code, Some(0));
        assert_eq!(
            completed.stack_status.as_deref(),
            Some("Healthy"),
            "runtime health: {health}"
        );
        let mounted = fixture.root.join("mounted");
        let version = std::fs::read_to_string(mounted.join(".citadel-mounted-secrets")).unwrap();
        assert!(!version.is_empty());
        assert!(mounted.join("secrets").join(version).is_dir());
    }
}

#[tokio::test]
async fn compose_and_post_deploy_failures_remain_failed() {
    for post_deploy in [false, true] {
        let fixture = Fixture::new("healthy").await;
        let mut request = fixture.request();
        if post_deploy {
            request.post_deploy = Some(StackCommand {
                commands: vec!["exit 7".into()],
                path: ".".into(),
            });
        } else {
            std::fs::write(fixture.root.join("fail-up"), []).unwrap();
        }
        let responses = fixture.apply(request).await;
        assert!(responses.iter().all(Result::is_ok));
        assert!(
            responses
                .iter()
                .any(|r| r.as_ref().unwrap().exit_code == Some(7))
        );
        let completed = responses.last().unwrap().as_ref().unwrap();
        assert_eq!(
            completed.r#type,
            StackApplyEventType::CommandCompleted as i32
        );
        assert_eq!(completed.exit_code, Some(1));
        assert_eq!(completed.stack_status.as_deref(), Some("Failed"));
        assert!(
            !fixture
                .root
                .join("mounted/.citadel-mounted-secrets")
                .exists()
        );
    }
}

#[tokio::test]
async fn cancelled_apply_does_not_report_completion() {
    let fixture = Fixture::new("healthy").await;
    let mut request = fixture.request();
    request.pre_deploy = Some(StackCommand {
        commands: vec!["echo hook-ready; sleep 60".into()],
        path: ".".into(),
    });
    let mut stream = fixture
        .runtime
        .apply_with_admission(Request::new(request))
        .await
        .unwrap()
        .into_inner();
    let responses: Vec<_> = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frame = stream.next().await.unwrap().unwrap();
            if frame.message.as_deref() == Some("hook-ready") {
                break;
            }
        }
        fixture.runtime.shutdown.cancel();
        stream.collect().await
    })
    .await
    .expect("Cancellation must interrupt the running hook");
    assert_eq!(
        responses.last().unwrap().as_ref().unwrap_err().code(),
        tonic::Code::Cancelled
    );
    assert!(!responses.iter().any(|r| {
        r.as_ref()
            .is_ok_and(|r| r.stack_status.as_deref() == Some("Healthy"))
    }));
}

#[tokio::test]
async fn private_stack_transport_forwards_safe_failure_before_completion() {
    let fixture = Fixture::new("healthy").await;
    std::fs::write(
        fixture.root.join("fail-up"),
        "Bind for 0.0.0.0:8085 failed: port is already allocated private-sentinel",
    )
    .unwrap();
    let mut request = fixture.request();
    request.private_environment = true;
    let frames = fixture
        .apply(request)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let diagnostic = frames
        .iter()
        .find(|frame| frame.r#type == StackApplyEventType::SystemMessage as i32)
        .unwrap();
    assert!(
        diagnostic
            .message
            .as_deref()
            .unwrap()
            .contains("published port is already in use")
    );
    assert!(!format!("{frames:?}").contains("private-sentinel"));
    let last = frames.last().unwrap();
    assert_eq!(last.r#type, StackApplyEventType::CommandCompleted as i32);
    assert_eq!(last.exit_code, Some(1));
    assert!(last.policy_rule_json.is_none());
}

#[tokio::test]
async fn private_policy_denial_keeps_the_rule_on_completion_only_when_enforced() {
    use citadel_platforms::security::{PolicyMode, WorkloadAdmission};

    let fixture = Fixture::new("healthy").await;
    std::fs::write(
        fixture.root.join("rendered.json"),
        r#"{"services":{"counter":{"cgroup":"private","environment":{"TOKEN":"fixture-secret"}}}}"#,
    )
    .unwrap();
    std::fs::write(fixture.root.join("fail-up"), []).unwrap();
    for mode in [PolicyMode::Enforced, PolicyMode::Evaluate] {
        let mut request = fixture.request();
        request.private_environment = true;
        let mut admission = WorkloadAdmission::default();
        admission.policy.mode = mode;
        request.workload_admission_json = serde_json::to_string(&admission).unwrap();
        let frames: Vec<_> = fixture
            .apply(request)
            .await
            .into_iter()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].r#type, StackApplyEventType::PolicyFinding as i32);
        assert!(frames[0].policy_rule_json.is_some());
        assert_eq!(
            frames[1].r#type,
            StackApplyEventType::CommandCompleted as i32
        );
        assert_eq!(frames[1].exit_code, Some(1));
        assert_eq!(
            frames[1].policy_rule_json,
            if mode == PolicyMode::Enforced {
                frames[0].policy_rule_json.clone()
            } else {
                None
            }
        );
        assert!(frames.iter().all(|f| f.policy_service.is_none()));
        assert!(!format!("{frames:?}").contains("fixture-secret"));
    }
}

#[tokio::test]
async fn socket_denial_reaches_the_agent_stream_as_a_terminal_failure() {
    let fixture = Fixture::new("healthy").await;
    std::fs::write(fixture.root.join("rendered.json"),
        r#"{"services":{"counter":{"use_api_socket":true,"environment":{"TOKEN":"fixture-secret"}}}}"#).unwrap();
    let responses = fixture.apply(fixture.request()).await;
    let frames: Vec<_> = responses.into_iter().collect::<Result<_, _>>().unwrap();
    assert!(
        frames
            .iter()
            .filter_map(|f| f.message.as_deref())
            .any(|m| m.contains("counter grants engine control through use_api_socket"))
    );
    assert!(
        frames
            .iter()
            .filter_map(|f| f.message.as_deref())
            .all(|m| !m.contains("fixture-secret") && !m.contains("Started"))
    );
    assert_eq!(
        frames.last().unwrap().r#type,
        StackApplyEventType::PreflightRejected as i32
    );
    assert_eq!(
        frames.last().unwrap().stack_status.as_deref(),
        Some("Failed")
    );
}
