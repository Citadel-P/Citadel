//! One fresh database per run: independent connections exercise committed notifications and admission.
use chrono::{DateTime, Utc};
use citadel_adapters::persistence::postgres::{
    backups::PostgresBackupPersistence, instance::PostgresSchedules,
    scripts::PostgresScriptRepository,
};
use citadel_backups::BackupPersistence;
use citadel_database::MigrationRunner;
use citadel_instance::{SchedulePurpose as Purpose, ScheduleReader};
use citadel_scripts::ScriptRepository;
use sqlx::{PgPool, postgres::PgListener};
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires an isolated CITADEL_EXECUTION_DATABASE_URL"]
async fn catalog_changes_require_commit_and_failed_admission_can_retry() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let catalog = PostgresSchedules::new(pool.clone(), Default::default());
    let scripts = PostgresScriptRepository::new(pool.clone());
    let actor = citadel_identity::SYSTEM_ACTOR_ID;
    let owner = Uuid::now_v7();
    let mut listener = PgListener::connect(&url).await.unwrap();
    listener.listen("citadel_schedules").await.unwrap();
    let mut change = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO scripts(id,name,code,enabled,scheduleenabled,schedulecron,scheduletimezone,alertonfailure,timeoutseconds,createdbyactorid,runasactorid)
                 VALUES($1,$1::text,'return true',true,true,'* * * * *','UTC',false,30,$2,$2)")
        .bind(owner).bind(actor).execute(&mut *change).await.unwrap();
    assert!(catalog.one(Purpose::Script, owner).await.unwrap().is_none());
    change.commit().await.unwrap();
    let wake = tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(wake.payload(), format!("Script:{owner}"));
    let minute = DateTime::from_timestamp(Utc::now().timestamp().div_euclid(60) * 60, 0).unwrap();
    let def = catalog.one(Purpose::Script, owner).await.unwrap().unwrap();
    assert_eq!(def.script_timeout_seconds, Some(30));
    assert_eq!(def.next_time(minute), Some(minute));

    // Abort after creating the execution but before the watermark/transaction can commit.
    sqlx::raw_sql(
        "CREATE FUNCTION reject_test_admission() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RAISE EXCEPTION 'injected admission failure'; END $$;
        CREATE TRIGGER reject_test_admission BEFORE UPDATE OF lastscheduledrunat ON scripts
        FOR EACH ROW EXECUTE FUNCTION reject_test_admission()",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        scripts
            .enqueue_scheduled(owner, minute, 30, Default::default())
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM scriptruns WHERE scriptid=$1")
            .bind(owner)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert!(
        catalog
            .one(Purpose::Script, owner)
            .await
            .unwrap()
            .unwrap()
            .anchor
            .is_none()
    );
    sqlx::raw_sql(
        "DROP TRIGGER reject_test_admission ON scripts; DROP FUNCTION reject_test_admission()",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        scripts
            .enqueue_scheduled(owner, minute, 30, Default::default())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        scripts
            .enqueue_scheduled(owner, minute, 30, Default::default())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        catalog
            .one(Purpose::Script, owner)
            .await
            .unwrap()
            .unwrap()
            .anchor,
        Some(minute)
    );

    let current_status = || async {
        catalog
            .one(Purpose::Script, owner)
            .await
            .unwrap()
            .unwrap()
            .active_run_status
    };
    assert_eq!(current_status().await.as_deref(), Some("Queued"));
    let mut run_change = pool.begin().await.unwrap();
    sqlx::query("UPDATE scriptruns SET status='Running' WHERE scriptid=$1")
        .bind(owner)
        .execute(&mut *run_change)
        .await
        .unwrap();
    assert_eq!(current_status().await.as_deref(), Some("Queued"));
    run_change.commit().await.unwrap();
    let notice = tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(notice.payload(), "Catalog");
    assert_eq!(current_status().await.as_deref(), Some("Running"));
    sqlx::query("UPDATE scriptruns SET trigger='Manual' WHERE scriptid=$1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(current_status().await, None);

    // A backup can remain active while it applies retention.
    for statement in [
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$1::text,'InternalEncrypted')",
        "INSERT INTO backuprepositories(id,name,normalizedname,createdbyactorid,passwordsecretid,spec,status,type)
         VALUES($1,$1::text,$1::text,$2,$1,'{}','Ready','Local')",
        "INSERT INTO backuppolicies(id,name,normalizedname,createdbyactorid,runasactorid,backuprepositoryid,source,cron)
         VALUES($1,$1::text,$1::text,$2,$2,$1,'{}','0 1 * * *')",
        "INSERT INTO backupruns(id,backuppolicyid,backuprepositoryid,policynamesnapshot,repositorytypesnapshot,sourcesnapshot,trigger,status,snapshotavailability,triggeredbyactorid)
         VALUES($1,$1,$1,'fixture','Local','{}','Schedule','ApplyingRetention','Pending',$2)",
        "UPDATE backuppolicies SET currentrunid=$1 WHERE id=$1",
    ] {
        let mut query = sqlx::query(sqlx::AssertSqlSafe(statement)).bind(owner);
        if statement.contains("$2") {
            query = query.bind(actor);
        }
        query.execute(&pool).await.unwrap();
    }
    let backup = || async { catalog.one(Purpose::Backup, owner).await.unwrap().unwrap() };
    assert_eq!(
        backup().await.active_run_status.as_deref(),
        Some("ApplyingRetention")
    );
    sqlx::query("UPDATE backupruns SET status='Succeeded' WHERE id=$1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    assert!(backup().await.active_run_status.is_none());

    let service_account = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,type) VALUES($1,'ServiceAccount')")
        .bind(service_account)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE backuppolicies SET runasactorid=$1 WHERE id=$2")
        .bind(service_account)
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    assert!(backup().await.blocker.unwrap().contains("Service Account"));
    let access = citadel_adapters::persistence::postgres::backups::scheduling::BackupScheduleAccess::new(std::sync::Arc::new(
        citadel_adapters::persistence::postgres::identity::authentication::store::StaticEntitlementService::new(true)
    ));
    let licensed = PostgresSchedules::new(pool.clone(), access);
    assert!(
        licensed
            .one(Purpose::Backup, owner)
            .await
            .unwrap()
            .unwrap()
            .blocker
            .is_none()
    );
    sqlx::query("UPDATE backuppolicies SET runasactorid=$1 WHERE id=$2")
        .bind(actor)
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();

    // Filter before applying the page size, across both selected purpose families.
    let policy = citadel_instance::ScheduleCatalogPolicy {
        max_script_timeout: 30,
        ..Default::default()
    };
    // A pause suppresses the catalog's next run without disarming the worker's
    // calendar, so the first future occurrence after resume still runs.
    for sql in [
        "INSERT INTO platforms (id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
         VALUES ($1,'https://agent.test','Agent',0,0,0,'Paused',0,'{}','Maintenance',0)",
        "UPDATE scripts SET executor=jsonb_build_object('kind','Agent','agentId',$1::uuid) WHERE id=$1",
        "UPDATE backuppolicies SET source=jsonb_build_object('$type','DockerVolume','platformId',$1::uuid,'volumeName','data') WHERE id=$1",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(sql)).bind(owner).execute(&pool).await.unwrap();
    }
    let paused = catalog
        .page(&[Purpose::Script, Purpose::Backup], "", 0, 10, &policy)
        .await
        .unwrap();
    assert_eq!(paused.len(), 2);
    for row in paused {
        assert!(row.enabled && row.paused && !row.needs_attention);
        assert_eq!(
            row.blocker.as_deref(),
            Some("Platform management is paused.")
        );
        assert!(row.next_time(Utc::now()).is_none());
        assert!(
            catalog
                .one(row.purpose, owner)
                .await
                .unwrap()
                .unwrap()
                .blocker
                .is_none()
        );
    }
    let upcoming = || async {
        catalog
            .upcoming(&[], 10, minute, Default::default(), &policy)
            .await
            .unwrap()
            .into_iter()
            .filter(|row| {
                row.owner == owner && matches!(row.purpose, Purpose::Script | Purpose::Backup)
            })
            .count()
    };
    assert_eq!(upcoming().await, 0);
    sqlx::query("UPDATE platforms SET status='Online' WHERE id=$1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        catalog
            .page(&[Purpose::Script, Purpose::Backup], "", 0, 10, &policy)
            .await
            .unwrap()
            .iter()
            .all(|r| !r.paused && r.blocker.is_none())
    );
    assert_eq!(upcoming().await, 2);
    let kinds = [Purpose::Release, Purpose::Install];
    let first = catalog.page(&kinds, "CoRe", 0, 1, &policy).await.unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].purpose, Purpose::Install);
    assert!(first[0].resource_status.is_none());
    let next = catalog.page(&kinds, "CoRe", 1, 1, &policy).await.unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].purpose, Purpose::Release);
    assert!(next[0].resource_status.is_none());
    assert!(
        catalog
            .page(&kinds, "%", 0, 1, &policy)
            .await
            .unwrap()
            .is_empty()
    );
    let mut all = Vec::new();
    loop {
        let page = catalog
            .page(&Purpose::ALL, "", all.len() as i64, 2, &policy)
            .await
            .unwrap();
        if page.is_empty() {
            break;
        }
        all.extend(page.into_iter().map(|d| (d.purpose, d.owner)));
    }
    assert!(all.windows(2).all(|w| w[0] < w[1]));
    let discovered = catalog.discover(Purpose::Install, None, 1).await.unwrap();
    assert_eq!(discovered[0].owner, Uuid::nil());
    assert!(
        catalog
            .discover(Purpose::Install, Some(Uuid::nil()), 1)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(all.contains(&(Purpose::Script, owner)));
    assert!(all.contains(&(Purpose::Install, Uuid::nil())));
    assert!(all.contains(&(Purpose::Release, Uuid::nil())));
    let counts = catalog.counts("", &policy).await.unwrap();
    assert_eq!(
        counts.iter().map(|row| row.total).sum::<i64>(),
        all.len() as i64
    );
    for row in counts {
        let (purpose, count) = (row.purpose, row.total);
        assert_eq!(row.attention, 0);
        assert_eq!(
            count as usize,
            all.iter().filter(|(p, _)| *p == purpose).count()
        );
    }
    let mut matched: Vec<_> = catalog
        .counts("CoRe", &policy)
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.purpose, r.total))
        .collect();
    matched.sort();
    assert_eq!(matched, [(Purpose::Install, 1), (Purpose::Release, 1)]);
    assert!(catalog.counts("%", &policy).await.unwrap().is_empty());

    // A more recent manual run must not replace the scheduled outcome.
    sqlx::query("INSERT INTO backupruns(id,backuppolicyid,backuprepositoryid,policynamesnapshot,repositorytypesnapshot,sourcesnapshot,trigger,status,snapshotavailability,triggeredbyactorid,queuedat)
                 VALUES($1,$2,$2,'fixture','Local','{}','Manual','Failed','Pending',$3,now()+interval '1 second')")
        .bind(Uuid::now_v7()).bind(owner).bind(actor).execute(&pool).await.unwrap();
    let backups = catalog
        .page(&[Purpose::Backup], "", 0, 15, &policy)
        .await
        .unwrap();
    let run = backups[0].latest_run.as_ref().unwrap();
    assert_eq!(run.id, owner);
    assert_eq!(run.status, "Succeeded");
    assert!(
        catalog
            .page(&[Purpose::Script], "", 0, 15, &policy)
            .await
            .unwrap()[0]
            .latest_run
            .is_none()
    );
    let mut filter = citadel_instance::ScheduleCatalogPolicy {
        max_script_timeout: 10,
        attention_only: true,
        ..Default::default()
    };
    let blocked = catalog
        .page(&Purpose::ALL, "", 0, 1, &filter)
        .await
        .unwrap();
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].purpose, Purpose::Script);
    assert!(blocked[0].needs_attention);
    assert_eq!(
        catalog
            .counts("", &filter)
            .await
            .unwrap()
            .iter()
            .map(|r| r.attention)
            .sum::<i64>(),
        1
    );
    filter.blockers.insert(
        Purpose::Script,
        citadel_instance::SchedulePolicyBlocker::EligibilityUnknown,
    );
    assert_eq!(
        catalog
            .page(&[Purpose::Script], "", 0, 15, &filter)
            .await
            .unwrap()
            .len(),
        1
    );
    filter.max_script_timeout = 30;
    assert!(
        catalog
            .page(&[Purpose::Script], "", 0, 15, &filter)
            .await
            .unwrap()
            .is_empty()
    );
    filter.blockers.insert(
        Purpose::Backup,
        citadel_instance::SchedulePolicyBlocker::Blocked("Backups are disabled in Core settings."),
    );
    assert_eq!(
        catalog
            .page(&[Purpose::Backup], "", 0, 15, &filter)
            .await
            .unwrap()
            .len(),
        1
    );
    sqlx::query("UPDATE backuppolicies SET enabled=false WHERE id=$1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        catalog
            .page(&[Purpose::Backup], "", 0, 15, &filter)
            .await
            .unwrap()
            .is_empty()
    );

    sqlx::query("UPDATE scripts SET scheduleenabled=false WHERE id=$1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    let page = catalog
        .page(&[Purpose::Script], "", 0, 25, &policy)
        .await
        .unwrap();
    assert_eq!(page[0].resource_status.as_deref(), Some("Enabled"));
    assert!(!page[0].enabled);

    sqlx::query("INSERT INTO scripts(id,name,code,enabled,scheduleenabled,schedulecron,scheduletimezone,alertonfailure,timeoutseconds,createdbyactorid,runasactorid)
        SELECT n::text::uuid, 'Paged script ' || n, 'return true', true, true, '* * * * *','UTC',false,30,$1,$1
        FROM (SELECT lpad(to_hex(i),32,'0') AS n FROM generate_series(1,200) i) fixture")
        .bind(actor).execute(&pool).await.unwrap();
    let purposes = [Purpose::Script];
    let last = catalog
        .page(&purposes, "Paged script", 175, 25, &policy)
        .await
        .unwrap();
    assert_eq!(last.len(), 25);
    assert_eq!(
        (last[0].owner, last[24].owner),
        (Uuid::from_u128(176), Uuid::from_u128(200))
    );
    assert_eq!(
        catalog
            .page(&purposes, "Paged script", 0, 200, &policy)
            .await
            .unwrap()
            .len(),
        200
    );

    // Dispatch the calendar occurrence before the maintenance worker commits.
    // Deferral must leave the occurrence available to the regular retry path.
    let backups = PostgresBackupPersistence::new(pool.clone());
    for statement in [
        "UPDATE scriptruns SET status='Succeeded' WHERE scriptid=$1",
        "UPDATE scripts SET scheduleenabled=true,controlstate='Idle',currentrunid=NULL,lastscheduledrunat=NULL WHERE id=$1",
        "UPDATE backuppolicies SET enabled=true,controlstate='Idle',currentrunid=NULL,cron='* * * * *' WHERE id=$1",
        "UPDATE platforms SET nexttransition=date_trunc('minute',now()) WHERE id=$1",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .bind(owner)
            .execute(&pool)
            .await
            .unwrap();
    }
    for status in ["Online", "Maintenance", "Disabled"] {
        sqlx::query("UPDATE platforms SET status=$2, nexttransition=CASE WHEN $2='Online' THEN nexttransition END WHERE id=$1")
            .bind(owner).bind(status).execute(&pool).await.unwrap();
        assert!(
            scripts
                .enqueue_scheduled(owner, minute, 30, Default::default())
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            !backups
                .enqueue_scheduled_backup(owner, minute)
                .await
                .unwrap()
        );
    }
    sqlx::query(
        "UPDATE platforms SET status='Online', nexttransition=now()+interval '1 hour' WHERE id=$1",
    )
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        scripts
            .enqueue_scheduled(owner, minute, 30, Default::default())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        backups
            .enqueue_scheduled_backup(owner, minute)
            .await
            .unwrap()
    );

    // Retain paid placements and identities across a downgrade. They are
    // actionable in the catalog and excluded from upcoming occurrences.
    let community = citadel_instance::ScheduleCatalogPolicy {
        max_script_timeout: 30,
        automated_operations: Some(false),
        ..Default::default()
    };
    let team = citadel_instance::ScheduleCatalogPolicy {
        automated_operations: Some(true),
        max_script_timeout: 30,
        ..Default::default()
    };
    for (executor, identity, reason) in [
        ("Automatic", actor, "Automated Operations"),
        ("Core", service_account, "Service Account"),
    ] {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO scripts(id,name,code,enabled,scheduleenabled,schedulecron,scheduletimezone,alertonfailure,timeoutseconds,createdbyactorid,runasactorid,executor)
            VALUES($1,$1::text,'return true',true,true,'* * * * *','UTC',false,30,$2,$3,jsonb_build_object('kind',$4::text))")
            .bind(id).bind(actor).bind(identity).bind(executor).execute(&pool).await.unwrap();
        let name = id.to_string();
        let mut timer = catalog.one(Purpose::Script, id).await.unwrap().unwrap();
        timer.apply_script_placement(Some(false));
        assert!(timer.next_time(minute).is_none());
        let mut restored = licensed.one(Purpose::Script, id).await.unwrap().unwrap();
        restored.apply_script_placement(Some(true));
        assert_eq!(restored.next_time(minute), Some(minute));
        let page = catalog
            .page(&[Purpose::Script], &name, 0, 1, &community)
            .await
            .unwrap();
        assert!(page[0].needs_attention && page[0].next_time(minute).is_none());
        assert!(page[0].blocker.as_ref().unwrap().contains(reason));
        assert!(
            catalog
                .counts(&name, &community)
                .await
                .unwrap()
                .iter()
                .any(|c| c.purpose == Purpose::Script && c.attention == 1)
        );
        assert!(
            catalog
                .upcoming(&[], 250, minute, Default::default(), &community)
                .await
                .unwrap()
                .iter()
                .all(|d| d.owner != id)
        );
        assert!(
            scripts
                .enqueue_scheduled(id, minute, 30, Default::default())
                .await
                .unwrap()
                .is_none()
        );
        let access = citadel_scripts::ScriptExecutionAccess {
            automated_operations: executor == "Automatic",
            service_accounts: identity == service_account,
        };
        let page = licensed
            .page(&[Purpose::Script], &name, 0, 1, &team)
            .await
            .unwrap();
        assert_eq!(page[0].next_time(minute), Some(minute));
        let run = scripts
            .enqueue_scheduled(id, minute, 30, access)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(run.run_as_actor_id, identity);
        assert_eq!(
            serde_json::to_value(run.executor).unwrap()["kind"],
            executor
        );
    }
}
