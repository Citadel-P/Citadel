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
        kind: None,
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
                kind: None,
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
                kind: None,
                path: file.path.clone(),
                revision: file.revision.clone(),
                content: format!("# edited\n{}", file.content.as_deref().unwrap()),
            })
            .collect::<Vec<_>>()
    };
    let mut stale = updates(&snapshot);
    stale[1].revision.clear();
    assert!(
        super::project::save_batch(&project, &mut snapshot, &mut vec![], stale, |_| panic!(
            "stale batch wrote to disk"
        ))
        .is_err()
    );
    let edits = updates(&snapshot);
    super::project::save_batch(
        &project,
        &mut snapshot,
        &mut vec![],
        edits.clone(),
        |edit| {
            if edit.path == ".env" {
                fs::write(dir.join(".env"), "A=ssh\n").unwrap()
            }
            project.replace(edit)
        },
    )
    .unwrap();
    assert_eq!(snapshot.saved, ["compose.yaml"]);
    assert_eq!(snapshot.uncertain, [".env"]);
    let diff = saved_files(&snapshot, &edits);
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].original, snapshot.files[0].content);
    assert_eq!(diff[0].content.as_ref(), Some(&edits[0].content));
    assert_eq!(snapshot.save_originals.len(), 1);
    assert_eq!(snapshot.save_originals[0].path, "compose.yaml");
    assert_eq!(
        snapshot.save_originals[0].content,
        snapshot.files[0].content
    );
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

fn new_root(access: &str) -> (tempfile::TempDir, Vec<super::files::Root>, String) {
    let dir = tempfile::Builder::new()
        .prefix("citadel-host-")
        .tempdir()
        .unwrap();
    let roots = serde_json::from_value(serde_json::json!([{
        "id":"apps", "hostPath":dir.path(),"access":access
    }]))
    .unwrap();
    let project = dir.path().join("app").display().to_string();
    (dir, roots, project)
}

#[test]
fn discovery_lists_configured_roots_and_nested_projects_without_opening_contents() {
    let cancel = CancellationToken::new();
    let empty = super::files::discover(&[], &cancel).unwrap();
    assert_eq!(empty.discovery_configured, Some(false));
    assert!(empty.projects.is_empty() && empty.project_directories.is_empty());

    let (dir, roots, _) = new_root("read");
    let base = dir.path();
    for path in [
        "dev/photos/compose.override.yml",
        "dev/photos/compose.yaml",
        "dev/cache/docker-compose.yml",
        "dev/cache/.env",
        "dev/cache/not-compose.yaml",
        ".hidden/compose.yaml",
        "credentials/compose.yaml",
        "compose.yml",
    ] {
        let file = base.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "private-sentinel").unwrap();
    }
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("compose.yml"), "outside").unwrap();
    symlink(outside.path(), base.join("alias")).unwrap();
    let result = super::files::discover(&roots, &cancel).unwrap();
    assert_eq!(result.discovery_configured, Some(true));
    assert_eq!(result.project_directories, [base.to_str().unwrap()]);
    assert_eq!(result.problem, None);
    assert!(result.files.is_empty());
    assert_eq!(
        result.projects,
        [
            "compose.yml",
            "dev/cache/docker-compose.yml",
            "dev/photos/compose.yaml",
            "dev/photos/compose.override.yml",
        ]
        .map(|p| base.join(p).display().to_string())
    );
    assert!(
        !serde_json::to_string(&result)
            .unwrap()
            .contains("private-sentinel")
    );

    symlink(
        outside.path().join("compose.yml"),
        base.join("compose.override.yml"),
    )
    .unwrap();
    fs::hard_link(
        base.join("dev/cache/.env"),
        base.join("dev/cache/docker-compose.override.yaml"),
    )
    .unwrap();
    let blocked = super::files::discover(&roots, &cancel).unwrap();
    assert!(blocked.problem.is_some());
    assert_eq!(blocked.projects, result.projects[2..]);

    cancel.cancel();
    assert!(matches!(
        super::files::discover(&roots, &cancel),
        Err(citadel_stacks::StackError::Cancelled)
    ));
}

#[test]
fn discovery_reports_scan_limits_without_splitting_projects() {
    let (dir, roots, _) = new_root("read");
    let deep = dir.path().join("a/b/c/d/e/f/g/h");
    fs::create_dir_all(deep.join("i")).unwrap();
    fs::write(deep.join("compose.yml"), "").unwrap();
    fs::write(deep.join("i/compose.yml"), "").unwrap();
    let scan = || super::files::discover(&roots, &CancellationToken::new()).unwrap();
    let limited = scan();
    assert_eq!(
        limited.projects,
        [deep.join("compose.yml").display().to_string()]
    );
    assert!(limited.problem.is_some());
    for i in (0..257).rev() {
        let folder = dir.path().join(format!("app-{i:03}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("compose.yml"), "").unwrap();
        fs::write(folder.join("compose.override.yml"), "").unwrap();
    }
    let capped = scan();
    assert!(capped.problem.is_some());
    assert_eq!(capped.projects.len(), 512);
    assert!(capped.projects[0].ends_with("app-000/compose.yml"));
    assert!(capped.projects[511].ends_with("app-255/compose.override.yml"));
}

fn draft(path: &str, text: &str) -> HostEdit {
    HostEdit {
        kind: None,
        path: path.into(),
        revision: String::new(),
        content: text.into(),
    }
}

#[test]
fn inspect_keeps_direct_admin_reads_but_confines_delegated_selection() {
    use super::create::inspect;
    let (dir, roots, path) = new_root("read");
    let inspect_path =
        |restricted, roots: &[super::files::Root]| inspect(path.clone(), "host", restricted, roots);
    assert!(inspect_path(true, &roots).is_err());
    assert!(inspect_path(false, &roots).is_err());
    assert!(!Path::new(&path).exists());
    fs::create_dir(&path).unwrap();
    assert!(inspect_path(true, &roots).is_err());
    fs::write(Path::new(&path).join("docker-compose.yml"), "services: {}").unwrap();
    assert!(!inspect_path(false, &[]).unwrap().new_project);
    assert!(inspect_path(true, &[]).is_err());
    assert_eq!(
        inspect_path(true, &roots).unwrap().selection.compose_paths,
        ["docker-compose.yml"]
    );
    let alias = dir.path().join("alias");
    symlink(&path, &alias).unwrap();
    assert!(inspect(alias.display().to_string(), "host", true, &roots).is_err());
    assert!(super::files::accessible_hint(
        &roots,
        &format!("{path}/docker-compose.yml")
    ));
    assert!(!super::files::accessible_hint(
        &roots,
        &format!("{}/docker-compose.yml", alias.display())
    ));
    let overlapping = serde_json::from_value::<Vec<super::files::Root>>(serde_json::json!([
        {"id":"apps","hostPath":dir.path(),"access":"readWrite"},
        {"id":"child","hostPath":path,"access":"read"}
    ]))
    .unwrap();
    assert!(inspect_path(true, &overlapping).is_err());
    let outside = format!("{}-other/compose.yaml", dir.path().display());
    assert!(super::files::root_for(&roots, &outside).is_err());
}

#[test]
fn existing_project_stays_readable_without_a_verified_write_mapping() {
    let (dir, valid, directory) = new_root("readWrite");
    fs::create_dir(&directory).unwrap();
    fs::write(Path::new(&directory).join("compose.yaml"), "services: {}").unwrap();
    let inspected = super::create::inspect(directory, "host", true, &valid).unwrap();
    let mut host = inspected.selection;
    host.target = inspected.target;
    assert!(
        Project::open_scoped(&host, "host", true, &valid)
            .unwrap()
            .writable
    );
    let roots = serde_json::from_value::<Vec<super::files::Root>>(serde_json::json!([{
        "id":"apps", "hostPath":dir.path(), "access":"readWrite",
        "executorPath":dir.path().join("unmounted")
    }]))
    .unwrap();
    for restricted in [false, true] {
        assert!(Project::open_scoped(&host, "different-daemon", restricted, &roots).is_err());
        let project = Project::open_scoped(&host, "host", restricted, &roots).unwrap();
        let file = project.entry("compose.yaml", "compose", true).unwrap();
        assert!(file.content.is_some());
        assert!(!project.writable && !file.writable);
        let mut edit = draft("compose.yaml", "services: {}");
        edit.revision = file.revision;
        assert!(project.replace(&edit).is_err());
    }
    let other = dir.path().join("unmounted/app");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("compose.yaml"), "wrong file").unwrap();
    let project = Project::open_scoped(&host, "host", true, &roots).unwrap();
    assert!(!project.writable);
    let file = project.entry("compose.yaml", "compose", true).unwrap();
    assert_eq!(file.content.as_deref(), Some("services: {}"));
    assert!(Project::open_scoped(&host, "host", true, &[]).is_err());
    assert!(
        !Project::open_scoped(&host, "host", false, &[])
            .unwrap()
            .writable
    );
}

#[tokio::test]
async fn new_project_refuses_redirects_stale_destinations_and_unselected_files() {
    use super::create::{create, inspect};
    let (dir, roots, path) = new_root("readWrite");
    let preview = inspect(path.clone(), "host", true, &roots).unwrap();
    assert!(preview.new_project);
    assert!(!Path::new(&path).exists());
    let cancel = CancellationToken::new();
    let write = |edits| {
        create(
            preview.selection.clone(),
            "app".into(),
            preview.target.clone(),
            edits,
            "host",
            &cancel,
            &roots,
        )
    };
    let compose = || draft("compose.yaml", "services: {web: {image: nginx}}");
    for edits in [
        vec![draft("compose.yaml", "services: [")],
        vec![compose(), draft("other.txt", "not selected")],
        vec![compose(), draft("../escape", "bad")],
        vec![compose(), draft("compose.yaml", "duplicate")],
        vec![compose(), draft(".env", "DOCKER_HOST=wrong")],
        vec![
            draft("compose.yaml", "secrets: {token: {file: token}}"),
            draft("token", "hidden"),
        ],
    ] {
        assert!(write(edits).await.is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
    let different = tempfile::tempdir().unwrap();
    let bad_root = serde_json::from_value::<Vec<super::files::Root>>(serde_json::json!([{
        "id":"apps","hostPath":dir.path(),"executorPath":different.path(),"access":"readWrite"
    }]))
    .unwrap();
    assert!(inspect(path.clone(), "host", true, &bad_root).is_err());
    symlink(different.path(), &path).unwrap();
    assert!(write(vec![compose()]).await.is_err());
    assert_eq!(different.path().read_dir().unwrap().count(), 0);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(write(vec![compose()]).await.is_err());
    let empty = inspect(path.clone(), "host", true, &roots).unwrap();
    assert!(empty.new_project);
    let file = Path::new(&path).join(".env");
    fs::write(&file, "KEEP=1").unwrap();
    assert!(
        create(
            empty.selection,
            "app".into(),
            empty.target,
            vec![compose(), draft(".env", "OTHER=2")],
            "host",
            &cancel,
            &roots
        )
        .await
        .is_err()
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "KEEP=1");
    assert_eq!(Path::new(&path).read_dir().unwrap().count(), 1);
}

#[tokio::test]
#[ignore = "uses the installed Docker Compose CLI without a daemon"]
async fn create_checks_compose_before_publishing_new_and_empty_projects() {
    use super::create::{create, inspect};
    for existing in [false, true] {
        let (_dir, roots, path) = new_root("readWrite");
        if existing {
            fs::create_dir(&path).unwrap();
        }
        let preview = inspect(path.clone(), "host", true, &roots).unwrap();
        assert!(preview.new_project);
        let cancel = CancellationToken::new();
        let write = |edits| {
            create(
                preview.selection.clone(),
                "app".into(),
                preview.target.clone(),
                edits,
                "host",
                &cancel,
                &roots,
            )
        };
        assert!(
            write(vec![draft(
                "compose.yaml",
                "services: {web: {unknown_key: nope}}"
            )])
            .await
            .is_err()
        );
        if existing {
            assert_eq!(Path::new(&path).read_dir().unwrap().count(), 0);
        } else {
            assert!(!Path::new(&path).exists());
        }
        let edits = || {
            vec![
                draft(
                    "compose.yaml",
                    "services:\n  web:\n    image: nginx:${TAG}\n    env_file: env/web.env\n    configs: [app]\nconfigs:\n  app: {file: app.conf}\n",
                ),
                draft(".env", "TAG=alpine\n"),
                draft("env/web.env", "MODE=demo\n"),
                draft("app.conf", "setting=1\n"),
            ]
        };
        let saved = write(edits()).await.unwrap();
        assert!(saved.problem.is_none());
        assert_eq!(saved.services, ["web"]);
        assert_eq!(saved.selection.target, saved.target);
        assert_eq!(saved.files.len(), 4);
        for edit in edits() {
            let name = Path::new(&path).join(edit.path);
            assert_eq!(fs::read_to_string(&name).unwrap(), edit.content);
            assert_eq!(fs::metadata(&name).unwrap().mode() & 0o777, 0o600);
        }
        let linked = inspect(path, "host", true, &roots).unwrap();
        assert!(!linked.new_project);
        assert_eq!(saved.target, linked.target);
        assert!(write(edits()).await.is_err());
    }
}

#[test]
fn host_capture_resolves_nested_env_file_merges_in_compose_order() {
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    fs::write(
        dir.join("compose.yaml"),
        "x-input: &input {env_file: api.env}\nx-base: &base {<<: *input}\nservices:\n  api: {image: test, <<: [*base, {env_file: fallback.env}]}",
    )
    .unwrap();
    fs::write(dir.join("api.env"), "sops_version=3.13.3\n").unwrap();
    let disk = capture(&project, &host, "fixture", None).unwrap();
    assert_eq!(disk.encrypted_paths, ["api.env"]);
    assert!(disk.problem.is_none());
}

#[test]
fn sops_discovery_suggests_missing_input_and_keeps_mapped_source_read_only() {
    let (_tmp, project, mut host) = fixture();
    let dir = Path::new(&host.directory);
    fs::write(
        dir.join("compose.yaml"),
        "services: {api: {image: test, env_file: [./api.env, ./api.env]}}",
    )
    .unwrap();
    let missing = capture(&project, &host, "fixture", None).unwrap();
    assert!(
        missing
            .files
            .iter()
            .any(|f| f.path == "api.env" && f.required && f.revision.is_empty())
    );
    fs::write(dir.join("api.enc.env"), "sops_version=3.13.3\n").unwrap();
    host.sops_files.push(citadel_stacks::sops::SopsFile {
        path: "api.enc.env".into(),
        use_as: Some("api.env".into()),
    });
    let disk = capture(&project, &host, "fixture", None).unwrap();
    assert!(disk.problem.is_none());
    assert_eq!(disk.services, ["api"]);
    assert_eq!(disk.encrypted_paths, ["api.enc.env"]);
    assert!(
        disk.files
            .iter()
            .all(|f| !f.writable || f.path != "api.enc.env")
    );
    assert!(!dir.join("api.env").exists());
    fs::write(dir.join("api.env"), "").unwrap();
    assert!(capture(&project, &host, "fixture", None).is_err());
}

fn addition(path: &str, content: &str, kind: citadel_stacks::files::FileKind) -> HostEdit {
    HostEdit {
        kind: Some(kind),
        ..draft(path, content)
    }
}

#[test]
fn editor_creates_private_files_without_expanding_the_deployment_selection() {
    use citadel_stacks::files::FileKind::{Config, Environment};
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    fs::create_dir(dir.join("config")).unwrap();
    let mut before = capture(&project, &host, "fixture", None).unwrap();
    let edits = vec![
        addition(".env", "MODE=dev", Environment),
        addition("config/nginx.conf", "server {}", Config),
        addition(
            "secrets.enc.env",
            "TOKEN=ENC[AES256_GCM,example]\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_age__list_0__map_recipient=age1fixture\nsops_mac=ENC[AES256_GCM,mac]\nsops_version=3.13.3\n",
            Environment,
        ),
    ];
    let mut approved = before.approved();
    super::project::save_batch(
        &project,
        &mut before,
        &mut approved,
        edits.clone(),
        |edit| project.replace(edit),
    )
    .unwrap();
    assert_eq!(before.save_originals.len(), edits.len());
    for (prior, edit) in before.save_originals.iter().zip(&edits) {
        assert!(prior.content.is_none() && prior.revision.is_empty() && prior.writable);
        assert_eq!(Some(prior.role.as_str()), edit.editor_role());
        let path = dir.join(&edit.path);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(path).unwrap(), edit.content);
    }
    let mut fresh = capture(&project, &host, "fixture", Some(&approved)).unwrap();
    let deployed = fresh.clone();
    assert!(fresh.encrypted_paths.is_empty());
    assert_eq!(fresh.files.len(), 2);
    let mut metadata = deployed.clone();
    super::editor::view(&project, &mut metadata, &approved, None).unwrap();
    assert_eq!(metadata.files[2].revision, "present");
    assert!(metadata.files[2].writable && metadata.files[2].content.is_none());
    super::editor::view(&project, &mut fresh, &approved, Some("config/nginx.conf")).unwrap();
    assert!(fresh.can_add_files);
    assert_eq!(fresh.files.len(), 4);
    assert_eq!(fresh.revision, deployed.revision);
    assert!(fresh.changed_files(&deployed).is_empty());
    assert_eq!(fresh.source(&host).unwrap().files.len(), 2);
    assert_eq!(fresh.files[2].content.as_deref(), Some("server {}"));
    assert!(fresh.files[2].writable);
    assert_eq!(fresh.files[3].content, None);
    assert!(!fresh.files[3].writable);
    assert_eq!(fresh.encrypted_paths, ["secrets.enc.env"]);
    let mut update = draft("config/nginx.conf", "http {}");
    update.revision.clone_from(&fresh.files[2].revision);
    let mut disk = deployed;
    super::project::save_batch(&project, &mut disk, &mut approved, vec![update], |edit| {
        project.replace(edit)
    })
    .unwrap();
    assert_eq!(disk.save_originals[0].content.as_deref(), Some("server {}"));
    assert_eq!(
        fs::read_to_string(dir.join("config/nginx.conf")).unwrap(),
        "http {}"
    );
}

#[test]
fn selected_config_edits_use_the_actual_revision_without_freezing_live_mounts() {
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    fs::write(dir.join("compose.yaml"), "configs: {app: {file: app.conf}}").unwrap();
    fs::write(dir.join("app.conf"), "old").unwrap();
    let mut disk = capture(&project, &host, "fixture", None).unwrap();
    let mut preview = disk.clone();
    super::editor::view(&project, &mut preview, &[], Some("app.conf")).unwrap();
    let file = preview.files.iter().find(|f| f.role == "configs").unwrap();
    assert_eq!(file.content.as_deref(), Some("old"));
    assert!(file.writable);
    assert_ne!(file.revision, "present");
    let mut edit = draft("app.conf", "changed");
    edit.revision.clone_from(&file.revision);
    super::project::save_batch(&project, &mut disk, &mut vec![], vec![edit], |e| {
        project.replace(e)
    })
    .unwrap();
    let fresh = capture(&project, &host, "fixture", None).unwrap();
    assert_eq!(disk.save_originals[0].content.as_deref(), Some("old"));
    assert_eq!(fs::read_to_string(dir.join("app.conf")).unwrap(), "changed");
    assert_eq!(fresh.revision, preview.revision);
    assert!(
        fresh
            .files
            .iter()
            .find(|f| f.role == "configs")
            .unwrap()
            .content
            .is_none()
    );
}

#[test]
fn editor_creation_rechecks_destination_and_never_partially_overwrites_a_competing_file() {
    use citadel_stacks::files::FileKind::Environment;
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    let edits = vec![addition(".env", "MODE=local", Environment)];
    let mut disk = capture(&project, &host, "fixture", None).unwrap();
    assert!(
        super::project::save_batch(&project, &mut disk, &mut vec![], edits, |edit| {
            fs::write(dir.join(".env"), "MODE=ssh").unwrap();
            project.replace(edit)
        })
        .is_err()
    );
    assert_eq!(fs::read_to_string(dir.join(".env")).unwrap(), "MODE=ssh");
    assert!(disk.save_originals.is_empty());
    assert_eq!(dir.read_dir().unwrap().count(), 2);
}

#[test]
fn editor_rejects_non_project_inputs_and_checks_proposed_mounts_before_writing() {
    use citadel_stacks::files::FileKind::Config;
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    fs::create_dir(dir.join("data")).unwrap();
    symlink(dir.join("data"), dir.join("escaped")).unwrap();
    let mut initial = capture(&project, &host, "fixture", None).unwrap();
    let mut compose = draft(
        "compose.yaml",
        "services: {web: {image: nginx, volumes: ['./data:/etc', './logs/nginx:/logs']}}\nsecrets: {db: {file: db.key}, user: {file: keys/user}}",
    );
    compose.revision.clone_from(&initial.files[0].revision);
    for path in [
        "../secret",
        "escaped/file",
        "missing/file",
        "compose.yaml",
        "data/state",
        "logs",
        "keys",
        "db.key",
        ".env",
    ] {
        let edits = [compose.clone(), addition(path, "secret", Config)];
        assert!(
            super::editor::prepare(&project, &mut initial, &[], &edits).is_err(),
            "{path}"
        );
    }
    assert_eq!(dir.read_dir().unwrap().count(), 3);
}

#[test]
fn editor_publishes_files_before_compose_and_approves_only_explicitly_created_roles() {
    use citadel_stacks::files::FileKind::{Config, Environment};
    let (_tmp, project, host) = fixture();
    let mut disk = capture(&project, &host, "fixture", None).unwrap();
    let mut approved = disk.approved();
    let mut compose = draft(
        "compose.yaml",
        "services: {web: {image: nginx, env_file: app.env, configs: [app]}}\nconfigs: {app: {file: app.conf}}",
    );
    compose.revision.clone_from(&disk.files[0].revision);
    let edits = vec![
        compose,
        addition("app.env", "MODE=web", Environment),
        addition("app.conf", "port: 80", Config),
    ];
    super::project::save_batch(&project, &mut disk, &mut approved, edits, |edit| {
        project.replace(edit)
    })
    .unwrap();
    assert_eq!(disk.saved, ["app.env", "app.conf", "compose.yaml"]);
    let mut fresh = capture(&project, &host, "fixture", Some(&approved)).unwrap();
    assert!(fresh.problem.is_none());
    super::editor::view(&project, &mut fresh, &approved, None).unwrap();
    assert_eq!(fresh.files.len(), 4);
    assert_eq!(fresh.files[2].role, "env_file");
    assert_eq!(fresh.files[3].role, "configs");
    assert!(!approved.contains(&("app.conf".into(), "env_file".into())));
}

#[test]
fn oversized_attachments_keep_other_tabs_accessible_and_unresolved_binds_disable_creation() {
    let (_tmp, project, host) = fixture();
    let dir = Path::new(&host.directory);
    let approved = vec![("other.env".into(), "extra_env".into())];
    fs::File::create(dir.join("other.env"))
        .unwrap()
        .set_len(2097153)
        .unwrap();
    let mut disk = capture(&project, &host, "fixture", None).unwrap();
    super::editor::view(&project, &mut disk, &approved, Some("compose.yaml")).unwrap();
    assert!(disk.can_add_files);
    assert_eq!(disk.files[2].revision, "present");
    assert!(disk.files[2].content.is_none() && !disk.files[2].writable);
    fs::write(
        dir.join("compose.yaml"),
        "services: {web: {image: nginx, volumes: ['${DATA}:/data']}}",
    )
    .unwrap();
    let mut disk = capture(&project, &host, "fixture", None).unwrap();
    super::editor::view(&project, &mut disk, &[], None).unwrap();
    assert!(!disk.can_add_files);
    super::editor::view(&project, &mut disk, &approved, Some("compose.yaml")).unwrap();
    assert!(!disk.can_add_files);
    assert_eq!(disk.files.len(), 2);
}
