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

#[tokio::test]
#[ignore = "requires test-host-stack-source.sh private namespaces and disposable PostgreSQL"]
async fn local_files_only_source() {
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
    let source = router.host_sources().unwrap();
    let mut target = Target {
        directories: vec![],
        daemon,
        platform,
        policy_revision: 0,
        link: None,
    };
    let cancel = CancellationToken::new();
    let roots = source.roots(&target, cancel.clone()).await.unwrap();
    assert_eq!(roots, ["apps"]);
    // Approve an additional directory while the executor is running. The
    // installation's existing grant stays separate throughout.
    let mut managed = target.clone();
    std::fs::create_dir_all("/srv/live/photos").unwrap();
    std::fs::write("/srv/live/photos/compose.yaml", "services: {}").unwrap();
    managed
        .directories
        .push(citadel_stacks::host::HostDirectory {
            approval: Uuid::now_v7(),
            id: "apps-2".into(),
            path: "/srv/live".into(),
            identity: None,
        });
    let checked = source.root_details(&managed, cancel.clone()).await.unwrap();
    let live = checked.iter().find(|r| r.id == "apps-2").unwrap();
    assert!(!live.writable);
    assert!(
        source
            .discover(&managed, "apps-2", cancel.clone())
            .await
            .is_err()
    );
    managed.directories[0].identity = Some(live.identity.clone().unwrap());
    assert_eq!(
        source
            .discover(&managed, "apps-2", cancel.clone())
            .await
            .unwrap()
            .candidates[0]
            .directory,
        "photos"
    );
    let mut conflicting = managed.clone();
    conflicting.directories[0].id = "apps".into();
    assert!(
        source
            .roots(&conflicting, cancel.clone())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        source
            .discover(&conflicting, "apps", cancel.clone())
            .await
            .is_err()
    );
    std::fs::rename("/srv/live", "/srv/replaced").unwrap();
    std::fs::create_dir("/srv/live").unwrap();
    assert_eq!(
        source.roots(&managed, cancel.clone()).await.unwrap(),
        ["apps"]
    );
    assert!(
        source
            .discover(&managed, "apps-2", cancel.clone())
            .await
            .is_err()
    );
    managed.directories[0].identity = None;
    for denied in ["/srv/compose/notes", "/etc", "/srv/missing"] {
        managed.directories[0].path = denied.into();
        assert_eq!(
            source.roots(&managed, cancel.clone()).await.unwrap(),
            ["apps"]
        );
    }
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
    assert_eq!(client.info().await.unwrap().containers, 0);
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
}
