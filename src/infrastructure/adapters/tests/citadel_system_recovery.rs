use std::{path::PathBuf, sync::Arc, time::Duration};

use citadel_adapters::connectors::agent::client::AgentRequestSigner;

use citadel_adapters::external::backups::system_recovery::CitadelSystemRestoreOptions;
use citadel_adapters::external::backups::system_recovery::restore_citadel_system;
use citadel_adapters::external::backups::system_recovery::{
    PgDumpSystemBackupBuilder, RecoveryAssets,
};
use citadel_adapters::persistence::postgres::connection::connect_pool;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_backups::CitadelSystemBackupBuilder;
use citadel_database::MigrationRunner;
use citadel_identity::SYSTEM_ACTOR_ID;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires dedicated CITADEL_RECOVERY_SOURCE_DATABASE_URL and CITADEL_RECOVERY_TARGET_DATABASE_URL databases plus pg_dump and pg_restore"]
async fn system_bundle_restores_state_into_a_clean_database() {
    // ControlPlaneRecoveryTests.Candidate_ShouldRestoreControlPlaneAndOperateInCleanEnvironment:
    // database/instance/encrypted-state assertions. Packaged process + HTTP work
    // remain a separate acceptance boundary, not implied by this adapter test.
    let source_url = std::env::var("CITADEL_RECOVERY_SOURCE_DATABASE_URL").unwrap();
    let target_url = std::env::var("CITADEL_RECOVERY_TARGET_DATABASE_URL").unwrap();
    assert_ne!(
        database_identity(&source_url),
        database_identity(&target_url),
        "recovery source and target must be different databases"
    );
    MigrationRunner::migrate(&source_url).await.unwrap();

    let source = connect_pool(&source_url, 2, Duration::from_secs(30))
        .await
        .unwrap();
    let marker_id = Uuid::now_v7();
    let marker_name = format!("execution-recovery-{}", marker_id.simple());
    sqlx::query(
        "INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,lower($2),'#334455',$3)",
    )
    .bind(marker_id)
    .bind(&marker_name)
    .bind(SYSTEM_ACTOR_ID)
    .execute(&source)
    .await
    .unwrap();

    let secret_id = Uuid::now_v7();
    let protector = AesGcmSecretProtector::new(&[7; 32]).unwrap();
    citadel_adapters::persistence::postgres::identity::mfa::store::PostgresMfaStore::new(
        source.clone(),
    )
    .recovery_codes(&protector)
    .await
    .unwrap();
    let protected = protector.protect(b"recovery-secret-value").unwrap();
    sqlx::query("INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,'RECOVERY_SECRET','InternalEncrypted')")
        .bind(secret_id).execute(&source).await.unwrap();
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2)")
        .bind(secret_id)
        .bind(&protected)
        .execute(&source)
        .await
        .unwrap();

    let staging = std::env::temp_dir().join(format!(
        "citadel-execution-recovery-{}",
        Uuid::now_v7().simple()
    ));
    let cancellation = CancellationToken::new();
    let dump = std::env::var_os("CITADEL_PG_DUMP").unwrap_or_else(|| "pg_dump".into());
    let restore = std::env::var_os("CITADEL_PG_RESTORE").unwrap_or_else(|| "pg_restore".into());
    // An invalid selected client must fail before the first backup creates identity.
    for (dumper, inspector) in [(&restore, &restore), (&dump, &dump)] {
        let builder = PgDumpSystemBackupBuilder::new(
            source.clone(),
            source_url.clone(),
            dumper,
            inspector,
            staging.clone(),
            4096,
            "0.1.1".into(),
        );
        let error = builder
            .build(Uuid::now_v7(), &cancellation)
            .await
            .unwrap_err();
        assert!(matches!(error, citadel_backups::BackupError::Validation(_)));
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM citadelinstanceidentity")
            .fetch_one(&source)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
    let builder = PgDumpSystemBackupBuilder::new(
        source.clone(),
        source_url.clone(),
        dump,
        restore,
        staging.clone(),
        256 * 1024,
        "0.1.1".into(),
    );
    // A divergent backup mount must not leave the dump or staged keys behind.
    let data = tempfile::tempdir().unwrap();
    let signer =
        AgentRequestSigner::load_or_create(&data.path().join("agent/signing-key")).unwrap();
    tokio::fs::write(data.path().join("agent/signing-key"), [7; 32])
        .await
        .unwrap();
    let attempt = Uuid::now_v7();
    let failed = builder
        .clone()
        .with_recovery_assets(RecoveryAssets::for_core(
            protector.key_id(),
            data.path().to_owned(),
            None,
            None,
            Some(Arc::new(signer)),
        ))
        .build(attempt, &cancellation)
        .await
        .unwrap_err();
    assert!(
        matches!(failed, citadel_backups::BackupError::Validation(message) if message.contains("signing root"))
    );
    assert!(!staging.join(attempt.simple().to_string()).exists());

    use base64::{Engine, engine::general_purpose::STANDARD};
    tokio::fs::write(
        data.path().join("secret-encryption-key"),
        STANDARD.encode([7; 32]),
    )
    .await
    .unwrap();
    let file_bundle = builder
        .clone()
        .with_recovery_assets(RecoveryAssets::for_core(
            protector.key_id(),
            data.path().into(),
            None,
            Some(&[7; 32]),
            None,
        ))
        .build(Uuid::now_v7(), &cancellation)
        .await
        .unwrap();
    let builder = builder.with_recovery_assets(RecoveryAssets::for_core(
        protector.key_id(),
        staging.join("absent-data-root"),
        None,
        None,
        None,
    ));
    // A normal recovery bundle has no update checkpoint to finalize. It
    // must independently revoke authority without erasing the baseline.
    let link = Uuid::now_v7();
    let baseline = protector.protect(br#"{"project":"restore"}"#).unwrap();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',0,0,0,$2,0,'{}','Offline',0)")
        .bind(link).bind(link.to_string()).execute(&source).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'Host recovery',$2,'Host','{}','{}')")
        .bind(link).bind(SYSTEM_ACTOR_ID).execute(&source).await.unwrap();
    sqlx::query("INSERT INTO hoststacklinks(stackid,generation,platformid,daemonid,project,treeidentity,mappingrevision,sealedbaseline,importmapping,desiredselection,sealedgraph)
        VALUES($1,uuidv7(),$1,'daemon','restore','project','mapping',$2,'mapping','{}',$2)")
        .bind(link).bind(&baseline).execute(&source).await.unwrap();
    sqlx::query(
        "INSERT INTO hoststackdecisions(generation,kind,revision,administratorid,sealedscope)
        SELECT generation,'Deployment',1,$2,$3 FROM hoststacklinks WHERE stackid=$1",
    )
    .bind(link)
    .bind(SYSTEM_ACTOR_ID)
    .bind(&baseline)
    .execute(&source)
    .await
    .unwrap();
    sqlx::query("INSERT INTO hoststackprojectpaths(id,platformid,daemonid,actorid,credentialid,sessionid,expiresat,directory)
        VALUES(uuidv7(),$1,'demo',$1,uuidv7(),uuidv7(),now()+interval '5 minutes','{}'::jsonb)")
        .bind(link).execute(&source).await.unwrap();
    sqlx::query("INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,purpose,expiresat,sealedevidence)
        VALUES($1,$2,uuidv7(),$1,'Link',now()+interval '1 minute',$3)")
        .bind(link).bind(SYSTEM_ACTOR_ID).bind(&baseline).execute(&source).await.unwrap();
    let bundle = builder.build(Uuid::now_v7(), &cancellation).await.unwrap();
    // Return the source to the original seed-only scenario for the later bundles.
    sqlx::query("DELETE FROM hoststackreviews WHERE platformid=$1")
        .bind(link)
        .execute(&source)
        .await
        .unwrap();
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(link)
        .execute(&source)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(link)
        .execute(&source)
        .await
        .unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&tokio::fs::read(bundle.join("manifest.json")).await.unwrap())
            .unwrap();
    assert_eq!(manifest["formatVersion"], 2);
    assert_eq!(manifest["fieldKeyId"], protector.key_id());
    assert_eq!(
        manifest["requiredExternalConfiguration"],
        serde_json::json!([
            "CITADEL_JWT_KEY",
            "CITADEL_SECRETS_ENCRYPTION_KEY",
            "CITADEL_CORE_AGENT_PRIVATE_KEY_PATH"
        ])
    );
    assert_eq!(manifest["recoveryFiles"], serde_json::json!([]));
    assert!(!bundle.join("recovery").exists());
    for key in ["serverVersionNum", "dumpToolVersionNum"] {
        assert_eq!(manifest["database"][key].as_u64().unwrap() / 10000, 19);
    }
    assert_eq!(manifest["coreVersion"], "0.1.1");
    let instance = Uuid::parse_str(manifest["instanceId"].as_str().unwrap()).unwrap();
    assert!(
        !tokio::fs::read_to_string(bundle.join("manifest.json"))
            .await
            .unwrap()
            .contains("recovery-secret-value")
    );
    // A seed-only installation must still prove that its external key works.
    sqlx::query("DELETE FROM internalsecretvalues WHERE secretid=$1")
        .bind(secret_id)
        .execute(&source)
        .await
        .unwrap();
    let seed_only = builder.build(Uuid::now_v7(), &cancellation).await.unwrap();
    let stack = Uuid::now_v7();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'Retained',$2,'WebEditor','{}','{}')")
        .bind(stack).bind(SYSTEM_ACTOR_ID).execute(&source).await.unwrap();
    sqlx::query("INSERT INTO stackfilerevisions(stackid,id,kind,encryptedcontent,createdbyactorid) VALUES($1,$2,'Environment','damaged',$3)")
        .bind(stack).bind(Uuid::now_v7()).bind(SYSTEM_ACTOR_ID).execute(&source).await.unwrap();
    let damaged = builder.build(Uuid::now_v7(), &cancellation).await.unwrap();
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(stack)
        .execute(&source)
        .await
        .unwrap();
    source.close().await;

    // ControlPlaneRecoveryTests.Restore_ShouldRejectDatabaseArchiveWithoutSecretEncryptionKey:
    // This fixture supplies key material through external configuration.
    // Reject before pg_restore can alter the target, even with a valid bundle.
    let sentinel = connect_pool(&target_url, 1, Duration::from_secs(30))
        .await
        .unwrap();
    // These objects belong to this disposable test. The real recovery destination
    // must start empty, as specified by the operator recovery procedure.
    sqlx::raw_sql(
        "CREATE TABLE recovery_untouched(marker text);
         INSERT INTO recovery_untouched VALUES('untouched');
         CREATE TABLE statisticssamples (created integer PRIMARY KEY) PARTITION BY RANGE (created);
         CREATE TABLE statisticssamples_default PARTITION OF statisticssamples DEFAULT;
         INSERT INTO statisticssamples VALUES(42);
         CREATE VIEW recovery_partition_marker AS SELECT created FROM statisticssamples",
    )
    .execute(&sentinel)
    .await
    .unwrap();
    for candidate in [file_bundle, bundle.clone()] {
        let wrong_key = restore_citadel_system(
            &CitadelSystemRestoreOptions {
                bundle: candidate,
                database_url: target_url.clone(),
                pg_restore: "pg_restore".into(),
                maximum_output: 256 * 1024,
                secret_encryption_key: Some(zeroize::Zeroizing::new(vec![8; 32])),
            },
            &cancellation,
        )
        .await
        .unwrap_err();
        assert!(
            wrong_key
                .to_string()
                .contains("does not match the recovery bundle")
        );
    }
    for key in [None, Some(zeroize::Zeroizing::new(vec![7; 31]))] {
        let error = restore_citadel_system(
            &CitadelSystemRestoreOptions {
                bundle: bundle.clone(),
                database_url: target_url.clone(),
                pg_restore: "pg_restore".into(),
                maximum_output: 256 * 1024,
                secret_encryption_key: key,
            },
            &cancellation,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("CITADEL_SECRETS_ENCRYPTION_KEY"));
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT marker FROM recovery_untouched")
                .fetch_one(&sentinel)
                .await
                .unwrap(),
            "untouched"
        );
    }
    // Re-bind the inventory checksum so each rejection exercises provenance itself.
    use sha2::{Digest, Sha256};
    let manifest_path = bundle.join("manifest.json");
    let inventory_path = bundle.join("checksums.json");
    let original_manifest = tokio::fs::read(&manifest_path).await.unwrap();
    let original_inventory = tokio::fs::read(&inventory_path).await.unwrap();
    for (field, value) in [
        ("formatVersion", Some(1)),
        ("serverVersionNum", None),
        ("dumpToolVersionNum", Some(180006)),
        (
            "serverVersionNum",
            Some(manifest["database"]["serverVersionNum"].as_u64().unwrap() + 1),
        ),
        (
            "dumpToolVersionNum",
            Some(manifest["database"]["dumpToolVersionNum"].as_u64().unwrap() + 1),
        ),
    ] {
        let mut invalid = manifest.clone();
        if field == "formatVersion" {
            invalid[field] = value.unwrap().into();
        } else if let Some(value) = value {
            invalid["database"][field] = value.into();
        } else {
            invalid["database"].as_object_mut().unwrap().remove(field);
        }
        let bytes = serde_json::to_vec(&invalid).unwrap();
        let mut inventory: serde_json::Value = serde_json::from_slice(&original_inventory).unwrap();
        use std::fmt::Write;
        let mut checksum = String::with_capacity(64);
        for byte in Sha256::digest(&bytes) {
            write!(checksum, "{byte:02x}").unwrap();
        }
        inventory["manifest.json"] = checksum.into();
        tokio::fs::write(&manifest_path, bytes).await.unwrap();
        tokio::fs::write(&inventory_path, serde_json::to_vec(&inventory).unwrap())
            .await
            .unwrap();
        let result = restore_citadel_system(
            &CitadelSystemRestoreOptions {
                bundle: bundle.clone(),
                database_url: target_url.clone(),
                pg_restore: std::env::var_os("CITADEL_PG_RESTORE")
                    .unwrap_or_else(|| "pg_restore".into()),
                maximum_output: 4096,
                secret_encryption_key: Some(zeroize::Zeroizing::new(vec![7; 32])),
            },
            &cancellation,
        )
        .await;
        assert!(
            matches!(result, Err(citadel_backups::BackupError::Validation(_))),
            "{field}"
        );
        let imported: bool = sqlx::query_scalar("SELECT to_regclass('public.tags') IS NOT NULL")
            .fetch_one(&sentinel)
            .await
            .unwrap();
        assert!(!imported);
    }
    tokio::fs::write(&manifest_path, original_manifest)
        .await
        .unwrap();
    tokio::fs::write(&inventory_path, original_inventory)
        .await
        .unwrap();
    let options = CitadelSystemRestoreOptions {
        bundle: bundle.clone(),
        database_url: target_url.clone(),
        pg_restore: std::env::var_os("CITADEL_PG_RESTORE").unwrap_or_else(|| "pg_restore".into()),
        maximum_output: 256 * 1024,
        secret_encryption_key: Some(zeroize::Zeroizing::new(vec![7; 32])),
    };
    // The inherited constraint (PG19.0) or the external dependent view prevents
    // replacement. Both belong to this target and must survive the failed restore.
    let error = restore_citadel_system(&options, &cancellation)
        .await
        .unwrap_err();
    assert!(matches!(error, citadel_backups::BackupError::External(_)));
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT created FROM recovery_partition_marker")
            .fetch_one(&sentinel)
            .await
            .unwrap(),
        42
    );
    sqlx::raw_sql("DROP VIEW recovery_partition_marker; DROP TABLE statisticssamples; DROP TABLE recovery_untouched")
        .execute(&sentinel)
        .await
        .unwrap();
    // Each import needs a clean target, including the case that commits a
    // damaged revision and then fails verification.
    for (bundle, corrupt) in [(seed_only, false), (damaged, true)] {
        let name = format!("citadel_recovery_test_{}", Uuid::now_v7().simple());
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .execute(&sentinel)
            .await
            .unwrap();
        let mut url = url::Url::parse(&target_url).unwrap();
        url.set_path(&name);
        let result = restore_citadel_system(
            &CitadelSystemRestoreOptions {
                bundle,
                database_url: url.to_string(),
                ..options.clone()
            },
            &cancellation,
        )
        .await;
        if corrupt {
            let failed = result.unwrap_err();
            assert!(failed.to_string().contains("import committed"), "{failed}");
            let imported = connect_pool(url.as_str(), 1, Duration::from_secs(30))
                .await
                .unwrap();
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM stackfilerevisions WHERE stackid=$1"
                )
                .bind(stack)
                .fetch_one(&imported)
                .await
                .unwrap(),
                1
            );
            imported.close().await;
        } else {
            result.unwrap();
        }
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP DATABASE {name}")))
            .execute(&sentinel)
            .await
            .unwrap();
    }
    restore_citadel_system(&options, &cancellation)
        .await
        .unwrap();
    sentinel.close().await;
    let restored = connect_pool(&target_url, 1, Duration::from_secs(30))
        .await
        .unwrap();
    let restored_name: String = sqlx::query_scalar("SELECT name FROM tags WHERE id=$1")
        .bind(marker_id)
        .fetch_one(&restored)
        .await
        .unwrap();
    assert_eq!(restored_name, marker_name);
    let restored_link: (bool, bool, bool, bool, String) = sqlx::query_as(
        "SELECT l.requiresreview,l.continuitylost,d.revokedat IS NOT NULL,
            NOT EXISTS (SELECT FROM hoststackreviews WHERE platformid=$1)
            AND NOT EXISTS (SELECT FROM hoststackprojectpaths WHERE platformid=$1 AND stackid IS NULL), l.sealedbaseline
         FROM hoststacklinks l JOIN hoststackdecisions d USING(generation)
         WHERE l.stackid=$1 AND d.kind='Deployment'",
    )
    .bind(link)
    .fetch_one(&restored)
    .await
    .unwrap();
    assert_eq!(restored_link, (true, true, true, true, baseline));
    let restored_instance: Option<Uuid> =
        sqlx::query_scalar("SELECT instanceid FROM citadelinstanceidentity WHERE id=1")
            .fetch_optional(&restored)
            .await
            .unwrap();
    assert_eq!(
        restored_instance,
        Some(instance),
        "the manifest identity must be included in the dump, including the first backup"
    );
    let encrypted: String =
        sqlx::query_scalar("SELECT encryptedvalue FROM internalsecretvalues WHERE secretid=$1")
            .bind(secret_id)
            .fetch_one(&restored)
            .await
            .unwrap();
    assert_eq!(encrypted, protected);
    // Construct a fresh protector, as after a restart with the retained external key.
    let restored_protector = AesGcmSecretProtector::new(&[7; 32]).unwrap();
    assert_eq!(
        restored_protector.unprotect(&encrypted).unwrap().as_slice(),
        b"recovery-secret-value"
    );
    assert!(
        AesGcmSecretProtector::new(&[8; 32])
            .unwrap()
            .unprotect(&encrypted)
            .is_err()
    );
    restored.close().await;

    cleanup_marker(&source_url, marker_id).await;
    cleanup_marker(&target_url, marker_id).await;
    for url in [&source_url, &target_url] {
        let pool = connect_pool(url, 1, Duration::from_secs(30)).await.unwrap();
        sqlx::query("DELETE FROM secretdefinitions WHERE id=$1")
            .bind(secret_id)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }
    remove_directory(bundle).await;
    remove_directory(staging).await;
}

fn database_identity(database_url: &str) -> (String, u16, String) {
    let url = url::Url::parse(database_url).unwrap();
    (
        url.host_str().unwrap_or_default().to_ascii_lowercase(),
        url.port().unwrap_or(5432),
        url.path().trim_matches('/').to_owned(),
    )
}

async fn cleanup_marker(database_url: &str, marker_id: Uuid) {
    let pool = connect_pool(database_url, 1, Duration::from_secs(30))
        .await
        .unwrap();
    sqlx::query("DELETE FROM tags WHERE id=$1")
        .bind(marker_id)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

async fn remove_directory(path: PathBuf) {
    if tokio::fs::try_exists(&path).await.unwrap_or(false) {
        tokio::fs::remove_dir_all(path).await.unwrap();
    }
}
