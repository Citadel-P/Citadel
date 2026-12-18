use super::*;

#[tokio::test]
#[ignore = "requires disposable CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn physical_statistics_identity_uniqueness_and_alert_claims_survive_restart() {
    let database = Database::create().await;
    MigrationRunner::migrate(&database.url).await.unwrap();
    let mut connection = PgConnection::connect(&database.url).await.unwrap();
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,volumecount,platformdescriptor,status) VALUES($1,'stats','stats','Local',2,0,1000,0,0,'{}','Online')").bind(platform).execute(&mut connection).await.unwrap();
    sqlx::query("INSERT INTO platformstats(id,platformid,created,cpuusage,memoryusage,rxbytes,txbytes,alertpending) VALUES(gen_random_uuid(),$1,100,10,20,1000,2000,true)").bind(platform).execute(&mut connection).await.unwrap();
    let container = Uuid::now_v7();
    let source = "INSERT INTO statisticssources(platformid,containerid,dockertaskid) VALUES($1,$2,$3) RETURNING id";
    let id: i64 = sqlx::query_scalar(source)
        .bind(platform)
        .bind(container)
        .bind("task")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    for (other, task) in [(container, "other"), (Uuid::now_v7(), "task")] {
        assert!(
            sqlx::query(source)
                .bind(platform)
                .bind(other)
                .bind(task)
                .execute(&mut connection)
                .await
                .unwrap_err()
                .as_database_error()
                .unwrap()
                .is_unique_violation()
        );
    }
    let sample = "INSERT INTO statisticssamples(sourceid,created,cpuusage,memoryactive,memorycache,memorylimit,rxbytes,txbytes,blockreadbytes,blockwritebytes) VALUES($1,100,10,100,20,200,1000,2000,300,400)";
    sqlx::query(sample)
        .bind(id)
        .execute(&mut connection)
        .await
        .unwrap();
    let read = "SELECT to_jsonb(o),p.alertpending,p.xmin::text FROM statisticsobservations o CROSS JOIN platformstats p";
    let before: (serde_json::Value, bool, String) = sqlx::query_as(read)
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert!(before.1);
    assert_eq!(
        MigrationRunner::migrate(&database.url)
            .await
            .unwrap()
            .applied,
        0
    );
    assert_eq!(
        before,
        sqlx::query_as(read)
            .fetch_one(&mut connection)
            .await
            .unwrap()
    );
    assert!(
        sqlx::query(sample)
            .bind(id)
            .execute(&mut connection)
            .await
            .unwrap_err()
            .as_database_error()
            .unwrap()
            .is_unique_violation()
    );
    connection.close().await.unwrap();
    database.close().await;
}
