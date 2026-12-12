use super::*;

#[tokio::test]
#[ignore = "requires disposable CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn rejected_stack_release_does_not_become_the_applied_baseline() {
    let db = Database::create().await;
    let mut conn = PgConnection::connect(&db.url).await.unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(citadel_database::MIGRATION_MANIFEST_JSON).unwrap();
    let generated = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("generated");
    sqlx::raw_sql("CREATE TABLE citadel_schema_migrations (id text PRIMARY KEY,name text NOT NULL,checksum text NOT NULL,started_at timestamptz NOT NULL,completed_at timestamptz,failure text)")
        .execute(&mut conn).await.unwrap();
    for migration in manifest["migrations"].as_array().unwrap().iter().take(27) {
        let sql =
            std::fs::read_to_string(generated.join(migration["file"].as_str().unwrap())).unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql.as_str()))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO citadel_schema_migrations VALUES ($1,$2,$3,now(),now(),NULL)")
            .bind(migration["id"].as_str().unwrap())
            .bind(migration["name"].as_str().unwrap())
            .bind(migration["sha256"].as_str().unwrap())
            .execute(&mut conn)
            .await
            .unwrap();
    }

    // A succeeded, B failed preflight after the claim cleared health evidence.
    // The second Stack has no history on the current Platform.
    sqlx::raw_sql(r#"
        INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
            SELECT md5(p)::uuid,p,'Local',1,0,1000,p,0,'{}','Online',0 FROM unnest(ARRAY['local','other']) p;
        INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate)
            SELECT md5(n)::uuid,n,'00000000-0000-0000-0000-000000000001','WebEditor','{}','{}'
            FROM unnest(ARRAY['existing','first']) n;
        INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,status,version,spec)
            SELECT md5(name || 'A')::uuid,id,md5(CASE WHEN name='existing' THEN 'local' ELSE 'other' END)::uuid,
                createdbyactorid,'Healthy','1','{"ComposeFile":"A"}' FROM stacks;
        INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,status,version,spec)
            SELECT md5(name || 'B')::uuid,id,md5('local')::uuid,createdbyactorid,'Failed','2','{"ComposeFile":"B"}' FROM stacks;
        UPDATE stacks SET currentstackreleaseid=md5(name || 'B')::uuid;
    "#).execute(&mut conn).await.unwrap();
    MigrationRunner::migrate(&db.url).await.unwrap();
    let baselines: Vec<Option<String>> =
        sqlx::query_scalar("SELECT lastappliedspec->>'ComposeFile' FROM stacks ORDER BY name")
            .fetch_all(&mut conn)
            .await
            .unwrap();
    db.close().await;
    assert_eq!(baselines, [Some("A".into()), None]);
}
