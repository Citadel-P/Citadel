use super::roots::Root;
use citadel_stacks::host::HostSpec;
use std::{
    fs::{self, File},
    os::unix::fs::symlink,
};
use tokio_util::sync::CancellationToken;

fn fixture() -> (tempfile::TempDir, Root, HostSpec) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let root = Root::new("apps".into(), File::open(path).unwrap(), path.into()).unwrap();
    fs::create_dir_all(path.join("photos/deploy")).unwrap();
    let spec=serde_json::from_value(serde_json::json!({"rootId":"apps","projectDirectory":"photos","projectName":"family_photos",
        "composePaths":["deploy/compose.yaml"],"envMode":"Default"})).unwrap();
    (temp, root, spec)
}

#[test]
fn discovery_never_follows_aliases_or_enumerates_data() {
    let (temp, root, _) = fixture();
    for dir in [".private", "data", "public"] {
        let path = temp.path().join(dir);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("compose.yaml"), "services: {}").unwrap();
    }
    symlink("public", temp.path().join("alias")).unwrap();
    symlink(
        "../public/compose.yaml",
        temp.path().join("photos/compose.yml"),
    )
    .unwrap();
    let result = root.discover().unwrap();
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(result.candidates[0].directory, "public");
    assert_eq!(result.candidates[0].files, ["compose.yaml"]);
}

#[test]
fn capture_preserves_bytes_and_checks_optional_presence_and_tree_identity() {
    let (temp, root, spec) = fixture();
    let project = temp.path().join("photos");
    let text = "# private\r\nservices:\r\n  web:\r\n    image: test\r\n    env_file:\r\n      - path: ../app.env\r\n        required: false\r\n";
    fs::write(project.join("deploy/compose.yaml"), text).unwrap();
    let capture = || root.capture(&spec, None, &CancellationToken::new());
    let first = capture().unwrap();
    assert_eq!(first.inputs[0].contents.as_deref(), Some(text));
    assert_eq!(first.inputs[1].path, "deploy/.env");
    assert_eq!(first.inputs[2].path, "app.env");
    assert!(first.inputs[2].contents.is_none());
    fs::write(project.join("app.env"), "KEY=private").unwrap();
    assert!(first != capture().unwrap());
    symlink("../app.env", project.join("deploy/.env")).unwrap();
    assert!(capture().is_err());
    fs::remove_file(project.join("deploy/.env")).unwrap();
    fs::hard_link(project.join("app.env"), project.join("other")).unwrap();
    assert!(capture().is_err());
    fs::rename(&project, temp.path().join("retired")).unwrap();
    fs::create_dir(&project).unwrap();
    assert!(
        root.capture(
            &spec,
            Some(&citadel_stacks::host::LinkIdentity {
                generation: uuid::Uuid::now_v7(),
                sequence: 0,
                mapping: first.mapping.clone(),
                tree: first.tree.clone(),
            }),
            &CancellationToken::new()
        )
        .is_err()
    );
}

#[test]
fn rejects_special_files_parser_ambiguity_and_inactive_unsafe_fields() {
    let (temp, root, spec) = fixture();
    let path = temp.path().join("photos/deploy/compose.yaml");
    for yaml in [
        "services: {web: {image: x, image: y}}",
        "services: {}\n---\nservices: {}",
        "services: {web: {profiles: [off], build: .}}",
        "services: {web: {labels: ['com.citadel.managed=true']}}",
        "services: {web: {env_file: '../../private'}}",
        "services: {web: {env_file: '$FILE'}}",
        "services: {web: {image: private, post_start: [{command: whoami}]}}",
    ] {
        fs::write(&path, yaml).unwrap();
        let err = root
            .capture(&spec, None, &CancellationToken::new())
            .err()
            .unwrap();
        assert!(!err.to_string().contains("private"));
    }
    fs::remove_file(&path).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(
        root.capture(&spec, None, &CancellationToken::new())
            .is_err()
    );
}

#[test]
fn periodic_comparison_reads_only_the_approved_graph_and_compares_bytes() {
    use citadel_stacks::host::SourceState;
    let (temp, root, spec) = fixture();
    let dir = temp.path().join("photos/deploy");
    let path = dir.join("compose.yaml");
    let doc = "services: {web: {image: x}}";
    let token = CancellationToken::new();
    fs::write(&path, doc).unwrap();
    let baseline = root.capture(&spec, None, &token).unwrap();
    let observed = || root.observe(&baseline, &token).unwrap();
    fs::rename(&path, dir.join("old")).unwrap();
    fs::write(&path, doc).unwrap();
    assert_eq!(observed(), SourceState::Unchanged);
    fs::write(dir.join(".env"), "").unwrap();
    assert_eq!(observed(), SourceState::Changed);
    fs::remove_file(dir.join(".env")).unwrap();
    fs::write(&path, "services: {web: {env_file: unapproved.env}}").unwrap();
    // Discovery of an unreadable new input is reserved for an actor's review.
    symlink("/dev/null", dir.join("unapproved.env")).unwrap();
    assert_eq!(observed(), SourceState::Changed);
    assert!(root.capture(&spec, None, &token).is_err());
    for document in [
        "services: {web: {build: .}}",
        "services: {}",
        "services: {web: {env_file: compose.yaml}}",
        "services: {web: {label_file: .env}}",
    ] {
        fs::write(&path, document).unwrap();
        assert_eq!(observed(), SourceState::Invalid);
        assert!(root.capture(&spec, None, &token).is_err());
    }
    fs::remove_file(&path).unwrap();
    assert_eq!(observed(), SourceState::Missing);
    symlink("old", &path).unwrap();
    assert_eq!(observed(), SourceState::AccessDenied);
    token.cancel();
    assert!(matches!(
        root.observe(&baseline, &token),
        Err(citadel_stacks::StackError::Cancelled)
    ));
}

#[test]
fn monitor_rechecks_approved_labels_and_rejects_references_to_reserved_data() {
    use citadel_stacks::host::SourceState;
    let (temp, mut root, spec) = fixture();
    let dir = temp.path().join("photos/deploy");
    let path = dir.join("compose.yaml");
    let token = CancellationToken::new();
    root.reserve_data(
        serde_json::from_value(serde_json::json!([
            {"projectDirectory":"photos","path":"deploy/data","kind":"directory","access":"read"}
        ]))
        .unwrap(),
    )
    .unwrap();
    fs::write(&path, "services: {web: {label_file: labels}}").unwrap();
    fs::write(dir.join("labels"), "app=web").unwrap();
    let baseline = root.capture(&spec, None, &token).unwrap();
    let observed = || root.observe(&baseline, &token).unwrap();
    fs::write(dir.join("labels"), "com.citadel.managed=true").unwrap();
    assert_eq!(observed(), SourceState::Invalid);
    fs::write(dir.join("labels"), "app=web").unwrap();
    fs::write(&path, "services: {web: {env_file: ./data/private}}").unwrap();
    assert_eq!(observed(), SourceState::Invalid);
}

#[test]
fn c8b_metadata_is_confined_and_tracks_objects_without_reading_data() {
    use citadel_docker::stacks::host_mounts::Bind;
    let (temp, mut root, spec) = fixture();
    use std::os::unix::fs::PermissionsExt;
    let data = temp.path().join("photos/deploy/data");
    for parent in ["", "photos", "photos/deploy"] {
        fs::set_permissions(temp.path().join(parent), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let file = temp.path().join("photos/config");
    let project = root.project("photos").unwrap();
    let bind = |path: &str, ro: bool| Bind {
        service: "web".into(),
        source: path.into(),
        target: "/data".into(),
        read_only: ro,
        creation: Some(true),
        effective: true,
    };
    fs::create_dir(&data).unwrap();
    fs::write(&file, [0xff; 64]).unwrap();
    assert!(
        root.verify_bind(&project, &spec, bind("./data", false))
            .is_err()
    );
    root.reserve_data(serde_json::from_value(serde_json::json!([
        {"projectDirectory":"photos","path":"deploy/data","kind":"directory","access":"readWrite"},
        {"projectDirectory":"photos","path":"config","kind":"file","access":"read"}
    ])).unwrap()).unwrap();
    assert!(root.base_allowed("photos", "deploy"));
    let mut invalid_base = spec.clone();
    invalid_base.working_directory = Some("deploy/data/private".into());
    let error = root
        .capture(&invalid_base, None, &CancellationToken::new())
        .err()
        .unwrap();
    assert!(error.to_string().contains("working directory overlap"));
    let verify = |path, ro| root.verify_bind(&project, &spec, bind(path, ro));
    let first = verify("./data", false).unwrap();
    fs::set_permissions(data.parent().unwrap(), fs::Permissions::from_mode(0o770)).unwrap();
    assert!(verify("./data", false).is_err());
    fs::set_permissions(data.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(data.join("sentinel"), "private-marker").unwrap();
    assert!(first == verify("./data", false).unwrap());
    assert!(!verify("../config", true).unwrap().directory);
    assert!(verify("../config", false).is_err());
    for name in [
        "../../photos/deploy/data",
        "/var/run/docker.sock",
        "./data/sentinel",
        "../.env",
        "..",
    ] {
        assert!(verify(name, true).is_err());
    }
    fs::hard_link(&file, data.join("alias")).unwrap();
    assert!(verify("../config", true).is_err());
    fs::rename(&data, temp.path().join("old")).unwrap();
    assert!(verify("./data", false).is_err());
    assert!(!data.exists());
    fs::create_dir(&data).unwrap();
    assert!(first != verify("./data", false).unwrap());
    fs::remove_dir(&data).unwrap();
    fs::write(&data, "").unwrap();
    assert!(verify("./data", true).is_err());
    fs::remove_file(&data).unwrap();
    symlink(temp.path().join("old"), &data).unwrap();
    assert!(verify("./data", true).is_err());
    let path = temp.path().join("photos/deploy/compose.yaml");
    fs::write(path, "services: {web: {env_file: ./data/sentinel}}").unwrap();
    let error = root
        .capture(&spec, None, &CancellationToken::new())
        .err()
        .unwrap();
    assert!(error.to_string().contains("overlap"));
}
