use super::*;
use sqlx::postgres::PgPoolOptions;
use std::{collections::BTreeSet, path::Path};

// Real Restic against a unique Core repository. No production Docker or storage.
#[tokio::test]
#[ignore = "requires disposable CITADEL_LOCAL_BACKUP_DATABASE_URL and CITADEL_RESTIC_PATH"]
async fn repository_prune_preserves_all_snapshots_and_policy_retention_stays_scoped() {
    let database = std::env::var("CITADEL_LOCAL_BACKUP_DATABASE_URL").unwrap();
    let restic = std::env::var_os("CITADEL_RESTIC_PATH").unwrap();
    MigrationRunner::migrate(&database).await.unwrap();
    let pool = PgPoolOptions::new().connect(&database).await.unwrap();
    let root = std::env::temp_dir().join(format!("citadel-prune-{}", Uuid::now_v7()));
    std::fs::create_dir_all(root.join("source")).unwrap();
    std::fs::write(root.join("source/payload"), b"disposable fixture").unwrap();
    let result = AssertUnwindSafe(async {
        let actor = ActorId::new(SYSTEM_ACTOR_ID);
        let secret = Uuid::now_v7();
        sqlx::query("INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')")
            .bind(secret).bind(format!("prune-{secret}")).execute(&pool).await.unwrap();
        // This fixture explicitly supplies shared credentials for its backup repositories.
        sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Global','00000000-0000-0000-0000-000000000000') ON CONFLICT DO NOTHING").bind(secret).execute(&pool).await.unwrap();
        let store = PostgresBackupPersistence::new(pool.clone());
        let repository = store.create_repository(actor, &BackupRepositoryConfiguration {
            name: format!("prune-{}", Uuid::now_v7()), password_secret_id: secret,
            spec: serde_json::from_value(json!({"$type":"FileSystem","location":"Core","path":root.join("repository")})).unwrap(),
        }).await.unwrap();
        let executor = DockerResticBackupExecutor::new(
citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
"must-not-run-docker", IMAGE, Arc::new(Password), 1024 * 1024, pool.clone()).with_restic(restic.clone());
        let cancel = CancellationToken::new();
        repository_operation(&store, &executor, &repository, "Initialize", "Core", None, &cancel).await.unwrap();
        sqlx::query("UPDATE backuprepositories SET status='Ready' WHERE id=$1").bind(repository.id).execute(&pool).await.unwrap();
        let mut input: BackupPolicyConfiguration = serde_json::from_value(json!({
            "name":format!("retention-{}",Uuid::now_v7()), "enabled":true,
            "source":{"$type":"CitadelSystem"}, "backupRepositoryId":repository.id,
            "keepLastSuccessful":17, "timeoutSeconds":120, "alertOnFailure":false,
        })).unwrap();
        input.validate(actor).unwrap();
        let policy = store.create_policy(actor, &input).await.unwrap();
        let tag = format!("citadel-policy-{}", policy.id);
        let other_tag = format!("citadel-policy-{}", Uuid::now_v7());
        for i in 0..24 {
            let date = format!("2026-01-{:02} 12:00:00", i + 1);
            restic_command(&restic, &root, &["backup", "--host", &format!("helper-{i}"), "--tag", if i < 20 { &tag } else { &other_tag }, "--time", &date, root.join("source").to_str().unwrap()]).await;
        }
        let before = snapshots(&restic, &root).await;
        assert_eq!(before.len(), 24);
        let unrelated: BTreeSet<_> = before.iter().filter(|s| s["tags"].as_array().unwrap().contains(&json!(other_tag))).map(|s|s["id"].as_str().unwrap().to_owned()).collect();
        repository_operation(&store, &executor, &repository, "Prune", "Core", None, &cancel).await.unwrap();
        assert_eq!(ids(&before), ids(&snapshots(&restic, &root).await), "Prune must not expire snapshots, including policies retaining more than 14");
        let run = store.enqueue_backup(actor, policy.id, "Manual", None).await.unwrap();
        let claim = store.claim_backup(Utc::now() - chrono::Duration::hours(1)).await.unwrap().unwrap();
        assert_eq!(claim.run.id, run.id);
        let result = executor.backup(&claim, &BackupSourcePlan {
            display_name: "fixture".into(), items: vec![], warnings: vec![], local_directory: Some(root.join("source")),
        }, &cancel).await;
        assert_eq!(result.status, BackupRunStatus::Succeeded, "{:?}", result.warnings);
        let after = snapshots(&restic, &root).await;
        assert_eq!(after.iter().filter(|s|s["tags"].as_array().unwrap().contains(&json!(tag))).count(), 17);
        assert!(unrelated.is_subset(&ids(&after)), "Retention must preserve unrelated policy snapshots");
        assert_eq!(after.len(), 21);
        store.finish_backup(&claim, &result).await.unwrap();
        // A second source from the same run must survive, even when it
        // predates the keep-last window and shares a path with the new run.
        input.keep_last_successful = Some(2);
        let current = store.get_policy(policy.id).await.unwrap();
        store.update_policy(actor, policy.id, current.row_version, &input).await.unwrap();
        let first = format!("backup-run:{}", run.id);
        let source = root.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("second"), b"second source").unwrap();
        restic_command(&restic, &root, &["backup", "--host", "another-helper", "--tag", &tag,
            "--tag", &first, "--time", "2025-01-01 01:00:00", source.to_str().unwrap()]).await;
        // A fast clock on a different node must not keep an expired run.
        restic_command(&restic, &root, &["backup", "--host", "fast-helper", "--tag", &tag,
            "--tag", &first, "--time", "2099-01-01 01:00:00", source.to_str().unwrap()]).await;
        for expected in [3, 0] {
            std::fs::create_dir_all(&source).unwrap();
            std::fs::write(source.join("payload"), b"next run").unwrap();
            store.enqueue_backup(actor, policy.id, "Manual", None).await.unwrap();
            let next = store.claim_backup(Utc::now() - chrono::Duration::hours(1)).await.unwrap().unwrap();
            assert_eq!(next.retained_run_ids.contains(&run.id), expected == 3);
            let result = executor.backup(&next, &BackupSourcePlan {
                display_name: "fixture".into(), items: vec![], warnings: vec![], local_directory: Some(source.clone()),
            }, &cancel).await;
            assert!(result.retention_succeeded, "{:?}", result.warnings);
            store.finish_backup(&next, &result).await.unwrap();
            let remaining = snapshots(&restic, &root).await;
            assert!(unrelated.is_subset(&ids(&remaining)));
            assert_eq!(remaining.iter().filter(|s| s["tags"].as_array().unwrap().contains(&json!(first))).count(), expected);
            assert_eq!(store.get_run(run.id).await.unwrap().snapshot_availability,
                if expected == 3 { BackupSnapshotAvailability::Available } else { BackupSnapshotAvailability::Expired });
        }
        // A full protection list or invalid stored count must never delete
        // snapshots or mark their runs expired. Exercise the real executor.
        for (index, (keep, expected_warning)) in [
            (2, "1,000 runs"), (0, "between 1 and 1000"), (i32::MIN, "between 1 and 1000"),
            (1001, "between 1 and 1000"),
        ].into_iter().enumerate() {
            let protected = ids(&snapshots(&restic, &root).await);
            sqlx::query("UPDATE backuppolicies SET keeplastsuccessful=$2 WHERE id=$1")
                .bind(policy.id).bind(keep).execute(&pool).await.unwrap();
            store.enqueue_backup(actor, policy.id, "Manual", None).await.unwrap();
            let mut claim = store.claim_backup(Utc::now() - chrono::Duration::hours(1)).await.unwrap().unwrap();
            if index == 0 {
                claim.retained_run_ids = (0..1000).map(|_| Uuid::now_v7()).collect();
            }
            std::fs::create_dir_all(&source).unwrap();
            std::fs::write(source.join("payload"), b"new snapshot").unwrap();
            let warning = executor.backup(&claim, &BackupSourcePlan {
                display_name: "fixture".into(), items: vec![], warnings: vec![], local_directory: Some(source.clone()),
            }, &cancel).await;
            assert!(protected.is_subset(&ids(&snapshots(&restic, &root).await)), "lost snapshots with keep={keep}");
            assert_eq!(warning.status, BackupRunStatus::SucceededWithWarnings);
            assert!(!warning.retention_succeeded);
            assert!(warning.warnings.iter().any(|message| message.contains(expected_warning)));
            store.finish_backup(&claim, &warning).await.unwrap();
            let available: i64 = sqlx::query_scalar("SELECT count(*) FROM backupruns WHERE backuppolicyid=$1 AND snapshotavailability='Available'")
                .bind(policy.id).fetch_one(&pool).await.unwrap();
            assert_eq!(available, 3 + index as i64);
        }
        verify_agent_prune_dispatch(&pool, &repository).await;
    }).catch_unwind().await;
    pool.close().await;
    std::fs::remove_dir_all(&root).unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

// Direct and Edge use the same Agent command constructor. Exercise that branch
// through an Edge session; Agent allowlist coverage lives in swarm_policy tests.
async fn verify_agent_prune_dispatch(pool: &sqlx::PgPool, repository: &BackupRepository) {
    use citadel_adapters::connectors::edge::{EdgeRegistry, EdgeTarget};
    use citadel_contracts::citadel::{
        containers::v1::{
            CreateContainerRequest, CreateContainerResponse, ExecBinaryRequest, ExecExit,
            ExecServerMessage, exec_server_message,
        },
        edge::v1::{EdgeCommandKind as Kind, core_envelope},
        shared_models::v1::PlatformInfoResponse,
    };
    use prost::Message;

    let store = PostgresBackupPersistence::new(pool.clone());
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'EdgeAgent',0,0,0,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform).bind(format!("prune-{platform}")).execute(pool).await.unwrap();
    let registry = EdgeRegistry::default();
    let (session, mut outbound) = registry
        .register(EdgeTarget::platform(platform), Uuid::now_v7())
        .unwrap();
    let executor = DockerResticBackupExecutor::new(
        citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
        "docker-must-not-run",
        IMAGE,
        Arc::new(Password),
        4096,
        pool.clone(),
    )
    .with_edge(registry);
    let mut repository = repository.clone();
    repository.repository_type = "S3Compatible".into();
    repository.spec = serde_json::from_value(json!({"$type":"S3Compatible", "endpoint":"http://fixture.invalid", "bucket":"backups", "allowInsecureHttp":true,
        "accessKeySecretId":Uuid::now_v7(), "secretKeySecretId":Uuid::now_v7()})).unwrap();
    let cancellation = CancellationToken::new();
    let authority = Uuid::now_v7().to_string();
    let peer = async {
        for kind in [
            Kind::ImageCheckBuildHost,
            Kind::ImageReserveData,
            Kind::PlatformGetInfo,
            Kind::ContainerCreate,
            Kind::ContainerStart,
            Kind::ContainerExecBinary,
            Kind::ContainerDelete,
            Kind::ImageReconcileData,
        ] {
            let envelope = tokio::time::timeout(Duration::from_secs(5), outbound.recv())
                .await
                .unwrap()
                .unwrap();
            let id = Uuid::parse_str(&envelope.command_id).unwrap();
            let Some(core_envelope::Body::Command(command)) = envelope.body else {
                panic!("expected command")
            };
            assert_eq!(command.kind, kind as i32);
            assert_eq!(command.resource_id, platform.to_string());
            match kind {
                Kind::ImageCheckBuildHost => {
                    session.output(
                        id,
                        citadel_contracts::citadel::images::v1::CheckBuildHostResponse {
                            available: true,
                            docker_daemon_id: format!("prune-{platform}"),
                            admission_authority_id: authority.clone(),
                            admission_generation: 1,
                            build_capacity: 2,
                            data_capacity: 2,
                            heavy_capacity: 2,
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    );
                }
                Kind::ImageReserveData => {
                    session.output(id, citadel_contracts::citadel::images::v1::DataAdmissionResponse { admission: citadel_contracts::citadel::images::v1::BuildAdmissionResult::BuildAdmissionAccepted as i32 }.encode_to_vec());
                }
                Kind::ImageReconcileData => {
                    session.output(id, citadel_contracts::citadel::images::v1::ReconcileBuildResponse { state: citadel_contracts::citadel::images::v1::BuildCleanupState::BuildCleanupConfirmed as i32 }.encode_to_vec());
                }
                Kind::PlatformGetInfo => session.output(
                    id,
                    PlatformInfoResponse {
                        agent_runtime_image: "citadel-agent:fixture".into(),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                ),
                Kind::ContainerCreate => {
                    let request =
                        CreateContainerRequest::decode(command.payload.as_slice()).unwrap();
                    assert!(request.mounts.is_empty());
                    assert_eq!(request.image_id, "citadel-agent:fixture");
                    session.output(
                        id,
                        CreateContainerResponse {
                            container_id: "prune-helper".into(),
                        }
                        .encode_to_vec(),
                    );
                }
                Kind::ContainerExecBinary => {
                    let request = ExecBinaryRequest::decode(command.payload.as_slice()).unwrap();
                    assert_eq!(request.cmd, ["restic", "prune"]);
                    assert_eq!(request.container_id, "prune-helper");
                    assert!(request.env["RESTIC_REPOSITORY"].starts_with("s3:"));
                    assert!(!request.tty);
                    session.output(
                        id,
                        ExecServerMessage {
                            msg: Some(exec_server_message::Msg::Exit(ExecExit { exit_code: 0 })),
                        }
                        .encode_to_vec(),
                    );
                }
                _ => {}
            }
            session.complete(id, true);
        }
    };
    let (result, ()) = tokio::join!(
        repository_operation(
            &store,
            &executor,
            &repository,
            "Prune",
            "Platform",
            Some(platform),
            &cancellation
        ),
        peer
    );
    result.unwrap();
    assert_eq!(session.pending_count(), 0);
}

async fn restic_command(restic: &std::ffi::OsStr, root: &Path, args: &[&str]) -> Vec<u8> {
    let repository = root.join("repository");
    let output = run(
        ProcessRequest::new(restic)
            .args(
                ["-r", repository.to_str().unwrap()]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
            .env("RESTIC_PASSWORD", "disposable-acceptance-password"),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(
        output.succeeded(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
async fn snapshots(restic: &std::ffi::OsStr, root: &Path) -> Vec<serde_json::Value> {
    serde_json::from_slice(&restic_command(restic, root, &["snapshots", "--json"]).await).unwrap()
}
fn ids(values: &[serde_json::Value]) -> BTreeSet<String> {
    values
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_owned())
        .collect()
}
