use super::*;
use std::fs::{self, OpenOptions, Permissions};
use std::os::unix::fs::PermissionsExt;
use uuid::Uuid;

const FIRST: &str = "# first\r\nservices: {web: {image: test}}\r\n";
const NEXT: &str = "# changed\r\nservices: {}";
const OTHER: &str = "# concurrent rename\nservices: {}\n";

fn fixture() -> (tempfile::TempDir, Root, EditRequest) {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), Permissions::from_mode(0o700)).unwrap();
    let mut root = Root::new(
        "source".into(),
        File::open(dir.path()).unwrap(),
        dir.path().to_owned(),
    )
    .unwrap();
    root.writable = true;
    for name in [RECOVERY, "photos"] {
        fs::create_dir(dir.path().join(name)).unwrap();
        fs::set_permissions(dir.path().join(name), Permissions::from_mode(0o700)).unwrap();
    }
    let path = dir.path().join("photos/compose.yml");
    fs::write(&path, FIRST).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o640)).unwrap();
    let selection:HostSpec=serde_json::from_value(serde_json::json!({"rootId":"source","projectDirectory":"photos","projectName":"photos","composePaths":["compose.yml"],"envMode":"None"})).unwrap();
    let captured = root
        .capture(&selection, None, &CancellationToken::new())
        .unwrap();
    let link = LinkIdentity {
        private_inputs: Default::default(),
        generation: Uuid::now_v7(),
        sequence: 0,
        mapping: captured.mapping.clone(),
        tree: captured.tree.clone(),
    };
    (
        dir,
        root,
        EditRequest {
            selection,
            link,
            index: 0,
            candidate: None,
        },
    )
}

#[test]
fn journal_recovers_every_persisted_boundary_and_refuses_duplicate_writes() {
    let (_temp, root, file) = fixture();
    let cancel = CancellationToken::new();
    let read = |claim| {
        let request = RecoveryRequest {
            claim,
            selection: file.selection.clone(),
            link: file.link.clone(),
            document: RecoveryDocument::Selected(0),
        };
        root.recovery_observation(&request, &cancel).unwrap()
    };
    let claim = Uuid::now_v7();
    let slot = claim.simple().to_string();
    let before = read(claim);
    assert!(before.current.as_ref().unwrap().writable && before.displaced.is_none());
    let journal = root.recovery().unwrap();
    let dir = directory(&root.dir, "photos").unwrap();
    let old = pinned(&dir, "compose.yml").unwrap();
    let meta = ordinary(&old).unwrap();
    let incomplete = Uuid::now_v7();
    rustix::fs::mkdirat(&journal, incomplete.simple().to_string(), Mode::RWXU).unwrap();
    journal.sync_all().unwrap();
    let opened = read(incomplete);
    assert!(opened.displaced.unwrap().contents.is_none());
    assert_eq!(
        opened.current.unwrap().input.contents.as_deref(),
        Some(FIRST)
    );
    let (stage, candidate) = prepare(&journal, &slot, &meta, NEXT).unwrap();
    let ready = read(claim);
    assert_eq!(
        ready.current.unwrap().input.contents.as_deref(),
        Some(FIRST)
    );
    assert_eq!(ready.displaced.unwrap().contents.as_deref(), Some(NEXT));
    let swap = Exchange {
        dir: &dir,
        name: "compose.yml",
        stage: &stage,
        old: &old,
        candidate: &candidate,
    };
    swap.install().unwrap();
    let installed = read(claim);
    assert_eq!(
        installed.current.unwrap().input.contents.as_deref(),
        Some(NEXT)
    );
    assert_eq!(
        installed.displaced.unwrap().contents.as_deref(),
        Some(FIRST)
    );
    swap.verify(&before.current.as_ref().unwrap().input, NEXT, meta.mode())
        .unwrap();
    let receipt = DisplacedReceipt {
        claim,
        generation: file.link.generation,
        root: "source".into(),
        original: DisplacedReceipt::fingerprint(&before.current.as_ref().unwrap().input).unwrap(),
    };
    assert!(root.unchanged_receipt(&receipt).unwrap());
    assert!(prepare(&journal, &slot, &meta, OTHER).is_err());
    assert_eq!(
        read(claim).current.unwrap().input.contents.as_deref(),
        Some(NEXT)
    );
    rustix::fs::fchmod(&candidate, Mode::from_bits_truncate(0o600)).unwrap();
    assert!(
        swap.verify(&before.current.as_ref().unwrap().input, NEXT, meta.mode())
            .is_err()
    );
}

#[test]
fn recovery_wire_pins_the_document_scope_and_refuses_edit_payloads() {
    use super::super::{Read, Reply};
    let (_temp, root, file) = fixture();
    let platform = Uuid::now_v7();
    let claim = Uuid::now_v7();
    for document in [RecoveryDocument::Selected(0), RecoveryDocument::Retired] {
        let request = Read::Recover(RecoveryRequest {
            claim,
            selection: file.selection.clone(),
            link: file.link.clone(),
            document,
        });
        for session in ["", "edge-1"] {
            let wire = request
                .to_request(platform, "engine", session, &[])
                .unwrap();
            let mut invalid = wire.clone();
            invalid.selection =
                serde_json::to_vec(&serde_json::json!({"Recover":{"claim":claim,"file":file}}))
                    .unwrap();
            assert!(Read::from_request(&invalid, platform, session).is_err());
            let (Read::Recover(decoded), _) = Read::from_request(&wire, platform, session).unwrap()
            else {
                panic!()
            };
            assert!(decoded.document == document);
            let result = root
                .recovery_observation(&decoded, &CancellationToken::new())
                .unwrap();
            let response = Reply::Recovery(result).into_response(wire.clone()).unwrap();
            let Reply::Recovery(observed) =
                Reply::from_response(response, wire.action, &wire.request_id, session).unwrap()
            else {
                panic!()
            };
            assert_eq!(observed.claim, claim);
            assert_eq!(
                observed.current.is_some(),
                document != RecoveryDocument::Retired
            );
        }
    }
}

#[test]
fn recovery_observes_absence_without_reopening_a_retired_selector() {
    let (temp, root, file) = fixture();
    let cancel = CancellationToken::new();
    let mut request = RecoveryRequest {
        claim: Uuid::now_v7(),
        selection: file.selection.clone(),
        link: file.link.clone(),
        document: RecoveryDocument::Selected(0),
    };
    let path = temp.path().join("photos/compose.yml");
    fs::remove_file(&path).unwrap();
    let observation = root.recovery_observation(&request, &cancel).unwrap();
    let absent = observation.current.unwrap();
    assert!(absent.input.contents.is_none() && !absent.writable);
    assert!(root.edit(&file, &cancel).is_err());
    assert!(!path.exists());

    std::os::unix::fs::symlink("untrusted", &path).unwrap();
    assert!(root.recovery_observation(&request, &cancel).is_err());
    request.document = RecoveryDocument::Retired;
    request.selection.compose_paths[0] = "next.yml".into();
    std::os::unix::fs::symlink("untrusted", path.with_file_name("next.yml")).unwrap();
    let result = root.recovery_observation(&request, &cancel).unwrap();
    assert!(result.current.is_none());
    request.link.tree = "different".into();
    assert!(root.recovery_observation(&request, &cancel).is_err());
}

#[test]
fn rename_between_last_check_and_exchange_keeps_competing_bytes() {
    let (temp, root, file) = fixture();
    let dir = directory(&root.dir, "photos").unwrap();
    let original = root
        .edit(&file, &CancellationToken::new())
        .unwrap()
        .original;
    let old = pinned(&dir, "compose.yml").unwrap();
    let meta = ordinary(&old).unwrap();
    let journal = root.recovery().unwrap();
    let (stage, candidate) = prepare(&journal, "slot", &meta, NEXT).unwrap();
    let swap = Exchange {
        dir: &dir,
        name: "compose.yml",
        stage: &stage,
        old: &old,
        candidate: &candidate,
    };
    let project = temp.path().join("photos");
    fs::write(project.join("other"), OTHER).unwrap();
    fs::rename(project.join("other"), project.join("compose.yml")).unwrap();
    swap.install().unwrap();
    assert!(swap.verify(&original.input, NEXT, meta.mode()).is_err());
    assert_eq!(
        fs::read_to_string(project.join("compose.yml")).unwrap(),
        NEXT
    );
    assert_eq!(
        fs::read_to_string(temp.path().join(RECOVERY).join("slot/exchange")).unwrap(),
        OTHER
    );
}

#[test]
fn full_storage_and_failed_exchange_never_use_a_truncating_fallback() {
    let (temp, root, _) = fixture();
    let dir = directory(&root.dir, "photos").unwrap();
    let old = pinned(&dir, "compose.yml").unwrap();
    let meta = ordinary(&old).unwrap();
    let journal = root.recovery().unwrap();
    let mut full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    assert!(write_contents(&mut full, NEXT).is_err());
    let (stage, candidate) = prepare(&journal, "slot", &meta, NEXT).unwrap();
    let invalid = Exchange {
        dir: &dir,
        name: ".",
        stage: &stage,
        old: &old,
        candidate: &candidate,
    };
    assert!(invalid.install().is_err());
    assert_eq!(
        fs::read_to_string(temp.path().join(RECOVERY).join("slot/exchange")).unwrap(),
        NEXT
    );
    for i in 1..128 {
        fs::create_dir(temp.path().join(RECOVERY).join(format!("slot{i}"))).unwrap();
    }
    assert!(root.recovery().is_err());
    assert!(prepare(&journal, "next", &meta, OTHER).is_err());
    assert_eq!(
        fs::read_to_string(temp.path().join("photos/compose.yml")).unwrap(),
        FIRST
    );
}
