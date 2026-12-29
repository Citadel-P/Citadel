use super::*;

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn previous_checks_survive_without_fabricated_image_versions() {
    let db = Database::create().await;
    let mut conn = PgConnection::connect(&db.url).await.unwrap();
    for sql in [
        include_str!("../../generated/0001_initial.sql"),
        include_str!("../../generated/0002_secret_credentials.sql"),
        include_str!("../../generated/0003_viewer_binding_read.sql"),
        include_str!("../../generated/0004_external_secret_providers.sql"),
        include_str!("../../generated/0005_host_stack_sources.sql"),
        include_str!("../../generated/0006_adoption_monitoring.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
            VALUES(md5('local')::uuid,'local','Local',1,0,1000,'local',0,'{}','Online',0);
         INSERT INTO deployments(id,name,platformid,createdbyactorid,spec,status,autoupdatestate_status,autoupdatestate_currentdigest,autoupdatestate_remotedigest)
            VALUES(gen_random_uuid(),'app',md5('local')::uuid,'00000000-0000-0000-0000-000000000001','{}','Healthy','UpdateAvailable','old','new');
         INSERT INTO swarmservices(id,name,dockername,platformid,createdbyactorid,spec,desiredspechash,health,synchronizationstate,updatedat,autoupdatestate_status,autoupdatestate_currentdigest,autoupdatestate_remotedigest)
            VALUES(gen_random_uuid(),'worker','worker',md5('local')::uuid,'00000000-0000-0000-0000-000000000001','{}','desired','Healthy','InSync',now(),'UpdateAvailable','old','new');",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../generated/0007_image_update_details.sql"
    ))
    .execute(&mut conn)
    .await
    .unwrap();
    let valid = sqlx::query_scalar::<_, bool>(
        "SELECT autoupdatestate_status='UpdateAvailable' AND autoupdatestate_currentdigest='old'
            AND autoupdatestate_remotedigest='new' AND autoupdatestate_imagedetails IS NULL FROM deployments
         UNION ALL SELECT autoupdatestate_status='UpdateAvailable' AND autoupdatestate_currentdigest='old'
            AND autoupdatestate_remotedigest='new' AND autoupdatestate_imagedetails IS NULL FROM swarmservices",
    )
    .fetch_all(&mut conn)
    .await
    .unwrap();
    assert_eq!(valid, [true, true]);
    conn.close().await.unwrap();
    db.close().await;
}
