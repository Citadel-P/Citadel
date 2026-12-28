//! Run via test/scripts/test-host-stack-source.sh with an isolated Docker socket
//! and tmpfs source tree. No connection to the active CLI context.
#![cfg(target_os = "linux")]
use citadel_adapters::connectors::routing::stacks::StackRuntimeRouter;
use citadel_database::MigrationRunner;
use citadel_docker::client::DockerClient;
use citadel_stacks::{
    StackRuntime,
    host::{HostSpec, Target},
};
use serde_json::json;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

async fn fixture() -> (sqlx::PgPool, DockerClient, StackRuntimeRouter, Target) {
    let daemon = std::env::var("CITADEL_HOST_TEST_DAEMON").unwrap();
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    let path = "/run/citadel-isolated.sock";
    let client = DockerClient::new(path, Duration::from_secs(5)).unwrap();
    let info = client.info().await.unwrap();
    assert_eq!(info.id, daemon);
    assert_eq!(info.containers, 0);
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',1,0,1,$3,0,$4,'Online',0)")
        .bind(platform).bind(format!("unix://{path}")).bind(format!("host-{platform}"))
        .bind(json!({"$type":"Docker","daemonId":daemon})).execute(&pool).await.unwrap();
    let router = StackRuntimeRouter::new(pool.clone(), client.clone(), None);
    let target = Target {
        directories: vec![],
        daemon,
        platform,
        policy_revision: 0,
        link: None,
    };
    (pool, client, router, target)
}

async fn finish(pool: sqlx::PgPool, client: DockerClient, target: Target) {
    assert_eq!(client.info().await.unwrap().containers, 0);
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(target.platform)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires test-host-stack-source.sh private namespaces and disposable PostgreSQL"]
async fn local_single_project_without_directories() {
    assert!(std::env::var_os("CITADEL_STACK_HOST_ROOTS").is_none());
    let (pool, client, router, target) = fixture().await;
    let platform = target.platform;
    let source = router.host_sources().unwrap();
    let cancel = CancellationToken::new();
    assert!(
        source
            .root_details(&target, cancel.clone())
            .await
            .unwrap()
            .is_empty()
    );
    // A single project can be loaded without exposing its siblings.
    use citadel_stacks::host::{HostEnvMode, PreviewFile};
    let project = std::path::Path::new("/srv/own/photos");
    std::fs::create_dir_all(project.join("data")).unwrap();
    std::fs::write(
        project.join("compose.yaml"),
        r#"name: library
services:
  web:
    image: test
    env_file: [db.env]
    configs: [app]
    secrets: [token]
    volumes: ["./data:/data"]
configs:
  app:
    file: ./app.conf
  unused:
    file: ./unused.conf
secrets:
  token:
    file: ./fixture.key
"#,
    )
    .unwrap();
    for file in [".env", "app.conf", "fixture.key"] {
        std::fs::write(project.join(file), "PRIVATE=private-canary\n").unwrap();
    }
    let request = || {
        PreviewFile::new(
            "/srv/own/photos/compose.yaml".into(),
            None,
            vec![],
            None,
            HostEnvMode::Default,
            vec![],
            vec![],
        )
        .unwrap()
    };
    // A group-writable project must be diagnosed on load, before the
    // administrator approves its config, secret and short bind mount.
    use std::os::unix::fs::PermissionsExt;
    let project_mode = |mode| {
        std::fs::set_permissions(project, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    project_mode(0o775);
    let load_error = source
        .preview_file(&target, request(), cancel.clone())
        .await
        .err()
        .unwrap();
    assert!(
        load_error
            .to_string()
            .contains("project directory is writable by its group")
    );
    assert!(!load_error.to_string().contains("/srv/own"));
    project_mode(0o755);
    let incomplete = source
        .preview_file(&target, request(), cancel.clone())
        .await
        .unwrap();
    assert!(incomplete.files.iter().all(|file| file.content.is_none()));
    assert!(
        incomplete
            .files
            .iter()
            .any(|f| f.path == "db.env" && !f.present && !f.optional)
    );
    std::fs::write(project.join("db.env"), "KEY=private-canary\n").unwrap();
    // Round-trip only the requested YAML through both session formats.
    use citadel_docker::stacks::host_sources::{Read, Reply};
    let mut verified = None;
    for session in ["", "edge-session"] {
        let mut selected = request();
        selected.include_compose = true;
        let wire = Read::PreviewFile(selected)
            .to_request(platform, &target.daemon, session, &[])
            .unwrap();
        assert_eq!(wire.version, 4);
        assert!(Read::from_request(&wire, platform, "different").is_err());
        let (Read::PreviewFile(selection), dirs) =
            Read::from_request(&wire, platform, session).unwrap()
        else {
            panic!("unexpected source request")
        };
        assert!(dirs.is_empty());
        let preview = source
            .preview_file(&target, selection, cancel.clone())
            .await
            .unwrap();
        let reply = Reply::FilePreview(preview)
            .into_response(wire.clone())
            .unwrap();
        assert!(
            Reply::from_response(reply.clone(), wire.action, &wire.request_id, "different")
                .is_err()
        );
        let Reply::FilePreview(preview) =
            Reply::from_response(reply, wire.action, &wire.request_id, session).unwrap()
        else {
            panic!("unexpected source response")
        };
        assert!(preview.files.iter().all(|f| f.path != "unused.conf"));
        let yaml = std::fs::read_to_string(project.join("compose.yaml")).unwrap();
        assert_eq!(preview.files[0].content.as_deref(), Some(yaml.as_str()));
        assert!(preview.files[1..].iter().all(|file| file.content.is_none()));
        verified = Some(preview);
    }
    let preview = verified.unwrap();
    assert!(
        !serde_json::to_string(&preview)
            .unwrap()
            .contains("private-canary")
    );
    assert_eq!(preview.selection.project_name(), "library");
    assert_eq!(preview.services, ["web"]);
    for role in [
        "project", "env_file", "compose", "bind", "configs", "secrets",
    ] {
        assert!(
            preview.files.iter().any(|f| f.role == role && f.present),
            "{role}"
        );
    }
    let mut scoped = target.clone();
    let directory = preview.directory.unwrap();
    assert_eq!(directory.project.len(), 3);
    scoped.directories.push(directory);
    let requested = |path: &str, role: &str| citadel_stacks::host::ProjectInput {
        path: path.into(),
        role: role.into(),
    };
    for (path, role) in [
        (".env", "project"),
        ("db.env", "env_file"),
        ("app.conf", "configs"),
    ] {
        for session in ["", "edge-session"] {
            let wire = Read::Input {
                selection: preview.selection.clone(),
                link: None,
                input: requested(path, role),
            }
            .to_request(platform, &target.daemon, session, &scoped.directories)
            .unwrap();
            let (
                Read::Input {
                    selection, input, ..
                },
                dirs,
            ) = Read::from_request(&wire, platform, session).unwrap()
            else {
                panic!("unexpected source request")
            };
            assert_eq!(dirs.len(), 1);
            let opened = source
                .read_input(&scoped, &selection, &input, cancel.clone())
                .await
                .unwrap();
            let unavailable = Reply::Input(None).into_response(wire.clone()).unwrap();
            assert!(matches!(
                Reply::from_response(unavailable, wire.action, &wire.request_id, session),
                Ok(Reply::Input(None))
            ));
            let reply = Reply::Input(Some(opened))
                .into_response(wire.clone())
                .unwrap();
            assert!(
                Reply::from_response(reply.clone(), wire.action, &wire.request_id, "stale")
                    .is_err()
            );
            let Reply::Input(Some(file)) =
                Reply::from_response(reply, wire.action, &wire.request_id, session).unwrap()
            else {
                panic!("unexpected source response")
            };
            assert_eq!(file.path, path);
            assert_eq!(file.role, role);
            assert_eq!(
                file.contents.as_deref(),
                Some(
                    std::fs::read_to_string(project.join(path))
                        .unwrap()
                        .as_str()
                )
            );
        }
    }
    std::fs::write(project.join("unused.conf"), "unrelated").unwrap();
    for (path, role) in [
        ("fixture.key", "secrets"),
        ("fixture.key", "configs"),
        ("unused.conf", "configs"),
        ("db.env", "configs"),
        ("data", "bind"),
        ("app.conf", "env_file"),
        ("../.env", "project"),
        ("compose.yaml", "compose"),
    ] {
        assert!(
            source
                .read_input(
                    &scoped,
                    &preview.selection,
                    &requested(path, role),
                    cancel.clone()
                )
                .await
                .is_err(),
            "{role} {path}"
        );
    }
    let conf = project.join("app.conf");
    for invalid in [vec![0], vec![0xff], vec![b'a'; 2 * 1024 * 1024 + 1]] {
        std::fs::write(&conf, invalid).unwrap();
        assert!(matches!(
            source
                .read_input(
                    &scoped,
                    &preview.selection,
                    &requested("app.conf", "configs"),
                    cancel.clone()
                )
                .await,
            Err(citadel_stacks::StackError::Validation(_))
        ));
    }
    std::fs::remove_file(&conf).unwrap();
    std::os::unix::fs::symlink("fixture.key", &conf).unwrap();
    assert!(
        source
            .read_input(
                &scoped,
                &preview.selection,
                &requested("app.conf", "configs"),
                cancel.clone()
            )
            .await
            .is_err()
    );
    std::fs::remove_file(&conf).unwrap();
    std::fs::write(&conf, "PRIVATE=private-canary\n").unwrap();
    assert!(source.root_details(&scoped, cancel.clone()).await.is_err());
    assert!(
        source
            .discover(&scoped, &preview.selection.root_id, cancel.clone())
            .await
            .is_err()
    );
    project_mode(0o775);
    let review_error = source
        .capture(&scoped, &preview.selection, true, cancel.clone())
        .await
        .err()
        .unwrap();
    assert_eq!(review_error.to_string(), load_error.to_string());
    project_mode(0o755);
    let captured = source
        .capture(&scoped, &preview.selection, true, cancel.clone())
        .await
        .unwrap();
    assert_eq!(captured.binds.len(), 3);
    let tabs = captured.project_files(false);
    assert!(
        tabs.iter()
            .all(|f| f.content.is_none() && f.role != "compose")
    );
    assert!(requested("app.conf", "configs").matches(&tabs));
    assert!(!requested("fixture.key", "configs").matches(&tabs));
    assert!(!requested("fixture.key", "secrets").matches(&tabs));
    let mut changed = preview.selection.clone();
    changed.profiles.push("archive".into());
    assert!(matches!(
        source
            .capture(&scoped, &changed, true, cancel.clone())
            .await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    std::fs::write(project.join("db.env"), "KEY=different\n").unwrap();
    assert!(matches!(
        source
            .capture(&scoped, &preview.selection, true, cancel.clone())
            .await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    assert!(matches!(
        source
            .read_input(
                &scoped,
                &preview.selection,
                &requested("db.env", "env_file"),
                cancel.clone()
            )
            .await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    // A service edit must require another load even if the grants are identical.
    let reloaded = source
        .preview_file(&target, request(), cancel.clone())
        .await
        .unwrap();
    let mut next = target.clone();
    next.directories.push(reloaded.directory.unwrap());
    let file = project.join("compose.yaml");
    let yaml = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, yaml.replace("image: test", "image: changed")).unwrap();
    assert!(matches!(
        source
            .capture(&next, &reloaded.selection, true, cancel.clone())
            .await,
        Err(citadel_stacks::StackError::Conflict(_))
    ));
    // Linking consumes the pending preview. Later reviews can read new revisions.
    scoped.directories[0].preview_revision = None;
    source
        .capture(&scoped, &preview.selection, true, cancel.clone())
        .await
        .unwrap();
    let mut sibling = preview.selection;
    sibling.project_directory = "other".into();
    assert!(
        source
            .capture(&scoped, &sibling, true, cancel.clone())
            .await
            .is_err()
    );
    // A replacement project cannot inherit approved access to the old one.
    std::fs::rename(project, "/srv/own/previous").unwrap();
    std::fs::create_dir(project).unwrap();
    std::fs::write(
        project.join("compose.yaml"),
        "services: {web: {image: test}}",
    )
    .unwrap();
    assert!(
        source
            .preview_file(&target, request(), cancel.clone())
            .await
            .is_ok()
    );
    let original = &captured.selection;
    assert!(
        source
            .capture(&scoped, original, true, cancel.clone())
            .await
            .is_err()
    );
    finish(pool, client, target).await;
}

#[tokio::test]
#[ignore = "requires test-host-stack-source.sh private namespaces and disposable PostgreSQL"]
async fn local_files_only_source() {
    let (pool, client, router, mut target) = fixture().await;
    let source = router.host_sources().unwrap();
    let cancel = CancellationToken::new();
    let roots = source.root_details(&target, cancel.clone()).await.unwrap();
    assert_eq!(
        roots
            .iter()
            .map(|root| root.id.as_str())
            .collect::<Vec<_>>(),
        ["apps"]
    );
    // A configured project keeps its original mount policy and exposes the
    // approved absolute mount in the file summary without reading its contents.
    use citadel_stacks::host::{HostEnvMode, PreviewFile};
    let archive = "/srv/citadel-data/apps/photos/archive";
    let yaml = "/srv/compose/photos/absolute.yaml";
    std::fs::create_dir_all(archive).unwrap();
    let request = || {
        PreviewFile::new(
            yaml.into(),
            None,
            vec![],
            None,
            HostEnvMode::Default,
            vec![],
            vec![],
        )
        .unwrap()
    };
    let write_mount = |mode: &str| {
        std::fs::write(
            yaml,
            format!("services: {{web: {{image: test, volumes: [\"{archive}:/data:{mode}\"]}}}}"),
        )
        .unwrap()
    };
    write_mount("ro");
    let preview = source
        .preview_file(&target, request(), cancel.clone())
        .await
        .unwrap();
    assert!(preview.directory.is_none());
    assert_eq!(preview.selection.root_id, "apps");
    assert!(
        preview
            .files
            .iter()
            .any(|f| f.role == "bind" && f.path == archive && f.read_only && f.present)
    );
    write_mount("rw");
    assert!(
        source
            .preview_file(&target, request(), cancel.clone())
            .await
            .is_err()
    );
    std::fs::remove_file(yaml).unwrap();
    // A project preview never expands the installed discovery catalog.
    assert_eq!(
        source
            .root_details(&target, cancel.clone())
            .await
            .unwrap()
            .iter()
            .map(|root| root.id.as_str())
            .collect::<Vec<_>>(),
        ["apps"]
    );
    let page = source
        .discover(&target, "apps", cancel.clone())
        .await
        .unwrap();
    assert!(!page.incomplete);
    assert_eq!(page.candidates.len(), 1);
    assert_eq!(page.candidates[0].directory, "notes");
    let selection: HostSpec = serde_json::from_value(
        json!({"rootId":"apps","projectDirectory":"photos","projectName":"family_photos",
        "composePaths":["deploy/compose.yaml"],"envMode":"Default"}),
    )
    .unwrap();
    for case_name in ["missing", "linked", "mounted", "wrong"] {
        let mut denied = selection.clone();
        denied.compose_paths = vec![format!("deploy/{case_name}.yaml")];
        let reason = source
            .capture(&target, &denied, true, cancel.clone())
            .await
            .err()
            .expect("unsafe data must block review");
        assert!(
            reason.to_string().contains("at /app"),
            "{case_name}: {reason}"
        );
    }
    let mut occupied = serde_json::to_value(&selection).unwrap();
    occupied["projectName"] = json!("occupied");
    let conflict = source
        .capture(
            &target,
            &serde_json::from_value(occupied).unwrap(),
            true,
            cancel.clone(),
        )
        .await;
    let reason = conflict
        .err()
        .expect("a leftover volume must block linking");
    assert!(
        matches!(reason, citadel_stacks::StackError::ProjectInUse),
        "{reason}"
    );
    let first = source
        .capture(&target, &selection, true, cancel.clone())
        .await
        .unwrap();
    assert_eq!(first.inputs.len(), 3);
    assert_eq!(first.binds.len(), 4);
    let at = |target: &str| {
        first
            .binds
            .iter()
            .find(|bind| bind.target == target)
            .unwrap()
    };
    assert_eq!(at("/data").creation, Some(true));
    assert!(at("/data").directory && !at("/data").read_only);
    assert_eq!(at("/shared").source, "shared");
    assert_eq!(at("/config").creation, Some(true));
    assert!(at("/config").read_only && !at("/config").directory);
    assert_eq!(at("/long").creation, Some(false));
    let mut layered = selection.clone();
    layered.compose_paths.push("overrides/prod.yaml".into());
    let merged = source
        .capture(&target, &layered, true, cancel.clone())
        .await
        .unwrap();
    assert!(
        merged
            .binds
            .iter()
            .any(|b| b.source == "deploy/assets $one" && b.read_only)
    );
    assert!(
        merged
            .binds
            .iter()
            .any(|b| b.source == "shared" && b.target == "/data" && b.effective)
    );
    assert!(
        merged
            .binds
            .iter()
            .any(|b| b.source == "deploy/data" && b.target == "/data" && !b.effective)
    );
    assert!(
        !serde_json::to_string(&merged)
            .unwrap()
            .contains("private-marker")
    );
    use citadel_stacks::host::BindChangeKind;
    assert!(merged.bind_changes_since(&first).iter().any(|change| {
        change.kind == BindChangeKind::SourceChanged
            && change.service == "web"
            && change.target == "/data"
    }));
    // Ordinary data writes and an identity change on the shadowed source
    // must not produce an identity warning for the winning override.
    std::fs::File::create_new("/srv/compose/photos/shared/entry").unwrap();
    let mut again = source
        .capture(&target, &layered, true, cancel.clone())
        .await
        .unwrap();
    assert!(again.bind_changes_since(&merged).is_empty());
    let inactive = again.binds.iter_mut().find(|bind| !bind.effective).unwrap();
    inactive.identities = vec!["different".into()];
    assert!(again.bind_changes_since(&merged).is_empty());

    // While the override wins, a changed identity stays silent. The
    // previously shadowed source must be checked when it becomes active.
    let mut reactivated = source
        .capture(&target, &selection, true, cancel.clone())
        .await
        .unwrap();
    reactivated
        .binds
        .iter_mut()
        .find(|bind| bind.target == "/data")
        .unwrap()
        .identities = vec!["replaced".into()];
    let changes = reactivated.bind_changes_since(&merged);
    for kind in [BindChangeKind::SourceChanged, BindChangeKind::Replaced] {
        assert!(
            changes
                .iter()
                .any(|change| change.kind == kind && change.target == "/data")
        );
    }
    let mut long = selection.clone();
    long.compose_paths = vec!["deploy/absent-block.yaml".into()];
    let absent = source
        .capture(&target, &long, true, cancel.clone())
        .await
        .unwrap();
    long.compose_paths = vec!["deploy/empty-block.yaml".into()];
    let empty = source
        .capture(&target, &long, true, cancel.clone())
        .await
        .unwrap();
    assert_eq!(absent.binds[0].creation, None);
    assert!(absent.binds[0].creates_host_path());
    assert!(empty.binds[0].creates_host_path());
    assert!(!at("/long").creates_host_path());
    assert_eq!(empty.binds[0].creation, Some(true));
    let options = empty.bind_changes_since(&absent);
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].kind, BindChangeKind::OptionsChanged);
    let mut legacy = source
        .capture(&target, &long, true, cancel.clone())
        .await
        .unwrap();
    legacy.binds[0].creation = None;
    assert!(empty.bind_changes_since(&legacy).is_empty());

    // Compare each private mirror (including the generated path override)
    // to the independent native CLI. Never log the rendered environment.
    for (working_directory, prefix, marker, value) in [
        (None, "nested/", "nested", "nested"),
        (Some(".".to_owned()), "", "root", "canary"),
    ] {
        let mut nested = selection.clone();
        nested.compose_paths = vec!["nested/base.yaml".into(), "overrides/base.yaml".into()];
        nested.working_directory = working_directory;
        let captured = source
            .capture(&target, &nested, true, cancel.clone())
            .await
            .unwrap();
        assert_eq!(captured.inputs[2].path, format!("{prefix}.env"));
        assert_eq!(
            captured.inputs[2].contents.as_ref().unwrap(),
            &format!("LEVEL={marker}\n")
        );
        assert_eq!(captured.inputs[3].path, format!("{prefix}app.env"));
        assert_eq!(
            captured.inputs[3].contents.as_ref().unwrap(),
            &format!("KEY={value}\n")
        );
        assert_eq!(captured.binds[0].source, format!("{prefix}data"));
        let model = captured.model.as_ref().unwrap();
        let native = |flags: &[&str]| {
            let mut command =
                std::process::Command::new("/usr/libexec/docker/cli-plugins/docker-compose");
            command
                .current_dir("/srv/compose/photos")
                .env_clear()
                .env("HOME", "/run/home")
                .env("COMPOSE_DISABLE_ENV_FILE", "1")
                .args(["-p", "family_photos"]);
            if let Some(base) = &nested.working_directory {
                command.args(["--project-directory", base]);
            }
            command.args([
                "--env-file",
                &format!("{prefix}.env"),
                "-f",
                "nested/base.yaml",
                "-f",
                "overrides/base.yaml",
                "config",
            ]);
            let output = command.args(flags).output().unwrap();
            assert!(output.status.success());
            zeroize::Zeroizing::new(output.stdout)
        };
        use sha2::{Digest, Sha256};
        let native_model: serde_json::Value =
            serde_json::from_slice(&native(&["--format", "json"])).unwrap();
        assert!(
            model.digest
                == <[u8; 32]>::from(Sha256::digest(
                    zeroize::Zeroizing::new(serde_json::to_vec(&native_model).unwrap()).as_slice()
                ))
        );
        let hashes = native(&["--hash", "*"]);
        let mut lines = std::str::from_utf8(&hashes).unwrap().lines();
        assert!(
            lines.next().unwrap().split_once(' ')
                == Some(("web", model.services["web"].config_hash.as_str()))
        );
        assert!(lines.next().is_none());
    }
    {
        let mut mixed = selection.clone();
        mixed.compose_paths = vec!["nested/mixed.yaml".into()];
        mixed.env_mode = citadel_stacks::host::HostEnvMode::Explicit;
        mixed.env_file_paths = vec!["early.env".into(), "late.env".into()];
        let captured = source
            .capture(&target, &mixed, true, cancel.clone())
            .await
            .unwrap();
        let model = captured.model.unwrap();
        assert_eq!(model.required_bindings, ["TOKEN"]);
        assert!(
            model.consumers.contains_key("MODE")
                && model.consumers.contains_key("EMPTY")
                && model.consumers.contains_key("ORDER")
        );
        mixed.compose_paths = vec!["nested/missing.yaml".into()];
        assert!(
            source
                .capture(&target, &mixed, true, cancel.clone())
                .await
                .is_err()
        );
    }
    assert!(first.inputs[1].contents.is_none());
    assert_eq!(first.inputs[2].path, "app.env");
    target.link = Some(citadel_stacks::host::LinkIdentity {
        private_inputs: Default::default(),
        generation: uuid::Uuid::now_v7(),
        sequence: 0,
        mapping: first.mapping.clone(),
        tree: first.tree.clone(),
    });
    let input = citadel_stacks::host::ProjectInput {
        path: "app.env".into(),
        role: "env_file".into(),
    };
    let opened = source
        .read_input(&target, &selection, &input, cancel.clone())
        .await
        .unwrap();
    assert!(opened.contents.is_some() && opened.contents == first.inputs[2].contents);
    let mut stale = target.clone();
    stale.link.as_mut().unwrap().tree = "changed".into();
    assert!(
        source
            .read_input(&stale, &selection, &input, cancel.clone())
            .await
            .is_err()
    );
    let reviewed = source
        .capture(&target, &selection, false, cancel.clone())
        .await
        .unwrap();
    assert!(first == reviewed);
    assert_eq!(
        source
            .observe(&target, reviewed, cancel.clone())
            .await
            .unwrap(),
        citadel_stacks::host::SourceState::Unchanged
    );
    target.daemon = "wrong-daemon".into();
    assert!(
        source
            .capture(&target, &selection, false, cancel)
            .await
            .is_err()
    );
    finish(pool, client, target).await;
}
