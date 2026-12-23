#[path = "backup_execution/admission.rs"]
mod admission;
#[path = "backup_execution/completion.rs"]
mod completion;
use chrono::{Duration, Timelike, Utc};
use citadel_adapters::external::backups::restic::DockerResticBackupExecutor;
use citadel_adapters::persistence::postgres::backups::PostgresBackupPersistence;
use citadel_adapters::persistence::postgres::backups::secrets::PostgresBackupSecretResolver;
use citadel_adapters::persistence::postgres::backups::source_planner::PostgresBackupSourcePlanner;
use citadel_adapters::persistence::postgres::identity::authentication::store::PostgresIdentityStore;
use citadel_adapters::persistence::postgres::identity::authentication::store::StaticEntitlementService;
use citadel_adapters::security::identity::backup_authorization::IdentityBackupRunAuthorizer;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_adapters::security::identity::crypto::Argon2PasswordHasher;
use citadel_adapters::security::identity::crypto::JwtSessionTokenCodec;
use citadel_adapters::security::identity::crypto::OpaqueServiceAccountTokenCodec;
use citadel_backups::{
    BackupExecutionResult, BackupExecutor, BackupPersistence, BackupPolicyConfiguration,
    BackupRepositoryConfiguration, BackupRunAuthorizer, BackupRunItemResult, BackupSourceItem,
    BackupSourcePlan, BackupSourcePlanner,
};
use citadel_database::MigrationRunner;
use citadel_identity::{
    ADMIN_ROLE_ID, IdentityService, NoopServiceAccountLastUsedTracker, SYSTEM_ACTOR_ID, SystemClock,
};
use citadel_primitives::ActorId;
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn backup_claims_are_repository_exclusive_and_late_results_do_not_overwrite_recovery() {
    let database_url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(6)
        .connect(&database_url)
        .await
        .unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    let secret = Uuid::now_v7();
    let platform = Uuid::now_v7();
    let tag = Uuid::now_v7();
    let user = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdbyactorid,email,name) VALUES($1,$2,$3,$4,$5)")
        .bind(user)
        .bind(actor.value())
        .bind(SYSTEM_ACTOR_ID)
        .bind(format!("{user}@example.test"))
        .bind(format!("backup-user-{}", user.simple()))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,lower($2),'#445566',$3)")
        .bind(tag)
        .bind(format!("backup-tag-{}", tag.simple()))
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
    )
    .bind(secret)
    .bind(format!("backup-secret-{}", secret.simple()))
    .execute(&pool)
    .await
    .unwrap();
    // This fixture explicitly supplies shared credentials for its backup repositories.
    sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Global','00000000-0000-0000-0000-000000000000') ON CONFLICT DO NOTHING").bind(secret).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'http://localhost/' || $1::text,'Local',0,0,0,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform)
        .bind(format!("backup-platform-{}", platform.simple()))
        .execute(&pool)
        .await
        .unwrap();

    let store = PostgresBackupPersistence::new(pool.clone())
        .with_protector(Arc::new(AesGcmSecretProtector::new(&[92; 32]).unwrap()))
        .with_lease_options(90, 90);
    let mut repository_input = BackupRepositoryConfiguration {
        name: format!("backup-repository-{}", Uuid::now_v7().simple()),
        spec: serde_json::from_value(json!({"$type":"FileSystem","location":"Core","platformId":null,"path":"/tmp/citadel-backups"})).unwrap(),
        password_secret_id: secret,
    };
    repository_input.validate().unwrap();
    let repository = store
        .create_repository(actor, &repository_input)
        .await
        .unwrap();
    let expired_operation = Uuid::now_v7();
    assert!(
        store
            .acquire_repository_operation(
                repository.id,
                expired_operation,
                "Validate",
                Utc::now() - Duration::seconds(1)
            )
            .await
            .unwrap()
    );
    let operation_id = Uuid::now_v7();
    assert!(
        !store
            .acquire_repository_operation(
                repository.id,
                operation_id,
                "Validate",
                Utc::now() + Duration::minutes(5)
            )
            .await
            .unwrap()
    );
    // Expiration cannot prove that the old helper stopped. This fixture has no
    // helper; explicit owner cleanup releases it before a new operation starts.
    store
        .release_repository_operation(repository.id, expired_operation)
        .await
        .unwrap();
    assert!(
        store
            .acquire_repository_operation(
                repository.id,
                operation_id,
                "Validate",
                Utc::now() + Duration::minutes(5)
            )
            .await
            .unwrap()
    );
    assert!(matches!(
        store
            .record_repository_operation(
                repository.id,
                citadel_backups::BackupRepositoryOperation {
                    operation_id: expired_operation,
                    operation: "Validate",
                    location: "Core",
                    platform_id: None,
                    succeeded: false,
                    message: Some("stale result"),
                }
            )
            .await,
        Err(citadel_backups::BackupError::Conflict(_))
    ));
    let owner: Uuid = sqlx::query_scalar(
        "SELECT ownerrunid FROM backuprepositoryleases WHERE backuprepositoryid=$1",
    )
    .bind(repository.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owner, operation_id);
    let (_, validation) = store
        .record_repository_operation(
            repository.id,
            citadel_backups::BackupRepositoryOperation {
                operation_id,
                operation: "Validate",
                location: "Core",
                platform_id: None,
                succeeded: true,
                message: None,
            },
        )
        .await
        .unwrap();
    store
        .release_repository_operation(repository.id, operation_id)
        .await
        .unwrap();
    assert_eq!(
        validation.status,
        citadel_backups::BackupRepositoryValidationStatus::Ready
    );
    let persisted_validation: (String, String) =
        sqlx::query_as("SELECT location,status FROM backuprepositoryvalidations WHERE id=$1")
            .bind(validation.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(persisted_validation, ("Core".into(), "Ready".into()));

    let mut policies = Vec::new();
    for suffix in ["one", "two"] {
        let mut input = BackupPolicyConfiguration {
            name: format!("backup-policy-{suffix}-{}", Uuid::now_v7().simple()),
            description: None,
            source: serde_json::from_value(json!({"$type":"DockerVolume","platformId":platform,"volumeName":format!("volume-{suffix}")})).unwrap(),
            backup_repository_id: repository.id,
            enabled: true,
            cron: None,
            time_zone: None,
            webhook: None,
            keep_last_successful: Some(2),
            timeout_seconds: Some(60),
            alert_on_failure: true,
            run_as_actor_id: None,
            tag_ids: vec![tag],
        };
        input.validate(actor).unwrap();
        let created = store.create_policy(actor, &input).await.unwrap();
        assert_eq!(created.tags.len(), 1);
        assert_eq!(created.tags[0].id, tag);
        assert!(created.latest_run.is_none());
        policies.push(created);
    }
    // Empty queues must still repair orphaned control state from either dispatcher.
    for restores in [false, true] {
        sqlx::query(
            "UPDATE backuppolicies SET controlstate='Processing',currentrunid=NULL WHERE id=$1",
        )
        .bind(policies[0].id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE backuprepositories SET controlstate='Processing',currentrunid=NULL WHERE id=$1",
        )
        .bind(repository.id)
        .execute(&pool)
        .await
        .unwrap();
        if restores {
            assert!(
                store
                    .claim_restore(
                        Utc::now() - Duration::minutes(10),
                        citadel_backups::RestoreClaimScope::All
                    )
                    .await
                    .unwrap()
                    .is_none()
            );
        } else {
            assert!(
                store
                    .claim_backup(Utc::now() - Duration::minutes(10))
                    .await
                    .unwrap()
                    .is_none()
            );
        }
        let states: (String, String) = sqlx::query_as("SELECT (SELECT controlstate FROM backuppolicies WHERE id=$1), (SELECT controlstate FROM backuprepositories WHERE id=$2)")
            .bind(policies[0].id).bind(repository.id).fetch_one(&pool).await.unwrap();
        assert_eq!(states, ("Idle".into(), "Idle".into()));
    }
    // An expired lease is still ownership evidence until cleanup confirms release.
    let held = Uuid::now_v7();
    assert!(
        store
            .acquire_repository_operation(
                repository.id,
                held,
                "Validate",
                Utc::now() - Duration::seconds(1)
            )
            .await
            .unwrap()
    );
    assert!(
        store
            .claim_backup(Utc::now() - Duration::minutes(10))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .claim_restore(
                Utc::now() - Duration::minutes(10),
                citadel_backups::RestoreClaimScope::All
            )
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>(
            "SELECT ownerrunid FROM backuprepositoryleases WHERE backuprepositoryid=$1"
        )
        .bind(repository.id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        held
    );
    store
        .release_repository_operation(repository.id, held)
        .await
        .unwrap();
    admission::verify_queue_progress_and_owner_recovery(&pool, actor, platform, &repository_input)
        .await;
    admission::verify(&pool, actor, platform, &repository_input).await;
    admission::verify_source_deferral(&pool, actor, platform, &repository_input).await;
    completion::verify(&pool, actor, platform, repository.id).await;
    let persisted_tags: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM resourcetags WHERE resourcetype='BackupPolicy' AND resourceid=ANY($1) AND tagid=$2",
    )
    .bind(policies.iter().map(|policy| policy.id).collect::<Vec<_>>())
    .bind(tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(persisted_tags, 2);
    for policy in &policies {
        let created: (String, Uuid, String) = sqlx::query_as(
            "SELECT status,createdbyactorid,info FROM activityevents WHERE resourceid=$1 AND eventtype='BackupPolicyCreated'",
        ).bind(policy.id).fetch_one(&pool).await.unwrap();
        assert_eq!(created.0, "Success");
        assert_eq!(created.1, actor.value());
        let info: serde_json::Value = serde_json::from_str(&created.2).unwrap();
        assert_eq!(info["Policy"]["Id"], policy.id.to_string());
        assert_eq!(info["Policy"]["Name"], policy.name);
    }
    let mut invalid_policy = BackupPolicyConfiguration {
        name: format!("invalid-tag-policy-{}", Uuid::now_v7().simple()),
        description: None,
        source: serde_json::from_value(
            json!({"$type":"DockerVolume","platformId":platform,"volumeName":"invalid"}),
        )
        .unwrap(),
        backup_repository_id: repository.id,
        enabled: true,
        cron: None,
        time_zone: None,
        webhook: None,
        keep_last_successful: Some(2),
        timeout_seconds: Some(60),
        alert_on_failure: true,
        run_as_actor_id: None,
        tag_ids: vec![Uuid::now_v7()],
    };
    invalid_policy.validate(actor).unwrap();
    assert!(matches!(
        store.create_policy(actor, &invalid_policy).await,
        Err(citadel_backups::BackupError::Validation(_))
    ));
    let rolled_back: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM backuppolicies WHERE normalizedname=$1)")
            .bind(invalid_policy.name.to_uppercase())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!rolled_back);
    let rolled_back_activity: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM activityevents WHERE resourcename=$1)")
            .bind(&invalid_policy.name)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!rolled_back_activity);
    let first = store
        .enqueue_backup(actor, policies[0].id, "Manual", None)
        .await
        .unwrap();
    assert_eq!(store.run_policy_id(first.id).await.unwrap(), policies[0].id);
    assert!(matches!(
        store.run_policy_id(Uuid::now_v7()).await,
        Err(citadel_backups::BackupError::NotFound)
    ));
    assert!(matches!(
        store.restore_policy_id(Uuid::now_v7()).await,
        Err(citadel_backups::BackupError::NotFound)
    ));
    let _second = store
        .enqueue_backup(actor, policies[1].id, "Manual", None)
        .await
        .unwrap();
    assert_eq!(
        first.snapshot_availability,
        citadel_backups::BackupSnapshotAvailability::Pending
    );

    let (left, right) = tokio::join!(
        store.claim_backup(Utc::now() - Duration::minutes(5)),
        store.claim_backup(Utc::now() - Duration::minutes(5))
    );
    let claims = [left.unwrap(), right.unwrap()];
    assert_eq!(claims.iter().filter(|claim| claim.is_some()).count(), 1);
    let first_claim = claims.into_iter().flatten().next().unwrap();
    assert_eq!(
        lease_durations(&pool, first_claim.run.id).await,
        (90.0, 90.0)
    );
    // Reproduce the old multi-item bug: the run is older than two item
    // timeouts, but its owner is alive and renewable.
    sqlx::query("UPDATE backupruns SET startedat=CURRENT_TIMESTAMP-INTERVAL '6 hours' WHERE id=$1")
        .bind(first_claim.run.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .renew_leases(
                first_claim.repository.id,
                first_claim.run.id,
                first_claim.attempt_id
            )
            .await
            .unwrap()
    );
    assert!(
        !store
            .renew_leases(
                first_claim.repository.id,
                first_claim.run.id,
                Uuid::now_v7()
            )
            .await
            .unwrap()
    );
    citadel_adapters::persistence::postgres::maintenance::reconcile(&pool)
        .await
        .unwrap();
    assert_eq!(
        store.get_run(first_claim.run.id).await.unwrap().status,
        citadel_backups::BackupRunStatus::Running
    );
    let mut stale = first_claim.clone();
    stale.attempt_id = Uuid::now_v7();
    assert!(
        !store
            .finish_backup(&stale, &success_result("stale", None))
            .await
            .unwrap()
    );
    let guarded_claim = first_claim.clone();
    let identity = Arc::new(IdentityService::new(
        Arc::new(PostgresIdentityStore::new(pool.clone())),
        Arc::new(citadel_identity::CredentialWork::new(Arc::new(
            Argon2PasswordHasher::default(),
        ))),
        Arc::new(
            JwtSessionTokenCodec::new(&[71_u8; 32], "fixture".into(), "fixture".into()).unwrap(),
        ),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        Duration::minutes(15),
        Duration::days(30),
    ));
    let authorizer = IdentityBackupRunAuthorizer::new(identity);
    assert!(authorizer.authorize_backup(&guarded_claim).await.is_err());
    let mut bind_item = BackupSourceItem::new(platform, String::new(), None, None);
    bind_item.host_path = Some("/srv/application".into());
    let bind_plan = BackupSourcePlan {
        display_name: "Workload storage".into(),
        items: vec![bind_item],
        warnings: vec![],
        local_directory: None,
    };
    // Host access depends on the immutable items, even when the policy itself
    // is not a direct BindMount policy.
    assert!(
        authorizer
            .authorize_plan(&guarded_claim, &bind_plan)
            .await
            .is_err()
    );
    // Use the mutation boundary so the authorization cache observes the grant.
    use citadel_identity::UserRepository;
    citadel_adapters::persistence::postgres::identity::users::repository::PostgresUserRepository::new(pool.clone())
        .add_role(user, ADMIN_ROLE_ID, ActorId::new(SYSTEM_ACTOR_ID), Utc::now(), true)
        .await.unwrap();
    authorizer.authorize_backup(&guarded_claim).await.unwrap();
    authorizer
        .authorize_plan(&guarded_claim, &bind_plan)
        .await
        .unwrap();
    let planner = PostgresBackupSourcePlanner::new(pool.clone());
    let plan = planner
        .plan(&first_claim, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(plan.items.len(), 1);
    store
        .prepare_backup_items(&first_claim, &plan)
        .await
        .unwrap();
    let prepared = store.get_run(first_claim.run.id).await.unwrap();
    assert_eq!(prepared.items.len(), 1);
    assert_eq!(
        prepared.items[0].status,
        citadel_backups::BackupRunItemStatus::Queued
    );
    // A new request owns the policy before attempting its repository. Completion
    // must wait at the policy without taking the repository in reverse order.
    let mut enqueue = pool.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *enqueue)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM backuppolicies WHERE id=$1 FOR UPDATE")
        .bind(first_claim.policy.id)
        .fetch_one(&mut *enqueue)
        .await
        .unwrap();
    let result = success_result("a", Some(plan.items[0].id));
    let completion = store.finish_backup(&first_claim, &result);
    tokio::pin!(completion);
    tokio::select! {
        result = &mut completion => panic!("completion bypassed policy: {result:?}"),
        () = async {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))").bind(pid).fetch_one(&pool).await.unwrap();
                    if waiting { break; }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            }).await.unwrap();
        } => {}
    }
    sqlx::query("SELECT id FROM backuprepositories WHERE id=$1 FOR UPDATE NOWAIT")
        .bind(first_claim.repository.id)
        .fetch_one(&mut *enqueue)
        .await
        .unwrap();
    enqueue.commit().await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), completion)
        .await
        .unwrap()
        .unwrap();
    let completed = store.get_run(first_claim.run.id).await.unwrap();
    assert_eq!(
        completed.items[0].status,
        citadel_backups::BackupRunItemStatus::Succeeded
    );
    store.finish_backup(&first_claim, &result).await.unwrap();
    assert_run_activities(&pool, &first_claim.run, "Succeeded", "Success", true).await;
    assert_backup_alert_count(&pool, first_claim.run.id, 0).await;
    use citadel_backups::{coverage::CoverageReader, runs::read_models::VolumeCoverageReader};
    let coverage_reader =
        citadel_adapters::persistence::postgres::backups::coverage::PostgresVolumeCoverageReader::new(pool.clone(), Default::default());
    let keys = vec![(plan.items[0].volume_name.clone(), None)];
    let coverage = coverage_reader
        .volume_coverage(actor, true, platform, &keys, true)
        .await
        .unwrap();
    assert_eq!(
        coverage[0].status,
        citadel_backups::BackupCoverageStatus::Warning
    );
    assert!(coverage[0].last_successful_run_at.is_some());
    assert_eq!(coverage[0].policies[0].id, first_claim.policy.id);
    assert_eq!(coverage[0].policies[0].name, first_claim.policy.name);
    assert!(!coverage[0].policies[0].schedule_configured);
    assert!(
        !coverage_reader
            .snapshot(actor, true, &[platform], None)
            .await
            .unwrap()
            .successes
            .is_empty()
    );
    sqlx::query("UPDATE backuppolicies SET cron='0 0 * * *',timezone='UTC' WHERE id=$1")
        .bind(first_claim.policy.id)
        .execute(&pool)
        .await
        .unwrap();
    let coverage = coverage_reader
        .volume_coverage(actor, true, platform, &keys, true)
        .await
        .unwrap();
    assert_eq!(
        coverage[0].status,
        citadel_backups::BackupCoverageStatus::Protected
    );

    let paused = coverage_reader
        .volume_coverage(actor, true, platform, &keys, false)
        .await
        .unwrap();
    assert!(paused[0].policies[0].schedule_configured);
    assert_eq!(
        paused[0].reasons,
        vec![citadel_backups::coverage::CoverageReason::SchedulingUnavailable]
    );
    assert_eq!(
        paused[0].status,
        citadel_backups::BackupCoverageStatus::Warning
    );
    use citadel_backups::coverage::CoverageChangeSource;
    let mut changes=citadel_adapters::persistence::postgres::backups::coverage::changes::PostgresCoverageChanges::connect(&pool).await.unwrap();
    store
        .update_policy_description(actor, first_claim.policy.id, Some("Coverage notification"))
        .await
        .unwrap();
    let change = tokio::time::timeout(std::time::Duration::from_secs(2), changes.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(change.platform_id, platform);

    let restore_request = citadel_backups::BackupRestoreRequest {
        actor,
        backup_run_id: first_claim.run.id,
        target_platform_id: platform,
        target_volume_name: "configured-lease-restore".into(),
        target_host_path: None,
        overwrite_existing: false,
        target_docker_node_id: None,
        source_backup_run_item_id: Some(completed.items[0].id),
    };
    store
        .enqueue_restore(restore_request.clone())
        .await
        .unwrap();
    let restore = store
        .claim_restore(
            Utc::now() - Duration::minutes(5),
            citadel_backups::RestoreClaimScope::All,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.restore_policy_id(restore.run.id).await.unwrap(),
        first_claim.run.backup_policy_id
    );
    let run = Some(first_claim.run.id);
    let policy = Some(first_claim.policy.id);
    for (run_filter, policy_filter) in [(run, None), (None, policy), (run, policy), (None, None)] {
        let history = store
            .list_restores(actor, false, run_filter, policy_filter, 50)
            .await
            .unwrap();
        assert!(history.iter().any(|item| item.id == restore.run.id));
    }
    let other_policy = policies
        .iter()
        .find(|p| p.id != first_claim.policy.id)
        .unwrap()
        .id;
    assert!(
        store
            .list_restores(actor, true, run, Some(other_policy), 50)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(lease_durations(&pool, restore.run.id).await, (90.0, 90.0));
    store
        .finish_restore(
            &restore,
            &citadel_backups::RestoreExecutionResult {
                status: citadel_backups::BackupRestoreStatus::Succeeded,
                exit_code: Some(0),
                error_code: None,
                error_message: None,
                logs: vec![],
            },
        )
        .await
        .unwrap();

    let late_claim = store
        .claim_backup(Utc::now() - Duration::minutes(5))
        .await
        .unwrap()
        .unwrap();
    // Port worker startup interruption: periodic maintenance must preserve a
    // fresh execution, but exclusive Core startup recovery interrupts it.
    citadel_adapters::persistence::postgres::maintenance::reconcile(&pool)
        .await
        .unwrap();
    assert_ne!(
        store.get_run(late_claim.run.id).await.unwrap().status,
        citadel_backups::BackupRunStatus::Interrupted
    );
    citadel_adapters::persistence::postgres::maintenance::recover_on_startup(&pool)
        .await
        .unwrap();
    citadel_adapters::persistence::postgres::maintenance::recover_on_startup(&pool)
        .await
        .unwrap();
    store
        .finish_backup(&late_claim, &success_result("late", None))
        .await
        .unwrap();
    assert_run_activities(&pool, &late_claim.run, "Interrupted", "Failure", true).await;
    assert_eq!(late_claim.run.trigger, "Manual");
    assert_backup_alert_count(&pool, late_claim.run.id, 0).await;

    // The Activities tab reads this authorized, resource-scoped query.
    use citadel_activities::{
        ActivityAccess, ActivityFilter, ActivityQueryStore, ActivityResourceType,
    };
    let activity_store =
        citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore::new(
            pool.clone(),
        );
    let page = activity_store
        .list_authorized(
            &ActivityAccess {
                actor_id: actor,
                administrator: false,
            },
            ActivityFilter {
                resource_id: Some(first_claim.policy.id),
                resource_type: Some(ActivityResourceType::BackupPolicy),
                ..Default::default()
            }
            .validated()
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(page.total_count, 5); // Includes the metadata edit used to verify coverage notifications.
    assert!(
        page.items
            .iter()
            .all(|activity| activity.resource_id == Some(first_claim.policy.id))
    );
    let access = ActivityAccess {
        actor_id: actor,
        administrator: false,
    };
    let failures = activity_store
        .list_authorized(
            &access,
            ActivityFilter {
                resource_type: Some(ActivityResourceType::BackupPolicy),
                event_type: Some(citadel_activities::ActivityEventType::BackupRunCompleted),
                status: Some(citadel_activities::ActivityStatus::Failure),
                page_size: Some(500),
                ..Default::default()
            }
            .validated()
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(!failures.items.is_empty());
    assert_eq!(failures.total_count, failures.items.len() as i64);
    assert!(failures.items.iter().all(|activity| activity.event_type
        == citadel_activities::ActivityEventType::BackupRunCompleted
        && activity.status == citadel_activities::ActivityStatus::Failure));
    // The shared SQL filter must also leave direct activity lookup intact.
    assert!(
        activity_store
            .get_authorized(&access, failures.items[0].id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .backup_logs(late_claim.run.id)
            .await
            .unwrap()
            .is_empty()
    );
    release_interrupted_fixture(&pool, &late_claim, false).await;

    // A restore waiting for its target must survive a competing retention pass.
    let waiting = store
        .enqueue_restore(restore_request.clone())
        .await
        .unwrap();
    for marker in ["b", "c", "d"] {
        store
            .enqueue_backup(actor, first_claim.policy.id, "Manual", None)
            .await
            .unwrap();
        let active = store
            .claim_backup(Utc::now() - Duration::minutes(5))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            active.retained_run_ids.contains(&first_claim.run.id),
            marker != "d"
        );
        if marker == "d" {
            assert!(matches!(
                store.enqueue_restore(restore_request.clone()).await,
                Err(citadel_backups::BackupError::Conflict(_))
            ));
        }
        assert!(
            store
                .finish_backup(&active, &success_result(marker, None))
                .await
                .unwrap()
        );
        let source = store.get_run(first_claim.run.id).await.unwrap();
        assert_eq!(
            source.snapshot_availability,
            if marker == "d" {
                citadel_backups::BackupSnapshotAvailability::Expired
            } else {
                citadel_backups::BackupSnapshotAvailability::Available
            }
        );
        if marker == "c" {
            assert!(store.cancel_restore(waiting.id).await.unwrap());
        }
    }

    sqlx::query("UPDATE backuppolicies SET cron='* * * * *',timezone='UTC',controlstate='Idle',currentrunid=NULL WHERE id=$1")
        .bind(policies[0].id)
        .execute(&pool)
        .await
        .unwrap();
    let copies: Vec<Uuid> = sqlx::query_scalar("INSERT INTO backuppolicies SELECT (jsonb_populate_record(NULL::backuppolicies,to_jsonb(p)||jsonb_build_object('id',gen_random_uuid(),'name',p.name||'-schedule-'||n,'normalizedname',lower(p.name)||'-schedule-'||n,'cron','0 0 * * *','enabled',true,'archivedat',NULL,'controlstate','Idle','currentrunid',NULL))).* FROM backuppolicies p CROSS JOIN generate_series(1,65)n WHERE p.id=$1 RETURNING id")
        .bind(policies[0].id).fetch_all(&pool).await.unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut after = None;
    loop {
        use citadel_instance::{SchedulePurpose, ScheduleReader};
        let page = citadel_adapters::persistence::postgres::instance::PostgresSchedules::new(
            pool.clone(),
            Default::default(),
        )
        .discover(SchedulePurpose::Backup, after, 64)
        .await
        .unwrap();
        assert!(page.len() <= 64);
        if page.is_empty() {
            break;
        }
        for candidate in page {
            assert!(seen.insert(candidate.owner));
            after = Some(candidate.owner);
        }
    }
    assert!(copies.iter().all(|id| seen.contains(id)));
    sqlx::query("DELETE FROM backuppolicies WHERE id=ANY($1)")
        .bind(copies)
        .execute(&pool)
        .await
        .unwrap();
    let scheduled_minute = Utc::now()
        .with_second(0)
        .unwrap()
        .with_nanosecond(0)
        .unwrap();
    // A deadline calculated before a cron edit must be fenced under the policy lock.
    let different = format!("{} * * * *", (scheduled_minute.minute() + 1) % 60);
    sqlx::query("UPDATE backuppolicies SET cron=$2 WHERE id=$1")
        .bind(policies[0].id)
        .bind(different)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !store
            .enqueue_scheduled_backup(policies[0].id, scheduled_minute)
            .await
            .unwrap()
    );
    sqlx::query("UPDATE backuppolicies SET cron='* * * * *' WHERE id=$1")
        .bind(policies[0].id)
        .execute(&pool)
        .await
        .unwrap();
    let (left, right) = tokio::join!(
        store.enqueue_scheduled_backup(policies[0].id, scheduled_minute),
        store.enqueue_scheduled_backup(policies[0].id, scheduled_minute)
    );
    assert_eq!(usize::from(left.unwrap()) + usize::from(right.unwrap()), 1);
    let scheduled_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM backupruns WHERE backuppolicyid=$1 AND trigger='Schedule'",
    )
    .bind(policies[0].id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(scheduled_count, 1);
    let schedule: (chrono::DateTime<Utc>, String, Uuid) = sqlx::query_as("SELECT p.lastscheduledrunat,r.trigger,r.triggeredbyactorid FROM backuppolicies p JOIN backupruns r ON r.id=p.currentrunid WHERE p.id=$1")
        .bind(policies[0].id).fetch_one(&pool).await.unwrap();
    assert_eq!(schedule.0, scheduled_minute);
    assert_eq!(schedule.1, "Schedule");
    assert_eq!(schedule.2, policies[0].run_as_actor_id);
    let scheduled = store
        .list_runs(actor, true, Some(policies[0].id), 1)
        .await
        .unwrap()
        .remove(0);
    assert!(store.cancel_backup(scheduled.id).await.unwrap());
    assert!(!store.cancel_backup(scheduled.id).await.unwrap());
    assert_run_activities(&pool, &scheduled, "Cancelled", "Warning", false).await;
    assert_backup_alert_count(&pool, scheduled.id, 0).await;
    sqlx::query("UPDATE backuppolicies SET controlstate='Idle',currentrunid=NULL WHERE id=$1")
        .bind(policies[0].id)
        .execute(&pool)
        .await
        .unwrap();
    let restarted = PostgresBackupPersistence::new(pool.clone())
        .with_protector(Arc::new(AesGcmSecretProtector::new(&[92; 32]).unwrap()));
    assert!(
        !restarted
            .enqueue_scheduled_backup(policies[0].id, scheduled_minute)
            .await
            .unwrap()
    );
    sqlx::query("UPDATE backuppolicies SET enabled=false WHERE id=$1")
        .bind(policies[0].id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !restarted
            .enqueue_scheduled_backup(policies[0].id, scheduled_minute + Duration::minutes(1))
            .await
            .unwrap()
    );
    let last: chrono::DateTime<Utc> =
        sqlx::query_scalar("SELECT lastscheduledrunat FROM backuppolicies WHERE id=$1")
            .bind(policies[0].id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(last, scheduled_minute);
    sqlx::query("UPDATE backuppolicies SET enabled=true WHERE id=$1")
        .bind(policies[0].id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        restarted
            .enqueue_scheduled_backup(policies[0].id, scheduled_minute + Duration::minutes(1))
            .await
            .unwrap()
    );

    sqlx::query("UPDATE platforms SET connectortype='EdgeAgent' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let protector = Arc::new(AesGcmSecretProtector::new(&[92_u8; 32]).unwrap());
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2)")
        .bind(secret)
        .bind(protector.protect(b"fixture-password").unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let executor = DockerResticBackupExecutor::new(
        citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
        "docker-command-must-not-run",
        "restic/restic:test",
        Arc::new(PostgresBackupSecretResolver::new(pool.clone(), protector).unwrap()),
        4096,
        pool.clone(),
    );
    let plan = BackupSourcePlan {
        display_name: "fixture".into(),
        items: vec![BackupSourceItem::new(
            platform,
            "volume-one".into(),
            None,
            None,
        )],
        warnings: vec![],
        local_directory: None,
    };
    let invalid_target = executor
        .backup(&guarded_claim, &plan, &CancellationToken::new())
        .await;
    assert_eq!(invalid_target.error_code.as_deref(), Some("ResticFailed"));
    assert!(
        invalid_target
            .error_message
            .as_deref()
            .is_some_and(|message| message.contains("requires Agent execution")),
        "unexpected rejection: {invalid_target:?}"
    );
    assert!(invalid_target.items.is_empty());

    // Remote recovery requires storage reachable by the execution host. Core
    // filesystem repositories are rejected before checking Agent availability.
    let mut remote_claim = guarded_claim.clone();
    remote_claim.repository.repository_type = "S3Compatible".into();
    remote_claim.repository.spec = serde_json::from_value(json!({
        "$type": "S3Compatible", "endpoint": "http://s3.test", "bucket": "backups",
        "accessKeySecretId": secret, "secretKeySecretId": secret, "allowInsecureHttp": true
    }))
    .unwrap();
    let rejected = executor
        .backup(&remote_claim, &plan, &CancellationToken::new())
        .await;
    assert_eq!(rejected.status, citadel_backups::BackupRunStatus::Failed);
    assert_eq!(
        rejected.error_code.as_deref(),
        Some("HostBusy"),
        "offline pre-execution work must defer"
    );
    edge_failure_cleans_helper_on_the_exact_node(&pool, executor, &remote_claim, platform).await;
    edge_restore_uses_the_saved_snapshot_root(&pool, &guarded_claim, platform).await;

    // The first scheduled run is already queued. Exercise real enqueue paths
    // for every trigger: manual failures must not create observations.
    let webhook = json!({"enabled": true, "provider":"Generic", "authScheme":"BearerToken", "secret":"fixture-key"});
    sqlx::query("UPDATE backuppolicies SET webhook=$2 WHERE id=$1")
        .bind(policies[0].id)
        .bind({
            let mut stored = webhook.clone();
            stored["secret"] = json!(
                AesGcmSecretProtector::new(&[92; 32])
                    .unwrap()
                    .protect(b"fixture-key")
                    .unwrap()
            );
            stored
        })
        .execute(&pool)
        .await
        .unwrap();
    let webhook_config = serde_json::from_value(webhook).unwrap();
    let outcomes = [
        ("Failed", "Failure"),
        ("TimedOut", "Failure"),
        ("Interrupted", "Failure"),
        ("Rejected", "Failure"),
        ("Cancelled", "Warning"),
        ("SucceededWithWarnings", "Warning"),
        ("Succeeded", "Success"),
    ];
    let cases = ["Schedule", "Manual", "Webhook"]
        .into_iter()
        .flat_map(|trigger| outcomes.map(|(outcome, status)| (trigger, outcome, status, true)))
        .chain([
            ("Schedule", "Failed", "Failure", false),
            ("Webhook", "Failed", "Failure", false),
        ]);
    for (index, (trigger, outcome, activity_status, notify)) in cases.enumerate() {
        if index > 0 {
            match trigger {
                "Schedule" => assert!(
                    store
                        .enqueue_scheduled_backup(
                            policies[0].id,
                            scheduled_minute + Duration::minutes(index as i64 + 2)
                        )
                        .await
                        .unwrap()
                ),
                "Webhook" => {
                    store
                        .enqueue_webhook(policies[0].id, &webhook_config)
                        .await
                        .unwrap();
                }
                _ => {
                    store
                        .enqueue_backup(actor, policies[0].id, trigger, None)
                        .await
                        .unwrap();
                }
            }
        }
        let claim = store
            .claim_backup(Utc::now() - Duration::minutes(5))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claim.run.trigger, trigger);
        sqlx::query("UPDATE backuppolicies SET alertonfailure=$2 WHERE id=$1")
            .bind(claim.policy.id)
            .bind(notify)
            .execute(&pool)
            .await
            .unwrap();
        let mut result = success_result("outcome", None);
        result.status = outcome.parse().unwrap();
        result.snapshot_availability = citadel_backups::BackupSnapshotAvailability::Missing;
        result.error_message = Some("Test outcome".into());
        if outcome == "Interrupted" && trigger == "Manual" {
            result.error_code = Some("LeaseLost".into());
        } else if outcome == "Interrupted" {
            citadel_adapters::persistence::postgres::maintenance::recover_on_startup(&pool)
                .await
                .unwrap();
            citadel_adapters::persistence::postgres::maintenance::recover_on_startup(&pool)
                .await
                .unwrap();
        }
        store.finish_backup(&claim, &result).await.unwrap();
        store.finish_backup(&claim, &result).await.unwrap();
        assert_run_activities(&pool, &claim.run, outcome, activity_status, true).await;
        let expected = i64::from(
            matches!(trigger, "Schedule" | "Webhook") && notify && activity_status == "Failure",
        );
        assert_backup_alert_count(&pool, claim.run.id, expected).await;
        if outcome == "Interrupted" {
            release_interrupted_fixture(&pool, &claim, trigger == "Manual").await;
        }
    }

    let alerts =
        citadel_adapters::persistence::postgres::alerts::PostgresAlertRepository::new(pool.clone());
    let owner = Uuid::now_v7();
    while alerts.process_pending_observation(owner).await.unwrap() {}
    assert!(!alerts.process_pending_observation(owner).await.unwrap());
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM alertevents WHERE type='BackupRunFailed' AND resourceid=ANY($1)",
    )
    .bind(policies.iter().map(|p| p.id).collect::<Vec<_>>())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        count, 8,
        "only scheduled and webhook failures, timeouts, interruptions and rejections produce alerts"
    );

    let webhook_run = store
        .enqueue_webhook(policies[0].id, &webhook_config)
        .await
        .unwrap();
    assert_eq!(webhook_run.triggered_by_actor_id, SYSTEM_ACTOR_ID);
    assert_eq!(webhook_run.trigger, "Webhook");
    assert!(store.cancel_backup(webhook_run.id).await.unwrap());
    assert_run_activities(&pool, &webhook_run, "Cancelled", "Warning", false).await;

    sqlx::query("DELETE FROM activityevents WHERE resourceid=ANY($1)")
        .bind(policies.iter().map(|policy| policy.id).collect::<Vec<_>>())
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("DELETE FROM backuprunlogs WHERE backuprunid IN (SELECT id FROM backupruns WHERE backuprepositoryid=$1)").bind(repository.id).execute(&pool).await.unwrap();
    sqlx::query("DELETE FROM backuprepositoryleases WHERE backuprepositoryid=$1")
        .bind(repository.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM backuprestoreruns WHERE id IN ($1,$2)")
        .bind(restore.run.id)
        .bind(waiting.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM backupruns WHERE backuprepositoryid=$1")
        .bind(repository.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM resourcetags WHERE resourcetype='BackupPolicy' AND resourceid=ANY($1)",
    )
    .bind(policies.iter().map(|policy| policy.id).collect::<Vec<_>>())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM backuppolicies WHERE backuprepositoryid=$1")
        .bind(repository.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tags WHERE id=$1")
        .bind(tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM backuprepositories WHERE id=$1")
        .bind(repository.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM secretdefinitions WHERE id=$1")
        .bind(secret)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actorroles WHERE actorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
}

// These activity fixtures never dispatch a helper. Exercise production owner
// recovery before another run on the same repository.
async fn release_interrupted_fixture(
    pool: &sqlx::PgPool,
    claim: &citadel_backups::BackupClaim,
    lease_lost: bool,
) {
    let retained: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM backuprepositoryleases WHERE ownerrunid=$1 AND attemptid=$2",
    )
    .bind(claim.run.id)
    .bind(claim.attempt_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(retained, 1);
    let external: i64 =
        sqlx::query_scalar("SELECT count(*) FROM dataexecutorreservations WHERE ownerid=$1")
            .bind(claim.run.id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(external, 0);
    use citadel_backups::BackupDataAdmission;
    let admission=citadel_adapters::persistence::postgres::backups::data_admission::PostgresBackupDataAdmission::new(pool.clone());
    let policy_state = || {
        sqlx::query_scalar::<_, String>("SELECT controlstate::text FROM backuppolicies WHERE id=$1")
            .bind(claim.run.backup_policy_id)
            .fetch_one(pool)
    };
    let mut listener = sqlx::postgres::PgListener::connect_with(pool)
        .await
        .unwrap();
    listener.listen("citadel_resource_recovery").await.unwrap();
    if lease_lost {
        assert_eq!(policy_state().await.unwrap(), "Processing");
    }
    assert!(admission.pending_cleanup(None).await.unwrap().is_empty());
    let notification = tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(notification.payload(), "backup");
    assert_eq!(policy_state().await.unwrap(), "Idle");
    assert!(admission.pending_cleanup(None).await.unwrap().is_empty());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), listener.recv())
            .await
            .is_err()
    );
    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM backuprepositoryleases WHERE ownerrunid=$1")
            .bind(claim.run.id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        remaining, 0,
        "unstarted interrupted owner is released by production recovery"
    );
}

async fn edge_failure_cleans_helper_on_the_exact_node(
    pool: &sqlx::PgPool,
    executor: DockerResticBackupExecutor,
    claim: &citadel_backups::BackupClaim,
    platform: Uuid,
) {
    use citadel_adapters::connectors::edge::EdgeRegistry;
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_contracts::citadel::{
        containers::v1::{
            CreateContainerRequest, CreateContainerResponse, ExecBinaryRequest, ExecExit,
            ExecServerMessage, exec_server_message,
        },
        edge::v1::{EdgeCommandKind, core_envelope},
        shared_models::v1::{PlatformInfoResponse, VolumeResponse},
        volumes::v1::{InspectVolumeRequest, inspect_volume_request},
    };
    use prost::Message;
    let mut claim = claim.clone();
    // Protocol-only fixture uses a real maintenance lease, not a synthetic run.
    claim.run.id = Uuid::now_v7();
    claim.attempt_id = claim.run.id;
    claim.repository =
        executor_repository(pool, &claim.repository, claim.run.id, claim.attempt_id).await;
    let registry = EdgeRegistry::default();
    let (_wrong, mut wrong_outbound) = registry
        .register(
            EdgeTarget::node(platform, "node-one".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let (selected, mut outbound) = registry
        .register(
            EdgeTarget::node(platform, "node-two".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let executor = executor.with_edge(registry);
    let plan = BackupSourcePlan {
        display_name: "fixture".into(),
        items: vec![BackupSourceItem::new(
            platform,
            "volume-one".into(),
            Some("node-two".into()),
            None,
        )],
        warnings: vec![],
        local_directory: None,
    };
    let cancellation = CancellationToken::new();
    let run = executor.backup(&claim, &plan, &cancellation);
    let agent = async {
        let mut probing = true;
        for kind in [
            EdgeCommandKind::ImageCheckBuildHost,
            EdgeCommandKind::ImageReserveData,
            EdgeCommandKind::PlatformGetInfo,
            EdgeCommandKind::ContainerCreate,
            EdgeCommandKind::ContainerStart,
            EdgeCommandKind::ContainerExecBinary,
            EdgeCommandKind::ContainerDelete,
            EdgeCommandKind::VolumeInspect,
            EdgeCommandKind::PlatformGetInfo,
            EdgeCommandKind::ContainerCreate,
            EdgeCommandKind::ContainerStart,
            EdgeCommandKind::ContainerDelete,
            EdgeCommandKind::ImageReconcileData,
        ] {
            let message = tokio::time::timeout(std::time::Duration::from_secs(5), outbound.recv())
                .await
                .unwrap()
                .unwrap();
            let id = Uuid::parse_str(&message.command_id).unwrap();
            let Some(core_envelope::Body::Command(command)) = message.body else {
                panic!("expected command")
            };
            assert_eq!(command.node_id, "node-two");
            assert_eq!(command.kind, kind as i32);
            admission_response(&selected, id, kind, platform);
            if kind == EdgeCommandKind::PlatformGetInfo {
                selected.output(
                    id,
                    PlatformInfoResponse {
                        agent_runtime_image: "citadel-agent:installed-on-node-two".into(),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
            }
            if kind == EdgeCommandKind::ContainerExecBinary {
                let request = ExecBinaryRequest::decode(command.payload.as_slice()).unwrap();
                assert_eq!(request.cmd, ["restic", "cat", "config"]);
                assert_eq!(request.env["RESTIC_PASSWORD"], "fixture-password");
                selected.output(
                    id,
                    ExecServerMessage {
                        msg: Some(exec_server_message::Msg::Exit(ExecExit { exit_code: 0 })),
                    }
                    .encode_to_vec(),
                );
            }
            if kind == EdgeCommandKind::VolumeInspect {
                probing = false;
                let request = InspectVolumeRequest::decode(command.payload.as_slice()).unwrap();
                assert_eq!(request.name, "volume-one");
                assert_eq!(
                    request.observation,
                    inspect_volume_request::Observation::Metadata as i32
                );
                selected.output(
                    id,
                    VolumeResponse {
                        name: request.name,
                        driver: "local".into(),
                        scope: "local".into(),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
            }
            if kind == EdgeCommandKind::ContainerCreate {
                let request = CreateContainerRequest::decode(command.payload.as_slice()).unwrap();
                if probing {
                    assert!(request.mounts.is_empty());
                } else {
                    assert_eq!(request.mounts.len(), 1);
                    assert_eq!(request.mounts[0].source.as_deref(), Some("volume-one"));
                    assert_eq!(request.mounts[0].read_only, Some(true));
                }
                assert_eq!(request.image_id, "citadel-agent:installed-on-node-two");
                assert!(!request.cap_add.iter().any(|cap| cap == "CHOWN"));
                selected.output(
                    id,
                    CreateContainerResponse {
                        container_id: "helper-on-node-two".into(),
                    }
                    .encode_to_vec(),
                );
            }
            selected.complete(id, probing || kind != EdgeCommandKind::ContainerStart);
        }
    };
    let (result, ()) = tokio::join!(run, agent);
    assert_eq!(result.status, citadel_backups::BackupRunStatus::Failed);
    assert_eq!(result.items.len(), 1);
    assert_eq!(
        result.items[0].status,
        citadel_backups::BackupRunItemStatus::Failed
    );
    assert!(wrong_outbound.try_recv().is_err());
    assert_eq!(selected.pending_count(), 0);
    release_executor_repository(pool, claim.repository.id, claim.run.id).await;
}

// Verify that restore resolves the saved snapshot root across connectors.
// The peer validates canonical Agent commands, not a real Restic installation.
async fn edge_restore_uses_the_saved_snapshot_root(
    pool: &sqlx::PgPool,
    backup: &citadel_backups::BackupClaim,
    platform: Uuid,
) {
    use citadel_adapters::connectors::edge::EdgeRegistry;
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_backups::{BackupRestoreRun, BackupSecretResolver, RestoreClaim};
    use citadel_contracts::citadel::{
        containers::v1::{
            CreateContainerRequest, CreateContainerResponse, ExecBinaryRequest, ExecExit,
            ExecOutput, ExecServerMessage, ListContainersResponse, exec_server_message,
        },
        edge::v1::{EdgeCommandKind as Kind, core_envelope},
        shared_models::v1::{PlatformInfoResponse, VolumeResponse},
        volumes::v1::{CreateVolumeRequest, InspectVolumeRequest, inspect_volume_request},
    };
    use futures_util::future::BoxFuture;
    use prost::Message;
    use zeroize::Zeroizing;
    struct Password;
    impl BackupSecretResolver for Password {
        fn resolve(
            &self,
            _: Uuid,
            _repository_id: Uuid,
        ) -> BoxFuture<'_, Result<Zeroizing<String>, citadel_backups::BackupError>> {
            Box::pin(async { Ok(Zeroizing::new("fixture-password".into())) })
        }
    }
    for root in ["/data", "/source", "/unexpected"] {
        let registry = EdgeRegistry::default();
        let (_wrong, mut other) = registry
            .register(
                EdgeTarget::node(platform, "source-node".into()),
                Uuid::now_v7(),
            )
            .unwrap();
        let (session, mut receiver) = registry
            .register(
                EdgeTarget::node(platform, "restore-node".into()),
                Uuid::now_v7(),
            )
            .unwrap();
        let executor = DockerResticBackupExecutor::new(
            citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
            "docker-must-not-run",
            "restic:test",
            Arc::new(Password),
            4096,
            pool.clone(),
        )
        .with_edge(registry);
        let snapshot = "a".repeat(64);
        let mut repository = backup.repository.clone();
        repository.repository_type = "S3Compatible".into();
        repository.spec = serde_json::from_value(json!({"$type":"S3Compatible", "endpoint":"http://s3.test", "bucket":"backups",
            "accessKeySecretId":Uuid::now_v7(), "secretKeySecretId":Uuid::now_v7(), "allowInsecureHttp":true})).unwrap();
        let mut source = backup.run.clone();
        source.restic_snapshot_id = Some(snapshot.clone());
        let mut claim = RestoreClaim {
            attempt_id: Uuid::now_v7(),
            repository,
            source,
            source_item: None,
            run: BackupRestoreRun {
                id: Uuid::now_v7(),
                backup_run_id: backup.run.id,
                backup_repository_id: backup.repository.id,
                source_backup_run_item_id: None,
                target_platform_id: platform,
                target_docker_node_id: Some("restore-node".into()),
                target_volume_name: "target".into(),
                target_host_path: None,
                overwrite_existing: false,
                status: citadel_backups::BackupRestoreStatus::Running,
                queued_at: Utc::now(),
                started_at: Some(Utc::now()),
                completed_at: None,
                exit_code: None,
                error_code: None,
                error_message: None,
                triggered_by_actor_id: SYSTEM_ACTOR_ID,
            },
        };
        claim.attempt_id = claim.run.id;
        let stored =
            executor_repository(pool, &backup.repository, claim.run.id, claim.attempt_id).await;
        claim.repository.id = stored.id;
        let cancellation = CancellationToken::new();
        let peer = async {
            // Snapshot metadata is read without mounting the destination. Only
            // a valid root permits destination allocation and writable access.
            let mut kinds = vec![
                Kind::ImageCheckBuildHost,
                Kind::ImageReserveData,
                Kind::PlatformGetInfo,
                Kind::ContainerCreate,
                Kind::ContainerStart,
                Kind::ContainerExecBinary,
                Kind::ContainerDelete,
            ];
            if root != "/unexpected" {
                kinds.extend([
                    Kind::VolumeInspect,
                    Kind::VolumeCreate,
                    Kind::PlatformGetInfo,
                    Kind::ContainerCreate,
                    Kind::VolumeInspect,
                    Kind::ContainerList,
                    Kind::ContainerStart,
                    Kind::ContainerExecBinary,
                    Kind::ContainerDelete,
                ]);
            }
            kinds.push(Kind::ImageReconcileData);
            let mut volume = VolumeResponse::default();
            let mut metadata = true;
            for kind in kinds {
                let envelope =
                    tokio::time::timeout(std::time::Duration::from_secs(5), receiver.recv())
                        .await
                        .unwrap()
                        .unwrap();
                let id = Uuid::parse_str(&envelope.command_id).unwrap();
                let Some(core_envelope::Body::Command(command)) = envelope.body else {
                    panic!("expected command");
                };
                assert_eq!(command.kind, kind as i32);
                assert_eq!(command.node_id, "restore-node");
                admission_response(&session, id, kind, platform);
                match kind {
                    Kind::PlatformGetInfo => {
                        session.output(
                            id,
                            PlatformInfoResponse {
                                agent_runtime_image: if root == "/data" {
                                    String::new()
                                } else {
                                    "citadel-agent:installed-on-restore-node".into()
                                },
                                ..Default::default()
                            }
                            .encode_to_vec(),
                        );
                    }
                    Kind::VolumeInspect if volume.name.is_empty() => {
                        let request =
                            InspectVolumeRequest::decode(command.payload.as_slice()).unwrap();
                        assert_eq!(request.name, "target");
                        assert_eq!(
                            request.observation,
                            inspect_volume_request::Observation::Metadata as i32
                        );
                        session.fail(id, "not_found");
                        continue;
                    }
                    Kind::VolumeCreate => {
                        let request =
                            CreateVolumeRequest::decode(command.payload.as_slice()).unwrap();
                        assert_eq!(request.name, "target");
                        assert_eq!(request.driver, "local");
                        assert_eq!(request.labels["citadel.platform-id"], platform.to_string());
                        assert_eq!(
                            request.labels["citadel.backup.restoreRunId"],
                            claim.run.id.to_string()
                        );
                        volume = VolumeResponse {
                            name: request.name,
                            driver: request.driver,
                            scope: "local".into(),
                            labels: request.labels,
                            ..Default::default()
                        };
                        session.output(id, volume.encode_to_vec());
                    }
                    Kind::VolumeInspect => {
                        session.output(id, volume.encode_to_vec());
                    }
                    Kind::ContainerList => {
                        session.output(id, ListContainersResponse::default().encode_to_vec());
                    }
                    Kind::ContainerCreate => {
                        let request =
                            CreateContainerRequest::decode(command.payload.as_slice()).unwrap();
                        assert_eq!(
                            request.image_id,
                            if root == "/data" {
                                "restic:test"
                            } else {
                                "citadel-agent:installed-on-restore-node"
                            }
                        );
                        if metadata {
                            assert!(
                                request.mounts.is_empty(),
                                "metadata cannot mount the target"
                            );
                        } else {
                            assert_eq!(request.mounts[0].source.as_deref(), Some("target"));
                            assert_eq!(
                                request.mounts[0].target.as_deref(),
                                Some(format!("/target{root}").as_str())
                            );
                            assert!(request.cap_add.iter().any(|cap| cap == "CHOWN"));
                        }
                        session.output(
                            id,
                            CreateContainerResponse {
                                container_id: if metadata {
                                    "metadata-helper"
                                } else {
                                    "restore-helper"
                                }
                                .into(),
                            }
                            .encode_to_vec(),
                        );
                    }
                    Kind::ContainerExecBinary => {
                        let request =
                            ExecBinaryRequest::decode(command.payload.as_slice()).unwrap();
                        assert_eq!(
                            request.container_id,
                            if metadata {
                                "metadata-helper"
                            } else {
                                "restore-helper"
                            }
                        );
                        assert_eq!(request.env["RESTIC_PASSWORD"], "fixture-password");
                        if metadata {
                            assert_eq!(request.cmd, ["restic", "snapshots", "--json", &snapshot]);
                            session.output(
                                id,
                                ExecServerMessage {
                                    msg: Some(exec_server_message::Msg::Output(ExecOutput {
                                        data: serde_json::to_vec(
                                            &json!([{"id":snapshot, "paths":[root]}]),
                                        )
                                        .unwrap(),
                                        stream: 0,
                                    })),
                                }
                                .encode_to_vec(),
                            );
                        } else {
                            assert_eq!(
                                request.cmd,
                                [
                                    "restic", "restore", &snapshot, "--target", "/target",
                                    "--delete"
                                ]
                            );
                        }
                        metadata = false;
                        session.output(
                            id,
                            ExecServerMessage {
                                msg: Some(exec_server_message::Msg::Exit(ExecExit {
                                    exit_code: 0,
                                })),
                            }
                            .encode_to_vec(),
                        );
                    }
                    _ => {}
                }
                session.complete(id, true);
            }
        };
        let (result, ()) = tokio::join!(executor.restore(&claim, &cancellation), peer);
        assert_eq!(
            result.status,
            if root == "/unexpected" {
                citadel_backups::BackupRestoreStatus::Failed
            } else {
                citadel_backups::BackupRestoreStatus::Succeeded
            }
        );
        assert!(
            other.try_recv().is_err(),
            "the source node must not receive restore commands"
        );
        assert_eq!(session.pending_count(), 0);
        release_executor_repository(pool, claim.repository.id, claim.run.id).await;
    }
}

fn success_result(marker: &str, item_id: Option<Uuid>) -> BackupExecutionResult {
    let snapshot = marker.repeat(64);
    BackupExecutionResult {
        retention_succeeded: true,
        status: citadel_backups::BackupRunStatus::Succeeded,
        snapshot_availability: citadel_backups::BackupSnapshotAvailability::Available,
        restic_snapshot_id: Some(snapshot.clone()),
        parent_snapshot_id: None,
        files_processed: Some(1),
        bytes_processed: Some(1),
        bytes_added: Some(1),
        exit_code: Some(0),
        error_code: None,
        error_message: None,
        warnings: vec![],
        logs: vec![],
        items: item_id
            .map(|id| BackupRunItemResult {
                id,
                status: citadel_backups::BackupRunItemStatus::Succeeded,
                restic_snapshot_id: Some(snapshot),
                parent_snapshot_id: None,
                files_processed: Some(1),
                bytes_processed: Some(1),
                bytes_added: Some(1),
                exit_code: Some(0),
                error_code: None,
                error_message: None,
            })
            .into_iter()
            .collect(),
    }
}

async fn lease_durations(pool: &sqlx::PgPool, owner: Uuid) -> (f64, f64) {
    sqlx::query_as("SELECT (SELECT EXTRACT(EPOCH FROM expiresat-createdat)::float8 FROM backuprepositoryleases WHERE ownerrunid=$1), (SELECT EXTRACT(EPOCH FROM expiresat-createdat)::float8 FROM backupsourceleases WHERE ownerrunid=$1)")
        .bind(owner).fetch_one(pool).await.unwrap()
}

async fn assert_run_activities(
    pool: &sqlx::PgPool,
    run: &citadel_backups::BackupRun,
    outcome: &str,
    activity_status: &str,
    started: bool,
) {
    let events: Vec<(String, String, Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT eventtype,status,resourceid,createdbyactorid,info FROM activityevents WHERE info::jsonb->>'RunId'=$1 ORDER BY createdat,id",
    ).bind(run.id.to_string()).fetch_all(pool).await.unwrap();
    let mut expected = vec![("BackupRunQueued", "Information")];
    if started {
        expected.push(("BackupRunStarted", "Information"));
    }
    expected.push(("BackupRunCompleted", activity_status));
    assert_eq!(
        events
            .iter()
            .map(|event| (event.0.as_str(), event.1.as_str()))
            .collect::<Vec<_>>(),
        expected
    );
    for event in &events {
        assert_eq!(event.2, run.backup_policy_id);
        assert_eq!(event.3, run.triggered_by_actor_id);
        let info: serde_json::Value = serde_json::from_str(&event.4).unwrap();
        assert_eq!(info["$type"], event.0);
        assert_eq!(info["Trigger"], run.trigger);
    }
    let info: serde_json::Value = serde_json::from_str(&events.last().unwrap().4).unwrap();
    assert_eq!(info["Status"], outcome);
    assert_eq!(info["DurationMs"].is_number(), started);
}

async fn assert_backup_alert_count(pool: &sqlx::PgPool, run: Uuid, expected: i64) {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM alertobservations WHERE payload->>'alert_type'='BackupRunFailed' AND payload->'info'->>'RunId'=$1")
        .bind(run.to_string()).fetch_one(pool).await.unwrap();
    assert_eq!(count, expected, "failure observation count for run {run}");
}

async fn executor_repository(
    pool: &sqlx::PgPool,
    base: &citadel_backups::BackupRepository,
    owner: Uuid,
    attempt: Uuid,
) -> citadel_backups::BackupRepository {
    let store = PostgresBackupPersistence::new(pool.clone());
    let repo = store
        .create_repository(
            ActorId::new(SYSTEM_ACTOR_ID),
            &BackupRepositoryConfiguration {
                name: format!("executor-fixture-{}", Uuid::now_v7()),
                spec: base.spec.clone(),
                password_secret_id: base.password_secret_id,
            },
        )
        .await
        .unwrap();
    assert!(
        store
            .acquire_repository_operation(
                repo.id,
                owner,
                "Check",
                Utc::now() + Duration::minutes(5)
            )
            .await
            .unwrap()
    );
    sqlx::query("UPDATE backuprepositoryleases SET attemptid=$2 WHERE backuprepositoryid=$1 AND ownerrunid=$3").bind(repo.id).bind(attempt).bind(owner).execute(pool).await.unwrap();
    repo
}
async fn release_executor_repository(pool: &sqlx::PgPool, repo: Uuid, owner: Uuid) {
    let retained: i64 =
        sqlx::query_scalar("SELECT count(*) FROM dataexecutorreservations WHERE repositoryid=$1")
            .bind(repo)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(retained, 0, "the protocol peer confirmed cleanup");
    PostgresBackupPersistence::new(pool.clone())
        .release_repository_operation(repo, owner)
        .await
        .unwrap();
    sqlx::query("DELETE FROM backuprepositories WHERE id=$1")
        .bind(repo)
        .execute(pool)
        .await
        .unwrap();
}
fn admission_response(
    session: &citadel_adapters::connectors::edge::EdgeSession,
    id: Uuid,
    kind: citadel_contracts::citadel::edge::v1::EdgeCommandKind,
    platform: Uuid,
) {
    use citadel_contracts::citadel::{edge::v1::EdgeCommandKind as Kind, images::v1::*};
    use prost::Message;
    match kind {
        Kind::ImageCheckBuildHost => {
            session.output(
                id,
                CheckBuildHostResponse {
                    available: true,
                    docker_daemon_id: format!("fixture-{platform}"),
                    admission_authority_id: platform.to_string(),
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
            session.output(
                id,
                DataAdmissionResponse {
                    admission: BuildAdmissionResult::BuildAdmissionAccepted as i32,
                }
                .encode_to_vec(),
            );
        }
        Kind::ImageReconcileData => {
            session.output(
                id,
                ReconcileBuildResponse {
                    state: BuildCleanupState::BuildCleanupConfirmed as i32,
                }
                .encode_to_vec(),
            );
        }
        _ => {}
    }
}
