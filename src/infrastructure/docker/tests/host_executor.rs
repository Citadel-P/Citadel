//! Exercise the real packaged UID and bind mapping in a disposable guest.
#![cfg(target_os = "linux")]
use citadel_docker::{
    client::DockerEndpoint,
    stacks::host_sources::{HostCompletion, HostExecutor, Read, Reply},
};
use std::{path::Path, sync::Arc};
use tokio_util::sync::CancellationToken;

#[tokio::test]
#[ignore = "only run by the diskless Host source guest"]
async fn native_host_source_directories() {
    assert!(Path::new("/run/citadel-disposable-guest").is_file());
    let daemon = std::env::var("CITADEL_TEST_HOST_DAEMON").unwrap();
    let executor = HostExecutor::new(
        DockerEndpoint::Unix("/run/docker.sock".into()),
        Arc::new(tokio::sync::Semaphore::new(1)),
    );
    let cancel = CancellationToken::new();
    let Reply::Roots(roots) = executor
        .read(&daemon, Read::Roots, cancel.clone())
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(roots.len(), 3);
    for root in roots {
        assert!(!root.writable);
        let Reply::Projects(page) = executor
            .read(&daemon, Read::Discover { root: root.id }, cancel.clone())
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(page.candidates.len(), 1);
        assert_eq!(page.candidates[0].directory, "photos");
    }
}

#[tokio::test]
#[ignore = "requires a disposable mapped Host executor container"]
async fn packaged_host_source_mapping() {
    let daemon = std::env::var("CITADEL_TEST_HOST_DAEMON").unwrap();
    assert_eq!(rustix::process::getuid().as_raw(), 65532);
    let read = HostExecutor::new(
        DockerEndpoint::Unix("/var/run/docker.sock".into()),
        Arc::new(tokio::sync::Semaphore::new(1)),
    );
    let cancel = CancellationToken::new();
    let roots = read.read(&daemon, Read::Roots, cancel.clone()).await;
    if std::env::var("CITADEL_TEST_HOST_REFUSE").as_deref() == Ok("1") {
        assert!(roots.is_err());
        return;
    }
    let Reply::Roots(roots) = roots.unwrap() else {
        panic!()
    };
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].id, "apps");
    let missing_plugin = std::env::var("CITADEL_TEST_NO_PLUGIN").as_deref() == Ok("1");
    assert_eq!(roots[0].can_render, !missing_plugin);
    let Reply::Projects(page) = read
        .read(
            &daemon,
            Read::Discover {
                root: "apps".into(),
            },
            cancel.clone(),
        )
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(page.candidates.len(), 1);
    if missing_plugin {
        return;
    }
    let selection:citadel_stacks::host::HostSpec=serde_json::from_value(serde_json::json!({"rootId":"apps","projectDirectory":"photos","projectName":"photos","composePaths":["compose.yaml"],"envMode":"None"})).unwrap();
    if std::env::var("CITADEL_TEST_HOST_RUNNING").as_deref() == Ok("1") {
        assert!(matches!(
            read.read(
                &daemon,
                Read::Link {
                    selection: selection.clone()
                },
                cancel.clone()
            )
            .await,
            Err(citadel_stacks::StackError::ProjectInUse)
        ));
        let Reply::Capture(source) = read
            .read(
                &daemon,
                Read::Inspect {
                    inspection: citadel_stacks::host::ProjectInspection::Review,
                    selection,
                    link: None,
                },
                cancel,
            )
            .await
            .unwrap()
        else {
            panic!()
        };
        if std::env::var("CITADEL_TEST_HOST_LAUNCH").as_deref() == Ok("1") {
            use citadel_docker::stacks::host_sources::HostLaunch;
            // Each run uses a newly verified invocation. The fixture checks
            // IDs and start times again independently with the original CLI.
            let link = LinkIdentity {
                private_inputs: Default::default(),
                generation: Uuid::now_v7(),
                sequence: 1,
                tree: source.tree.clone(),
                mapping: source.mapping.clone(),
            };
            // Refresh the installed mapping without discarding the project
            // identity or reopening previously private dependencies as YAML.
            let revalidate = |identity| Read::Inspect {
                inspection: citadel_stacks::host::ProjectInspection::RevalidateMapping,
                selection: source.selection.clone(),
                link: Some(identity),
            };
            let mut changed = link.clone();
            changed.mapping = "previous-mapping".into();
            let Reply::Capture(refreshed) = read
                .read(
                    &daemon,
                    revalidate(changed.clone()),
                    CancellationToken::new(),
                )
                .await
                .unwrap()
            else {
                panic!()
            };
            assert_eq!(refreshed.mapping, link.mapping);
            let mut replaced = changed.clone();
            replaced.tree = "another-tree".into();
            assert!(
                read.read(&daemon, revalidate(replaced), CancellationToken::new())
                    .await
                    .is_err()
            );
            changed
                .private_inputs
                .remember(
                    &[citadel_stacks::host::Input {
                        optional: false,
                        role: "env_file".into(),
                        path: "compose.yaml".into(),
                        identity: String::new(),
                        contents: None,
                    }],
                    &[],
                )
                .unwrap();
            assert!(
                read.read(&daemon, revalidate(changed), CancellationToken::new())
                    .await
                    .is_err()
            );
            let plan = |inputs, rollback| HostLaunch {
                registry: None,
                job: Uuid::now_v7(),
                fence: Uuid::now_v7(),
                platform: Uuid::now_v7(),
                policy_revision: 1,
                admission: citadel_platforms::security::WorkloadAdmission {
                    // Match registration of a standalone Platform. The
                    // same binds must be rejected under enforced HostStorage.
                    policy: citadel_platforms::security::WorkloadPolicy::for_new_platform(false),
                    workload_kind: Some(citadel_primitives::ResourceType::Stack),
                    storage: citadel_platforms::security::WorkloadStorageAccess {
                        use_host_binds: true,
                        read_existing: true,
                        write_existing: true,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                values: Default::default(),
                daemon: daemon.clone(),
                inputs,
                link: link.clone(),
                rollback,
                permit: Uuid::now_v7(),
                expires: chrono::Utc::now().timestamp() + 60,
            };
            if std::env::var("CITADEL_TEST_HOST_DENIALS").as_deref() == Ok("1") {
                check_storage_vetoes(&read, plan(source, None)).await;
                return;
            }
            if std::env::var("CITADEL_TEST_HOST_BOUND").as_deref() == Ok("1") {
                let mut deployment = plan(source, None);
                let consumer = deployment.inputs.model.as_ref().unwrap();
                assert_eq!(
                    consumer.consumers["BANNER"],
                    vec![("web".to_owned(), "MESSAGE".to_owned())]
                );
                deployment
                    .values
                    .0
                    .insert("BANNER".into(), "guest-only-bound".into());
                let applied = read
                    .launch(deployment, CancellationToken::new())
                    .await
                    .unwrap();
                let HostCompletion::Finished(applied) = applied else {
                    panic!("Host execution rejected")
                };
                assert!(applied.success && applied.verified);
                return;
            }
            if std::env::var("CITADEL_TEST_HOST_ROLLOUT").as_deref() == Ok("1") {
                use std::fs;
                let path = Path::new("/mnt/stack-roots/apps/photos/compose.yaml");
                let bytes = fs::read_to_string(path).unwrap();
                let changed = bytes.replace("REV: one", "REV: two");
                assert_ne!(bytes, changed);
                let before = source.project.as_ref().unwrap();
                let member = |p: &citadel_stacks::host::HostProject, s: &str| {
                    p.instances
                        .iter()
                        .find(|(_, m)| m.service == s)
                        .map(|(id, m)| (id.clone(), m.started_at.clone()))
                        .unwrap()
                };
                let worker = member(before, "worker");
                let web = member(before, "web");
                fs::write(path, &changed).unwrap();
                let selection = source.selection.clone();
                let reread = Read::Inspect {
                    inspection: citadel_stacks::host::ProjectInspection::Review,
                    selection,
                    link: Some(link.clone()),
                };
                let Reply::Capture(updated) = read
                    .read(&daemon, reread, CancellationToken::new())
                    .await
                    .unwrap()
                else {
                    panic!()
                };
                let applied = read
                    .launch(plan(updated, None), CancellationToken::new())
                    .await
                    .unwrap();
                let HostCompletion::Finished(applied) = applied else {
                    panic!("Host execution rejected")
                };
                assert!(applied.success && applied.verified);
                assert_eq!(worker, member(&applied.observed, "worker"));
                assert_ne!(web, member(&applied.observed, "web"));
                fs::write("/mnt/stack-roots/apps/photos/data/marker", "new").unwrap();
                let prior = Read::Frozen {
                    snapshot: source,
                    link: link.clone(),
                };
                let Reply::Capture(snapshot) = read
                    .read(&daemon, prior, CancellationToken::new())
                    .await
                    .unwrap()
                else {
                    panic!()
                };
                let restored = read
                    .launch(
                        plan(snapshot, Some(Uuid::now_v7())),
                        CancellationToken::new(),
                    )
                    .await
                    .unwrap();
                let HostCompletion::Finished(restored) = restored else {
                    panic!("Host execution rejected")
                };
                assert!(restored.success && restored.verified);
                assert_eq!(worker, member(&restored.observed, "worker"));
                assert_ne!(
                    member(&applied.observed, "web"),
                    member(&restored.observed, "web")
                );
                assert_eq!(fs::read_to_string(path).unwrap(), changed);
                assert_eq!(
                    fs::read_to_string("/mnt/stack-roots/apps/photos/data/marker").unwrap(),
                    "new"
                );
                return;
            }
            let plan = plan(source, None);
            let result = read.launch(plan, CancellationToken::new()).await.unwrap();
            let HostCompletion::Finished(result) = result else {
                panic!("Host execution rejected")
            };
            assert!(result.success);
            assert!(result.verified);
            assert_eq!(result.observed.instances.len(), 2);
            return;
        }
        let project = source.project.unwrap();
        let model = source.model.unwrap();
        assert_eq!(model.version, "5.6.1");
        assert_eq!(project.instances.len(), 2);
        for (id, m) in project.instances {
            assert_eq!(id.len(), 64);
            assert_eq!(m.replica, 1);
            assert!(!m.one_off);
            assert_eq!(model.services[&m.service].config_hash, m.config_hash);
            match m.service.as_str() {
                "worker" => assert_eq!(m.state, "exited"),
                "web" => assert_eq!(m.state, "running"),
                _ => panic!(),
            }
        }
        return;
    }
    let Reply::Capture(source) = read
        .read(&daemon, Read::Link { selection }, cancel.clone())
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(source.model.as_ref().unwrap().version, "5.6.1");
    assert!(
        source.inputs[0]
            .contents
            .as_ref()
            .unwrap()
            .contains("guest-only")
    );
    assert!(!Path::new("/srv/compose/photos/compose.yaml").exists());
    use citadel_stacks::host::{EditRequest, LinkIdentity, SavePermit, SaveStatus};
    use uuid::Uuid;
    let generation = Uuid::now_v7();
    let link = LinkIdentity {
        private_inputs: Default::default(),
        generation,
        mapping: source.mapping,
        tree: source.tree,
        sequence: 1,
    };
    let request = |candidate: Option<String>| EditRequest {
        selection: source.selection.clone(),
        index: 0,
        link: link.clone(),
        candidate,
    };
    let Reply::Edit(open) = read
        .read(&daemon, Read::Edit(request(None)), cancel.clone())
        .await
        .unwrap()
    else {
        panic!()
    };
    let candidate =
        "services:\r\n  web:\r\n    image: guest-only\r\n# changed without deployment".to_owned();
    let draft = || request(Some(candidate.clone()));
    let proposed = read
        .read(&daemon, Read::Edit(draft()), cancel.clone())
        .await;
    if std::env::var("CITADEL_TEST_HOST_WRITE").as_deref() == Ok("1") {
        assert!(open.original.writable);
        let Reply::Edit(plan) = proposed.unwrap() else {
            panic!()
        };
        let permit = || SavePermit {
            claim: Uuid::now_v7(),
            generation,
            permit: Uuid::now_v7(),
            fence: Uuid::now_v7(),
            daemon: daemon.clone(),
            platform: Uuid::now_v7(),
            expires: chrono::Utc::now().timestamp() + 30,
        };
        let stale = read
            .read(&daemon, Read::Edit(draft()), cancel.clone())
            .await
            .unwrap();
        assert_eq!(
            read.save(permit(), draft(), plan, cancel.clone())
                .await
                .unwrap(),
            SaveStatus::Saved
        );
        let Reply::Edit(stale) = stale else { panic!() };
        assert!(
            read.save(permit(), draft(), stale, cancel.clone())
                .await
                .is_err()
        );
        let Reply::Edit(current) = read
            .read(&daemon, Read::Edit(request(None)), cancel.clone())
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            current.original.input.contents.as_deref(),
            Some(candidate.as_str())
        );
    } else {
        assert!(!open.original.writable);
        assert!(proposed.is_err());
    }
    assert!(read.read("another", Read::Roots, cancel).await.is_err());
}

// This test uses read-only admission operations. An unsafe fixture must
// never reach the launcher, even if the implementation has a regression.
async fn check_storage_vetoes(
    executor: &HostExecutor,
    plan: citadel_docker::stacks::host_sources::HostLaunch,
) {
    use citadel_platforms::security::PolicyMode;
    use citadel_stacks::{StackAction, host::ControlBatch};
    use std::{
        fs,
        os::unix::{
            fs::{PermissionsExt, symlink},
            net::UnixListener,
        },
    };
    let project = Path::new("/mnt/stack-roots/apps/photos");
    assert_eq!(
        fs::read(project.join(".guest-fixture")).unwrap(),
        b"disposable"
    );
    let source = project.join("data");
    let original = project.join("original-data");
    assert!(!original.try_exists().unwrap());
    let prior = plan.inputs.project.as_ref().unwrap();
    let snapshot = serde_json::to_vec(&plan.inputs).unwrap();
    let mut enforced = plan.admission.clone();
    enforced.policy.mode = PolicyMode::Enforced;
    let denied = executor
        .read(
            &plan.daemon,
            Read::Admit {
                snapshot: serde_json::from_slice(&snapshot).unwrap(),
                link: plan.link.clone(),
                rollback: false,
                admission: enforced,
            },
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(denied,Err(citadel_stacks::StackError::Conflict(reason)) if reason.contains("workload protections"))
    );
    let check = async |allow| {
        for mode in [PolicyMode::Disabled, PolicyMode::Evaluate] {
            for rollback in [false, true] {
                let mut admission = plan.admission.clone();
                admission.policy.mode = mode;
                let request = Read::Admit {
                    snapshot: serde_json::from_slice(&snapshot).unwrap(),
                    link: plan.link.clone(),
                    rollback,
                    admission,
                };
                let result = executor
                    .read(&plan.daemon, request, CancellationToken::new())
                    .await;
                assert_eq!(matches!(result, Ok(Reply::Admitted)), allow);
            }
            for action in [StackAction::Start, StackAction::Restart] {
                let mut admission = plan.admission.clone();
                admission.policy.mode = mode;
                let request = Read::Members(ControlBatch {
                    admission,
                    boot: prior.boot,
                    selection: plan.inputs.selection.clone(),
                    link: plan.link.clone(),
                    daemon: plan.daemon.clone(),
                    action,
                    members: prior.instances.clone(),
                    binds: plan.inputs.binds.clone(),
                });
                let result = executor
                    .read(&plan.daemon, request, CancellationToken::new())
                    .await;
                assert_eq!(
                    matches!(result, Ok(Reply::CheckedMembers(entries)) if entries.len()==prior.instances.len() && entries.iter().all(|d| d.denial.is_none())),
                    allow
                );
            }
        }
    };
    if std::env::var("CITADEL_TEST_HOST_SYSTEM").as_deref() == Ok("1") {
        check(false).await;
        return;
    }
    check(true).await;
    if std::env::var("CITADEL_TEST_HOST_BARRIERS").as_deref() == Ok("1") {
        for (stage, allowed) in [("nested", false), ("restore", true), ("disk", false)] {
            let changed = project.join(format!(".changed-{stage}"));
            assert!(!changed.exists());
            fs::write(project.join(format!(".ready-{stage}")), b"").unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(30), async {
                while !changed.exists() {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            })
            .await
            .unwrap();
            check(allowed).await;
        }
        return;
    }
    fs::rename(&source, &original).unwrap();
    check(false).await;
    assert!(!source.try_exists().unwrap());
    fs::write(&source, b"wrong kind").unwrap();
    check(false).await;
    assert_eq!(fs::read(&source).unwrap(), b"wrong kind");
    fs::remove_file(&source).unwrap();
    fs::create_dir(&source).unwrap();
    check(false).await;
    fs::remove_dir(&source).unwrap();
    for target in ["original-data", "/proc/self/root"] {
        symlink(target, &source).unwrap();
        check(false).await;
        fs::remove_file(&source).unwrap();
    }
    let socket = UnixListener::bind(&source).unwrap();
    check(false).await;
    drop(socket);
    fs::remove_file(&source).unwrap();
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &source,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR,
        0,
    )
    .unwrap();
    check(false).await;
    fs::remove_file(&source).unwrap();
    fs::rename(&original, &source).unwrap();
    let original_mode = fs::metadata(project).unwrap().permissions();
    fs::set_permissions(project, fs::Permissions::from_mode(0o777)).unwrap();
    check(false).await;
    fs::set_permissions(project, original_mode).unwrap();
    check(true).await;
    fs::hard_link(project.join("NOTICE"), project.join("another-name")).unwrap();
    check(false).await;
    fs::remove_file(project.join("another-name")).unwrap();
    // Removing the extra name changed the approved inode's ctime.
    check(false).await;
}
