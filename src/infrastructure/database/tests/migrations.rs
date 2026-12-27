use citadel_database::{MigrationError, MigrationRunner};
use sqlx::{Connection, PgConnection, Row};

mod parity;

fn migration_count() -> usize {
    serde_json::from_str::<serde_json::Value>(citadel_database::MIGRATION_MANIFEST_JSON).unwrap()["migrations"].as_array().unwrap().len()
}

fn database_url() -> String {
    std::env::var("CITADEL_TEST_DATABASE_URL")
        .expect("CITADEL_TEST_DATABASE_URL is required for this integration test")
}

#[tokio::test]
#[ignore = "requires a fresh disposable CITADEL_TEST_DATABASE_URL"]
async fn instance_updates_restart_preserves_existing_settings_and_migration_history() {
    let database = parity::Database::create().await;
    let url = database.url.clone();
    let mut connection = PgConnection::connect(&url).await.unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    sqlx::query("UPDATE instancesetupstates SET updatechecksenabled=false, mfapolicy='RequiredForAdministrators'").execute(&mut connection).await.unwrap();
    let before: Vec<(String, String)> =
        sqlx::query_as("SELECT id, checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    let result = MigrationRunner::migrate(&url).await.unwrap();
    assert_eq!(result.applied, 0);
    assert_eq!(result.already_applied, migration_count());
    let settings: (bool, String, i32, bool) = sqlx::query_as("SELECT updatechecksenabled, mfapolicy, updatecheckintervalhours, updateregistrationdeferred FROM instancesetupstates WHERE id=1")
        .fetch_one(&mut connection).await.unwrap();
    assert_eq!(
        settings,
        (false, "RequiredForAdministrators".into(), 6, false)
    );
    let retained: Vec<(String, String)> =
        sqlx::query_as("SELECT id, checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    assert_eq!(retained, before);
    assert!(
        sqlx::query("UPDATE instancesetupstates SET updatecheckintervalhours=7")
            .execute(&mut connection)
            .await
            .is_err()
    );
    assert_eq!(MigrationRunner::migrate(&url).await.unwrap().applied, 0);
    connection.close().await.unwrap();
    database.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL"]
async fn clean_install_restart_and_checksum_enforcement() {
    let database = parity::Database::create().await;
    let database_url = database.url.clone();

    let (left, right) = tokio::join!(
        MigrationRunner::migrate(&database_url),
        MigrationRunner::migrate(&database_url)
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .map(|outcome| outcome.applied)
            .sum::<usize>(),
        migration_count(),
        "the advisory lock must serialize concurrent startup"
    );

    let second = MigrationRunner::migrate(&database_url)
        .await
        .expect("restart migration should be idempotent");
    assert_eq!(second.applied, 0);
    assert_eq!(second.already_applied, migration_count());

    let mut connection = PgConnection::connect(&database_url).await.unwrap();
    let tables: std::collections::BTreeSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT tablename FROM pg_tables WHERE schemaname = 'public'",
    )
    .fetch_all(&mut connection)
    .await
    .unwrap()
    .into_iter()
    .collect();
    // Execute the declarative schema: later migrations may replace tables with
    // views, and daily partitions are created dynamically rather than literal DDL.
    let declarative = parity::Database::create().await;
    let mut schema_connection = PgConnection::connect(&declarative.url).await.unwrap();
    sqlx::raw_sql(citadel_database::SCHEMA_SQL)
        .execute(&mut schema_connection)
        .await
        .unwrap();
    let mut expected: std::collections::BTreeSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT tablename FROM pg_tables WHERE schemaname='public'",
    )
    .fetch_all(&mut schema_connection)
    .await
    .unwrap()
    .into_iter()
    .collect();
    schema_connection.close().await.unwrap();
    declarative.close().await;
    expected.insert("citadel_schema_migrations".into());
    assert_eq!(
        tables, expected,
        "the migrated tables must match the declarative schema plus the journal"
    );
    let description_tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.columns WHERE table_schema='public' AND table_name IN ('backuprepositories','backuppolicies') AND column_name='description' ORDER BY table_name",
    )
    .fetch_all(&mut connection)
    .await
    .unwrap();
    assert_eq!(description_tables, vec!["backuppolicies"]);

    let outbox_exists: bool =
        sqlx::query_scalar("SELECT to_regclass('public.alertdeliveryoutbox') IS NOT NULL")
            .fetch_one(&mut connection)
            .await
            .unwrap();
    assert!(outbox_exists);

    let role_count: i64 = sqlx::query("SELECT count(*) AS count FROM roles")
        .fetch_one(&mut connection)
        .await
        .unwrap()
        .try_get("count")
        .unwrap();
    assert_eq!(role_count, 3);

    sqlx::query(
        "INSERT INTO citadel_schema_migrations (id, name, checksum, started_at) VALUES ('9999', 'unknown', 'unknown', CURRENT_TIMESTAMP)",
    )
    .execute(&mut connection)
    .await
    .unwrap();
    drop(connection);
    assert!(matches!(
        MigrationRunner::migrate(&database_url).await,
        Err(MigrationError::UnknownMigration(id)) if id == "9999"
    ));

    let mut connection = PgConnection::connect(&database_url).await.unwrap();
    sqlx::query("DELETE FROM citadel_schema_migrations WHERE id = '9999'")
        .execute(&mut connection)
        .await
        .unwrap();

    sqlx::query("UPDATE citadel_schema_migrations SET checksum = 'tampered' WHERE id = '0001'")
        .execute(&mut connection)
        .await
        .unwrap();
    drop(connection);

    assert!(matches!(
        MigrationRunner::migrate(&database_url).await,
        Err(MigrationError::AppliedChecksum { .. })
    ));
    database.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn host_stacks_install_on_0004_with_link_and_recovery_guards() {
    let database = parity::Database::create().await;
    let mut connection = PgConnection::connect(&database.url).await.unwrap();
    for sql in [
        include_str!("../generated/0001_initial.sql"),
        include_str!("../generated/0002_secret_credentials.sql"),
        include_str!("../generated/0003_viewer_binding_read.sql"),
        include_str!("../generated/0004_external_secret_providers.sql"),
        include_str!("../generated/0005_host_stacks.sql"),
        r#"
        DO $$
        DECLARE
            host uuid := uuidv7();
            actor uuid := (SELECT id FROM actors LIMIT 1);
            created uuid := uuidv7();
        BEGIN
            INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
            VALUES(host,'host','Local',0,0,0,'test',0,'{"daemonId":"daemon"}','Offline',0);
            INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,currentstackreleaseid)
            VALUES(host,'Files',actor,'Host','{}','{}',created);
            INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version)
            VALUES(created,actor,host,'{"$type":"Host","ProjectName":"photos"}',host,'Created','1');
            INSERT INTO hoststacklinks(stackid,generation,platformid,daemonid,project,treeidentity,mappingrevision,sealedbaseline,sourcestate,sourcesequence,desiredselection,importmapping)
            VALUES(host,uuidv7(),host,'daemon','photos','project','whole-root','original-ciphertext','Changed',32,
                (SELECT spec FROM stackreleases WHERE id=created),'whole-root');
            INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,purpose,expiresat,sealedevidence)
            VALUES(uuidv7(),actor,uuidv7(),host,'Link',now()+interval '5 minutes','original-review');
        END $$;
        "#,
        include_str!("../generated/0006_host_link_reviews.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut connection).await.unwrap();
    }
    let retained: String = sqlx::query_scalar("SELECT sealedevidence FROM hoststackreviews")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(retained, "original-review");
    sqlx::query(
        "INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,purpose,expiresat,sealedevidence)
         SELECT uuidv7(),actorid,credentialid,platformid,p,now()+interval '1 hour','session-review'
         FROM hoststackreviews CROSS JOIN unnest(ARRAY['Link','Import']) AS p",
    )
    .execute(&mut connection)
    .await
    .unwrap();
    let paths: (bool, bool) = sqlx::query_as(
        "SELECT to_regclass('hoststackprojectpaths') IS NOT NULL, to_regclass('hoststackwatches') IS NOT NULL",
    ).fetch_one(&mut connection).await.unwrap();
    assert_eq!(paths, (true, true));
    let preserved: bool = sqlx::query_scalar(
        "SELECT l.desiredselection=r.spec AND l.selectionrevision=0 AND l.sealedgraph IS NULL
           AND l.mappingrevision='whole-root' AND l.importmapping=l.mappingrevision
           AND l.sealedbaseline='original-ciphertext' AND l.confirmedreleaseid IS NULL
           AND l.sourcestate='Changed' AND l.sourcesequence=32
           AND NOT EXISTS(SELECT FROM hoststackdecisions)
           AND NOT EXISTS(SELECT FROM hoststackmembers)
           AND NOT EXISTS(SELECT FROM hoststackattempts)
         FROM hoststacklinks l JOIN stackreleases r ON l.stackid=r.stackid",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert!(preserved);
    sqlx::query("INSERT INTO hoststackattempts(id,generation,operationkey,actorid,credentialid,purpose,claimfence,grantrevision,deploymentrevision,membershiprevision,sealedevidence,savestate)
        SELECT uuidv7(),generation,uuidv7(),uuidv7(),uuidv7(),'Save',uuidv7(),0,0,0,'sealed','Replacing' FROM hoststacklinks")
        .execute(&mut connection).await.unwrap();
    for forbidden in [
        "UPDATE hoststackreviews SET purpose='Apply',generation=(SELECT generation FROM hoststacklinks)
         WHERE sealedevidence='session-review'",
        "UPDATE hoststackattempts SET settledat=now()",
        "DELETE FROM stacks WHERE stacksource='Host'",
        "UPDATE hoststacklinks SET confirmedreleaseid=(SELECT id FROM stackreleases LIMIT 1)",
    ] {
        assert!(
            sqlx::query(forbidden)
                .execute(&mut connection)
                .await
                .is_err()
        );
    }
    sqlx::query("UPDATE hoststackattempts SET settledat=now(),savestate='Conflict'")
        .execute(&mut connection)
        .await
        .unwrap();
    sqlx::query("DELETE FROM stacks WHERE stacksource='Host'")
        .execute(&mut connection)
        .await
        .unwrap();
    connection.close().await.unwrap();
    database.close().await;
}
