use super::*;

#[tokio::test]
#[ignore = "requires disposable CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn coarse_history_restart_preserves_minute_rows_and_applied_checksums() {
    let database = Database::create().await;
    let mut connection = PgConnection::connect(&database.url).await.unwrap();
    MigrationRunner::migrate(&database.url).await.unwrap();
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,name,platformdescriptor,status,cpucount,imagecount,memtotal,networkcount,volumecount) VALUES($1,$1::text,'Local','memory','{\"$type\":\"Docker\"}','Online',1,0,1000,0,0)").bind(platform).execute(&mut connection).await.unwrap();
    sqlx::query("WITH s AS (INSERT INTO platformhistorysources(platformid,nodeid,compacteduntil) VALUES($1,'',900) RETURNING id)
        INSERT INTO platformiorollups SELECT id,'old-container',100,150,ARRAY[1,2,3,4]::float8[],ARRAY[2,3,4,5]::float8[],ARRAY[1,1,1,1]::float8[],ARRAY[50,50,50,50]::bigint[],3.5,4.5,6,6 FROM s")
        .bind(platform).execute(&mut connection).await.unwrap();
    let before: serde_json::Value =
        sqlx::query_scalar("SELECT to_jsonb(s) FROM platformiorollups s")
            .fetch_one(&mut connection)
            .await
            .unwrap();
    let checksums: Vec<(String, String)> =
        sqlx::query_as("SELECT id,checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    let outcome = MigrationRunner::migrate(&database.url).await.unwrap();
    assert_eq!(outcome.already_applied, crate::migration_count());
    assert_eq!(outcome.applied, 0);
    let after: serde_json::Value =
        sqlx::query_scalar("SELECT to_jsonb(s) FROM platformiorollups s")
            .fetch_one(&mut connection)
            .await
            .unwrap();
    assert_eq!(before, after);
    let unprocessed: bool = sqlx::query_scalar(
        "SELECT coarseneduntil=0 AND compacteduntil=900 FROM platformhistorysources",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert!(unprocessed);
    let after_checksums: Vec<(String, String)> =
        sqlx::query_as("SELECT id,checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    assert_eq!(checksums, after_checksums);
    connection.close().await.unwrap();
    database.close().await;
}
