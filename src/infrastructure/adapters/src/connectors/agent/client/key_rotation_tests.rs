use super::*;

#[test]
fn restored_root_reproduces_the_pinned_v3_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signing-key");
    fs::write(&path, [7; 32]).unwrap();
    let signer = AgentRequestSigner::load_or_create(&path).unwrap();
    let pin = base64::engine::general_purpose::STANDARD
        .decode(signer.public_key_base64())
        .unwrap();
    assert_eq!(
        base64::engine::general_purpose::STANDARD.encode(Sha256::digest(&pin)),
        "UxXsnSv6dvufcW+roPepA0b8lHpWgP5HdyznNhjEaXQ="
    );
    assert_eq!(fs::read(path).unwrap(), [7; 32]);
}

#[test]
fn rotation_persists_restricted_key_and_updates_every_signer_clone() {
    let root = std::env::temp_dir().join(format!("citadel-key-{}", uuid::Uuid::now_v7()));
    let path = root.join("signing-key");
    let signer = AgentRequestSigner::load_or_create(&path).unwrap();
    let clone = signer.clone().for_agent(uuid::Uuid::now_v7());
    let previous = signer.public_key_base64();
    let generation = signer.generation();
    let public = signer.rotate().unwrap();
    assert_ne!(public, previous);
    assert_eq!(clone.public_key_base64(), public);
    assert!(!generation.ptr_eq(&signer.generation()));
    assert_eq!(
        AgentRequestSigner::from_file(&path)
            .unwrap()
            .public_key_base64(),
        public
    );
    let request = clone.sign_with((), "/test", None, 1, [0; 16]).unwrap();
    let signature = request
        .metadata()
        .get_bin("x-signature-bin")
        .unwrap()
        .to_bytes()
        .unwrap();
    let mut payload = b"citadel-direct-v3\0".to_vec();
    payload.extend_from_slice(&clone.audience);
    payload.extend_from_slice(&1_i64.to_le_bytes());
    payload.extend_from_slice(&[0; 16]);
    payload.extend_from_slice(b"/test");
    payload.extend_from_slice(&Sha256::digest([]));
    signer
        .key
        .read()
        .unwrap()
        .verifying_key()
        .verify(&payload, &signature)
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    fs::remove_file(path).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn rotation_without_durable_storage_does_not_change_the_active_key() {
    let signer = AgentRequestSigner::from_bytes(&[11; 32]).unwrap();
    let before = signer.public_key_base64();
    let generation = signer.generation();
    assert!(signer.rotate().is_err());
    assert_eq!(before, signer.public_key_base64());
    assert!(generation.ptr_eq(&signer.generation()));
}

#[test]
fn rotation_write_failure_preserves_the_active_and_persisted_key() {
    let root = std::env::temp_dir().join(format!("citadel-key-failure-{}", uuid::Uuid::now_v7()));
    let moved = root.with_extension("moved");
    let signer = AgentRequestSigner::load_or_create(&root.join("signing-key")).unwrap();
    let clone = signer.clone();
    let before = signer.public_key_base64();
    let generation = signer.generation();
    fs::rename(&root, &moved).unwrap();
    assert!(signer.rotate().is_err());
    assert_eq!(clone.public_key_base64(), before);
    assert!(generation.ptr_eq(&signer.generation()));
    assert_eq!(
        AgentRequestSigner::from_file(&moved.join("signing-key"))
            .unwrap()
            .public_key_base64(),
        before
    );
    fs::remove_file(moved.join("signing-key")).unwrap();
    fs::remove_dir(moved).unwrap();
}

#[test]
fn concurrent_rotations_leave_disk_and_all_clones_on_the_same_key() {
    let root =
        std::env::temp_dir().join(format!("citadel-key-concurrent-{}", uuid::Uuid::now_v7()));
    let path = root.join("signing-key");
    let signer = AgentRequestSigner::load_or_create(&path).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let signer = signer.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                signer.rotate().unwrap()
            })
        })
        .collect();
    let keys: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert_ne!(keys[0], keys[1]);
    let active = signer.public_key_base64();
    assert!(keys.contains(&active));
    assert_eq!(
        AgentRequestSigner::from_file(&path)
            .unwrap()
            .public_key_base64(),
        active
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_file(path).unwrap();
    fs::remove_dir(root).unwrap();
}

#[tokio::test]
async fn recipient_identity_is_independent_of_address() {
    let first_id = uuid::Uuid::now_v7();
    let second_id = uuid::Uuid::now_v7();
    let signer = AgentRequestSigner::from_bytes(&[42; 32]).unwrap();
    let base = AgentClient::lazy(
        "http://localhost:9001",
        signer,
        Duration::from_secs(2),
        true,
    )
    .unwrap();
    let first = base.at_address("http://localhost:9001", first_id).unwrap();
    let second = base.at_address("http://localhost:9001", second_id).unwrap();
    assert_ne!(first.signer.audience, second.signer.audience);
    let moved = first
        .at_address("https://different-network.test:9000", first_id)
        .unwrap();
    assert_eq!(first.signer.audience, moved.signer.audience);
    let rebound = first
        .at_address("http://localhost:9001", second_id)
        .unwrap();
    assert_eq!(second.signer.audience, rebound.signer.audience);
    // ML-DSA can produce distinct signatures even for identical messages.
    // Verify which audience was signed instead of comparing signature bytes.
    let key = first.signer.key.read().unwrap().verifying_key();
    let payload = |audience: &[u8; 32]| {
        citadel_agent_auth::direct_request(
            audience,
            &1_i64.to_le_bytes(),
            &[0; 16],
            "/test",
            Sha256::digest([]).as_ref(),
        )
    };
    for (recipient, other) in [(&first, &second), (&second, &first)] {
        let request = recipient
            .signer
            .sign_with((), "/test", None, 1, [0; 16])
            .unwrap();
        let signature = request
            .metadata()
            .get_bin("x-signature-bin")
            .unwrap()
            .to_bytes()
            .unwrap();
        key.verify(&payload(&recipient.signer.audience), &signature)
            .unwrap();
        assert!(
            key.verify(&payload(&other.signer.audience), &signature)
                .is_err()
        );
    }
}
