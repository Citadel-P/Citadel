use super::{files::*, keys::*, postgres::*, recovery::*};
use crate::connectors::agent::client::AgentRequestSigner;
use base64::{Engine, engine::general_purpose::STANDARD};
use citadel_backups::BackupError;
use std::{collections::BTreeMap, path::Path, sync::Arc};
use uuid::Uuid;

#[test]
fn postgres_failures_do_not_echo_data_or_connection_details() {
    for tool in ["pg_dump", "pg_restore"] {
        let output = citadel_execution::ProcessOutput {
            exit_code: Some(1),
            stdout: b"private output".to_vec(),
            stderr:
                b"ERROR: COPY failed on private-db\nDETAIL: Failing row contains (private value)."
                    .to_vec(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        let error = check_postgres_output(tool, output).unwrap_err().to_string();
        assert!(error.contains(tool) && error.contains("exit code 1"));
        assert!(!error.contains("private"));
    }
}

#[tokio::test]
async fn oversized_recovery_manifest_is_rejected_before_parsing() {
    let root = std::env::temp_dir().join(format!("citadel-recovery-limit-{}", Uuid::now_v7()));
    tokio::fs::create_dir(&root).await.unwrap();
    let file = tokio::fs::File::create(root.join("manifest.json"))
        .await
        .unwrap();
    file.set_len(1024 * 1024 * 1024).await.unwrap();
    drop(file);
    tokio::fs::write(root.join("checksums.json"), b"{}")
        .await
        .unwrap();
    let error = validate_recovery_bundle(&root).await.unwrap_err();
    assert!(matches!(error, BackupError::Validation(_)));
    assert!(error.to_string().contains("size limit"));
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test]
async fn recovery_key_read_accepts_the_limit_and_rejects_an_extra_byte() {
    let path = std::env::temp_dir().join(format!("citadel-recovery-key-{}", Uuid::now_v7()));
    let file = tokio::fs::File::create(&path).await.unwrap();
    file.set_len(MAX_RECOVERY_KEY_BYTES).await.unwrap();
    let key = read_recovery_file(&path, MAX_RECOVERY_KEY_BYTES)
        .await
        .unwrap();
    assert_eq!(key.len() as u64, MAX_RECOVERY_KEY_BYTES);
    file.set_len(MAX_RECOVERY_KEY_BYTES + 1).await.unwrap();
    assert!(matches!(
        read_recovery_file(&path, MAX_RECOVERY_KEY_BYTES).await,
        Err(BackupError::Validation(_))
    ));
    drop(file);
    tokio::fs::remove_file(path).await.unwrap();
}

#[tokio::test]
async fn file_backed_keys_are_archived_and_external_keys_are_never_copied() {
    let root = std::env::temp_dir().join(format!("citadel-recovery-{}", Uuid::now_v7()));
    let data = root.join("custom-data");
    tokio::fs::create_dir_all(data.join("agent")).await.unwrap();
    let jwt = [b'j'; 32];
    let encryption = [7; 32];
    tokio::fs::write(data.join("jwtsecret"), jwt).await.unwrap();
    tokio::fs::write(
        data.join("secret-encryption-key"),
        format!("{}\n", STANDARD.encode(encryption)),
    )
    .await
    .unwrap();
    let signer =
        Arc::new(AgentRequestSigner::load_or_create(&data.join("agent/signing-key")).unwrap());
    let assets = RecoveryAssets::for_core(
        "test",
        data.clone(),
        Some(&jwt),
        Some(&encryption),
        Some(signer.clone()),
    );
    let bundle = root.join("bundle");
    let mut checksums = BTreeMap::new();
    let (files, external) = copy_recovery_assets(&assets, &bundle, &mut checksums)
        .await
        .unwrap();
    assert_eq!(files.len(), 3);
    assert!(external.is_empty());
    for file in files {
        assert_eq!(
            tokio::fs::read(bundle.join(&file)).await.unwrap(),
            tokio::fs::read(data.join(file.strip_prefix("recovery/").unwrap()))
                .await
                .unwrap()
        );
        assert_eq!(
            checksums[&file],
            sha256_file(&bundle.join(&file)).await.unwrap()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(bundle.join(&file))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }
    let external_bundle = root.join("external");
    let (files, external) = copy_recovery_assets(
        &RecoveryAssets::for_core("test", data.clone(), None, None, Some(signer)),
        &external_bundle,
        &mut BTreeMap::new(),
    )
    .await
    .unwrap();
    assert_eq!(files, ["recovery/agent/signing-key"]);
    assert_eq!(
        external,
        ["CITADEL_JWT_KEY", "CITADEL_SECRETS_ENCRYPTION_KEY"]
    );
    assert!(!external_bundle.join("recovery/jwtsecret").exists());
    tokio::fs::remove_file(data.join("secret-encryption-key"))
        .await
        .unwrap();
    assert!(
        copy_recovery_assets(&assets, &root.join("missing"), &mut BTreeMap::new())
            .await
            .is_err()
    );
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test]
async fn backup_rejects_stale_or_malformed_identity_files() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let bundle = data.join("bundle");
    let jwt = [b'j'; 32];
    let encryption = [7; 32];
    let assets = RecoveryAssets::for_core("test", data.into(), Some(&jwt), Some(&encryption), None);
    for (name, contents) in [
        ("jwtsecret", vec![b'k'; 32]),
        ("jwtsecret", vec![b'j'; 31]),
        (
            "secret-encryption-key",
            STANDARD.encode([8; 32]).into_bytes(),
        ),
        ("secret-encryption-key", b"malformed".to_vec()),
    ] {
        tokio::fs::write(data.join("jwtsecret"), jwt).await.unwrap();
        tokio::fs::write(data.join(name), contents).await.unwrap();
        assert!(matches!(
            copy_recovery_assets(&assets, &bundle, &mut BTreeMap::new()).await,
            Err(BackupError::Validation(_))
        ));
        assert!(!bundle.join("recovery").join(name).exists());
    }
}

#[tokio::test]
async fn backup_rejects_missing_malformed_or_stale_roots_and_follows_live_rotation() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let path = data.join("agent/signing-key");
    let signer = Arc::new(AgentRequestSigner::load_or_create(&path).unwrap());
    let assets = RecoveryAssets::for_core("test", data, None, None, Some(signer.clone()));
    let bundle = root.path().join("bundle");
    let mut checksums = BTreeMap::new();
    tokio::fs::remove_file(&path).await.unwrap();
    assert!(
        copy_recovery_assets(&assets, &bundle, &mut checksums)
            .await
            .is_err()
    );
    assert!(!path.exists());
    for bytes in [vec![1; 31], vec![2; 32]] {
        tokio::fs::write(&path, bytes).await.unwrap();
        assert!(matches!(
            copy_recovery_assets(&assets, &bundle, &mut checksums).await,
            Err(BackupError::Validation(_))
        ));
        assert!(!bundle.join("recovery/agent/signing-key").exists());
        assert!(checksums.is_empty());
    }
    let rotated = signer.rotate().unwrap();
    copy_recovery_assets(&assets, &bundle, &mut checksums)
        .await
        .unwrap();
    let restored =
        AgentRequestSigner::from_file(&bundle.join("recovery/agent/signing-key")).unwrap();
    assert_eq!(restored.public_key_base64(), rotated);
}

#[tokio::test]
async fn external_signer_skips_even_a_stale_default_file() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let bundle = root.path().join("bundle");
    tokio::fs::create_dir_all(data.join("agent")).await.unwrap();
    tokio::fs::write(data.join("agent/signing-key"), [7; 32])
        .await
        .unwrap();
    tokio::fs::write(data.join("jwtsecret"), [8; 32])
        .await
        .unwrap();
    let assets = RecoveryAssets::for_core("test", data, Some(&[8; 32]), None, None);
    let mut checksums = BTreeMap::new();
    let (files, external) = copy_recovery_assets(&assets, &bundle, &mut checksums)
        .await
        .unwrap();
    assert_eq!(files, ["recovery/jwtsecret"]);
    assert_eq!(
        external,
        [
            "CITADEL_SECRETS_ENCRYPTION_KEY",
            "CITADEL_CORE_AGENT_PRIVATE_KEY_PATH"
        ]
    );
    assert_eq!(checksums.len(), 1);
    assert!(!bundle.join("recovery/agent").exists());
}

#[test]
fn postgres_credentials_are_passed_in_environment_not_arguments() {
    if citadel_database::test_support::rerun_without_pg_tls() {
        return;
    }
    let (arguments, environment) = pg_dump_request(
        "postgres://citadel:secret@database:5432/citadel?sslmode=require",
        Path::new("dump"),
    )
    .unwrap();
    assert!(
        !arguments
            .iter()
            .any(|value| value.to_string_lossy().contains("secret"))
    );
    assert!(
        environment
            .iter()
            .any(|(key, value)| { key == "PGPASSWORD" && value == "secret" })
    );
    assert!(
        environment
            .iter()
            .any(|(key, value)| { key == "PGSSLMODE" && value == "require" })
    );
}

#[test]
fn restore_is_transactional_and_credentials_are_not_arguments() {
    if citadel_database::test_support::rerun_without_pg_tls() {
        return;
    }
    let (arguments, environment) = pg_restore_request(
        "postgres://citadel:secret@database:5432/citadel",
        Path::new("citadel.dump"),
    )
    .unwrap();
    assert!(arguments.contains(&"--single-transaction".into()));
    assert!(arguments.contains(&"--exit-on-error".into()));
    assert!(!arguments.iter().any(|value| value == "secret"));
    assert!(
        environment
            .iter()
            .any(|(key, value)| key == "PGPASSWORD" && value == "secret")
    );
}

#[tokio::test]
async fn recovery_bundle_rejects_parent_path() {
    let root = std::env::temp_dir().join(format!("citadel-recovery-{}", Uuid::now_v7()));
    tokio::fs::create_dir(&root).await.unwrap();
    let error = checked_bundle_file(&root, "../citadel.dump")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("unsafe path"));
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test]
async fn key_inventory_rejects_missing_conflicting_duplicate_or_unknown_sources() {
    let root = tempfile::tempdir().unwrap();
    tokio::fs::create_dir(root.path().join("recovery"))
        .await
        .unwrap();
    tokio::fs::write(root.path().join("recovery/jwtsecret"), [0; 32])
        .await
        .unwrap();
    let files = ["recovery/jwtsecret".to_owned()];
    for external in [
        vec![ENCRYPTION_KEY.1],
        vec![ENCRYPTION_KEY.1, JWT_KEY.1],
        vec![ENCRYPTION_KEY.1, AGENT_KEY.1, AGENT_KEY.1],
        vec![ENCRYPTION_KEY.1, "UNKNOWN"],
    ] {
        assert!(matches!(
            validate_key_sources(root.path(), &files, &external).await,
            Err(BackupError::Validation(_))
        ));
    }
}

#[tokio::test]
async fn restore_rejects_a_malformed_bundled_signing_root() {
    let root = tempfile::tempdir().unwrap();
    let signer = "recovery/agent/signing-key";
    tokio::fs::create_dir_all(root.path().join("recovery/agent"))
        .await
        .unwrap();
    tokio::fs::write(root.path().join(signer), [0; 31])
        .await
        .unwrap();
    let error = validate_key_sources(
        root.path(),
        &[signer.into()],
        &[JWT_KEY.1, ENCRYPTION_KEY.1],
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("32 bytes"));
}

#[tokio::test]
async fn checkpoint_rejects_malformed_signing_root_during_copy() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    tokio::fs::create_dir_all(data.join("agent")).await.unwrap();
    tokio::fs::write(data.join("agent/signing-key"), [7; 31])
        .await
        .unwrap();
    let assets = RecoveryAssets::for_checkpoint(data, true, true);
    let bundle = root.path().join("bundle");
    assert!(matches!(
        copy_recovery_assets(&assets, &bundle, &mut BTreeMap::new()).await,
        Err(BackupError::Validation(_))
    ));
    assert!(!bundle.join("recovery/agent/signing-key").exists());
}

#[tokio::test]
async fn recovery_bundle_detects_database_tampering_before_restore() {
    let root = std::env::temp_dir().join(format!("citadel-recovery-{}", Uuid::now_v7()));
    let database = root.join("database");
    tokio::fs::create_dir_all(&database).await.unwrap();
    let dump = database.join("citadel.dump");
    tokio::fs::write(&dump, b"PGDMPfixture").await.unwrap();
    let dump_hash = sha256_file(&dump).await.unwrap();
    tokio::fs::create_dir(root.join("recovery")).await.unwrap();
    let key = root.join("recovery/jwtsecret");
    tokio::fs::write(&key, [b'j'; 32]).await.unwrap();
    let manifest = RecoveryManifest {
        format_version: 2,
        field_key_id: Some("test".into()),
        product: "citadel",
        core_version: "test",
        instance_id: Uuid::now_v7(),
        created_at: chrono::Utc::now(),
        database: DatabaseManifest {
            server_version_num: 190000,
            dump_tool_version_num: 190000,
            engine: "PostgreSQL",
            path: "database/citadel.dump",
            sha256: dump_hash.clone(),
        },
        required_external_configuration: vec![
            "CITADEL_SECRETS_ENCRYPTION_KEY",
            "CITADEL_CORE_AGENT_PRIVATE_KEY_PATH",
        ],
        recovery_files: vec!["recovery/jwtsecret".into()],
    };
    write_json(&root.join("manifest.json"), &manifest)
        .await
        .unwrap();
    let checksums = BTreeMap::from([
        (
            "recovery/jwtsecret".to_owned(),
            sha256_file(&key).await.unwrap(),
        ),
        ("database/citadel.dump".to_owned(), dump_hash),
        (
            "manifest.json".to_owned(),
            sha256_file(&root.join("manifest.json")).await.unwrap(),
        ),
    ]);
    write_json(&root.join("checksums.json"), &checksums)
        .await
        .unwrap();
    assert_eq!(
        validate_recovery_bundle(&root).await.unwrap(),
        dump.canonicalize().unwrap()
    );

    let stale = root.join("recovery/agent/signing-key");
    tokio::fs::create_dir(root.join("recovery/agent"))
        .await
        .unwrap();
    tokio::fs::write(&stale, [4; 32]).await.unwrap();
    assert!(
        validate_recovery_bundle(&root)
            .await
            .unwrap_err()
            .to_string()
            .contains("CITADEL_CORE_AGENT_PRIVATE_KEY_PATH")
    );
    tokio::fs::remove_file(stale).await.unwrap();

    tokio::fs::write(&key, [b'k'; 32]).await.unwrap();
    assert!(
        validate_recovery_bundle(&root)
            .await
            .unwrap_err()
            .to_string()
            .contains("does not match")
    );
    tokio::fs::write(&key, [b'j'; 32]).await.unwrap();
    tokio::fs::write(&dump, b"PGDMPtampered").await.unwrap();
    let error = validate_recovery_bundle(&root).await.unwrap_err();
    assert!(error.to_string().contains("does not match"));
    tokio::fs::remove_dir_all(root).await.unwrap();
}
