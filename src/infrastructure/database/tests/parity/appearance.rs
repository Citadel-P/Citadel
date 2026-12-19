use super::*;

#[tokio::test]
#[ignore = "requires disposable CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn radius_restart_defaults_to_small_and_preserves_saved_preferences() {
    let database = Database::create().await;
    let mut connection = PgConnection::connect(&database.url).await.unwrap();
    MigrationRunner::migrate(&database.url).await.unwrap();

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
    assert_eq!(old_default, "Small");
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
    assert_eq!(migration.already_applied, crate::migration_count());
    assert_eq!(migration.applied, 0);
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
