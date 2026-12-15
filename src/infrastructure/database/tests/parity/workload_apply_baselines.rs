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
    // v0.1.6 shipped through 0012.
    let migrations = manifest["migrations"].as_array().unwrap();
    for migration in &migrations[..12] {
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

    // Applying B again reuses its row and clears health evidence. The failed
    // release alone cannot distinguish the first rejection from a later one.
    sqlx::raw_sql(r#"
        INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
            SELECT md5(p)::uuid,p,'Local',1,0,1000,p,0,
                   json_build_object('$type',CASE WHEN p='swarm' THEN 'DockerSwarm' ELSE 'DockerStandalone' END),'Online',0
            FROM unnest(ARRAY['local','other','swarm']) p;
        INSERT INTO actors(id,type) VALUES (md5('operator')::uuid,'User');
        INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate)
            SELECT md5(n)::uuid,n,'00000000-0000-0000-0000-000000000001','WebEditor','{}','{}'
            FROM unnest(ARRAY['rejected','first','repeated','scoped','build','moved','edited',
                              'rollback','warning','pruned','superseded','manual','swarm']) n;
        INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,status,version,spec)
            SELECT md5(name || 'A')::uuid,id,md5(CASE name WHEN 'first' THEN 'other' WHEN 'swarm' THEN 'swarm' ELSE 'local' END)::uuid,
                createdbyactorid,'Healthy','1','{"ComposeFile":"A"}' FROM stacks;
        INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,status,version,spec)
            SELECT md5(name || 'B')::uuid,id,md5(CASE WHEN name='swarm' THEN 'swarm' ELSE 'local' END)::uuid,createdbyactorid,'Failed','2',
                jsonb_build_object('ComposeFile','B',
                    'UpdateBehavior',CASE WHEN name IN ('scoped','rollback','manual') THEN 'ServiceAutoDeploy' ELSE 'Disabled' END,
                    'BuildImageBindings',CASE name WHEN 'build' THEN '[{"RedeployOnBuild":true}]'::jsonb
                                                   WHEN 'swarm' THEN '[{"RedeployOnBuild":false}]'::jsonb ELSE '[]' END)
            FROM stacks;
        UPDATE stacks SET currentstackreleaseid=md5(name || 'B')::uuid;

        INSERT INTO activityevents(id,createdat,createdbyactorid,eventtype,info,platformid,resourceid,resourcename,resourcetype,status)
            SELECT md5(s.name || r.version)::uuid, now() + r.version::int * interval '1 second',
                CASE WHEN s.name='manual' THEN md5('operator')::uuid ELSE s.createdbyactorid END,
                CASE WHEN s.name='rollback' AND r.version='2' THEN 'StackRollback' ELSE 'StackApplied' END,
                jsonb_build_object(CASE WHEN s.name='rollback' AND r.version='2' THEN 'NewStack' ELSE 'Stack' END,
                    jsonb_build_object('StackRelease',jsonb_build_object('PlatformId',r.platformid,'Version',r.version,
                        'Spec',CASE WHEN s.name='edited' AND r.version='2' THEN '{"ComposeFile":"before edit"}' ELSE r.spec END)))::text,
                CASE WHEN s.name='moved' THEN md5('other')::uuid ELSE r.platformid END,s.id,s.name,'Stack',
                CASE WHEN s.name='warning' THEN 'Warning' ELSE 'Success' END
            FROM stacks s JOIN stackreleases r ON r.stackid=s.id
            WHERE s.name <> 'pruned' AND (r.version='1' OR s.name NOT IN ('rejected','first'));
        -- An old matching success must not win over a newer successful rollback.
        UPDATE activityevents SET createdat=now() + interval '2.5 seconds',eventtype='StackRollback',
            info=jsonb_build_object('NewStack',info::jsonb->'Stack')::text
            WHERE id=md5('superseded1')::uuid;
        INSERT INTO activityevents(id,createdat,createdbyactorid,eventtype,info,platformid,resourceid,resourcename,resourcetype,status)
            SELECT md5(s.name || 'failure')::uuid,now() + interval '3 seconds',s.createdbyactorid,'StackApplied',
                jsonb_build_object('Stack',jsonb_build_object('StackRelease',jsonb_build_object(
                    'PlatformId',r.platformid,'Version',r.version,'Spec',r.spec)))::text,
                r.platformid,s.id,s.name,'Stack','Failure'
            FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid;
    "#).execute(&mut conn).await.unwrap();
    let result = MigrationRunner::migrate(&db.url).await.unwrap();
    assert_eq!(result.already_applied, 12);
    assert_eq!(result.applied, migrations.len() - 12);
    let baselines: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT name,lastappliedspec->>'ComposeFile' FROM stacks ORDER BY name")
            .fetch_all(&mut conn)
            .await
            .unwrap();
    db.close().await;
    assert_eq!(baselines.len(), 13);
    for (name, baseline) in baselines {
        let expected = match name.as_str() {
            "first" => None,
            "repeated" | "rollback" | "warning" | "manual" | "swarm" => Some("B"),
            "rejected" | "scoped" | "build" | "moved" | "edited" | "pruned" | "superseded" => {
                Some("A")
            }
            _ => panic!("unexpected Stack {name}"),
        };
        assert_eq!(baseline.as_deref(), expected, "{name}");
    }
}
