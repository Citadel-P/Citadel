use super::*;

#[tokio::test]
#[ignore = "requires disposable CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn instance_settings_restart_preserves_setup_choices_and_applied_history() {
    let database = Database::create().await;
    let mut connection = PgConnection::connect(&database.url).await.unwrap();
    MigrationRunner::migrate(&database.url).await.unwrap();
    sqlx::raw_sql("        UPDATE instancesetupstates SET updatechecksenabled=false,updatecheckintervalhours=24,mfapolicy='RequiredForAdministrators';").execute(&mut connection).await.unwrap();
    let before: Vec<(String, String)> =
        sqlx::query_as("SELECT id,checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    let result = MigrationRunner::migrate(&database.url).await.unwrap();
    assert_eq!(result.applied, 0);
    assert_eq!(result.already_applied, crate::migration_count());
    let settings: (bool,i32,String,serde_json::Value) = sqlx::query_as("SELECT updatechecksenabled,updatecheckintervalhours,mfapolicy,instanceconfiguration FROM instancesetupstates WHERE id=1").fetch_one(&mut connection).await.unwrap();
    assert_eq!(
        settings,
        (
            false,
            24,
            "RequiredForAdministrators".into(),
            serde_json::json!({})
        )
    );
    let retained: Vec<(String, String)> =
        sqlx::query_as("SELECT id,checksum FROM citadel_schema_migrations ORDER BY id")
            .fetch_all(&mut connection)
            .await
            .unwrap();
    assert_eq!(before, retained);
    assert!(
        sqlx::query("UPDATE instancesetupstates SET instanceconfiguration='[]'")
            .execute(&mut connection)
            .await
            .is_err()
    );
    sqlx::query("UPDATE instancesetupstates SET instanceconfiguration='{\"scriptsEnabled\":false,\"scriptsDefaultTimeoutSeconds\":42}'").execute(&mut connection).await.unwrap();
    assert_eq!(
        MigrationRunner::migrate(&database.url)
            .await
            .unwrap()
            .applied,
        0
    );
    let saved: serde_json::Value =
        sqlx::query_scalar("SELECT instanceconfiguration FROM instancesetupstates WHERE id=1")
            .fetch_one(&mut connection)
            .await
            .unwrap();
    assert_eq!(saved["scriptsEnabled"], false);
    assert_eq!(saved["scriptsDefaultTimeoutSeconds"], 42);
    connection.close().await.unwrap();
    database.close().await;
}
