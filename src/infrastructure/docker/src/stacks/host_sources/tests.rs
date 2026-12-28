use super::roots::Root;
use citadel_stacks::host::HostSpec;
use std::{
    fs::{self, File},
    os::unix::fs::symlink,
};
use tokio_util::sync::CancellationToken;

#[tokio::test]
#[ignore = "only run by the diskless CLI comparison guest"]
async fn compare_native_compose_mirror() {
    use sha2::{Digest, Sha256};
    use std::path::Path;
    use zeroize::Zeroizing;
    assert!(Path::new("/run/citadel-disposable-guest").is_file());
    assert_eq!(
        std::env::var("DOCKER_HOST").unwrap(),
        "unix:///run/docker.sock"
    );
    let selection: HostSpec =
        serde_json::from_str(&std::env::var("CITADEL_TEST_SELECTION").unwrap()).unwrap();
    selection.validate().unwrap();
    // Compare the offline mirror on the original guest files. The installed
    // executor alone verifies Docker identity, ownership and live mounts.
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let (source, host) = tokio::task::spawn_blocking(move || {
        let roots =
            super::roots::Roots::load(Path::new("/var/lib/docker"), Default::default(), None, &[])
                .unwrap();
        let root = roots.get(&selection.root_id).unwrap();
        let source = root.capture(&selection, None, &token).unwrap();
        let host = root.host_project(&selection.project_directory);
        (source, host)
    })
    .await
    .unwrap();
    let (_mirror, model, rendered) = super::compose::prepare(&source, &host, &cancel)
        .await
        .unwrap()
        .unwrap();
    let native: serde_json::Value =
        serde_json::from_slice(&Zeroizing::new(std::fs::read("/run/native-model").unwrap()))
            .unwrap();
    let encoded = Zeroizing::new(serde_json::to_vec(&native).unwrap());
    // Never print private model or hash values, including on failure.
    assert!(rendered == native);
    assert!(model.digest == <[u8; 32]>::from(Sha256::digest(encoded.as_slice())));
    let hashes = Zeroizing::new(std::fs::read_to_string("/run/native-hash").unwrap());
    let mut services = model.services;
    for line in hashes.lines() {
        let (name, hash) = line.split_once(' ').unwrap();
        assert!(services.remove(name).is_some_and(|s| s.config_hash == hash));
    }
    assert!(services.is_empty());
}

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
    for dir in [
        ".private", "data", "-flag", "~home", "ends ", "bad:name", "public",
    ] {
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
fn execution_copy_preserves_private_inputs_but_drops_the_manual_mapping_proof() {
    let (temp, root, spec) = fixture();
    let project = temp.path().join("photos/deploy");
    fs::write(
        project.join("compose.yaml"),
        "services: {web: {image: test}}",
    )
    .unwrap();
    fs::write(project.join(".env"), "COLOR=blue").unwrap();
    let mut source = root
        .capture(&spec, None, &CancellationToken::new())
        .unwrap();
    source.verified_project_mapping = Some("manual".into());
    let copy = source.execution_copy().unwrap();
    assert!(copy.verified_project_mapping.is_none());
    assert_eq!(
        source.verified_project_mapping.take().as_deref(),
        Some("manual")
    );
    assert!(copy == source);
    source.selection.compose_paths.clear();
    assert!(source.execution_copy().is_err());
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
                private_inputs: Default::default(),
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
fn service_inputs_respect_winning_raw_format_and_literal_dollars() {
    let (temp, root, spec) = fixture();
    let dir = temp.path().join("photos/deploy");
    let capture = |field: &str, text: &str| {
        fs::write(
            dir.join("compose.yaml"),
            format!("services: {{web: {{image: x, {field}}}}}"),
        )
        .unwrap();
        fs::write(dir.join("service.env"), text).unwrap();
        root.capture(&spec, None, &CancellationToken::new()).is_ok()
    };
    for name in ["PATH", "PWD", "HOME", "DOCKER_HOST"] {
        let implicit = format!("TOOL=${{{name}}}");
        for field in ["env_file: service.env", "label_file: service.env"] {
            assert!(!capture(field, &implicit));
            assert!(!capture(field, name));
            assert!(!capture(
                field,
                &format!("TOOL=\"first\nKEY='${name}'\nlast\"")
            ));
            assert!(!capture(field, &format!("TOOL=\"${name}\"")));
            assert!(capture(field, &format!("TOOL='${name}'")));
            assert!(capture(field, &format!("TOOL=$${name}")));
        }
        assert!(capture(
            "env_file: [{path: service.env, format: raw}]",
            &implicit
        ));
        assert!(!capture(
            "env_file: [{path: service.env, format: raw}, service.env]",
            &implicit
        ));
    }
}

#[test]
fn config_preview_only_opens_an_exact_read_only_mount() {
    use citadel_stacks::host::ProjectInput;
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    use std::os::unix::fs::PermissionsExt;
    let (temp, mut root, spec) = fixture();
    let dir = temp.path().join("photos/deploy");
    fs::create_dir(dir.join("settings")).unwrap();
    for parent in ["", "photos", "photos/deploy", "photos/deploy/settings"] {
        fs::set_permissions(temp.path().join(parent), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let file = dir.join("settings/app.conf");
    fs::write(&file, "color=blue").unwrap();
    let yaml =
        "services: {web: {image: x, configs: [app]}}\nconfigs: {app: {file: ./settings/app.conf}}";
    fs::write(dir.join("compose.yaml"), yaml).unwrap();
    root.reserve_data(
        serde_json::from_value(serde_json::json!([
            {"projectDirectory":"photos","path":"deploy/settings/app.conf","kind":"file","access":"read"}
        ]))
        .unwrap(),
    )
    .unwrap();
    let request = ProjectInput {
        path: "deploy/settings/app.conf".into(),
        role: "configs".into(),
    };
    let token = CancellationToken::new();
    let open = |root: &Root| root.read_dependency(&spec, None, &request, &token).unwrap();
    let events = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).unwrap();
    inotify::add_watch(&events, &file, WatchFlags::OPEN | WatchFlags::ACCESS).unwrap();
    for (mounted, read_only) in [
        ("photos/deploy/settings/app.conf", false),
        ("photos/deploy/settings", true),
        ("photos/deploy/settings", false),
    ] {
        root.live = [(mounted.into(), read_only)].into();
        assert!(open(&root).is_none());
    }
    root.live = [("photos/deploy/settings/app.conf".into(), true)].into();
    // An unused secret alias must still keep the file private.
    fs::write(
        dir.join("compose.yaml"),
        format!("{yaml}\nsecrets: {{token: {{file: settings/app.conf}}}}"),
    )
    .unwrap();
    assert!(open(&root).is_none());
    let mut buffer = [0; 1024];
    assert_eq!(
        rustix::io::read(&events, &mut buffer[..]),
        Err(rustix::io::Errno::AGAIN)
    );
    fs::write(dir.join("compose.yaml"), yaml).unwrap();
    assert_eq!(open(&root).unwrap().contents.as_deref(), Some("color=blue"));
    assert!(rustix::io::read(&events, &mut buffer[..]).unwrap() > 0);
}

#[test]
fn live_data_is_never_opened_as_yaml_or_as_a_previously_approved_dependency() {
    use citadel_stacks::host::SourceState;
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    let (temp, mut root, spec) = fixture();
    let dir = temp.path().join("photos/deploy");
    let document = dir.join("compose.yaml");
    fs::create_dir(dir.join("data")).unwrap();
    fs::write(
        &document,
        "services: {web: {image: x, env_file: ./data/app.env}}",
    )
    .unwrap();
    fs::write(dir.join("data/app.env"), "MODE=private").unwrap();
    fs::write(dir.join(".env"), "MODE=private").unwrap();
    let cancel = CancellationToken::new();
    let baseline = root.capture(&spec, None, &cancel).unwrap();
    for (live, file) in [
        ("photos/deploy/data", "data/app.env"),
        ("photos/deploy/.env", ".env"),
        ("photos/deploy/compose.yaml", "compose.yaml"),
    ] {
        // After approval an unrelated workload begins using this file or
        // directory. Even valid source text must be rejected before opening.
        root.live = [(live.into(), false)].into();
        let path = dir.join(file);
        let events = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).unwrap();
        inotify::add_watch(&events, &path, WatchFlags::OPEN | WatchFlags::ACCESS).unwrap();
        assert!(root.capture(&spec, None, &cancel).is_err());
        assert!(matches!(
            root.observe(&baseline, &cancel).unwrap(),
            SourceState::AccessDenied | SourceState::Invalid
        ));
        let mut buffer = [0u8; 1024];
        assert_eq!(
            rustix::io::read(&events, &mut buffer[..]),
            Err(rustix::io::Errno::AGAIN)
        );
        // Positive control on the same watch and inode.
        fs::read(&path).unwrap();
        assert!(rustix::io::read(&events, &mut buffer[..]).unwrap() > 0);
    }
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
fn absolute_data_is_exactly_scoped_and_never_accepted_as_a_file_selector() {
    let (_temp, mut root, _) = fixture();
    let grant = |path: &str| {
        serde_json::from_value(serde_json::json!([
            {"projectDirectory":"photos","path":path,"kind":"directory","access":"read"}
        ]))
        .unwrap()
    };
    let path = "/srv/citadel-data/apps/photos/album";
    assert!(!citadel_stacks::host::valid_selector(path));
    root.reserve_data(grant(path)).unwrap();
    assert!(root.data_overlaps(std::path::Path::new("/srv/citadel-data")));
    for bad in [
        "/etc/passwd",
        "/srv/citadel-data/apps/photos/../album",
        "/srv/citadel-data/apps/other/album",
        "/srv/citadel-data/apps/photos//album",
        "/srv/citadel-data/apps/photos/credentials",
        "/srv/citadel-data/other/photos/album",
    ] {
        assert!(root.reserve_data(grant(bad)).is_err());
    }
}

#[test]
fn c8b_metadata_is_confined_and_tracks_objects_without_reading_data() {
    use crate::stacks::host_mounts::Bind;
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
    let preview_error = root
        .preview_mount(&project, "photos", "deploy/data", false, false)
        .unwrap_err();
    let review_error = verify("./data", false).err().unwrap();
    assert_eq!(preview_error.to_string(), review_error.to_string());
    assert!(
        review_error
            .to_string()
            .contains("parent directory of a mount source")
    );
    assert!(!review_error.to_string().contains("deploy/data"));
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

#[test]
fn late_directory_creation_and_wrong_attachments_fence_only_the_affected_service() {
    use crate::stacks::host_mounts::Bind;
    use citadel_stacks::host::{HostInstance, HostProject};
    use std::{os::unix::fs::PermissionsExt, path::Path};
    let (temp, mut root, spec) = fixture();
    let photos = temp.path().join("photos");
    let data = photos.join("deploy/data");
    fs::create_dir(&data).unwrap();
    for dir in [temp.path(), &photos, &photos.join("deploy")] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(
        photos.join("deploy/compose.yaml"),
        "services: {web: {image: web}, worker: {image: worker}}\n",
    )
    .unwrap();
    root.reserve_data(serde_json::from_value(serde_json::json!([
        {"projectDirectory":"photos","path":"deploy/data","kind":"directory","access":"readWrite"}
    ])).unwrap()).unwrap();
    let project = root.project("photos").unwrap();
    let mut inputs = root
        .capture(&spec, None, &CancellationToken::new())
        .unwrap();
    let source = root
        .verify_bind(
            &project,
            &spec,
            Bind {
                service: "web".into(),
                target: "/data".into(),
                source: "./data".into(),
                read_only: false,
                creation: Some(true),
                effective: true,
            },
        )
        .unwrap();
    inputs.binds.push(source);
    let web: HostInstance = serde_json::from_value(serde_json::json!({
        "service":"web","image":"web:test","image_id":"image","replica":1,
        "started_at":"time","state":"running","config_hash":"hash",
        "one_off":false,"security":vec![0;32],"contract":vec![0;32],
        "mounts":{"/data":["/srv/compose/photos/deploy/data",true]},"bind_create":{"/data":true}
    }))
    .unwrap();
    let mut worker = web.clone();
    worker.service = "worker".into();
    worker.mounts.clear();
    worker.bind_create.clear();
    let mut observed: HostProject = serde_json::from_value(serde_json::json!({
        "name":"family_photos","boot":uuid::Uuid::now_v7(),"resources":vec![0;32],
        "continuity":vec![0;32],"images":{},"instances":{"A":web, "W":worker}
    }))
    .unwrap();
    let host = Path::new("/srv/compose/photos");
    let verify =
        |project: &HostProject| super::launch::verify_installed_binds(project, &inputs, host);
    assert!(root.stable_binds(&inputs).unwrap());
    assert!(verify(&observed).is_ok());

    // Only the test writer touches the app tree. No Engine command runs
    // after the simulated final check and executor dispatch boundary.
    fs::write(data.join("marker"), "working").unwrap();
    assert!(root.stable_binds(&inputs).unwrap());
    let original = photos.join("deferred");
    fs::rename(&data, &original).unwrap();
    let broken = || {
        assert!(!root.stable_binds(&inputs).unwrap());
        assert_eq!(
            root.changed_mounts(&project, &inputs),
            ["web".to_string()].into()
        );
        assert_eq!(fs::read(original.join("marker")).unwrap(), b"working");
    };
    broken();
    assert!(!data.exists());
    fs::create_dir(&data).unwrap();
    broken();
    // Engine's unchanged path cannot prove the identity of the live object.
    assert!(verify(&observed).is_ok());
    fs::remove_dir(&data).unwrap();
    fs::rename(&original, &data).unwrap();
    for (path, writable, creates) in [
        ("/wrong", true, true),
        ("/srv/compose/photos/deploy/data", false, true),
        ("/srv/compose/photos/deploy/data", true, false),
    ] {
        let target = observed.instances.get_mut("A").unwrap();
        target
            .mounts
            .insert("/data".into(), (path.into(), writable));
        target.bind_create.insert("/data".into(), creates);
        assert!(verify(&observed).is_err());
    }
    assert_eq!(fs::read(data.join("marker")).unwrap(), b"working");
}

fn link(capture: &citadel_stacks::host::Capture) -> citadel_stacks::host::LinkIdentity {
    citadel_stacks::host::LinkIdentity {
        private_inputs: capture.private_inputs.clone(),
        generation: uuid::Uuid::now_v7(),
        sequence: 0,
        mapping: capture.mapping.clone(),
        tree: capture.tree.clone(),
    }
}

#[test]
fn private_dependency_cannot_become_a_document_by_reselection_or_rename() {
    use citadel_stacks::host::{EditRequest, SourceState};
    let (temp, root, spec) = fixture();
    let dir = temp.path().join("photos/deploy");
    let file = dir.join("compose.yaml");
    let private = dir.join("private.yaml");
    fs::write(
        &file,
        "services: {web: {image: test, env_file: private.yaml}}",
    )
    .unwrap();
    // Valid as a document if the role fence were missing.
    fs::write(&private, "services: {other: {image: test}}").unwrap();
    let token = CancellationToken::new();
    let original = root.capture(&spec, None, &token).unwrap();
    let approved = link(&original);
    let mut changed = spec.clone();
    changed.compose_paths = vec!["deploy/private.yaml".into()];
    assert!(root.capture(&changed, Some(&approved), &token).is_err());
    fs::rename(&private, &file).unwrap();
    assert!(root.capture(&spec, Some(&approved), &token).is_err());
    assert_eq!(
        root.observe(&original, &token).unwrap(),
        SourceState::AccessDenied
    );
    let open = EditRequest {
        link: approved,
        selection: spec,
        index: 0,
        candidate: None,
    };
    assert!(root.edit(&open, &token).is_err());
}

#[test]
fn reservations_are_scoped_to_the_linked_project_and_include_unused_paths() {
    use citadel_stacks::{StackError, host::SourceState};
    use serde_json::json;
    let (temp, _, photos) = fixture();
    let mut notes = serde_json::to_value(&photos).unwrap();
    notes["projectDirectory"] = json!("notes");
    notes["projectName"] = json!("notes");
    let notes: HostSpec = serde_json::from_value(notes).unwrap();
    for name in ["photos", "notes"] {
        let path = temp.path().join(name).join("deploy");
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("compose.yaml"),
            "services: {web: {image: x, env_file: app.env}}",
        )
        .unwrap();
        fs::write(path.join("app.env"), "A=B").unwrap();
    }
    let entry = |project: &str, path: &str, access: &str| {
        json!({
            "projectDirectory": project, "path":path, "kind":"file","access":access
        })
    };
    let config = |entries| {
        let mut root = Root::new(
            "apps".into(),
            File::open(temp.path()).unwrap(),
            temp.path().into(),
        )
        .unwrap();
        root.reserve_data(serde_json::from_value(entries).unwrap())
            .unwrap();
        root
    };
    let a = entry("photos", "archive", "read");
    let b = entry("photos", "media", "readWrite");
    let c = entry("notes", "content", "readWrite");
    let d = entry("notes", "drafts", "read");
    let initial = config(json!([b, c, a]));
    let token = CancellationToken::new();
    let baseline = initial.capture(&photos, None, &token).unwrap();
    let other = initial.capture(&notes, None, &token).unwrap();

    // A previous whole-root fingerprint can only be narrowed while the
    // complete original policy (including order) can still be verified.
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    let mut legacy = initial.capture(&photos, None, &token).unwrap();
    let ordered = Sha256::digest(serde_json::to_vec(&initial.data_sources).unwrap());
    legacy.mapping = format!(
        "{}:{}",
        initial.mapping,
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(ordered)
    );
    assert_eq!(
        initial.observe(&legacy, &token).unwrap(),
        SourceState::Unchanged
    );
    let verified = initial
        .capture(&photos, Some(&link(&legacy)), &token)
        .unwrap();
    assert_eq!(
        verified.verified_project_mapping.as_ref(),
        Some(&baseline.mapping)
    );
    assert_eq!(verified.mapping, legacy.mapping);

    let compare = |root: &Root| {
        assert_eq!(
            root.observe(&baseline, &token).unwrap(),
            SourceState::Unchanged
        );
        assert!(
            root.capture(&photos, Some(&link(&baseline)), &token)
                .unwrap()
                == baseline
        );
    };
    compare(&config(json!([b, c, a, d])));
    compare(&config(json!([d, a, c, b])));
    compare(&config(json!([b, a])));
    let reordered = config(json!([a, b, c]));
    assert_eq!(
        reordered.observe(&other, &token).unwrap(),
        SourceState::Unchanged
    );
    let restricted = config(json!([a, b, entry("notes", "content", "read")]));
    compare(&restricted);
    assert_eq!(
        restricted.observe(&legacy, &token).unwrap(),
        SourceState::Unavailable
    );
    assert!(matches!(
        restricted.capture(&photos, Some(&link(&legacy)), &token),
        Err(StackError::ProjectIdentityChanged)
    ));
    assert_eq!(
        restricted.observe(&other, &token).unwrap(),
        SourceState::Unavailable
    );
    for changed in [
        config(json!([a, c, entry("photos", "media", "read")])),
        config(json!([a, b, c, entry("photos", "deploy/app.env", "read")])),
    ] {
        assert_eq!(
            changed.observe(&baseline, &token).unwrap(),
            SourceState::Unavailable
        );
        assert!(matches!(
            changed.capture(&photos, Some(&link(&baseline)), &token),
            Err(StackError::ProjectIdentityChanged)
        ));
    }
}

#[test]
fn scheduled_checks_verify_the_working_directory_even_without_dependencies() {
    use citadel_stacks::host::{HostEnvMode, SourceState};
    for mode in [HostEnvMode::Default, HostEnvMode::None] {
        let (temp, root, mut spec) = fixture();
        let base = temp.path().join("photos/base");
        fs::create_dir(&base).unwrap();
        fs::write(
            temp.path().join("photos/deploy/compose.yaml"),
            "services: {web: {image: x}}",
        )
        .unwrap();
        spec.working_directory = Some("base".into());
        spec.env_mode = mode;
        let token = CancellationToken::new();
        let baseline = root.capture(&spec, None, &token).unwrap();
        let observed = || root.observe(&baseline, &token).unwrap();
        fs::remove_dir(&base).unwrap();
        assert!(root.capture(&spec, Some(&link(&baseline)), &token).is_err());
        assert_eq!(observed(), SourceState::Missing);
        symlink("deploy", &base).unwrap();
        assert_eq!(observed(), SourceState::AccessDenied);
        fs::remove_file(&base).unwrap();
        fs::create_dir(&base).unwrap();
        assert_eq!(observed(), SourceState::Unchanged);
    }
}

#[test]
fn scheduled_checks_use_current_requiredness_only_for_approved_roles() {
    use citadel_stacks::host::SourceState;
    let (temp, root, spec) = fixture();
    let base = temp.path().join("photos/deploy");
    let path = base.join("compose.yaml");
    let old = base.join("old.env");
    let token = CancellationToken::new();
    let required = "services: {web: {image: x, env_file: old.env}}";
    let optional = "services: {web: {image: x, env_file: [{path: old.env, required: false}]}}";
    fs::write(&path, required).unwrap();
    fs::write(&old, "KEY=old").unwrap();
    let baseline = root.capture(&spec, None, &token).unwrap();
    let observed = || root.observe(&baseline, &token).unwrap();
    fs::remove_file(&old).unwrap();
    assert_eq!(observed(), SourceState::Missing);
    fs::write(base.join("new.env"), "KEY=new").unwrap();
    for doc in [
        "services: {web: {image: x}}",
        "services: {web: {image: x, env_file: new.env}}",
        optional,
    ] {
        fs::write(&path, doc).unwrap();
        for _ in 0..2 {
            let manual = root.capture(&spec, Some(&link(&baseline)), &token).unwrap();
            assert!(manual.inputs != baseline.inputs);
            assert_eq!(observed(), SourceState::Changed);
        }
    }
    let optional_baseline = root.capture(&spec, None, &token).unwrap();
    fs::write(&path, required).unwrap();
    assert_eq!(
        root.observe(&optional_baseline, &token).unwrap(),
        SourceState::Missing
    );

    // Every attempted read of an old, new or role-switched path would fail.
    fs::remove_file(base.join("new.env")).unwrap();
    symlink("/dev/null", &old).unwrap();
    symlink("/dev/null", base.join("new.env")).unwrap();
    for doc in [
        "services: {web: {image: x}}",
        "services: {web: {env_file: new.env}}",
        "services: {web: {label_file: old.env}}",
    ] {
        fs::write(&path, doc).unwrap();
        assert_eq!(observed(), SourceState::Changed);
    }
    fs::write(&path, "services: {}").unwrap();
    assert_eq!(observed(), SourceState::Invalid);
}

#[test]
fn env_file_merge_is_scoped_by_service_and_literal_key_before_confinement() {
    use citadel_stacks::host::SourceState;
    let (temp, root, mut spec) = fixture();
    let dir = temp.path().join("photos/deploy");
    let file = dir.join("app.env");
    let token = CancellationToken::new();
    spec.compose_paths.push("override.yaml".into());
    let optional = "[{path: ./app.env, required: false, format: raw}]";
    let required = "[{path: ./app.env, required: true}]";
    for (first, last, other, missing) in [
        (required, optional, false, false),
        ("./app.env", optional, false, false),
        (optional, "./app.env", false, true),
        (optional, required, false, true),
        ("app.env", optional, false, true),
        (required, optional, true, true),
    ] {
        fs::write(
            dir.join("compose.yaml"),
            format!("services: {{web: {{image: busybox, env_file: {first}}}}}"),
        )
        .unwrap();
        let other = if other {
            ", worker: {image: busybox, env_file: ./app.env}"
        } else {
            ""
        };
        fs::write(
            temp.path().join("photos/override.yaml"),
            format!("services: {{web: {{env_file: {last}}}{other}}}"),
        )
        .unwrap();
        fs::write(&file, "K=one").unwrap();
        let linked = root.capture(&spec, None, &token).unwrap();
        fs::remove_file(&file).unwrap();
        assert_eq!(root.capture(&spec, None, &token).is_err(), missing);
        for _ in 0..2 {
            assert_eq!(
                root.capture(&spec, Some(&link(&linked)), &token).is_err(),
                missing
            );
            assert_eq!(
                root.observe(&linked, &token).unwrap(),
                if missing {
                    SourceState::Missing
                } else {
                    SourceState::Changed
                }
            );
        }
    }
}
