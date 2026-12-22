use super::*;

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn provider_upgrade_rejects_conflicting_sources_and_preserves_compatible_consumers() {
    let db = Database::create().await;
    let mut conn = PgConnection::connect(&db.url).await.unwrap();
    for sql in [
        include_str!("../../generated/0001_initial.sql"),
        include_str!("../../generated/0002_secret_credentials.sql"),
        include_str!("../../generated/0003_viewer_binding_read.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    sqlx::raw_sql("
        INSERT INTO credentials(id,name,usage,method,destination,mountpath,protectedconfiguration,createdbyactorid)
        SELECT md5(method)::uuid,method,usage,method,destination,mount,'sealed','00000000-0000-0000-0000-000000000001'
        FROM (VALUES ('Git','Token','https://git.example.test',NULL),('Registry','Custom','registry.test',NULL),
        ('SecretProvider','VaultKvV2','https://vault.test','kv')) AS fixture(usage,method,destination,mount);
        INSERT INTO secretdefinitions(id,name,providertype,credentialid,externalpath,externalkey,externalversion) VALUES
        (md5('pinned')::uuid,'PINNED','VaultCompatibleKvV2',md5('VaultKvV2')::uuid,'app','TOKEN',3),
        (md5('local')::uuid,'LOCAL','InternalEncrypted',NULL,NULL,NULL,NULL);
        INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES
        (md5('local')::uuid,'sealed'),(md5('pinned')::uuid,'conflicting');
        INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES
        (md5('pinned')::uuid,'Global','00000000-0000-0000-0000-000000000000');
        INSERT INTO resourcebindings(id,kind,name,scope,secretid,secretdeliverymode)
        VALUES(md5('binding')::uuid,'Secret','PINNED','Global',md5('pinned')::uuid,'EnvironmentVariable');
    ").execute(&mut conn).await.unwrap();
    let fingerprint = "SELECT revision::text FROM workload_binding_sources('Stack',md5('owner')::uuid,ARRAY['pinned'])";
    let upgrade = include_str!("../../generated/0004_external_secret_providers.sql");
    let mut tx = conn.begin().await.unwrap();
    let error = sqlx::raw_sql(upgrade).execute(&mut *tx).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("External secrets with local values")
    );
    tx.rollback().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM internalsecretvalues")
            .fetch_one(&mut conn)
            .await
            .unwrap(),
        2
    );
    sqlx::query("DELETE FROM internalsecretvalues WHERE encryptedvalue='conflicting'")
        .execute(&mut conn)
        .await
        .unwrap();
    let before: String = sqlx::query_scalar(fingerprint)
        .fetch_one(&mut conn)
        .await
        .unwrap();
    sqlx::raw_sql(upgrade).execute(&mut conn).await.unwrap();
    assert_eq!(
        before,
        sqlx::query_scalar::<_, String>(fingerprint)
            .fetch_one(&mut conn)
            .await
            .unwrap()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM credentials WHERE protectedconfiguration='sealed'"
        )
        .fetch_one(&mut conn)
        .await
        .unwrap(),
        3
    );
    assert!(sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES(md5('pinned')::uuid,'conflicting')").execute(&mut conn).await.is_err());
    assert!(
        sqlx::query(
            "UPDATE secretdefinitions SET credentialid=md5('Token')::uuid WHERE name='PINNED'"
        )
        .execute(&mut conn)
        .await
        .is_err()
    );
    assert!(
        sqlx::query(
            "UPDATE credentials SET method='Infisical',mountpath=NULL WHERE usage='SecretProvider'"
        )
        .execute(&mut conn)
        .await
        .is_err()
    );
    conn.close().await.unwrap();
    db.close().await;
}
