use super::*;

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn existing_host_links_keep_their_baseline_and_start_without_editor_grants() {
    let db = Database::create().await;
    let mut conn = PgConnection::connect(&db.url).await.unwrap();
    for sql in [
        include_str!("../../generated/0001_initial.sql"),
        include_str!("../../generated/0002_secret_credentials.sql"),
        include_str!("../../generated/0003_viewer_binding_read.sql"),
        include_str!("../../generated/0004_external_secret_providers.sql"),
        include_str!("../../generated/0005_host_stack_sources.sql"),
        include_str!("../../generated/0006_adoption_monitoring.sql"),
        include_str!("../../generated/0007_image_update_details.sql"),
        include_str!("../../generated/0008_sops_credentials.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate)
            VALUES(md5('app')::uuid,'app','00000000-0000-0000-0000-000000000001','Host','{}','{}');
         INSERT INTO stackhostsources(stackid,daemonid,project,initialrevision,changedfiles)
            VALUES(md5('app')::uuid,'daemon','app','initial',ARRAY['compose.yaml']);",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../../generated/0009_host_editor_files.sql"))
        .execute(&mut conn)
        .await
        .unwrap();
    assert!(sqlx::query_scalar::<_, bool>(
        "SELECT initialrevision='initial' AND changedfiles=ARRAY['compose.yaml'] AND editorfiles='{}'
         FROM stackhostsources WHERE stackid=md5('app')::uuid"
    ).fetch_one(&mut conn).await.unwrap());
    assert!(sqlx::query(
        "UPDATE stackhostsources SET editorfiles=(SELECT jsonb_object_agg(i::text,'extra_env'::text) FROM generate_series(1,65) AS i)"
    ).execute(&mut conn).await.is_err());
    conn.close().await.unwrap();
    db.close().await;
}
