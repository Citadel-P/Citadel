#![cfg(unix)]

use citadel_builds::{BuildArgSpec, BuildError, BuildLogSink, BuildRegistryCredentials};
use citadel_docker::builds::runtime::BuildRuntimeError;
use citadel_docker::builds::runtime::DockerBuildOptions;
use citadel_docker::builds::runtime::DockerBuildSession;
use citadel_docker::builds::runtime::DockerBuildSource;
use citadel_docker::client::DockerEndpoint;
use citadel_docker::stacks::LocalStackApply;
use citadel_stacks::{
    StackApplySource, StackOrchestrationMode, StackReleaseStatus, StackSourceFile,
};
use futures_util::future::BoxFuture;
use std::{path::PathBuf, sync::Mutex, time::Duration};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

struct Fixture(PathBuf);
impl Fixture {
    fn new(script: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("citadel-runtime-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("script"), script).unwrap();
        // Execute a stable launcher: freshly written executables can intermittently
        // fail with ETXTBSY when these fixtures run concurrently.
        std::os::unix::fs::symlink(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/local-runtime-docker.sh"
            ),
            root.join("docker"),
        )
        .unwrap();
        Self(root)
    }
    fn docker(&self) -> String {
        self.0.join("docker").to_str().unwrap().to_owned()
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Logs(Mutex<String>);
impl BuildLogSink for Logs {
    fn append<'a>(&'a self, _: &'a str, message: &'a str) -> BoxFuture<'a, Result<(), BuildError>> {
        Box::pin(async move {
            self.0.lock().unwrap().push_str(message);
            Ok(())
        })
    }
}
fn endpoint() -> DockerEndpoint {
    "tcp://fixture-docker:2375".parse().unwrap()
}

async fn push_daemon(
    body: &'static str,
    truncated: bool,
) -> (DockerEndpoint, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let task = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap();
            let version = request.starts_with("GET /version ");
            let response = if version {
                r#"{"ApiVersion":"1.45","MinAPIVersion":"1.24"}"#
            } else {
                assert!(request.contains("/push?tag=latest "));
                assert!(request.to_ascii_lowercase().contains("x-registry-auth:"));
                body
            };
            let size = response.len() + usize::from(!version && truncated) * 128;
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{response}").as_bytes()).await.unwrap();
        }
    });
    (endpoint, task)
}

#[tokio::test]
async fn build_streams_archive_secrets_and_push_using_private_credentials_and_selected_daemon() {
    let (daemon,server)=push_daemon("{\"aux\":{\"Digest\":\"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"}}\n",false).await;
    let fixture = Fixture::new(
        &r#"
root=$(dirname "$0")
test "$DOCKER_HOST" = tcp://fixture-docker:2375
test -z "$DOCKER_CONTEXT$DOCKER_TLS_VERIFY$DOCKER_CERT_PATH"
printf '%s' "$DOCKER_CONFIG" > "$root/config-path"
test "$(stat -c %a "$DOCKER_CONFIG")" = 700
case "$1" in
login)
  test "$2" = registry.example
  test "$3" = --username
  test "$4" = builder
  test "$5" = --password-stdin
  test "$(cat)" = login-password
  printf '%s' login-password > "$DOCKER_CONFIG/config.json" ;;
build)
  printf '%s\n' "$@" > "$root/build-args"
  test -f "$DOCKER_CONFIG/config.json"
  test "$DOCKER_BUILDKIT" = 1
  test "$CITADEL_BUILDKIT_SECRET_0" = build-secret
  cat > "$root/context"
  printf 'progress: %s and login-password\n' "$CITADEL_BUILDKIT_SECRET_0" >&2 ;;
push)
  printf 'digest: sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n' ;;
*) exit 4 ;;
esac
"#
        .replace("tcp://fixture-docker:2375", &daemon.docker_host().unwrap()),
    );
    let cancel = CancellationToken::new();
    let credentials = BuildRegistryCredentials {
        username: "builder".into(),
        password: Zeroizing::new("login-password".into()),
    };
    let logs = Logs::default();
    let session = DockerBuildSession::open(
        fixture.docker(),
        daemon,
        Some(("https://registry.example/", &credentials)),
        Duration::from_secs(3),
        4096,
        &cancel,
    )
    .await
    .unwrap();
    // The runtime forwards the archive unchanged; Docker owns its decoding.
    let archive = [0, 255, 42, 0, 1];
    session
        .build(
            DockerBuildOptions {
                source: DockerBuildSource::Archive {
                    data: archive.to_vec(),
                    dockerfile: "build/Dockerfile",
                },
                tags: &["registry.example/test:latest".into()],
                build_args: &[BuildArgSpec {
                    name: "VALUE".into(),
                    value: Some("two words".into()),
                }],
                target: Some("runtime"),
                secrets: &[("token".into(), Zeroizing::new("build-secret".into()))],
            },
            &logs,
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(std::fs::read(fixture.0.join("context")).unwrap(), archive);
    let args = fixture.read("build-args");
    assert!(args.contains("--file\nbuild/Dockerfile\n--target\nruntime\n"));
    assert!(args.contains("--build-arg\nVALUE=two words\n"));
    assert!(args.contains("--secret\nid=token,env=CITADEL_BUILDKIT_SECRET_0\n"));
    let digest = session
        .push("registry.example/test:latest", &logs, &cancel)
        .await
        .unwrap();
    assert_eq!(
        digest.as_deref(),
        Some("sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    server.await.unwrap();
    let config = PathBuf::from(fixture.read("config-path"));
    assert!(config.exists());
    drop(session);
    assert!(!config.exists());
    let output = logs.0.lock().unwrap();
    assert!(output.contains("progress:"));
    assert!(!output.contains("build-secret"));
    assert!(!output.contains("login-password"));
}

#[tokio::test]
async fn failed_build_without_daemon_evidence_stays_uncertain_and_logs_once() {
    let fixture = Fixture::new(
        r#"
if [ "$1" = build ]; then cat >/dev/null; fi
printf 'progress\n'
printf 'ERROR: command failed\n' >&2
exit 7
"#,
    );
    let cancel = CancellationToken::new();
    let session = DockerBuildSession::open(
        fixture.docker(),
        endpoint(),
        None,
        Duration::from_secs(3),
        4096,
        &cancel,
    )
    .await
    .unwrap();
    for operation in ["build"] {
        let logs = Logs::default();
        let error = if operation == "build" {
            session
                .build(
                    DockerBuildOptions {
                        source: DockerBuildSource::Archive {
                            data: b"archive".to_vec(),
                            dockerfile: "Dockerfile",
                        },
                        tags: &[],
                        build_args: &[],
                        target: None,
                        secrets: &[],
                    },
                    &logs,
                    &cancel,
                )
                .await
                .unwrap_err()
        } else {
            session
                .push("fixture:latest", &logs, &cancel)
                .await
                .unwrap_err()
        };
        assert!(matches!(error, BuildRuntimeError::Command(_)));
        assert_eq!(
            error.to_string(),
            format!(
                "Docker {operation} failed with exit code 7. See the build output for details."
            )
        );
        let transcript = format!("{}\n{error}", logs.0.lock().unwrap());
        assert_eq!(transcript.matches("progress").count(), 1);
        assert_eq!(transcript.matches("ERROR: command failed").count(), 1);
    }
}

async fn failed_login() -> PathBuf {
    let fixture = Fixture::new(
        r#"
cat > "$DOCKER_CONFIG/config.json"
printf '%s' "$DOCKER_CONFIG" > "$(dirname "$0")/config-path"
cat "$DOCKER_CONFIG/config.json" >&2
exit 1
"#,
    );
    let credentials = BuildRegistryCredentials {
        username: "builder".into(),
        password: Zeroizing::new("private-password".into()),
    };
    let result = DockerBuildSession::open(
        fixture.docker(),
        endpoint(),
        Some(("registry.example", &credentials)),
        Duration::from_secs(3),
        4096,
        &CancellationToken::new(),
    )
    .await;
    let error = result.err().expect("fixture login must fail");
    assert!(error.is_known_not_started(), "{error:?}");
    assert!(matches!(error.cause(), BuildRuntimeError::Command(_)));
    let error = error.to_string();
    assert!(
        error.contains("[redacted]"),
        "login must return its redacted diagnostic: {error}"
    );
    assert!(!error.contains("private-password"));
    let config = PathBuf::from(fixture.read("config-path"));
    assert!(
        !config.exists(),
        "failed login left credentials at {}",
        config.display()
    );
    config
}

#[tokio::test]
async fn failed_login_cleans_credentials_and_redacts_failure() {
    failed_login().await;
}

#[tokio::test]
async fn concurrent_failed_logins_use_distinct_private_directories_and_clean_them() {
    let paths = futures_util::future::join_all((0..8).map(|_| failed_login())).await;
    let unique: std::collections::HashSet<_> = paths.iter().collect();
    assert_eq!(
        unique.len(),
        paths.len(),
        "login sessions shared credentials"
    );
}

#[tokio::test]
async fn cancelling_login_removes_written_credentials() {
    let fixture = Fixture::new(
        r#"
cat > "$DOCKER_CONFIG/config.json"
printf '%s' "$DOCKER_CONFIG" > "$(dirname "$0")/config-path"
exec sleep 30
"#,
    );
    let credentials = BuildRegistryCredentials {
        username: "builder".into(),
        password: Zeroizing::new("private-password".into()),
    };
    let cancel = CancellationToken::new();
    let login = DockerBuildSession::open(
        fixture.docker(),
        endpoint(),
        Some(("registry.example", &credentials)),
        Duration::from_secs(3),
        4096,
        &cancel,
    );
    let stop = async {
        let path = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(path) = std::fs::read_to_string(fixture.0.join("config-path"))
                    && !path.is_empty()
                {
                    break PathBuf::from(path);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("login did not write its credential marker");
        assert_eq!(
            std::fs::read_to_string(path.join("config.json")).unwrap(),
            "private-password"
        );
        cancel.cancel();
        path
    };
    let (result, config) =
        tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(login, stop) })
            .await
            .expect("cancelled login did not finish");
    let error = result.err().expect("login must be cancelled");
    assert!(error.is_known_not_started());
    assert!(matches!(
        error.cause(),
        BuildRuntimeError::Process(citadel_execution::ProcessError::Cancelled)
    ));
    assert!(
        !config.exists(),
        "cancelled login left credentials at {}",
        config.display()
    );
}

#[tokio::test]
async fn build_rejects_unsafe_dockerfile_paths_and_cancels_running_process() {
    let fixture = Fixture::new("touch \"$(dirname \"$0\")/started\"\nexec sleep 30");
    let cancel = CancellationToken::new();
    let session = DockerBuildSession::open(
        fixture.docker(),
        endpoint(),
        None,
        Duration::from_secs(40),
        4096,
        &cancel,
    )
    .await
    .unwrap();
    let logs = Logs::default();
    for dockerfile in ["../Dockerfile", "/Dockerfile", ".git/config"] {
        let result = session
            .build(
                DockerBuildOptions {
                    source: DockerBuildSource::Archive {
                        data: b"archive".to_vec(),
                        dockerfile,
                    },
                    tags: &[],
                    build_args: &[],
                    target: None,
                    secrets: &[],
                },
                &logs,
                &cancel,
            )
            .await;
        let error = result.unwrap_err();
        assert!(error.is_known_not_started());
        assert!(matches!(error.cause(), BuildRuntimeError::Validation(_)));
    }
    assert!(!fixture.0.join("started").exists());
    let build = session.build(
        DockerBuildOptions {
            source: DockerBuildSource::Archive {
                data: b"archive".to_vec(),
                dockerfile: "Dockerfile",
            },
            tags: &[],
            build_args: &[],
            target: None,
            secrets: &[],
        },
        &logs,
        &cancel,
    );
    let stop = async {
        tokio::time::timeout(Duration::from_secs(3), async {
            while !fixture.0.join("started").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        cancel.cancel();
    };
    let (result, ()) =
        tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(build, stop) })
            .await
            .unwrap();
    assert!(matches!(
        result,
        Err(BuildRuntimeError::Process(
            citadel_execution::ProcessError::Cancelled
        ))
    ));
}

fn stack_source() -> StackApplySource {
    StackApplySource {
        host: None,
        config_volumes: Default::default(),
        protected_dotenv: false,
        private_environment: false,
        generated_env_path: None,
        files: vec![StackSourceFile {
            relative_path: "compose.yml".into(),
            content: b"services: {}".to_vec(),
        }],
        compose_paths: vec!["compose.yml".into()],
        env_file_paths: vec![],
        working_directory: ".".into(),
        labels_override_path: None,
        resolved_commit_sha: None,
    }
}
fn stack(fixture: &Fixture, orchestration: StackOrchestrationMode) -> LocalStackApply {
    LocalStackApply {
        admission: citadel_platforms::security::WorkloadAdmission {
            policy: citadel_platforms::security::WorkloadPolicy {
                mode: citadel_platforms::security::PolicyMode::Evaluate,
                ..Default::default()
            },
            ..Default::default()
        },
        docker: fixture.docker(),
        client: citadel_docker::client::DockerClient::with_endpoint(
            endpoint(),
            std::time::Duration::from_secs(10),
            "/host",
        )
        .unwrap(),
        project_name: "test-stack".into(),
        orchestration,
        destroy_before_deploy: false,
        pre_deploy: None,
        post_deploy: None,
        service_names: vec![],
        pull_images: true,
    }
}

#[tokio::test]
async fn cancelling_compose_or_swarm_cleans_staged_files() {
    for mode in [
        StackOrchestrationMode::DockerCompose,
        StackOrchestrationMode::DockerSwarm,
    ] {
        let fixture = Fixture::new("pwd > \"$(dirname \"$0\")/workspace\"\nexec sleep 30");
        let cancel = CancellationToken::new();
        let runtime = stack(&fixture, mode);
        let source = stack_source();
        let apply = runtime.apply(&source, &[], None, &cancel, None);
        let stop = async {
            tokio::time::timeout(Duration::from_secs(3), async {
                while !fixture.0.join("workspace").exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            cancel.cancel();
        };
        let (result, ()) =
            tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(apply, stop) })
                .await
                .unwrap();
        assert!(matches!(result, Err(citadel_stacks::StackError::Cancelled)));
        assert!(!PathBuf::from(fixture.read("workspace").trim()).exists());
    }
}

#[tokio::test]
async fn stack_apply_stages_and_cleans_files_for_compose_and_swarm_including_failures() {
    for mode in [
        StackOrchestrationMode::DockerCompose,
        StackOrchestrationMode::DockerSwarm,
    ] {
        for fail in [false, true] {
            let fixture = Fixture::new(
                r#"
root=$(dirname "$0")
pwd > "$root/workspace"
case " $* " in *' stack config '*|*' config --format json '*) echo '{"services":{}}'; exit 0;; esac
test "$(cat compose.yml)" = 'services: {}'
test "$DOCKER_HOST" = tcp://fixture-docker:2375
test -z "$DOCKER_CONTEXT$DOCKER_TLS_VERIFY$DOCKER_CERT_PATH"
printf '%s\n' "$@" > "$root/args"
test "$1" = --config
test "$(stat -c %a "$2/config.json")" = 600
printf 'applying\n'
test -z "${FAIL-}"
test ! -f "$root/fail"
"#,
            );
            if fail {
                std::fs::write(fixture.0.join("fail"), []).unwrap();
            }
            let result = stack(&fixture, mode)
                .apply(
                    &stack_source(),
                    &["FAIL=application value".into()],
                    Some(("registry.example", "fixture-auth", None)),
                    &CancellationToken::new(),
                    None,
                )
                .await
                .unwrap();
            assert_eq!(
                result.status,
                if fail {
                    StackReleaseStatus::Failed
                } else {
                    StackReleaseStatus::Healthy
                }
            );
            assert!(result.messages.iter().any(|item| {
                item.message
                    .as_deref()
                    .is_some_and(|value| value.contains("applying"))
            }));
            assert!(!PathBuf::from(fixture.read("workspace").trim()).exists());
            let args = fixture.read("args");
            if mode == StackOrchestrationMode::DockerSwarm {
                assert!(args.contains("stack\ndeploy\n"));
                assert!(args.contains("--with-registry-auth\n"));
            } else {
                assert!(args.contains("compose\n-p\ntest-stack\n"));
                assert!(args.contains("up\n-d\n--pull\nalways\n--remove-orphans\n"));
            }
        }
    }
}

#[tokio::test]
async fn failed_swarm_conversion_restores_compose_without_removing_volumes() {
    let fixture = Fixture::new(
        r#"
root=$(dirname "$0")
case " $* " in *' stack config '*|*' config --format json '*) echo '{"services":{}}'; exit 0;; esac
printf '%s\n' "$*" >> "$root/calls"
case "$1" in stack) exit 7;; esac
"#,
    );
    let source = stack_source();
    std::fs::write(fixture.0.join("compose.yml"), "services: {}").unwrap();
    let result = stack(&fixture, StackOrchestrationMode::DockerSwarm)
        .apply_directory(
            &fixture.0,
            &source,
            &[],
            None,
            true,
            &CancellationToken::new(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(result.status, StackReleaseStatus::Failed);
    let calls = fixture.read("calls");
    let calls: Vec<_> = calls.lines().collect();
    assert_eq!(calls.len(), 3);
    assert!(calls[0].starts_with("compose ") && calls[0].ends_with("down"));
    assert!(calls[1].starts_with("stack deploy "));
    assert!(calls[2].starts_with("compose ") && calls[2].ends_with("up -d --pull missing"));
    assert!(!calls.iter().any(|v| v.contains("--volumes")));
    assert!(!fixture.0.join(".citadel/environment.env").exists());
}

#[tokio::test]
async fn dropping_stack_apply_kills_the_process_and_removes_temporary_source() {
    let fixture = Fixture::new(
        r#"
root=$(dirname "$0")
pwd > "$root/workspace"
printf '%s' "$$" > "$root/pid"
exec sleep 30
"#,
    );
    let runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
    let source = stack_source();
    let cancel = CancellationToken::new();
    let mut apply = Box::pin(runtime.apply(&source, &[], None, &cancel, None));
    tokio::time::timeout(Duration::from_secs(3), async {
        tokio::select! {
            result = &mut apply => panic!("apply returned early: {result:?}"),
            () = async { while !fixture.0.join("pid").exists() { tokio::time::sleep(Duration::from_millis(10)).await; } } => {}
        }
    }).await.unwrap();
    let pid = fixture.read("pid");
    let workspace = fixture.read("workspace");
    drop(apply);
    assert!(!PathBuf::from(workspace.trim()).exists());
    tokio::time::timeout(Duration::from_secs(3), async {
        while PathBuf::from(format!("/proc/{}", pid.trim())).exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn push_terminal_failure_releases_but_interrupted_stream_remains_uncertain() {
    for (body, truncated, finished) in [
        (
            "{\"errorDetail\":{\"message\":\"denied by registry\"}}\n",
            false,
            true,
        ),
        (
            "{\"errorDetail\":{\"message\":\"denied by registry\"}}\n",
            true,
            false,
        ),
        ("{\"status\":\"uploading\"}\n", false, false),
    ] {
        let (daemon, server) = push_daemon(body, truncated).await;
        let session = DockerBuildSession::open(
            "docker",
            daemon,
            None,
            Duration::from_secs(3),
            4096,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let logs = Logs::default();
        let error = session
            .push("fixture:latest", &logs, &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(error.execution_finished(), finished, "{error}");
        assert!(!error.is_known_not_started());
        if finished {
            assert_eq!(
                logs.0.lock().unwrap().matches("denied by registry").count(),
                1
            );
        }
        server.await.unwrap();
    }
}

#[tokio::test]
async fn containerd_push_digest_requires_matching_tag_and_complete_stream() {
    for (body, truncated, success) in [
        (
            "{\"status\":\"latest: digest: sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa size: 855\"}\n",
            false,
            true,
        ),
        (
            "{\"status\":\"latest: digest: sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa size: 855\"}\n",
            true,
            false,
        ),
        (
            "{\"status\":\"other: digest: sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa size: 855\"}\n",
            false,
            false,
        ),
    ] {
        let (daemon, server) = push_daemon(body, truncated).await;
        let session = DockerBuildSession::open(
            "docker",
            daemon,
            None,
            Duration::from_secs(3),
            4096,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let result = session
            .push(
                "fixture:latest",
                &Logs::default(),
                &CancellationToken::new(),
            )
            .await;
        if success {
            assert_eq!(
                result.unwrap().as_deref(),
                Some("sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
            );
        } else {
            assert!(!result.unwrap_err().execution_finished());
        }
        server.await.unwrap();
    }
}

#[tokio::test]
async fn failed_build_is_terminal_only_when_exact_daemon_history_confirms_completion() {
    let fixture = Fixture::new(
        r#"
root=$(dirname "$0")
case "$1" in
build)
  for arg in "$@"; do case "$arg" in BUILDKIT_BUILD_NAME=*) printf '%s' "${arg#BUILDKIT_BUILD_NAME=}" > "$root/name";; esac; done
  cat >/dev/null
  exit 7;;
buildx)
  name=$(cat "$root/name")
  case "$3" in
  ls) printf '{"name":"%s","ref":"default/default/exact-ref"}\n' "$name";;
  inspect) test "$6" = exact-ref; printf '{"Name":"%s","Ref":"exact-ref","CompletedAt":"2026-10-27T00:00:00Z","Status":"failed"}' "$name";;
  esac;;
esac
"#,
    );
    let cancel = CancellationToken::new();
    let session = DockerBuildSession::open(
        fixture.docker(),
        endpoint(),
        None,
        Duration::from_secs(3),
        4096,
        &cancel,
    )
    .await
    .unwrap();
    let error = session
        .build(
            DockerBuildOptions {
                source: DockerBuildSource::Archive {
                    data: b"archive".to_vec(),
                    dockerfile: "Dockerfile",
                },
                tags: &[],
                build_args: &[],
                target: None,
                secrets: &[],
            },
            &Logs::default(),
            &cancel,
        )
        .await
        .unwrap_err();
    assert!(error.execution_finished(), "{error}");
    assert!(!error.is_known_not_started());
    assert_eq!(error.code(), "build.command");
}

#[tokio::test]
#[ignore = "requires explicit CITADEL_TEST_DOCKER_ENDPOINT and postgres:17-alpine fixture image"]
async fn real_buildkit_terminal_failure_has_authoritative_history_evidence() {
    let endpoint = std::env::var("CITADEL_TEST_DOCKER_ENDPOINT")
        .unwrap()
        .parse()
        .unwrap();
    let fixture = Fixture::new("");
    let dockerfile = fixture.0.join("Dockerfile");
    std::fs::write(
        &dockerfile,
        "FROM postgres:17-alpine\nRUN echo citadel-terminal-failure; exit 7\n",
    )
    .unwrap();
    let cancel = CancellationToken::new();
    let session = DockerBuildSession::open(
        "docker",
        endpoint,
        None,
        Duration::from_secs(60),
        16384,
        &cancel,
    )
    .await
    .unwrap();
    let logs = Logs::default();
    let error = session
        .build(
            DockerBuildOptions {
                source: DockerBuildSource::Directory {
                    context: &fixture.0,
                    dockerfile: &dockerfile,
                },
                tags: &[],
                build_args: &[],
                target: None,
                secrets: &[],
            },
            &logs,
            &cancel,
        )
        .await
        .unwrap_err();
    assert!(
        error.execution_finished(),
        "{error}; logs: {}",
        logs.0.lock().unwrap()
    );
    assert!(!error.is_known_not_started());
}

#[tokio::test]
async fn compose_preflight_denial_leaves_the_running_project_alone() {
    for (response, expected) in [
        (
            r#"echo '{"services":{"worker":{"volumes":[{"type":"bind","source":"/var/run/docker.sock","read_only":true}]}}}'"#,
            "worker grants engine control through volumes",
        ),
        ("echo private-test-value; exit 1", "Could not verify"),
        ("echo private-test-value", "Could not verify"),
    ] {
        let fixture = Fixture::new(&format!(
            r#"case " $* " in *' config --format json '*) {response};; *) touch "$(dirname "$0")/mutation";; esac"#
        ));
        let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
        runtime.destroy_before_deploy = true;
        let error = runtime
            .apply(&stack_source(), &[], None, &CancellationToken::new(), None)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("private-test-value"));
        assert!(!fixture.0.join("mutation").exists());
    }
}

#[tokio::test]
async fn init_steps_are_rejected_before_full_or_scoped_apply() {
    for scoped in [false, true] {
        for source_step in [false, true] {
            let fixture = Fixture::new(
                r#"case " $* " in
                *' config --format json '*) echo '{"services":{"web":{"image":"example:stable","pre_start":[{"image":"example:init","command":["true"]}]}}}';;
                *) touch "$(dirname "$0")/mutation";;
            esac"#,
            );
            let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
            runtime.destroy_before_deploy = true;
            if scoped {
                runtime.service_names.push("web".into());
            }
            let mut source = stack_source();
            source.files[0].content = if source_step {
                b"x-base: &base {pre_start: [{image: example:init}]}\nservices: {web: {<<: *base, image: example}}"
                    .to_vec()
            } else {
                b"services: {web: {image: example}}".to_vec()
            };
            let error = runtime
                .apply(&source, &[], None, &CancellationToken::new(), None)
                .await
                .unwrap_err();
            assert!(
                error.to_string().contains("Service web uses pre_start"),
                "{error}"
            );
            assert!(!fixture.0.join("mutation").exists());
        }
    }
}

#[tokio::test]
async fn private_apply_explains_blocked_home_binds_without_disclosing_the_rendered_path() {
    let fixture = Fixture::new(
        r#"case " $* " in
        *' config --format json '*) cat compose.yml;;
        *) touch "$(dirname "$0")/mutation";;
        esac"#,
    );
    let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
    runtime.client = citadel_docker::client::DockerClient::new(
        fixture.0.join("unused.sock"),
        Duration::from_secs(1),
    )
    .unwrap();
    let mut source = stack_source();
    source.private_environment = true;
    source.files[0].content = br#"{"services":{"web":{"image":"nginx:alpine","volumes":[{"type":"bind","source":"/home/private-sentinel/demo/data","target":"/usr/share/nginx/html","read_only":true}]}}}"#.to_vec();
    for (admin, reason) in [(false, "administrator"), (true, "under /home")] {
        runtime.admission.storage.use_host_binds = admin;
        let error = runtime
            .apply(&source, &[], None, &CancellationToken::new(), None)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(reason), "{error}");
        assert!(!error.contains("private-sentinel"));
        assert!(!fixture.0.join("mutation").exists());
    }
}

#[tokio::test]
async fn private_apply_reports_clean_checks_without_exposing_docker_output() {
    use citadel_platforms::security::{PolicyMode, Protection};
    use citadel_stacks::{StackApplyEventType, StackError, StackProgress};

    let fixture = Fixture::new(
        r#"case " $* " in
        *' config --format json '*) cat compose.yml;;
        *' rm '*) echo private-sentinel >&2; exit 1;;
        *) echo private-sentinel;;
    esac"#,
    );
    let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
    runtime.admission.policy.protections = [Protection::NoNewPrivileges].into();
    let mut source = stack_source();
    source.private_environment = true;
    for (mode, warn) in [
        (PolicyMode::Enforced, false),
        (PolicyMode::Evaluate, true),
        (PolicyMode::Evaluate, false),
        (PolicyMode::Disabled, false),
    ] {
        runtime.admission.policy.mode = mode;
        source.files[0].content = if warn {
            br#"{"services":{"web":{"image":"example"}}}"#.to_vec()
        } else {
            br#"{"services":{"web":{"image":"example","security_opt":["no-new-privileges:true"]}}}"#
                .to_vec()
        };
        let cancel = CancellationToken::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let progress = StackProgress::new(tx, vec![], cancel.clone());
        let result = runtime
            .apply(&source, &[], None, &cancel, Some(&progress))
            .await
            .unwrap();
        assert_eq!(result.status, StackReleaseStatus::Healthy);
        assert_eq!(
            result.messages.len(),
            usize::from(mode != PolicyMode::Disabled)
        );
        for item in &result.messages {
            let sent = rx.try_recv().unwrap();
            for event in [item, &sent] {
                assert_eq!(event.event_type, StackApplyEventType::PolicyFinding);
                assert!(event.service.is_none());
                assert_eq!(event.policy_rule.is_some(), warn);
                assert_eq!(event.message.is_some(), warn);
                assert!(
                    !event
                        .message
                        .as_deref()
                        .unwrap_or_default()
                        .contains("private-sentinel")
                );
            }
        }
        assert!(rx.try_recv().is_err());
    }
    // A clean model check does not imply the deployment command ran.
    runtime.admission.policy.mode = PolicyMode::Evaluate;
    runtime.destroy_before_deploy = true;
    assert!(matches!(
        runtime.apply(&source, &[], None, &CancellationToken::new(), None).await,
        Err(StackError::Validation(message)) if !message.contains("private-sentinel")
    ));

    // A real advisory must reach progress (and the failure Activity) even
    // when removal fails before Compose up can be submitted.
    source.files[0].content = br#"{"services":{"web":{"image":"example"}}}"#.to_vec();
    let cancel = CancellationToken::new();
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let progress = StackProgress::new(tx, vec![], cancel.clone());
    assert!(matches!(
        runtime.apply(&source, &[], None, &cancel, Some(&progress)).await,
        Err(StackError::Validation(message)) if !message.contains("private-sentinel")
    ));
    let warning = rx
        .try_recv()
        .expect("private teardown dropped the advisory");
    assert_eq!(warning.event_type, StackApplyEventType::PolicyFinding);
    assert!(warning.service.is_none());
    assert!(warning.policy_rule.is_some());
    let message = warning.message.unwrap();
    assert!(message.contains("no-new-privileges"), "{message}");
    assert!(!message.contains("private-sentinel"));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn private_rollout_explains_a_port_conflict_without_quoting_docker_output() {
    use citadel_stacks::{StackApplyEventType, StackProgress};
    let fixture = Fixture::new(
        r#"case " $* " in
        *' stack config '*|*' config --format json '*) echo '{"services":{}}'; exit 0;;
        *' stack deploy '*) echo 'port 31999 is already in use by service private-sentinel as an ingress port' >&2;;
        *) echo 'private-sentinel Bind for 127.0.0.1:31999 failed: port is already allocated' >&2;;
    esac
    exit 1"#,
    );
    for mode in [
        StackOrchestrationMode::DockerCompose,
        StackOrchestrationMode::DockerSwarm,
    ] {
        let mut source = stack_source();
        source.private_environment = true;
        let cancel = CancellationToken::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let progress = StackProgress::new(tx, vec![], cancel.clone());
        let result = stack(&fixture, mode)
            .apply(&source, &[], None, &cancel, Some(&progress))
            .await
            .unwrap();
        assert_eq!(result.status, StackReleaseStatus::Failed);
        let mut sent = Vec::new();
        while let Ok(item) = rx.try_recv() {
            sent.push(item);
        }
        assert_eq!(result.messages, sent);
        let [check, diagnostic] = sent.as_slice() else {
            panic!("missing diagnostic: {sent:?}")
        };
        assert_eq!(check.event_type, StackApplyEventType::PolicyFinding);
        assert_eq!(diagnostic.event_type, StackApplyEventType::SystemMessage);
        assert!(
            diagnostic
                .error_detail()
                .unwrap()
                .contains("published port is already in use")
        );
        assert!(!format!("{sent:?}").contains("private-sentinel"));
        assert!(!format!("{sent:?}").contains("31999"));
    }
}

#[tokio::test]
async fn scoped_private_apply_redacts_docker_failure_but_retains_submission_outcome() {
    let fixture = Fixture::new(
        r#"case " $* " in
        *' config --format json '*) echo '{"services":{"web":{"image":"example"}}}';;
        *) echo "private-sentinel" >&2; exit 1;;
    esac"#,
    );
    let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
    runtime.admission.policy.mode = citadel_platforms::security::PolicyMode::Disabled;
    runtime.service_names.push("web".into());
    let mut source = stack_source();
    source.private_environment = true;
    source.files[0].content = b"services: {web: {image: example}}".to_vec();
    let result = runtime
        .apply(&source, &[], None, &CancellationToken::new(), None)
        .await
        .unwrap();
    assert_eq!(result.status, StackReleaseStatus::Failed);
    assert!(result.messages.is_empty());
}

fn compose_config_fixture() -> Fixture {
    Fixture::new(
        r#"case " $* " in *' config --format json '*) exec docker "$@";; *) touch "$(dirname "$0")/mutation";; esac"#,
    )
}

#[tokio::test]
#[ignore = "requires Compose and an isolated CITADEL_FILES_TEST_SOCKET with caddy:2-alpine"]
async fn managed_mount_conflicts_stop_before_compose_removal() {
    let socket = std::env::var("CITADEL_FILES_TEST_SOCKET").unwrap();
    assert!(socket.starts_with("/tmp/"));
    for (target, separate) in [
        ("/${CONFIG_PATH}", None),
        ("/app/config", Some(false)),
        ("/app/config", Some(true)),
    ] {
        let fixture = compose_config_fixture();
        let mut source = stack_source();
        let mut base = String::from(
            "volumes:\n  citadel-file-first: {external: true}\n  citadel-file-second: {external: true}\nservices:\n  web:\n    image: nginx:alpine\n    volumes:\n      - {type: volume, source: citadel-file-first, target: 'TARGET', read_only: true, volume: {subpath: content}}\n",
        );
        base = base.replace("TARGET", target);
        if let Some(separate) = separate {
            let extra = "      - {type: volume, source: citadel-file-second, target: '${DEST}/extra.conf', read_only: true, volume: {subpath: content}}\n";
            if separate {
                source.compose_paths.push("override.yml".into());
                source.files.push(StackSourceFile {
                    relative_path: "override.yml".into(),
                    content: format!("services:\n  web:\n    volumes:\n{extra}").into_bytes(),
                });
            } else {
                base.push_str(extra);
            }
        }
        source.files[0].content = base.into_bytes();
        let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
        runtime.client = citadel_docker::client::DockerClient::with_endpoint(
            DockerEndpoint::Unix(socket.clone().into()),
            Duration::from_secs(30),
            "/host",
        )
        .unwrap();
        runtime.admission.storage.read_existing = true;
        runtime.destroy_before_deploy = true;
        let owner = uuid::Uuid::now_v7().simple();
        for path in ["first", "second"] {
            let name = format!("citadel-file-{owner}-{}", uuid::Uuid::now_v7().simple());
            for file in &mut source.files {
                file.content = String::from_utf8_lossy(&file.content)
                    .replace(&format!("citadel-file-{path}"), &name)
                    .into_bytes();
            }
            source.files.push(StackSourceFile {
                relative_path: path.into(),
                content: b"test".to_vec(),
            });
            source.config_volumes.insert(path.into(), name);
        }
        let (invalid, valid, expected) = if separate.is_some() {
            (
                vec!["DEST=/app/config"],
                "DEST=/app/config-cache",
                "at or below",
            )
        } else {
            (
                vec!["CONFIG_PATH=", "CONFIG_PATH=."],
                "CONFIG_PATH=app/app.conf",
                "non-root",
            )
        };
        for value in invalid {
            let err = runtime
                .apply(
                    &source,
                    &[value.into()],
                    None,
                    &CancellationToken::new(),
                    None,
                )
                .await
                .unwrap_err();
            assert!(err.to_string().contains(expected), "{value}: {err}");
            assert!(!fixture.0.join("mutation").exists());
        }
        runtime
            .apply(
                &source,
                &[valid.into()],
                None,
                &CancellationToken::new(),
                None,
            )
            .await
            .unwrap();
        assert!(fixture.0.join("mutation").exists());
        for volume in source.config_volumes.values() {
            runtime.client.delete_volume(volume, false).await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires Docker Compose CLI; renders configuration without contacting a daemon"]
async fn compose_namespace_override_survives_sibling_interpolation() {
    use citadel_platforms::security::{PolicyMode, Protection, RuleOverride, WorkloadOverrides};

    let fixture = compose_config_fixture();
    let mut source = stack_source();
    source.files[0].content = b"services:\n  web:\n    image: example\n    network_mode: host\n    cgroup: private\n    security_opt: [no-new-privileges:true]\n  db:\n    image: example\n    pull_policy: ${PULL_POLICY}\n    cgroup: private\n    security_opt: [no-new-privileges:true]\n".to_vec();
    let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
    runtime.admission.policy.mode = PolicyMode::Enforced;
    let env = ["PULL_POLICY=always".into()];
    let cancel = CancellationToken::new();
    let denied = runtime
        .apply(&source, &env, None, &cancel, None)
        .await
        .unwrap();
    assert_eq!(denied.status, StackReleaseStatus::Failed);
    assert!(
        denied
            .messages
            .iter()
            .any(|message| message.service.as_deref() == Some("web")
                && message.policy_rule == Some(citadel_stacks::StackPolicyRule::NetworkMode))
    );
    assert!(!fixture.0.join("mutation").exists());

    runtime.admission.policy = WorkloadOverrides {
        protections: [(Protection::HostNamespaces, RuleOverride::Off)].into(),
        ..Default::default()
    }
    .resolve(&runtime.admission.policy)
    .unwrap();
    let allowed = runtime
        .apply(&source, &env, None, &cancel, None)
        .await
        .unwrap();
    assert_eq!(
        allowed.status,
        StackReleaseStatus::Healthy,
        "{:?}",
        allowed.messages
    );
    assert!(fixture.0.join("mutation").exists());
}

#[tokio::test]
#[ignore = "requires Docker Compose CLI; renders configuration without contacting a daemon"]
async fn compose_storage_override_keeps_engine_mounts_blocked() {
    use citadel_platforms::security::{Protection, RuleOverride, WorkloadOverrides};

    let fixture = compose_config_fixture();
    let mut source = stack_source();
    source.files[0].content =
        b"services:\n  web:\n    image: example\n    volumes: [\"/run:/data:${MODE}\"]\n".to_vec();
    let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
    runtime.admission.storage.use_host_binds = true;
    runtime.admission.policy = WorkloadOverrides {
        protections: [(Protection::HostStorage, RuleOverride::Off)].into(),
        ..Default::default()
    }
    .resolve(&runtime.admission.policy)
    .unwrap();
    for mode in ["ro", "rw"] {
        let error = runtime
            .apply(
                &source,
                &[format!("MODE={mode}")],
                None,
                &CancellationToken::new(),
                None,
            )
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("web grants engine control through volumes"),
            "{error}"
        );
        assert!(!fixture.0.join("mutation").exists());
    }
}

#[tokio::test]
#[ignore = "requires Docker Compose CLI; renders configuration without contacting a daemon"]
async fn compose_preflight_checks_interpolated_profile_service_in_an_override() {
    let fixture = compose_config_fixture();
    let mut source = stack_source();
    source.files[0].content =
        b"services:\n  web:\n    image: example\n    profiles: [manual]\n    depends_on: [dependency]\n  dependency:\n    image: example\n    volumes: [/run:/data:ro]\n".to_vec();
    source.files.push(StackSourceFile {
        relative_path: "extra.yaml".into(),
        content: b"services:\n  web:\n    volumes:\n      - \"${TEST_MOUNT}:/data:ro\"\n".to_vec(),
    });
    source.compose_paths.push("extra.yaml".into());
    let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
    runtime.service_names = vec!["web".into()];
    let error = runtime
        .apply(
            &source,
            &["TEST_MOUNT=/run".into()],
            None,
            &CancellationToken::new(),
            None,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("web grants engine control through volumes"),
        "{error}"
    );
    assert!(!fixture.0.join("mutation").exists());
    let denied = runtime
        .apply(
            &source,
            &["TEST_MOUNT=/srv/example".into()],
            None,
            &CancellationToken::new(),
            None,
        )
        .await
        .unwrap_err();
    assert!(denied.to_string().contains("require an administrator"));
    assert!(!fixture.0.join("mutation").exists());
    runtime.admission.storage.use_host_binds = true;
    let unverified = runtime
        .apply(
            &source,
            &["TEST_MOUNT=/srv/example".into()],
            None,
            &CancellationToken::new(),
            None,
        )
        .await
        .unwrap_err();
    assert!(
        unverified
            .to_string()
            .contains("Cannot verify bind sources")
    );
    assert!(!fixture.0.join("mutation").exists());
    // The dependency still has its denied mount, but a service-scoped up does not start it.
    source.files.last_mut().unwrap().content =
        b"services:\n  web:\n    tmpfs: [ /data ]\n".to_vec();
    let ordinary = runtime
        .apply(&source, &[], None, &CancellationToken::new(), None)
        .await
        .unwrap();
    assert_eq!(ordinary.status, StackReleaseStatus::Healthy);
    assert!(fixture.0.join("mutation").exists());
}

#[tokio::test]
async fn swarm_stack_limit_support_follows_each_services_placement() {
    use axum::{Json, Router, routing::get};
    use citadel_platforms::security::{PolicyMode, WorkloadPolicy};
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let node_checks = Arc::new(AtomicUsize::new(0));
    let counter = node_checks.clone();
    let app = Router::new()
        .route("/version", get(|| async { Json(json!({"ApiVersion": "1.49", "MinAPIVersion": "1.41"})) }))
        .route("/v1.49/info", get(|| async {
            Json(json!({"MemoryLimit": true, "Swarm": {"ControlAvailable": true, "NodeID": "manager"}}))
        }))
        .route("/v1.49/nodes", get(move || {
            counter.fetch_add(1, Ordering::Relaxed);
            async { Json(json!([{"ID": "manager"}, {"ID": "worker"}])) }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let fixture =
        Fixture::new(r#"case " $* " in *" stack config "*) cat "$(dirname "$0")/rendered";; esac"#);
    let flexible = json!({"deploy": {"resources": {"limits": {"memory": "32M"}}}});
    let rendered = json!({"services": {
        "a_flexible": flexible,
        "b_manager": {"deploy": {
            "placement": {"constraints": ["node.id == manager"]},
            "resources": {"limits": {"memory": "64M"}}
        }},
        "c_worker": {"deploy": {
            "placement": {"constraints": ["node.role == worker"]},
            "resources": {"limits": {"memory": "32M"}}
        }}
    }});
    std::fs::write(fixture.0.join("rendered"), rendered.to_string()).unwrap();
    let mut runtime = stack(&fixture, StackOrchestrationMode::DockerSwarm);
    runtime.client = citadel_docker::client::DockerClient::with_endpoint(
        endpoint,
        Duration::from_secs(2),
        "/host",
    )
    .unwrap();
    runtime.admission.policy = WorkloadPolicy {
        mode: PolicyMode::Enforced,
        restrict_limits: true,
        max_memory_bytes: Some(64 << 20),
        ..WorkloadPolicy::for_new_platform(true)
    };
    let result = runtime
        .apply(&stack_source(), &[], None, &CancellationToken::new(), None)
        .await
        .unwrap();
    server.abort();
    let services: Vec<_> = result
        .messages
        .iter()
        .filter(|item| item.event_type == citadel_stacks::StackApplyEventType::PolicyFinding)
        .filter_map(|item| item.service.as_deref())
        .collect();
    assert_eq!(services, ["a_flexible", "c_worker"]);
    assert_eq!(node_checks.load(Ordering::Relaxed), 1);
}

#[tokio::test]
#[ignore = "requires Docker CLI; renders native Swarm configuration without contacting a daemon"]
async fn swarm_preflight_denies_a_resolved_driver_device_before_deploy() {
    let fixture = Fixture::new(
        r#"case " $* " in *' stack config '*) exec docker "$@";; *) touch "$(dirname "$0")/mutation";; esac"#,
    );
    let mut source = stack_source();
    source.files[0].content = b"version: '3.8'\nservices:\n  web:\n    image: example\n    volumes: [data:/data]\nvolumes:\n  data:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: ${TEST_MOUNT}\n".to_vec();
    let runtime = stack(&fixture, StackOrchestrationMode::DockerSwarm);
    let error = runtime
        .apply(
            &source,
            &["TEST_MOUNT=/run".into()],
            None,
            &CancellationToken::new(),
            None,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("web grants engine control through volumes"),
        "{error}"
    );
    assert!(!fixture.0.join("mutation").exists());
}

#[tokio::test]
async fn conversion_checks_both_models_before_stopping_compose() {
    for unsafe_mode in ["compose", "swarm"] {
        let fixture = Fixture::new(
            r#"case " $* " in
            *' config --format json '*) mode=compose;;
            *' stack config '*) mode=swarm;;
            *) touch "$(dirname "$0")/mutation"; exit 0;;
        esac
        if [ "$mode" = "$(cat "$(dirname "$0")/unsafe-mode")" ]; then
            echo '{"services":{"worker":{"volumes":[{"type":"bind","source":"/run"}]}}}'
        else
            echo '{"services":{}}'
        fi"#,
        );
        std::fs::write(fixture.0.join("unsafe-mode"), unsafe_mode).unwrap();
        std::fs::write(fixture.0.join("compose.yml"), "services: {}").unwrap();
        let runtime = stack(&fixture, StackOrchestrationMode::DockerSwarm);
        let error = runtime
            .apply_directory(
                &fixture.0,
                &stack_source(),
                &[],
                None,
                true,
                &CancellationToken::new(),
                None,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("worker grants engine control through volumes"),
            "{error}"
        );
        assert!(!fixture.0.join("mutation").exists());
    }
}

#[tokio::test]
#[ignore = "requires an isolated disposable CITADEL_FILES_TEST_SOCKET with caddy:2-alpine loaded"]
async fn managed_config_survives_staging_cleanup_restart_and_rollback() {
    use citadel_stacks::{
        StackOperationClaim, StackSpec,
        files::{FileKind, StackFile},
    };
    use uuid::Uuid;
    let socket = std::env::var("CITADEL_FILES_TEST_SOCKET").unwrap();
    assert!(socket.starts_with("/tmp/"));
    let endpoint = DockerEndpoint::Unix(socket.into());
    let fixture = Fixture::new("");
    let mut runtime = stack(&fixture, StackOrchestrationMode::DockerCompose);
    runtime.client = citadel_docker::client::DockerClient::with_endpoint(
        endpoint.clone(),
        Duration::from_secs(30),
        "/host",
    )
    .unwrap();
    runtime.project_name = format!("files-{}", Uuid::now_v7().simple());
    runtime.docker = "docker".into();
    runtime.pull_images = false;
    runtime.admission.storage.read_existing = true;
    let compose = r#"services:
  web:
    image: caddy:${TAG}
    env_file: [.env, ./env/web.env]
    environment:
      APP_MODE: production
    volumes: ['./Caddyfile:/etc/caddy/Caddyfile:ro']
"#;
    let docker = |args: &[&str]| {
        let output = std::process::Command::new("docker")
            .arg("-H")
            .arg(endpoint.docker_host().unwrap())
            .args(["compose", "-p", &runtime.project_name])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let mut spec = StackSpec::WebEditor {
        compose_file: compose.into(),
        common: Default::default(),
        update_behavior: citadel_stacks::StackUpdateBehavior::Disabled,
    };
    let owner = Uuid::now_v7();
    let first = Uuid::now_v7();
    for (revision, text) in [
        (first, "revision-one"),
        (Uuid::now_v7(), "revision-two"),
        (first, "revision-one"),
    ] {
        let caddyfile = format!(":80 {{\n    respond \"{text}\"\n}}\n");
        let mut source = stack_source();
        source.files[0].content = compose.as_bytes().to_vec();
        spec.common_mut().files = Some(
            [
                (".env", "TAG=2-alpine\r\nSITE_NAME=demo", true),
                (
                    "env/web.env",
                    "TAG=service-only\nAPP_MODE=development",
                    false,
                ),
                ("Caddyfile", caddyfile.as_str(), false),
            ]
            .into_iter()
            .map(|(path, value, project)| StackFile {
                bindings: None,
                path: path.into(),
                kind: if path == "Caddyfile" {
                    FileKind::Config
                } else {
                    FileKind::Environment
                },
                project,
                content: Some(value.into()),
                revision: Some(if path == "Caddyfile" {
                    revision
                } else {
                    Uuid::now_v7()
                }),
            })
            .collect(),
        );
        let claim = StackOperationClaim {
            registry_association: None,
            stack_id: owner,
            release_id: Uuid::now_v7(),
            platform_id: Uuid::now_v7(),
            name: runtime.project_name.clone(),
            project_name: runtime.project_name.clone(),
            platform_type: citadel_platforms::PlatformKind::Docker,
            spec: spec.clone(),
            row_version: 1,
            actor_id: Uuid::now_v7(),
            operation: "Apply".into(),
            service_names: vec![],
        };
        citadel_stacks::files::prepare(&mut source, &claim).unwrap();
        if text == "revision-two" {
            // Admission inspects the actual external volume. A rejection must
            // discard the staged revision and leave revision one available.
            runtime.admission.policy.mode = citadel_platforms::security::PolicyMode::Enforced;
            let denied = runtime
                .apply(&source, &[], None, &CancellationToken::new(), None)
                .await;
            assert!(!matches!(denied, Ok(result) if result.status == StackReleaseStatus::Healthy));
            assert!(
                matches!(runtime.client.inspect_volume(&source.config_volumes["Caddyfile"]).await,
                Err(citadel_docker::client::DockerError::Api { status, .. }) if status.as_u16() == 404)
            );
            runtime
                .client
                .inspect_volume(&format!(
                    "citadel-file-{}-{}",
                    owner.simple(),
                    first.simple()
                ))
                .await
                .unwrap();
            runtime.admission.policy.mode = citadel_platforms::security::PolicyMode::Evaluate;
        }
        let result = runtime
            .apply(&source, &[], None, &CancellationToken::new(), None)
            .await
            .unwrap();
        assert_eq!(result.status, StackReleaseStatus::Healthy);
        docker(&["restart", "web"]);
        let output = docker(&[
            "exec",
            "-T",
            "web",
            "sh",
            "-ec",
            r#"test -f /etc/caddy/Caddyfile && test -f /etc/passwd && test "$APP_MODE" = production && test "$TAG" = service-only && test "$SITE_NAME" = demo && wget -qO- http://127.0.0.1:80/"#,
        ]);
        assert_eq!(output, text);
    }
    let mut previous = None;
    for text in ["prod-one", "prod-two"] {
        let mut source = stack_source();
        source.files[0].content=b"services:\n  web:\n    image: caddy:2-alpine\n    configs: [{source: app, target: /etc/caddy/Caddyfile}]\nconfigs: {app: {file: ./default.conf}}".to_vec();
        source.compose_paths.push("prod.yml".into());
        source.resolved_commit_sha = Some("b".repeat(40));
        let prod = format!(":80 {{\n respond \"{text}\"\n}}\n");
        for (path, data) in [
            ("default.conf", ":80"),
            ("prod.conf", prod.as_str()),
            ("prod.yml", "configs: {app: {file: ./prod.conf}}"),
        ] {
            source.files.push(StackSourceFile {
                relative_path: path.into(),
                content: data.as_bytes().into(),
            });
        }
        let spec = serde_json::from_value(serde_json::json!({"$type":"Git","gitRepoId":Uuid::now_v7(),"branch":"main","composePaths":source.compose_paths})).unwrap();
        let claim = StackOperationClaim {
            registry_association: None,
            stack_id: owner,
            release_id: Uuid::now_v7(),
            platform_id: Uuid::now_v7(),
            actor_id: Uuid::now_v7(),
            row_version: 1,
            name: "web".into(),
            project_name: runtime.project_name.clone(),
            platform_type: citadel_platforms::PlatformKind::Docker,
            spec,
            operation: "Apply".into(),
            service_names: vec![],
        };
        citadel_stacks::files::prepare(&mut source, &claim).unwrap();
        assert_ne!(previous.as_ref(), Some(&source.config_volumes["prod.conf"]));
        previous = Some(source.config_volumes["prod.conf"].clone());
        let result = runtime
            .apply(&source, &[], None, &CancellationToken::new(), None)
            .await
            .unwrap();
        assert_eq!(result.status, StackReleaseStatus::Healthy);
        assert_eq!(
            docker(&["exec", "-T", "web", "cat", "/etc/caddy/Caddyfile"]),
            prod
        );
    }
    docker(&["down"]);
}

#[test]
fn nested_git_files_stay_private_and_reject_committed_collisions() {
    use citadel_stacks::{
        StackOperationClaim, StackSpec,
        files::{FileKind, StackFile, prepare},
    };
    use uuid::Uuid;
    let mut source = stack_source();
    source.working_directory = "apps/api".into();
    source.compose_paths = vec!["apps/api/compose.yml".into()];
    source.files[0].relative_path = source.compose_paths[0].clone();
    source.files[0].content = b"services:\n  web:\n    image: caddy:2\n    env_file: .env\n    volumes: ['./Caddyfile:/etc/caddy/Caddyfile:ro']".to_vec();
    source.files.push(StackSourceFile {
        relative_path: "apps/api/Caddyfile".into(),
        content: b":80".to_vec(),
    });
    source.resolved_commit_sha = Some("a".repeat(40));
    let mut spec:StackSpec = serde_json::from_value(serde_json::json!({
        "$type":"Git", "gitRepoId":Uuid::now_v7(), "branch":"main", "workingDirectory":source.working_directory,
        "composePaths":source.compose_paths,
    })).unwrap();
    spec.common_mut().files = Some(vec![StackFile {
        bindings: None,
        path: ".env".into(),
        kind: FileKind::Environment,
        project: true,
        revision: Some(Uuid::now_v7()),
        content: Some("TAG=one".into()),
    }]);
    let mut claim = StackOperationClaim {
        registry_association: None,
        stack_id: Uuid::now_v7(),
        release_id: Uuid::now_v7(),
        platform_id: Uuid::now_v7(),
        actor_id: Uuid::now_v7(),
        row_version: 1,
        name: "web".into(),
        project_name: "web".into(),
        platform_type: citadel_platforms::PlatformKind::Docker,
        spec,
        operation: "Apply".into(),
        service_names: vec![],
    };
    let mut first = source.clone();
    prepare(&mut first, &claim).unwrap();
    assert_eq!(first.env_file_paths, ["apps/api/.env"]);
    assert_eq!(first.config_volumes.len(), 1);
    assert_eq!(source.files.len(), 2);
    let mut second = source.clone();
    let file = &mut claim.spec.common_mut().files.as_mut().unwrap()[0];
    file.revision = Some(Uuid::now_v7());
    file.content = Some("TAG=two".into());
    prepare(&mut second, &claim).unwrap();
    assert_eq!(first.config_volumes, second.config_volumes);
    assert_eq!(second.files.last().unwrap().content, b"TAG=two");
    source.files.push(StackSourceFile {
        relative_path: "apps/api/.env".into(),
        content: b"TAG=committed".to_vec(),
    });
    let error = prepare(&mut source, &claim).unwrap_err().to_string();
    assert!(error.contains("apps/api/.env"));
    assert!(!error.contains("TAG="));
    assert_eq!(source.files.last().unwrap().content, b"TAG=committed");
}

#[tokio::test]
#[ignore = "requires an isolated disposable CITADEL_FILES_TEST_SOCKET with caddy:2-alpine loaded"]
async fn deployment_managed_config_survives_recreation_and_failed_preparation() {
    use citadel_docker::client::{DockerClient, deployments::with_configs};
    let socket = std::env::var("CITADEL_FILES_TEST_SOCKET").unwrap();
    assert!(socket.starts_with("/tmp/"));
    let endpoint = DockerEndpoint::Unix(socket.into());
    let client =
        DockerClient::with_endpoint(endpoint.clone(), Duration::from_secs(30), "/host").unwrap();
    let cancel = CancellationToken::new();
    let owner = uuid::Uuid::now_v7().simple();
    let name = format!("deployment-{owner}");
    let volume = format!("citadel-file-{owner}-{}", uuid::Uuid::now_v7().simple());
    let image = "caddy:2-alpine";
    let config = std::collections::HashMap::from([(
        volume.clone(),
        ":80 {\n respond \"managed\"\n}\n".to_string(),
    )]);
    // A failed writer must not poison future attempts at this revision.
    assert!(
        client
            .prepare_configs("missing:writer", config.clone(), &cancel)
            .await
            .is_err()
    );
    assert!(matches!(client.inspect_volume(&volume).await,
        Err(citadel_docker::client::DockerError::Api { status, .. }) if status.as_u16() == 404));
    let body = with_configs(
        serde_json::json!({"Image":image,"HostConfig":{"Mounts":[]}}),
        [
            (volume.clone(), "/etc/caddy/Caddyfile".to_string()),
            (volume.clone(), "/etc/second.conf".into()),
        ],
    )
    .unwrap();
    for _ in 0..2 {
        client
            .prepare_configs(image, config.clone(), &cancel)
            .await
            .unwrap();
        let deployed = client
            .apply_container_config(&name, image, &body, false, &cancel)
            .await
            .unwrap();
        let id = &deployed.docker_container_id;
        let wrong =
            std::collections::HashMap::from([(volume.clone(), "unrelated content".to_string())]);
        assert!(client.prepare_configs(image, wrong, &cancel).await.is_err());
        let output = std::process::Command::new("docker")
            .arg("-H")
            .arg(endpoint.docker_host().unwrap())
            .args([
                "exec",
                id,
                "sh",
                "-ec",
                "test -f /etc/passwd && cmp /etc/second.conf /etc/caddy/Caddyfile || exit 1
                 for i in 1 2 3 4 5; do wget -qO- http://127.0.0.1:80/ && exit 0; sleep 1; done
                 exit 1",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"managed");
        client.delete_container(id, true, true).await.unwrap();
    }
}
