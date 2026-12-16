use chrono::{Duration, Utc};
use citadel_activities::{
    ActivityAccess, ActivityFilter, ActivityQueryStore, ActivityResourceType,
};
use citadel_adapters::persistence::postgres::updates::{
    can_initialize_registration, check_startup_updates, set_registration_deferred,
    startup_update_owned,
};
use citadel_adapters::persistence::postgres::{
    activities::store::PostgresActivityStore, updates::PostgresUpdateRepository,
};
use citadel_database::MigrationRunner;
use citadel_identity::{
    ADMIN_ROLE_ID, ActorPrincipal, AuthenticatedPrincipalType, MfaPolicy, SYSTEM_ACTOR_ID,
};
use citadel_instance::{InstanceRepository, PatchInstallationSettings};
use citadel_primitives::{ActorId, PatchField};
use citadel_updates::*;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

#[path = "instance_updates/acceptance.rs"]
mod acceptance;
#[path = "instance_updates/drain.rs"]
mod drain;
#[path = "instance_updates/ownership.rs"]
mod ownership;

#[tokio::test]
#[ignore = "requires a disposable CITADEL_UPDATE_TEST_DATABASE_URL (database name citadel_update_test_*)"]
async fn database_engine_version_comes_from_the_connected_server() {
    let url = std::env::var("CITADEL_UPDATE_TEST_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_update_test_")
    );
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let repo = PostgresUpdateRepository::new(pool.clone());
    let version = repo.database_version().await.unwrap();
    assert!((100_000..1_000_000).contains(&version));
    // Closing the connected database must not return a cached image/build version.
    pool.close().await;
    assert!(repo.database_version().await.is_err());
}

#[tokio::test]
#[ignore = "requires a fresh disposable CITADEL_UPDATE_TEST_DATABASE_URL (database name citadel_update_test_*)"]
async fn update_state_activities_and_receipts_commit_atomically() {
    let url = std::env::var("CITADEL_UPDATE_TEST_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_update_test_")
    );
    let pool = PgPoolOptions::new()
        .max_connections(6)
        .connect(&url)
        .await
        .unwrap();
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT to_regclass('public.users') IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap(),
        "fixture requires a fresh database"
    );
    check_startup_updates(&pool, None).await.unwrap();
    assert!(!startup_update_owned(&pool).await.unwrap());
    assert!(can_initialize_registration(&pool).await.unwrap());
    assert!(
        check_startup_updates(&pool, Some(Uuid::now_v7()))
            .await
            .is_err()
    );
    check_interrupted_first_install(&pool).await;
    MigrationRunner::migrate(&url).await.unwrap();
    check_startup_updates(&pool, None).await.unwrap();
    assert!(!startup_update_owned(&pool).await.unwrap());
    assert!(can_initialize_registration(&pool).await.unwrap());
    use citadel_adapters::persistence::postgres::updates::read_instance_identity;
    assert!(read_instance_identity(&pool).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM citadelinstanceidentity")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    set_registration_deferred(&pool, true).await.unwrap();
    check_registration_history(&pool).await;
    let actor = UpdateActor {
        subject_id: Uuid::now_v7(),
        actor_id: ActorId::new(Uuid::now_v7()),
    };
    let instance = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(actor.actor_id.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdat,createdbyactorid,email,name,password) VALUES($1,$2,CURRENT_TIMESTAMP,$3,'update-test@example.test','update-test',NULL)").bind(actor.subject_id).bind(actor.actor_id.value()).bind(SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(actor.actor_id.value())
        .bind(ADMIN_ROLE_ID)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO citadelinstanceidentity(id,instanceid,createdat) VALUES(1,$1,CURRENT_TIMESTAMP)").bind(instance).execute(&pool).await.unwrap();
    assert!(read_instance_identity(&pool).await.is_err());
    sqlx::query("UPDATE instancesetupstates SET initializedat=CURRENT_TIMESTAMP,initialadministratoractorid=$1 WHERE id=1").bind(actor.actor_id.value()).execute(&pool).await.unwrap();
    assert_eq!(read_instance_identity(&pool).await.unwrap(), instance);
    assert!(can_initialize_registration(&pool).await.unwrap());
    set_registration_deferred(&pool, false).await.unwrap();
    assert!(!can_initialize_registration(&pool).await.unwrap());
    assert!(set_registration_deferred(&pool, true).await.is_err());
    check_startup_updates(&pool, Some(instance)).await.unwrap();
    assert!(
        check_startup_updates(&pool, Some(Uuid::now_v7()))
            .await
            .is_err()
    );
    let repo = PostgresUpdateRepository::new(pool.clone());
    let release = ReleaseNotice {
        version: "0.1.2".into(),
        release_url: "https://github.com/Citadel-P/Citadel/releases/tag/v0.1.2".into(),
    };
    let checks = futures_util::future::join_all(
        (0..12).map(|_| repo.record_check(Ok(Some(&release)), Utc::now())),
    )
    .await;
    assert_eq!(
        checks.into_iter().filter(|r| *r.as_ref().unwrap()).count(),
        1
    );
    assert_eq!(count(&pool, "UpdateDiscovered").await, 1);
    repo.record_check(
        Err("must not persist credentials or transport output"),
        Utc::now(),
    )
    .await
    .unwrap();
    let status = repo.checks().await.unwrap();
    assert_eq!(status.available, Some(release.clone()));
    assert!(status.last_success.is_some());
    assert!(!status.error.unwrap().contains("credentials"));

    let now = Utc::now();
    let source = CoreIdentity {
        version: "0.1.1".into(),
        image: format!("ghcr.io/citadel-p/citadel@sha256:{}", "a".repeat(64)),
        catalog_sha256: MigrationRunner::catalog_sha256().unwrap(),
        architecture: "amd64".into(),
    };
    let plan = UpdatePlan {
        database: None,
        id: Uuid::now_v7(),
        instance_id: instance,
        target: CoreIdentity {
            version: "0.1.2".into(),
            image: format!("ghcr.io/citadel-p/citadel@sha256:{}", "c".repeat(64)),
            ..source.clone()
        },
        helper_image: source.image.clone(),
        source,
        configuration_sha256: "d".repeat(64),
        registration_id: Uuid::now_v7(),
        reviewed_at: now,
        expires_at: now + Duration::minutes(10),
        checkpoint_directory: "/private/fixture/checkpoints".into(),
        agent_requirements: vec![],
    };
    UpdateRepository::save_review(&repo, actor, &plan)
        .await
        .unwrap();
    sqlx::query("UPDATE actors SET isenabled=FALSE WHERE id=$1")
        .bind(actor.actor_id.value())
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        repo.claim(actor, &plan, Uuid::now_v7(), now).await,
        Err(UpdateError::Forbidden)
    ));
    sqlx::query("UPDATE actors SET isenabled=TRUE WHERE id=$1")
        .bind(actor.actor_id.value())
        .execute(&pool)
        .await
        .unwrap();

    sqlx::raw_sql("CREATE FUNCTION reject_update_activity() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.eventtype='InstanceUpdateStarted' THEN RAISE EXCEPTION 'fixture activity failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER reject_update_activity BEFORE INSERT ON activityevents FOR EACH ROW EXECUTE FUNCTION reject_update_activity();").execute(&pool).await.unwrap();
    assert!(repo.claim(actor, &plan, Uuid::now_v7(), now).await.is_err());
    assert!(repo.active().await.unwrap().is_none());
    assert_eq!(count(&pool, "InstanceUpdateStarted").await, 0);
    sqlx::raw_sql("DROP TRIGGER reject_update_activity ON activityevents; DROP FUNCTION reject_update_activity();").execute(&pool).await.unwrap();
    let key = Uuid::now_v7();
    let claims =
        futures_util::future::join_all((0..8).map(|_| repo.claim(actor, &plan, key, now))).await;
    let operation = claims[0].as_ref().unwrap().0.clone();
    assert_eq!(
        claims
            .iter()
            .filter(|claim| claim.as_ref().unwrap().1)
            .count(),
        1
    );
    assert!(check_startup_updates(&pool, None).await.is_err());
    for claim in claims {
        assert_eq!(claim.unwrap().0, operation);
    }
    assert!(repo.claim(actor, &plan, Uuid::now_v7(), now).await.is_err());
    assert_eq!(count(&pool, "InstanceUpdateStarted").await, 1);
    drain::verify_owned_drain_observations(&pool, &repo, &operation).await;
    let mut journal = UpdateJournal {
        protocol: UPDATE_PROTOCOL,
        history: vec![operation.clone()],
        operation,
        helper_container_id: "fixture-helper".into(),
        verified_target: None,
        completion_acknowledged: false,
        maintenance_released: false,
    };
    for phase in [
        UpdatePhase::Draining,
        UpdatePhase::BackingUp,
        UpdatePhase::ReplacingCore,
        UpdatePhase::Verifying,
        UpdatePhase::Succeeded,
    ] {
        if phase == UpdatePhase::ReplacingCore {
            journal.operation.checkpoint = Some("fixture-checkpoint".into());
        }
        journal
            .operation
            .advance(journal.operation.revision, phase, Utc::now())
            .unwrap();
        journal.history.push(journal.operation.clone());
        if phase == UpdatePhase::Verifying {
            acceptance::verify_target_acceptance(&pool, &journal, actor.subject_id).await;
        }
    }
    assert!(repo.import(&journal).await.is_err());
    journal.verified_target = Some(plan.target.clone());
    let uncommitted = CompletionReceipt {
        instance_id: journal.operation.instance_id,
        operation_id: journal.operation.id,
        fence: journal.operation.fence,
        revision: journal.operation.revision,
        target: plan.target.clone(),
    };
    assert!(
        citadel_adapters::persistence::postgres::updates::check_committed_update_receipt(
            &pool,
            &journal,
            &uncommitted
        )
        .await
        .is_err()
    );
    ownership::verify_reconciliation_ownership(&pool, &repo, &journal).await;
    // Outcome, revision, receipt and Activities must still be one transaction.
    sqlx::raw_sql("CREATE FUNCTION reject_update_completion() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.eventtype='InstanceUpdateCompleted' THEN RAISE EXCEPTION 'fixture completion failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER reject_update_completion BEFORE INSERT ON activityevents FOR EACH ROW EXECUTE FUNCTION reject_update_completion();")
        .execute(&pool).await.unwrap();
    assert!(repo.import(&journal).await.is_err());
    assert_eq!(
        repo.active().await.unwrap(),
        journal.history.first().cloned()
    );
    assert_eq!(count(&pool, "InstanceUpdateCompleted").await, 0);
    sqlx::raw_sql("DROP TRIGGER reject_update_completion ON activityevents; DROP FUNCTION reject_update_completion();")
        .execute(&pool).await.unwrap();
    let receipt = repo.import(&journal).await.unwrap().unwrap();
    ownership::verify_reconciliation_ownership(&pool, &repo, &journal).await;
    citadel_adapters::persistence::postgres::updates::check_committed_update_receipt(
        &pool, &journal, &receipt,
    )
    .await
    .unwrap();
    let mut foreign_receipt = receipt.clone();
    foreign_receipt.fence = Uuid::now_v7();
    assert!(
        citadel_adapters::persistence::postgres::updates::check_committed_update_receipt(
            &pool,
            &journal,
            &foreign_receipt
        )
        .await
        .is_err()
    );
    assert!(
        repo.blockers(&journal.operation).await.is_err(),
        "a completed update must not enter drain again"
    );
    assert!(
        check_startup_updates(&pool, Some(instance)).await.is_err(),
        "terminal but unreleased ownership still blocks startup"
    );
    assert_eq!(repo.import(&journal).await.unwrap(), Some(receipt.clone()));
    assert_eq!(count(&pool, "InstanceUpdateCompleted").await, 1);
    assert!(repo.release(&journal, &plan.target).await.is_err());
    journal.completion_acknowledged = true;
    journal.maintenance_released = true;
    assert!(repo.release(&journal, &plan.source).await.is_err());
    repo.release(&journal, &plan.target).await.unwrap();
    assert_eq!(
        repo.previous(actor, key).await.unwrap(),
        Some(journal.operation.clone())
    );
    let mut expired_plan = plan.clone();
    expired_plan.expires_at = Utc::now() - Duration::seconds(1);
    sqlx::query("UPDATE instanceupdateplans SET expiresat=$2,plan=$3 WHERE id=$1")
        .bind(plan.id)
        .bind(expired_plan.expires_at)
        .bind(sqlx::types::Json(&expired_plan))
        .execute(&pool)
        .await
        .unwrap();
    assert!(repo.review(actor, plan.id).await.is_err());
    assert_eq!(
        repo.previous(actor, key).await.unwrap(),
        Some(journal.operation.clone())
    );
    sqlx::query("DELETE FROM instanceupdateplans WHERE id=$1")
        .bind(plan.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        repo.previous(actor, key).await.unwrap(),
        Some(journal.operation.clone())
    );
    let (replayed, created) = repo.claim(actor, &plan, key, Utc::now()).await.unwrap();
    UpdateRepository::save_review(&repo, actor, &plan)
        .await
        .unwrap();
    assert_eq!(replayed, journal.operation);
    assert!(!created);

    repo.release(&journal, &plan.target).await.unwrap();
    assert!(repo.active().await.unwrap().is_none());
    let mut completed_only = journal.clone();
    completed_only.completion_acknowledged = false;
    completed_only.maintenance_released = false;
    // Replaying a released terminal result must not write, even with identical values.
    sqlx::raw_sql("CREATE FUNCTION reject_released_update_changes() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NOT OLD.ownsinstallation THEN RAISE EXCEPTION 'released claim is read-only'; END IF; RETURN NEW; END $$; CREATE TRIGGER reject_released_update_changes BEFORE UPDATE ON instanceupdates FOR EACH ROW EXECUTE FUNCTION reject_released_update_changes();")
        .execute(&pool).await.unwrap();
    assert_eq!(
        repo.import(&completed_only).await.unwrap(),
        Some(receipt.clone())
    );
    repo.release(&journal, &plan.target).await.unwrap();
    assert!(
        citadel_adapters::persistence::postgres::updates::check_committed_update_receipt(
            &pool,
            &completed_only,
            &receipt
        )
        .await
        .is_err()
    );

    let instance_settings =
        citadel_adapters::persistence::postgres::instance::PostgresInstanceRepository::new(
            pool.clone(),
        );
    check_startup_updates(&pool, Some(instance)).await.unwrap();
    let principal = ActorPrincipal {
        subject_id: actor.subject_id,
        actor_id: actor.actor_id,
        name: "update-test".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec!["Admin".into()],
    };
    let patch = PatchInstallationSettings {
        update_checks_enabled: PatchField::Value(false),
        update_check_interval_hours: PatchField::Value(12),
        mfa_policy: PatchField::Value(MfaPolicy::RequiredForAdministrators),
        configuration: PatchField::Value(
            serde_json::from_value(serde_json::json!({"passwordMinimumLength":20})).unwrap(),
        ),
        ..Default::default()
    };
    instance_settings
        .patch_installation_settings(&principal, &patch, Utc::now())
        .await
        .unwrap();
    instance_settings
        .patch_installation_settings(&principal, &patch, Utc::now())
        .await
        .unwrap();
    assert_eq!(count(&pool, "UpdateChecksChanged").await, 1);
    assert_eq!(count(&pool, "InstanceConfigurationUpdated").await, 1);
    assert_eq!(count(&pool, "InstallationSettingsUpdated").await, 0);
    assert_eq!(
        instance_settings
            .installation_settings()
            .await
            .unwrap()
            .update_check_interval_hours,
        12
    );
    let frequency = PatchInstallationSettings {
        update_check_interval_hours: PatchField::Value(24),
        ..Default::default()
    };
    for _ in 0..2 {
        instance_settings
            .patch_installation_settings(&principal, &frequency, Utc::now())
            .await
            .unwrap();
    }
    assert_eq!(
        count(&pool, "UpdateChecksChanged").await,
        2,
        "frequency-only edits must record one activity"
    );
    assert_eq!(
        count(&pool, "InstanceConfigurationUpdated").await,
        1,
        "frequency must not create MFA history"
    );
    let settings = instance_settings.installation_settings().await.unwrap();
    assert_eq!(settings.update_check_interval_hours, 24);
    assert!(
        !settings.update_checks_enabled,
        "changing frequency must not enable checks"
    );
    let info: serde_json::Value = sqlx::query_scalar("SELECT info::jsonb FROM activityevents WHERE eventtype='UpdateChecksChanged' AND info::jsonb->>'UpdateCheckIntervalHours'='24'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(info["PreviousUpdateCheckIntervalHours"], 12);
    let info: serde_json::Value = sqlx::query_scalar(
        "SELECT info::jsonb FROM activityevents WHERE eventtype='InstanceConfigurationUpdated'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(info["PreviousMfaPolicy"], "Optional");
    assert_eq!(info["MfaPolicy"], "RequiredForAdministrators");
    let store = PostgresActivityStore::new(pool.clone());
    let scope = ActivityFilter {
        resource_type: Some(ActivityResourceType::Updates),
        ..Default::default()
    }
    .validated()
    .unwrap();
    let denied = ActivityAccess {
        actor_id: actor.actor_id,
        administrator: false,
    };
    assert_eq!(
        store
            .list_authorized(&denied, scope)
            .await
            .unwrap()
            .total_count,
        0
    );
    let id: Uuid = sqlx::query_scalar(
        "SELECT id FROM activityevents WHERE eventtype='InstanceUpdateCompleted'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(store.get_authorized(&denied, id).await.unwrap().is_none());
    let allowed = ActivityAccess {
        administrator: true,
        ..denied
    };
    assert!(store.get_authorized(&allowed, id).await.unwrap().is_some());
    let instance_scope = ActivityFilter {
        resource_type: Some(ActivityResourceType::Instance),
        resource_id: Some(instance),
        ..Default::default()
    }
    .validated()
    .unwrap();
    assert_eq!(
        store
            .list_authorized(&denied, instance_scope)
            .await
            .unwrap()
            .total_count,
        0
    );
    let activities = store
        .list_authorized(&allowed, instance_scope)
        .await
        .unwrap();
    assert_eq!(activities.total_count, 1);
    let instance_events: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, resourceid, createdbyactorid FROM activityevents WHERE resourcetype='Instance'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    for (activity_id, resource_id, actor_id) in instance_events {
        assert_eq!(resource_id, instance);
        assert_eq!(actor_id, actor.actor_id.value());
        assert!(
            store
                .get_authorized(&denied, activity_id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .get_authorized(&allowed, activity_id)
                .await
                .unwrap()
                .is_some()
        );
    }

    let attributed: Uuid =
        sqlx::query_scalar("SELECT createdbyactorid FROM activityevents WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(attributed, actor.actor_id.value());

    // Restart uses the same installation identity and transactional update exclusion.
    let restart = citadel_instance::InstanceRestartService::new(
        std::sync::Arc::new(instance_settings.clone()),
        std::sync::Arc::new(citadel_identity::SystemClock),
    );
    let boot = restart.status(&principal).await.unwrap().boot_id;
    assert!(
        restart.request(&principal, boot).await.is_err(),
        "startup must acknowledge before admitting restart"
    );
    restart.complete_startup().await.unwrap();
    assert!(restart.request(&principal, Uuid::now_v7()).await.is_err());
    let mut denied_principal = principal.clone();
    denied_principal.roles.clear();
    assert!(restart.request(&denied_principal, boot).await.is_err());
    sqlx::query("ALTER TABLE activityevents ADD CONSTRAINT reject_restart_test CHECK(eventtype <> 'InstanceRestarted') NOT VALID").execute(&pool).await.unwrap();
    assert!(restart.request(&principal, boot).await.is_err());
    assert!(
        !restart.pending().await.unwrap(),
        "audit failure must roll back restart admission"
    );
    sqlx::query("ALTER TABLE activityevents DROP CONSTRAINT reject_restart_test")
        .execute(&pool)
        .await
        .unwrap();
    restart.request(&principal, boot).await.unwrap();
    restart.request(&principal, boot).await.unwrap();
    assert_eq!(count(&pool, "InstanceRestarted").await, 1);
    assert!(restart.pending().await.unwrap());
    assert!(
        instance_settings
            .patch_installation_settings(&principal, &patch, Utc::now())
            .await
            .is_err(),
        "settings must remain fixed during restart"
    );
    assert!(
        repo.claim(actor, &plan, Uuid::now_v7(), Utc::now())
            .await
            .is_err(),
        "restart must exclude updates"
    );
    restart.complete_startup().await.unwrap();
    assert!(
        restart.pending().await.unwrap(),
        "the requesting boot cannot acknowledge its own restart"
    );
    let next_boot = citadel_instance::InstanceRestartService::new(
        std::sync::Arc::new(instance_settings.clone()),
        std::sync::Arc::new(citadel_identity::SystemClock),
    );
    next_boot.complete_startup().await.unwrap();
    assert!(!restart.pending().await.unwrap());
    assert!(
        next_boot.request(&principal, boot).await.is_err(),
        "replaying an old browser request must not restart the new boot"
    );
    let (status, info): (String, serde_json::Value) = sqlx::query_as(
        "SELECT status, info::jsonb FROM activityevents WHERE eventtype='InstanceRestarted'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "Success");
    assert_eq!(info["Phase"], "Completed");

    let mut previous_stopped = None;
    for phase in [UpdatePhase::Postponed, UpdatePhase::Failed] {
        let operation = repo
            .claim(actor, &plan, Uuid::now_v7(), Utc::now())
            .await
            .unwrap()
            .0;
        if let Some(previous) = &previous_stopped {
            // Replaying an old release must not release the new attempt's owner.
            assert!(repo.import(previous).await.unwrap().is_none());
            repo.release(previous, &plan.source).await.unwrap();
            assert_eq!(repo.active().await.unwrap(), Some(operation.clone()));
        }
        let mut stopped = UpdateJournal {
            protocol: UPDATE_PROTOCOL,
            history: vec![operation.clone()],
            operation,
            helper_container_id: "fixture-helper".into(),
            verified_target: None,
            completion_acknowledged: false,
            maintenance_released: false,
        };
        stopped.operation.advance(0, phase, Utc::now()).unwrap();
        stopped.history.push(stopped.operation.clone());
        stopped.maintenance_released = true;
        assert!(repo.release(&stopped, &plan.source).await.is_err());
        stopped.maintenance_released = false;
        assert!(repo.import(&stopped).await.unwrap().is_none());
        assert!(repo.import(&stopped).await.unwrap().is_none());
        assert!(repo.release(&stopped, &plan.source).await.is_err());
        stopped.maintenance_released = true;
        assert!(repo.release(&stopped, &plan.target).await.is_err());
        assert!(
            repo.claim(actor, &plan, Uuid::now_v7(), Utc::now())
                .await
                .is_err()
        );
        assert_eq!(
            repo.active().await.unwrap(),
            Some(stopped.operation.clone())
        );
        repo.release(&stopped, &plan.source).await.unwrap();
        repo.release(&stopped, &plan.source).await.unwrap();
        assert!(repo.active().await.unwrap().is_none());
        previous_stopped = Some(stopped);
    }
    assert_eq!(count(&pool, "InstanceUpdatePostponed").await, 1);
    assert_eq!(count(&pool, "InstanceUpdateFailed").await, 1);
    assert_eq!(count(&pool, "InstanceUpdateCompleted").await, 1);

    // No helper identity is invented for a failed pre-launch attempt.
    let untouched = repo
        .claim(actor, &plan, Uuid::now_v7(), Utc::now())
        .await
        .unwrap()
        .0;
    repo.abort_source(&untouched).await.unwrap();
    assert!(repo.active().await.unwrap().is_none());
    assert_eq!(
        UpdateRepository::operation(&repo, untouched.id)
            .await
            .unwrap()
            .phase,
        UpdatePhase::Failed
    );
    check_startup_updates(&pool, Some(instance)).await.unwrap();

    let operation = repo
        .claim(actor, &plan, Uuid::now_v7(), Utc::now())
        .await
        .unwrap()
        .0;
    let mut recovery = UpdateJournal {
        protocol: UPDATE_PROTOCOL,
        history: vec![operation.clone()],
        operation,
        helper_container_id: "fixture-helper".into(),
        verified_target: None,
        completion_acknowledged: false,
        maintenance_released: false,
    };
    for phase in [
        UpdatePhase::Draining,
        UpdatePhase::BackingUp,
        UpdatePhase::ReplacingCore,
        UpdatePhase::RecoveryRequired,
    ] {
        if phase == UpdatePhase::ReplacingCore {
            recovery.operation.checkpoint = Some("fixture-checkpoint".into());
        }
        recovery
            .operation
            .advance(recovery.operation.revision, phase, Utc::now())
            .unwrap();
        recovery.history.push(recovery.operation.clone());
    }
    repo.import(&recovery).await.unwrap();
    assert!(repo.release(&recovery, &plan.source).await.is_err());
    recovery.maintenance_released = true;
    assert!(repo.release(&recovery, &plan.source).await.is_err());
    assert!(
        repo.claim(actor, &plan, Uuid::now_v7(), Utc::now())
            .await
            .is_err()
    );
    assert_eq!(repo.active().await.unwrap(), Some(recovery.operation));
    assert!(check_startup_updates(&pool, None).await.is_err());
    // Even unreadable journal JSON must not bypass retained ownership.
    sqlx::query("UPDATE instanceupdates SET operation='{}'::jsonb WHERE ownsinstallation")
        .execute(&pool)
        .await
        .unwrap();
    assert!(check_startup_updates(&pool, None).await.is_err());
    assert!(startup_update_owned(&pool).await.unwrap());
    assert!(!can_initialize_registration(&pool).await.unwrap());
    // A missing table after a completed migration is corruption, not a new install.
    sqlx::query("ALTER TABLE instanceupdates RENAME TO instanceupdates_fixture_missing")
        .execute(&pool)
        .await
        .unwrap();
    assert!(check_startup_updates(&pool, None).await.is_err());
    assert!(startup_update_owned(&pool).await.is_err());
    assert!(!can_initialize_registration(&pool).await.unwrap());
    pool.close().await;
}

// Present inconsistent snapshots without changing the runner's stored history.
async fn check_registration_history(pool: &sqlx::PgPool) {
    sqlx::query("ALTER TABLE citadel_schema_migrations RENAME TO fixture_migrations")
        .execute(pool)
        .await
        .unwrap();
    for projection in [
        "SELECT id, 'incorrect'::text AS checksum, completed_at, failure FROM fixture_migrations",
        "SELECT * FROM fixture_migrations WHERE id <> '0003'",
        "SELECT * FROM fixture_migrations WHERE id < '0015'",
        "SELECT id, checksum, CASE WHEN id <> '0002' THEN completed_at END AS completed_at, failure FROM fixture_migrations",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE VIEW citadel_schema_migrations AS {projection}"
        )))
        .execute(pool)
        .await
        .unwrap();
        assert!(
            !can_initialize_registration(pool).await.unwrap(),
            "{projection}"
        );
        sqlx::query("DROP VIEW citadel_schema_migrations")
            .execute(pool)
            .await
            .unwrap();
    }
    // A real pre-0015 database lacks both the column and the journal entry.
    // An interrupted 0015 also has no column until its transaction commits.
    sqlx::raw_sql(
        "ALTER TABLE instancesetupstates RENAME COLUMN updateregistrationdeferred TO fixture_flag;
         CREATE VIEW citadel_schema_migrations AS SELECT * FROM fixture_migrations WHERE id < '0015';",
    )
    .execute(pool).await.unwrap();
    assert!(can_initialize_registration(pool).await.unwrap());
    sqlx::raw_sql(
        "DROP VIEW citadel_schema_migrations;
         CREATE VIEW citadel_schema_migrations AS
         SELECT id, checksum, CASE WHEN id < '0015' THEN completed_at END AS completed_at, failure
         FROM fixture_migrations WHERE id <= '0015';",
    )
    .execute(pool)
    .await
    .unwrap();
    assert!(can_initialize_registration(pool).await.unwrap());
    sqlx::raw_sql(
        "DROP VIEW citadel_schema_migrations;
         ALTER TABLE instancesetupstates RENAME COLUMN fixture_flag TO updateregistrationdeferred;",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE fixture_migrations RENAME TO citadel_schema_migrations")
        .execute(pool)
        .await
        .unwrap();
    assert!(can_initialize_registration(pool).await.unwrap());
}

// Leave an interrupted 0002 for the real runner to resume in the same fixture.
async fn check_interrupted_first_install(pool: &sqlx::PgPool) {
    let checksums = citadel_database::expected_checksums().unwrap();
    sqlx::query(
        "CREATE TABLE citadel_schema_migrations (
        id text PRIMARY KEY, name text NOT NULL, checksum text NOT NULL,
        started_at timestamptz NOT NULL, completed_at timestamptz, failure text)",
    )
    .execute(pool)
    .await
    .unwrap();
    assert!(can_initialize_registration(pool).await.unwrap());

    sqlx::query(
        "INSERT INTO citadel_schema_migrations (id,name,checksum,started_at)
        VALUES ('0001','initial','incorrect',now())",
    )
    .execute(pool)
    .await
    .unwrap();
    assert!(!can_initialize_registration(pool).await.unwrap());
    sqlx::query("UPDATE citadel_schema_migrations SET checksum=$1 WHERE id='0001'")
        .bind(&checksums["0001"])
        .execute(pool)
        .await
        .unwrap();
    assert!(can_initialize_registration(pool).await.unwrap());

    sqlx::raw_sql(include_str!("../../database/generated/0001_initial.sql"))
        .execute(pool)
        .await
        .unwrap();
    assert!(!can_initialize_registration(pool).await.unwrap());
    sqlx::query("UPDATE citadel_schema_migrations SET completed_at=now() WHERE id='0001'")
        .execute(pool)
        .await
        .unwrap();
    assert!(can_initialize_registration(pool).await.unwrap());
    sqlx::query(
        "INSERT INTO citadel_schema_migrations (id,name,checksum,started_at)
        VALUES ('0002','instance_updates',$1,now())",
    )
    .bind(&checksums["0002"])
    .execute(pool)
    .await
    .unwrap();
    check_startup_updates(pool, None).await.unwrap();
    assert!(can_initialize_registration(pool).await.unwrap());
    sqlx::query(
        "UPDATE instancesetupstates SET initializedat=now(), initialadministratoractorid=$1",
    )
    .bind(SYSTEM_ACTOR_ID)
    .execute(pool)
    .await
    .unwrap();
    assert!(!can_initialize_registration(pool).await.unwrap());
    sqlx::query(
        "UPDATE instancesetupstates SET initializedat=NULL, initialadministratoractorid=NULL",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn count(pool: &sqlx::PgPool, event: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE eventtype=$1")
        .bind(event)
        .fetch_one(pool)
        .await
        .unwrap()
}
