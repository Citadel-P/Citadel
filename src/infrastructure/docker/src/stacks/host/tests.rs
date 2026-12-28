use super::{compose, files::Project, project::capture};
use citadel_stacks::host::*;
use std::{
    fs,
    os::unix::fs::{MetadataExt, symlink},
    path::Path,
};
use tokio_util::sync::CancellationToken;

fn fixture() -> (tempfile::TempDir, Project, HostSelection) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("app");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("compose.yaml"),
        "services:\n  web:\n    image: test\n",
    )
    .unwrap();
    let host = HostSelection {
        directory: dir.display().to_string(),
        compose_paths: vec!["compose.yaml".into()],
        ..Default::default()
    };
    let project = Project {
        target: "fixture".into(),
        dir: fs::File::open(dir).unwrap(),
        writable: true,
    };
    (tmp, project, host)
}

#[tokio::test]
#[ignore = "uses the installed Docker Compose CLI without a daemon"]
async fn invalid_env_reports_the_selected_file_and_line_without_values() {
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    fs::write(
        dir.join("compose.yaml"),
        "services: {web: {image: nginx, env_file: app.env}}",
    )
    .unwrap();
    for path in [".env", "app.env"] {
        fs::write(dir.join(".env"), "").unwrap();
        fs::write(dir.join("app.env"), "").unwrap();
        fs::write(
            dir.join(path),
            "# project\necho 'TOKEN=private-sentinel' > app.env\n",
        )
        .unwrap();
        let mut snap = capture(&project, &host, "fixture", None).unwrap();
        let err = compose::preview(&mut snap, &project, &CancellationToken::new())
            .await
            .unwrap_err();
        let citadel_stacks::StackError::Validation(message) = err else {
            panic!("expected a safe validation error")
        };
        assert!(
            message.contains(&format!("file {path} at line 2")),
            "{message}"
        );
        assert!(!message.contains("private-sentinel"));
        assert!(!message.contains("/tmp/"));
    }
}

#[test]
fn disk_revision_uses_bytes_and_order_and_ignores_inode_and_time() {
    let (_tmp, project, mut host) = fixture();
    let dir = Path::new(&host.directory);
    let load = |h: &HostSelection| capture(&project, h, "fixture", None).unwrap();
    let before = load(&host);
    assert_eq!(before.files.len(), 2);
    assert!(!before.files[1].writable);
    let yaml = dir.join("compose.yaml");
    let old = fs::metadata(&yaml).unwrap().modified().unwrap();
    fs::write(&yaml, "services: {web: {image: another}}").unwrap();
    fs::File::open(&yaml).unwrap().set_modified(old).unwrap();
    assert_eq!(load(&host).changed_files(&before), vec!["compose.yaml"]);
    fs::write(dir.join("new"), before.files[0].content.as_ref().unwrap()).unwrap();
    fs::rename(dir.join("new"), yaml).unwrap();
    let restored = load(&host);
    assert_eq!(restored.revision, before.revision);
    assert_ne!(restored.files[0].revision, before.files[0].revision);
    fs::write(dir.join(".env"), "").unwrap();
    assert_eq!(load(&host).changed_files(&before), vec![".env"]);
    fs::write(dir.join("extra.yaml"), "services: {}").unwrap();
    host.compose_paths.push("extra.yaml".into());
    let first = load(&host);
    host.compose_paths.reverse();
    assert_ne!(first.revision, load(&host).revision);
}

#[test]
fn do_not_follow_redirects_or_open_new_private_files_without_review() {
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    let before = capture(&project, &host, "fixture", None).unwrap();
    fs::write(
        dir.join("compose.yaml"),
        "services: {web: {image: test, env_file: new.env}}",
    )
    .unwrap();
    symlink("/dev/null", dir.join("new.env")).unwrap();
    let changed = capture(&project, &host, "fixture", Some(&before.approved())).unwrap();
    assert!(changed.problem.unwrap().contains("review"));
    assert!(capture(&project, &host, "fixture", None).is_err());
    assert!(project.entry("../else", "env_file", true).is_err());
    fs::write(dir.join("compose.yaml"), "services: [").unwrap();
    let invalid = capture(&project, &host, "fixture", None).unwrap();
    assert!(invalid.problem.is_some() && invalid.files[0].writable);
    fs::remove_file(dir.join("compose.yaml")).unwrap();
    assert!(
        capture(&project, &host, "fixture", None)
            .unwrap()
            .problem
            .is_some()
    );
}

#[test]
fn save_preserves_comments_mode_and_an_independent_ssh_edit() {
    let (_tmp, mut project, host) = fixture();
    let dir = Path::new(&host.directory);
    fs::write(dir.join(".env"), "ORIGINAL=1").unwrap();
    let snapshot = capture(&project, &host, "fixture", None).unwrap();
    let yaml = dir.join("compose.yaml");
    let original = fs::metadata(&yaml).unwrap();
    let edit = HostEdit {
        path: "compose.yaml".into(),
        revision: snapshot.files[0].revision.clone(),
        content: "# test\r\nservices: {}\r\n".into(),
    };
    project.writable = false;
    assert!(project.replace(&edit).is_err());
    project.writable = true;
    fs::write(dir.join(".env"), "SSH=1").unwrap();
    project.replace(&edit).unwrap();
    let saved = fs::metadata(&yaml).unwrap();
    assert_eq!(
        (original.mode(), original.uid(), original.gid()),
        (saved.mode(), saved.uid(), saved.gid())
    );
    assert_ne!(original.ino(), saved.ino());
    assert_eq!(fs::read_to_string(&yaml).unwrap(), edit.content);
    assert_eq!(fs::read_to_string(dir.join(".env")).unwrap(), "SSH=1");
    assert!(
        project
            .replace(&HostEdit {
                path: ".env".into(),
                revision: snapshot.files[1].revision.clone(),
                content: "DRAFT=1".into()
            })
            .is_err()
    );
    assert_eq!(fs::read_to_string(dir.join(".env")).unwrap(), "SSH=1");
    assert_eq!(dir.read_dir().unwrap().count(), 2);
}

#[tokio::test]
#[ignore = "uses the installed Docker Compose CLI without a daemon"]
async fn native_profile_precedence_and_host_paths() {
    let (_tmp, project, mut host) = fixture();
    let dir = Path::new(&host.directory);
    fs::create_dir(dir.join("base")).unwrap();
    fs::create_dir(dir.join("data")).unwrap();
    fs::write(
        dir.join("base/main.yaml"),
        r#"services:
  web:
    image: busybox
    pull_policy: never
    env_file: app.env
    environment:
      LITERAL: "$$HELLO"
      WIN: "${WIN}"
    volumes: ["./data:/data"]
    configs: [app]
    secrets: [token]
  jobs: {image: busybox, profiles: [jobs]}
  skip: {image: busybox, profiles: [extra]}
configs:
  app: {file: app.conf}
secrets:
  token: {file: token}
"#,
    )
    .unwrap();
    for (name, content) in [
        ("override.yaml", "services: {web: {command: echo}}"),
        ("one", "WIN=first"),
        ("two", "WIN=second"),
        ("app.env", "FROM_FILE=service"),
        ("app.conf", "configuration"),
        ("token", "hidden"),
    ] {
        fs::write(dir.join(name), content).unwrap();
    }
    host.compose_paths = vec!["base/main.yaml".into(), "override.yaml".into()];
    host.working_directory = Some(".".into());
    host.profiles = vec!["jobs".into()];
    host.env_mode = HostEnvMode::Explicit;
    host.env_file_paths = vec!["one".into(), "two".into()];
    let mut snap = capture(&project, &host, "fixture", None).unwrap();
    assert!(
        snap.files
            .iter()
            .find(|f| f.path == "token")
            .unwrap()
            .content
            .is_none()
    );
    let count = dir.read_dir().unwrap().count();
    let cancel = CancellationToken::new();
    let staged = compose::preview(&mut snap, &project, &cancel)
        .await
        .unwrap();
    snap.services.sort();
    assert_eq!(snap.services, vec!["jobs", "web"]);
    let args = compose::arguments(
        super::super::compose_args(
            &host
                .compose_paths
                .iter()
                .map(|p| dir.join(p))
                .collect::<Vec<_>>(),
            None,
            &host
                .env_file_paths
                .iter()
                .map(|p| dir.join(p))
                .collect::<Vec<_>>(),
            "fixture",
            &["config", "--format", "json"],
        ),
        &host,
        dir,
    );
    let native = super::super::engine_access::render("docker", args, dir, &[], &cancel)
        .await
        .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&native.stdout).unwrap();
    assert_eq!(
        staged, doc,
        "staged Compose must match native including escaped dollars"
    );
    let web = &doc["services"]["web"];
    assert_eq!(web["environment"]["WIN"], "second");
    assert_eq!(web["environment"]["FROM_FILE"], "service");
    assert!(
        web["environment"]["LITERAL"]
            .as_str()
            .unwrap()
            .ends_with("$HELLO")
    );
    assert_eq!(
        web["volumes"][0]["source"],
        dir.join("data").to_str().unwrap()
    );
    assert_eq!(dir.read_dir().unwrap().count(), count);
}

#[test]
fn preflight_prevents_partial_writes_and_interruption_preserves_the_competing_edit() {
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    fs::write(dir.join(".env"), "A=1\n").unwrap();
    let mut snapshot = capture(&project, &host, "fixture", None).unwrap();
    let updates = |data: &HostSnapshot| {
        data.files
            .iter()
            .map(|file| HostEdit {
                path: file.path.clone(),
                revision: file.revision.clone(),
                content: format!("# edited\n{}", file.content.as_deref().unwrap()),
            })
            .collect::<Vec<_>>()
    };
    let mut stale = updates(&snapshot);
    stale[1].revision.clear();
    assert!(
        super::project::save_batch(&mut snapshot, stale, |_| panic!(
            "stale batch wrote to disk"
        ))
        .is_err()
    );
    let edits = updates(&snapshot);
    super::project::save_batch(&mut snapshot, edits, |edit| {
        if edit.path == ".env" {
            fs::write(dir.join(".env"), "A=ssh\n").unwrap()
        }
        project.replace(edit)
    })
    .unwrap();
    assert_eq!(snapshot.saved, ["compose.yaml"]);
    assert_eq!(snapshot.uncertain, [".env"]);
    assert_eq!(fs::read_to_string(dir.join(".env")).unwrap(), "A=ssh\n");
    assert!(
        fs::read_to_string(dir.join("compose.yaml"))
            .unwrap()
            .starts_with("# edited\n")
    );
}

#[test]
fn shared_configuration_and_environment_stages_once_and_stays_read_only() {
    let (_tmp, project, mut host) = fixture();
    let dir = Path::new(&host.directory);
    fs::write(
        dir.join("compose.yaml"),
        "configs: {app: {file: settings.env}}",
    )
    .unwrap();
    fs::write(
        dir.join("extra.yaml"),
        "services: {web: {image: test, env_file: settings.env, configs: [app]}}",
    )
    .unwrap();
    fs::write(dir.join("settings.env"), "LEVEL=info").unwrap();
    host.compose_paths.push("extra.yaml".into());
    for _ in 0..2 {
        let captured = capture(&project, &host, "fixture", None).unwrap();
        let checked = capture(&project, &host, "fixture", Some(&captured.approved())).unwrap();
        assert!(checked.problem.is_none());
        let mut files = checked.files.iter().filter(|f| f.path == "settings.env");
        assert!(!files.next().unwrap().writable);
        assert!(files.next().is_none());
        let source = checked.source(&host).unwrap();
        assert!(
            source
                .files
                .iter()
                .any(|f| f.relative_path == "settings.env" && f.content == b"LEVEL=info")
        );
        host.compose_paths.reverse();
    }
}

#[tokio::test]
async fn empty_selected_working_directory_is_created_only_in_the_run_tree() {
    let (_tmp, _project, mut host) = fixture();
    let root = tempfile::tempdir().unwrap();
    host.working_directory = Some("nested/empty".into());
    let working = compose::stage_working_directory(root.path(), &host)
        .await
        .unwrap();
    assert!(working.is_dir());
    assert_eq!(working, root.path().join("nested/empty"));
    assert!(!Path::new(&host.directory).join("nested").exists());
    host.working_directory = Some("../outside".into());
    assert!(
        compose::stage_working_directory(root.path(), &host)
            .await
            .is_err()
    );
}

#[test]
fn reserved_project_controls_are_rejected_before_rendering() {
    let (_tmp, project, host) = fixture();
    for line in [
        "\u{feff}COMPOSE_PROFILES=skip",
        "export\tDOCKER_HOST=other",
        "BUILDX_CONFIG: other",
    ] {
        fs::write(Path::new(&host.directory).join(".env"), line).unwrap();
        assert!(
            capture(&project, &host, "fixture", None)
                .unwrap()
                .problem
                .is_some()
        );
    }
}
