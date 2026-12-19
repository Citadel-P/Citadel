use super::*;
use citadel_adapters::external::backups::settings::BackupExecutionSettings;
use citadel_adapters::persistence::postgres::backups::source_planner::PostgresBackupSourcePlanner;

// Only repository operations are dispatched through the service in this fixture.
struct NoRuns;
impl BackupRunAuthorizer for NoRuns {
    fn authorize_backup<'a>(
        &'a self,
        _: &'a BackupClaim,
    ) -> BoxFuture<'a, Result<(), BackupError>> {
        unreachable!()
    }
    fn authorize_plan<'a>(
        &'a self,
        _: &'a BackupClaim,
        _: &'a BackupSourcePlan,
    ) -> BoxFuture<'a, Result<(), BackupError>> {
        unreachable!()
    }
    fn authorize_restore<'a>(
        &'a self,
        _: &'a RestoreClaim,
    ) -> BoxFuture<'a, Result<(), BackupError>> {
        unreachable!()
    }
}

pub(super) async fn recover(
    pool: &sqlx::PgPool,
    store: &PostgresBackupPersistence,
    executor: &DockerResticBackupExecutor,
    policy: &BackupPolicy,
    platform: Uuid,
    cancel: &CancellationToken,
) {
    let service = BackupService::new(
        Arc::new(store.clone()),
        // Bound Restic retries on the deliberately rejected signing scope.
        Arc::new(executor.clone().with_settings(BackupExecutionSettings {
            working_directory: std::env::temp_dir(),
            allowed_core_paths: vec![],
            default_timeout: Duration::from_secs(45),
            maximum_log_line_bytes: 8192,
        })),
        Arc::new(PostgresBackupSourcePlanner::new(pool.clone())),
        chrono::Duration::hours(1),
        Arc::new(NoRuns),
    );
    let id = policy.backup_repository_id;
    let original = store.get_repository(id).await.unwrap();
    assert_eq!(original.status, BackupRepositoryStatus::Ready);

    let invalid = BackupRepositoryCredentials {
        access_key_secret_id: SECRET_KEY_ID,
        secret_key_secret_id: ACCESS_KEY_ID,
        session_token_secret_id: None,
    };
    assert!(matches!(
        service
            .update_repository_credentials(
                ActorId::new(SYSTEM_ACTOR_ID),
                id,
                &invalid,
                "Platform",
                Some(platform),
                cancel
            )
            .await,
        Err(BackupError::Validation(_))
    ));
    let unchanged = store.get_repository(id).await.unwrap();
    assert_eq!(unchanged.spec, original.spec);
    assert_eq!(unchanged.status, BackupRepositoryStatus::Ready);

    // Simulate a pre-upgrade Ready row. RustFS accepts arbitrary region names,
    // so use a misplaced separator to produce an invalid signing scope.
    sqlx::query("UPDATE backuprepositories SET spec=jsonb_set(spec,'{region}',to_jsonb('us/west/2'::text)) WHERE id=$1")
        .bind(id).execute(pool).await.unwrap();
    let correction = json!({"spec": original.spec});
    assert!(matches!(
        service
            .update_repository(ActorId::new(SYSTEM_ACTOR_ID), id, &correction)
            .await,
        Err(BackupError::Validation(_))
    ));
    let validate =
        || service.repository_operation(id, "Validate", "Platform", Some(platform), cancel);
    let failed = validate().await.unwrap();
    assert_eq!(
        failed.validation.status,
        BackupRepositoryValidationStatus::Unavailable
    );
    assert_eq!(
        store.get_repository(id).await.unwrap().status,
        BackupRepositoryStatus::Unavailable
    );

    service
        .update_repository(ActorId::new(SYSTEM_ACTOR_ID), id, &correction)
        .await
        .unwrap();
    let recovered = validate().await.unwrap();
    assert_eq!(
        recovered.validation.status,
        BackupRepositoryValidationStatus::Ready
    );
    assert_eq!(recovered.repository.status, BackupRepositoryStatus::Ready);
    assert_eq!(recovered.repository.id, id);
    assert_eq!(recovered.repository.spec, original.spec);
    assert_eq!(
        recovered.repository.password_secret_id,
        original.password_secret_id
    );
    assert_eq!(
        store
            .get_policy(policy.id)
            .await
            .unwrap()
            .backup_repository_id,
        id
    );
}
