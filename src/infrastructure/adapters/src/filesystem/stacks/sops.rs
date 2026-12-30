use crate::connectors::SopsProvider;
use citadel_bindings::secret_providers::{FileDecryptionError, FileDecryptor};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires an isolated Core data root with approved SOPS and a disposable age fixture"]
async fn sops_descriptor_decrypts_only_authenticated_documents() {
    let root = std::path::PathBuf::from(std::env::var_os("CITADEL_TEST_SOPS_FIXTURE").unwrap());
    let key = zeroize::Zeroizing::new(std::fs::read_to_string(root.join("sample.key")).unwrap());
    let mut input = std::fs::read(root.join("file.env")).unwrap();
    let cancel = CancellationToken::new();
    let output = SopsProvider
        .decrypt(&key, vec![&input], &cancel)
        .await
        .unwrap();
    assert_eq!(output.len(), 1);
    assert!(output[0].starts_with(b"APP_TOKEN="));
    assert!(!citadel_stacks::sops::encrypted(
        std::str::from_utf8(&output[0]).unwrap()
    ));
    assert!(
        SopsProvider
            .decrypt("", vec![&input], &cancel)
            .await
            .is_err()
    );
    let start = input.windows(5).position(|w| w == b"data:").unwrap() + 5;
    input[start] = if input[start] == b'A' { b'B' } else { b'A' };
    let error = SopsProvider
        .decrypt(&key, vec![&input], &cancel)
        .await
        .unwrap_err();
    assert_eq!(error, FileDecryptionError::Invalid);
    cancel.cancel();
    assert!(matches!(
        SopsProvider.decrypt(&key, vec![&input], &cancel).await,
        Err(FileDecryptionError::Cancelled)
    ));
}

#[tokio::test]
#[ignore = "uses the pinned SOPS executable and a disposable Docker socket preloaded with BusyBox"]
async fn sops_compose_snapshot_rollback_and_service_mapping() {
    use citadel_docker::{
        client::DockerClient,
        stacks::{LocalStackApply, host::execute},
    };
    use citadel_stacks::{
        StackOrchestrationMode, StackReleaseStatus,
        host::{HostEnvMode, HostRequest, HostSelection},
        sops::SopsFile,
    };
    use std::{env, fs};
    let root = std::path::PathBuf::from(env::var_os("CITADEL_TEST_SOPS_FIXTURE").unwrap());
    let key = zeroize::Zeroizing::new(fs::read_to_string(root.join("sample.key")).unwrap());
    let dir = tempfile::Builder::new()
        .prefix("sops-project-")
        .tempdir()
        .unwrap();
    let socket = env::var("CITADEL_RUNTIME_DOCKER_SOCKET").unwrap();
    assert_ne!(socket, "/var/run/docker.sock");
    assert_eq!(env::var("DOCKER_HOST").unwrap(), format!("unix://{socket}"));
    let client = DockerClient::new(socket, Duration::from_secs(10)).unwrap();
    let project = format!("sops-{}", Uuid::now_v7().simple());
    let runtime = LocalStackApply {
        admission: Default::default(),
        docker: "docker".into(),
        client,
        project_name: project.clone(),
        orchestration: StackOrchestrationMode::DockerCompose,
        destroy_before_deploy: false,
        pre_deploy: None,
        post_deploy: None,
        service_names: vec![],
        pull_images: false,
    };
    let cancel = CancellationToken::new();
    fs::write(
        dir.path().join("compose.yaml"),
        r#"services:
  api:
    image: busybox:1.37.0
    command: [sleep, '120']
    network_mode: none
    security_opt: [no-new-privileges:true]
    cgroup: private
    env_file: ./api.env
    environment:
      DATABASE_PASSWORD: "${DB_PASSWORD:?required}"
      MODE: production
"#,
    )
    .unwrap();
    fs::write(dir.path().join("defaults.env"), "DB_PASSWORD=overridden\n").unwrap();
    let service = fs::read(root.join("service.env")).unwrap();
    fs::write(dir.path().join("api.enc.env"), &service).unwrap();
    let host = HostSelection {
        directory: dir.path().display().to_string(),
        compose_paths: vec!["compose.yaml".into()],
        env_mode: HostEnvMode::Explicit,
        env_file_paths: vec!["defaults.env".into(), "secrets.enc.env".into()],
        sops_files: vec![SopsFile {
            path: "api.enc.env".into(),
            use_as: Some("api.env".into()),
        }],
        ..Default::default()
    };
    let mut original = None;
    let mut id = String::new();
    for (version, rollback) in [("A", false), ("B", false), ("A", true)] {
        let disk = if rollback {
            original.take().unwrap()
        } else {
            fs::copy(
                root.join(format!("{version}.env")),
                dir.path().join("secrets.enc.env"),
            )
            .unwrap();
            let snap = execute(
                &runtime.client,
                HostRequest::Read {
                    host: host.clone(),
                    restricted: false,
                    project: project.clone(),
                    approved: None,
                    preview_path: None,
                },
                &cancel,
            )
            .await
            .unwrap();
            assert!(snap.problem.is_none());
            assert_eq!(snap.encrypted_paths.len(), 2);
            if original.is_none() {
                original = Some(snap.clone())
            }
            snap
        };
        let mut source = disk.source(&disk.selection).unwrap();
        let docs = disk
            .encrypted_paths
            .iter()
            .map(|p| {
                source
                    .files
                    .iter()
                    .find(|f| &f.relative_path == p)
                    .unwrap()
                    .content
                    .as_slice()
            })
            .collect();
        let outputs = SopsProvider.decrypt(&key, docs, &cancel).await.unwrap();
        let mut inputs = vec![];
        for (path, text) in disk.encrypted_paths.iter().zip(outputs) {
            inputs.push((path.clone(), String::from_utf8(text.clone()).unwrap()));
            let file = source
                .files
                .iter_mut()
                .find(|f| f.relative_path == *path)
                .unwrap();
            file.content = text;
            if path == "api.enc.env" {
                file.relative_path = "api.env".into();
            }
        }
        if !rollback {
            let result = execute(
                &runtime.client,
                HostRequest::ValidateSops {
                    host: disk.selection.clone(),
                    restricted: false,
                    project: project.clone(),
                    revision: disk.revision,
                    inputs,
                },
                &cancel,
            )
            .await
            .unwrap();
            assert_eq!(result.services, ["api"]);
            assert!(result.files.is_empty());
        }
        source.protected_dotenv = true;
        let result = runtime
            .apply(&source, &[], None, &cancel, None)
            .await
            .unwrap();
        assert_eq!(result.status, StackReleaseStatus::Healthy);
        assert!(!format!("{:?}", result.messages).contains("synthetic-"));
        id = runtime
            .client
            .list_containers(false)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.labels.get("com.docker.compose.project") == Some(&project))
            .unwrap()
            .id;
        verify_env(&id, &format!("synthetic-{version}")).await;
        assert!(!dir.path().join("api.env").exists());
    }
    assert!(
        fs::read(dir.path().join("secrets.enc.env")).unwrap()
            == fs::read(root.join("B.env")).unwrap()
    );
    runtime
        .client
        .delete_container(&id, false, true)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "uses a disposable Docker socket and an optional Swarm manager"]
async fn protected_repository_and_web_editor_staging() {
    use citadel_docker::{client::DockerClient, stacks::LocalStackApply};
    use citadel_stacks::{
        StackApplySource, StackOrchestrationMode, StackReleaseStatus, StackSourceFile,
    };
    use std::{env, fs};
    let root = std::path::PathBuf::from(env::var_os("CITADEL_TEST_SOPS_FIXTURE").unwrap());
    let key = zeroize::Zeroizing::new(fs::read_to_string(root.join("sample.key")).unwrap());
    let socket = env::var("CITADEL_RUNTIME_DOCKER_SOCKET").unwrap();
    assert_ne!(socket, "/var/run/docker.sock");
    assert_eq!(env::var("DOCKER_HOST").unwrap(), format!("unix://{socket}"));
    let project = format!("sops-{}", Uuid::now_v7().simple());
    let mut runtime = LocalStackApply {
        admission: Default::default(),
        docker: "docker".into(),
        client: DockerClient::new(socket, Duration::from_secs(10)).unwrap(),
        project_name: project.clone(),
        orchestration: StackOrchestrationMode::DockerCompose,
        destroy_before_deploy: false,
        pre_deploy: None,
        post_deploy: None,
        service_names: vec![],
        pull_images: false,
    };
    let cancel = CancellationToken::new();
    let project_env = fs::read(root.join("A.env")).unwrap();
    let service_env = fs::read(root.join("service.env")).unwrap();
    let mut files = SopsProvider
        .decrypt(&key, vec![&project_env, &service_env], &cancel)
        .await
        .unwrap()
        .into_iter();
    let yaml = r#"version: '3.8'
services:
  api:
    image: busybox:1.37.0
    command: [sleep, '120']
    env_file: ./api.env
    environment:
      DATABASE_PASSWORD: "${DB_PASSWORD}"
      MODE: production
"#;
    let input = |path: &str, content| StackSourceFile {
        relative_path: path.into(),
        content,
    };
    let standalone = format!(
        "{yaml}    network_mode: none\n    security_opt: [no-new-privileges:true]\n    cgroup: private\n"
    );
    let mut source = StackApplySource {
        host: None,
        private_environment: true,
        protected_dotenv: true,
        generated_env_path: None,
        working_directory: ".".into(),
        labels_override_path: None,
        config_volumes: Default::default(),
        resolved_commit_sha: Some("a".repeat(40)),
        compose_paths: vec!["compose.yml".into()],
        env_file_paths: vec!["defaults.env".into(), "secrets.env".into()],
        files: vec![
            input("compose.yml", standalone.into_bytes()),
            input("defaults.env", b"DB_PASSWORD=overridden\n".to_vec()),
            input("secrets.env", files.next().unwrap()),
            input("api.env", files.next().unwrap()),
        ],
    };
    for (git, expected) in [(true, "synthetic-A"), (false, "binding")] {
        let bindings = if git {
            vec![]
        } else {
            source.resolved_commit_sha = None;
            vec!["DB_PASSWORD=binding".into()]
        };
        let result = runtime
            .apply(&source, &bindings, None, &cancel, None)
            .await
            .unwrap();
        assert_eq!(result.status, StackReleaseStatus::Healthy);
        let id = runtime
            .client
            .list_containers(false)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.labels.get("com.docker.compose.project") == Some(&project))
            .unwrap()
            .id;
        verify_env(&id, expected).await;
        runtime
            .client
            .delete_container(&id, false, true)
            .await
            .unwrap();
    }
    if env::var("CITADEL_RUN_SWARM_LIFECYCLE").as_deref() != Ok("true") {
        return;
    }
    runtime.orchestration = StackOrchestrationMode::DockerSwarm;
    source.resolved_commit_sha = Some("a".repeat(40));
    source.files[0].content = format!("{yaml}    deploy: {{replicas: 0}}\n").into_bytes();
    // Native Swarm cannot enforce no-new-privileges. SOPS must not
    // change the ordinary policy result, even on a zero-replica fixture.
    let rejected = runtime
        .apply(&source, &[], None, &cancel, None)
        .await
        .unwrap();
    assert_eq!(rejected.status, StackReleaseStatus::Failed);
    assert!(rejected.messages.iter().any(|event| matches!(
        event.policy_rule,
        Some(citadel_stacks::StackPolicyRule::SwarmNoNewPrivileges)
    )));
    runtime.admission.policy.mode = citadel_platforms::security::PolicyMode::Evaluate;
    let result = runtime
        .apply(&source, &[], None, &cancel, None)
        .await
        .unwrap();
    let checked = tokio::process::Command::new("docker")
        .args([
            "service",
            "inspect",
            &format!("{project}_api"),
            "--format",
            "{{json .Spec.TaskTemplate.ContainerSpec.Env}}",
        ])
        .output()
        .await
        .unwrap();
    let removed = tokio::process::Command::new("docker")
        .args(["stack", "rm", &project])
        .output()
        .await
        .unwrap();
    assert_eq!(result.status, StackReleaseStatus::Healthy);
    assert!(checked.status.success() && removed.status.success());
    let envs: Vec<String> = serde_json::from_slice(&checked.stdout).unwrap();
    for var in [
        "DATABASE_PASSWORD=synthetic-A",
        // docker stack config keeps literal quotes in service env_file.
        "API_TOKEN='synthetic-service'",
        "MODE=production",
    ] {
        assert!(envs.iter().any(|e| e == var));
    }
}

async fn verify_env(id: &str, expected: &str) {
    let check = format!(
        r#"test "$DATABASE_PASSWORD" = {expected} &&
        test "$API_TOKEN" = synthetic-service &&
        test "$MODE" = production &&
        ! env | grep -qE '^(SOPS_|sops_|DB_PASSWORD=)'"#
    );
    let status = tokio::process::Command::new("docker")
        .args(["exec", id, "sh", "-ec", &check])
        .output()
        .await
        .unwrap()
        .status;
    assert!(status.success());
}
