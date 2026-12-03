use super::*;

#[tokio::test]
#[ignore = "requires disposable CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn radius_upgrade_defaults_to_small_and_preserves_saved_preferences() {
    let database = Database::create().await;
    let mut connection = PgConnection::connect(&database.url).await.unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(citadel_database::MIGRATION_MANIFEST_JSON).unwrap();
    let source_catalog = [
        include_str!("../../generated/0001_initial.sql"),
        include_str!("../../generated/0002_instance_updates.sql"),
        include_str!("../../generated/0003_platform_io.sql"),
        include_str!("../../generated/0004_query_indexes.sql"),
        include_str!("../../generated/0005_health_history_retention.sql"),
        include_str!("../../generated/0006_memory_breakdown.sql"),
        include_str!("../../generated/0007_platform_coarse_history.sql"),
        include_str!("../../generated/0008_job_diagnostics.sql"),
        include_str!("../../generated/0009_job_history_write_overhead.sql"),
        include_str!("../../generated/0010_image_update_schedule.sql"),
        include_str!("../../generated/0011_dashboards.sql"),
    ];
    sqlx::raw_sql(
        "CREATE TABLE citadel_schema_migrations (id text PRIMARY KEY, name text NOT NULL,
         checksum text NOT NULL, started_at timestamptz NOT NULL, completed_at timestamptz, failure text)",
    )
    .execute(&mut connection)
    .await
    .unwrap();
    for (sql, migration) in source_catalog
        .into_iter()
        .zip(manifest["migrations"].as_array().unwrap())
    {
        sqlx::raw_sql(sql).execute(&mut connection).await.unwrap();
        sqlx::query("INSERT INTO citadel_schema_migrations VALUES($1,$2,$3,now(),now(),NULL)")
            .bind(migration["id"].as_str().unwrap())
            .bind(migration["name"].as_str().unwrap())
            .bind(migration["sha256"].as_str().unwrap())
            .execute(&mut connection)
            .await
            .unwrap();
    }

    let [square_user, rounded_user, new_user] = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
    sqlx::query(
        "WITH new_actors AS (
            INSERT INTO actors (id, type) SELECT unnest($1::uuid[]), 'User' RETURNING id
         )
         INSERT INTO users (id, actorid, createdbyactorid, name)
         SELECT id, id, id, id::text FROM new_actors",
    )
    .bind([square_user, rounded_user, new_user])
    .execute(&mut connection)
    .await
    .unwrap();
    let insert_default =
        "INSERT INTO userpreferences (userid, datetimeformat, theme, timezone, updatedat)
                          VALUES ($1,'System','System','UTC',now()) RETURNING radius";
    let old_default: String = sqlx::query_scalar(insert_default)
        .bind(square_user)
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(old_default, "None");
    sqlx::query(
        "INSERT INTO userpreferences (userid, datetimeformat, theme, timezone, updatedat, radius)
         VALUES ($1,'System','Dark','Europe/Paris',now(),'Large')",
    )
    .bind(rounded_user)
    .execute(&mut connection)
    .await
    .unwrap();

    let read_saved = "SELECT to_jsonb(p) FROM userpreferences p ORDER BY userid";
    let before: Vec<serde_json::Value> = sqlx::query_scalar(read_saved)
        .fetch_all(&mut connection)
        .await
        .unwrap();
    let migration = MigrationRunner::migrate(&database.url).await.unwrap();
    assert_eq!(migration.already_applied, source_catalog.len());
    assert_eq!(
        migration.applied,
        super::super::migration_count() - source_catalog.len()
    );
    let after: Vec<serde_json::Value> = sqlx::query_scalar(read_saved)
        .fetch_all(&mut connection)
        .await
        .unwrap();
    assert_eq!(before, after);
    let new_default: String = sqlx::query_scalar(insert_default)
        .bind(new_user)
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(new_default, "Small");

    connection.close().await.unwrap();
    database.close().await;
}
