use super::*;

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn upgrade_recovers_reviewed_membership_without_inventing_a_deployment_or_git_revision() {
    let db = Database::create().await;
    let mut conn = PgConnection::connect(&db.url).await.unwrap();
    for sql in [
        include_str!("../../generated/0001_initial.sql"),
        include_str!("../../generated/0002_secret_credentials.sql"),
        include_str!("../../generated/0003_viewer_binding_read.sql"),
        include_str!("../../generated/0004_external_secret_providers.sql"),
        include_str!("../../generated/0005_host_stack_sources.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    sqlx::raw_sql(r#"
        INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
            VALUES(md5('local')::uuid,'local','Local',1,0,1000,'local',0,'{"$type":"Docker"}','Online',0);
        INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate)
            SELECT md5(n)::uuid,n,'00000000-0000-0000-0000-000000000001','Git','{}','{}'
            FROM unnest(ARRAY['imported','draft','applied']) n;
        INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,status,version,spec)
            SELECT md5(name || 'r')::uuid,id,md5('local')::uuid,createdbyactorid,'Healthy','1',
            jsonb_build_object('ProjectName',name,'Branch','main') FROM stacks;
        UPDATE stacks SET currentstackreleaseid=md5(name || 'r')::uuid,
            lastappliedspec=CASE WHEN name='applied' THEN '{}'::jsonb END;
        INSERT INTO stackswarmnamespacereservations(stackid,namespace,platformid,importedcontainers)
            SELECT id,name,md5('local')::uuid,ARRAY['linked'] FROM stacks WHERE name<>'draft';
        INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,updated,controlstate,stackid,composeservicename)
            SELECT md5(n)::uuid,1,n,'image',n,md5('local')::uuid,'[]','imported','Running',1,'Idle',md5('imported')::uuid,n
            FROM unnest(ARRAY['linked','extra']) n;
        INSERT INTO deployments(id,name,platformid,createdbyactorid,spec,status,lastappliedspec)
            SELECT md5(n)::uuid,n,md5('local')::uuid,'00000000-0000-0000-0000-000000000001','{}','Running','{}'
            FROM unnest(ARRAY['adopted','redeployed']) n;
        INSERT INTO activityevents(id,createdbyactorid,eventtype,info,resourceid,resourcename,resourcetype,status)
            SELECT gen_random_uuid(),createdbyactorid,'DeploymentAdopted','{"ContainerId":"original"}',id,name,'Deployment','Information'
            FROM deployments;
        INSERT INTO activityevents(id,createdbyactorid,eventtype,info,resourceid,resourcename,resourcetype,status)
            SELECT gen_random_uuid(),createdbyactorid,'DeploymentApplied','{}',id,name,'Deployment','Success'
            FROM deployments WHERE name='redeployed';
    "#).execute(&mut conn).await.unwrap();
    sqlx::raw_sql(include_str!("../../generated/0006_adoption_monitoring.sql"))
        .execute(&mut conn)
        .await
        .unwrap();
    let imports: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT name,importreference FROM stacks WHERE importreference IS NOT NULL AND lastappliedspec IS NULL")
        .fetch_all(&mut conn).await.unwrap();
    assert_eq!(imports.len(), 1);
    assert_eq!(imports[0].0, "imported");
    assert_eq!(imports[0].1["services"], serde_json::json!(["linked"]));
    assert!(imports[0].1.get("git").is_none());
    let adopted: Vec<(String, String)> = sqlx::query_as(
        "SELECT name,adoptedcontainerid FROM deployments WHERE adoptedcontainerid IS NOT NULL",
    )
    .fetch_all(&mut conn)
    .await
    .unwrap();
    assert_eq!(adopted, [("adopted".to_owned(), "original".to_owned())]);
    conn.close().await.unwrap();
    db.close().await;
}
