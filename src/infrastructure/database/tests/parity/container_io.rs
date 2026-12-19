use super::*;

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn block_io_restart_preserves_recorded_statistics_and_applied_migrations() {
    let database = Database::create().await;
    let mut connection = PgConnection::connect(&database.url).await.unwrap();
    MigrationRunner::migrate(&database.url).await.unwrap();
    let platform = Uuid::now_v7();
    let container = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,volumecount,platformdescriptor,status) VALUES($1,'io','io','Local',2,0,1000,0,0,'{}','Online')")
        .bind(platform).execute(&mut connection).await.unwrap();
    sqlx::query("INSERT INTO containers(id,platformid,dockercontainerid,dockerimageid,name,state,created,updated,ports,issystem) VALUES($1,$2,'io','image','io','Running',0,0,'{}',false)")
        .bind(container).bind(platform).execute(&mut connection).await.unwrap();
    sqlx::query("WITH src AS (INSERT INTO statisticssources(platformid,containerid) VALUES($1,$2) RETURNING id) INSERT INTO statisticssamples(sourceid,created,cpuusage,memoryactive,memorycache,memorylimit,rxbytes,txbytes) SELECT id,100,10,100,20,200,1000,2000 FROM src")
        .bind(platform).bind(container).execute(&mut connection).await.unwrap();
    let before: Vec<(String, String)> =
        sqlx::query_as("SELECT id,checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    let outcome = MigrationRunner::migrate(&database.url).await.unwrap();
    assert_eq!(
        (outcome.applied, outcome.already_applied),
        (0, crate::migration_count())
    );
    let recorded: (f64,f64,Option<f64>,Option<f64>) = sqlx::query_as("SELECT rxbytes,txbytes,blockreadbytes,blockwritebytes FROM containerstats WHERE containerid=$1")
        .bind(container).fetch_one(&mut connection).await.unwrap();
    assert_eq!(recorded, (1000., 2000., None, None));
    let after: Vec<(String, String)> =
        sqlx::query_as("SELECT id,checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    assert_eq!(before, after);
    assert_eq!(
        MigrationRunner::migrate(&database.url)
            .await
            .unwrap()
            .applied,
        0
    );
    connection.close().await.unwrap();
    database.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn platform_io_restart_preserves_existing_platform_history_and_applied_checksums() {
    let database = Database::create().await;
    let mut connection = PgConnection::connect(&database.url).await.unwrap();
    MigrationRunner::migrate(&database.url).await.unwrap();
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,volumecount,platformdescriptor,status) VALUES($1,'io','io','Local',2,0,1000,0,0,'{}','Online')")
        .bind(platform).execute(&mut connection).await.unwrap();
    sqlx::query("INSERT INTO platformstats(id,platformid,created,cpuusage,memoryusage,rxbytes,txbytes) VALUES($1,$2,100,10,20,1000,2000)")
        .bind(Uuid::now_v7()).bind(platform).execute(&mut connection).await.unwrap();
    let before: Vec<(String, String)> =
        sqlx::query_as("SELECT id,checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    let outcome = MigrationRunner::migrate(&database.url).await.unwrap();
    assert_eq!(
        (outcome.applied, outcome.already_applied),
        (0, crate::migration_count())
    );
    let retained: (f64, f64, Option<serde_json::Value>) =
        sqlx::query_as("SELECT rxbytes,txbytes,containerio FROM platformstats WHERE platformid=$1")
            .bind(platform)
            .fetch_one(&mut connection)
            .await
            .unwrap();
    assert_eq!(retained, (1000., 2000., None));
    let after: Vec<(String, String)> =
        sqlx::query_as("SELECT id,checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    assert_eq!(before, after);
    let counters = serde_json::json!([{"containerId":"deleted","rxBytes":1000,"txBytes":2000}]);
    sqlx::query("UPDATE platformstats SET containerio=$2 WHERE platformid=$1")
        .bind(platform)
        .bind(&counters)
        .execute(&mut connection)
        .await
        .unwrap();
    sqlx::query("INSERT INTO platformnodeiostats(platformid,nodeid,created,containerio) VALUES($1,'worker',100,$2)")
        .bind(platform).bind(&counters).execute(&mut connection).await.unwrap();
    assert_eq!(
        MigrationRunner::migrate(&database.url)
            .await
            .unwrap()
            .applied,
        0
    );
    let host: serde_json::Value =
        sqlx::query_scalar("SELECT containerio FROM platformstats WHERE platformid=$1")
            .bind(platform)
            .fetch_one(&mut connection)
            .await
            .unwrap();
    let node: serde_json::Value = sqlx::query_scalar(
        "SELECT containerio FROM platformnodeiostats WHERE platformid=$1 AND nodeid='worker'",
    )
    .bind(platform)
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert_eq!(host, counters);
    assert_eq!(node, counters);
    connection.close().await.unwrap();
    database.close().await;
}
