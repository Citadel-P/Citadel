use super::scoped_fixture::*;
use super::*;

// A license change would also invalidate every workload capability.
// A tag usage notification reaches both sockets without refreshing rows.
async fn read_catalog_changes(socket: &mut Socket) -> Vec<Value> {
    let mut changes = Vec::new();
    loop {
        let event = receive(socket).await;
        if event["target"] == "TagCatalogChanged" {
            return changes;
        }
        changes.push(event);
    }
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn catalog_patches_only_emit_the_changed_visible_owner() {
    let f = fixture().await;
    let restricted = super::super::lookup::subject(&f).await;
    let [a, b] = std::array::from_fn(|_| Uuid::now_v7());
    let spec: citadel_deployments::DeploymentSpec = serde_json::from_value(json!({
        "image":{"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx"}
    })).unwrap();
    for id in [a, b] {
        sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,$1::text,$2,$3,'Healthy',$4)")
            .bind(id).bind(f.platform_id).bind(spec.to_storage_value().unwrap()).bind(SYSTEM_ACTOR_ID).execute(&f.pool).await.unwrap();
        for statement in [
            "INSERT INTO scripts(id,name,code,createdbyactorid,runasactorid,alertonfailure,enabled,scheduleenabled,scheduletimezone,timeoutseconds) VALUES($1,$1::text,'fixture',$2,$2,false,true,false,'UTC',30)",
            r#"INSERT INTO buildagentpools(id,name,normalizedname,createdbyactorid,provider,providerspec) VALUES($1,$1::text,$1::text,$2,'SelfManagedVm','{"$type":"SelfManagedVm","connectionMode":"EdgeAgent"}')"#,
            "INSERT INTO credentials(id,name,usage,method,destination,protectedconfiguration,createdbyactorid) VALUES($1,$1::text,'Registry','Custom','docker.io','fixture',$2)",
            r#"WITH secret AS (INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$1::text,'InternalEncrypted') RETURNING id)
            INSERT INTO backuprepositories(id,name,normalizedname,passwordsecretid,spec,status,type,createdbyactorid)
            SELECT $1,$1::text,$1::text,id,'{"$type":"FileSystem","location":"Core","platformId":null,"path":"/fixture/backups"}','Ready','FileSystem',$2 FROM secret"#,
        ] {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .bind(id)
                .bind(SYSTEM_ACTOR_ID)
                .execute(&f.pool)
                .await
                .unwrap();
        }
    }
    let catalogs = [
        (
            "deployments",
            ResourceType::Deployment,
            "Deployment",
            "updated",
        ),
        ("scripts", ResourceType::Script, "Script", "resourceChanged"),
        (
            "build-agent-pools",
            ResourceType::BuildAgentPool,
            "BuildAgentPool",
            "ownerChanged",
        ),
        (
            "backup-repositories",
            ResourceType::BackupRepository,
            "BackupRepository",
            "resourceChanged",
        ),
        (
            "credentials",
            ResourceType::Credential,
            "Credential",
            "credentialChanged",
        ),
    ];
    for (_, kind, _, _) in catalogs {
        grant(&f, restricted.actor_id.value(), kind, b, 0).await;
    }
    let (hub, _, address, cancellation, server) = serve(&f).await;
    let principal_reads = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT coalesce(sum(calls),0)::bigint FROM pg_stat_statements
         WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database())
           AND query LIKE '%WITH effective_roles AS%FROM refreshtokens%FROM scriptruns%'
           AND query NOT LIKE '%pg_stat_statements%'",
        )
        .fetch_one(&f.pool)
    };
    let before = if std::env::var_os("CITADEL_REQUIRE_QUERY_COUNTS").is_some() {
        sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
            .execute(&f.pool)
            .await
            .unwrap();
        Some(principal_reads().await.unwrap())
    } else {
        None
    };
    let mut admin = connect(&f, &f.administrator, address).await;
    let mut reader = connect(&f, &restricted, address).await;
    if let Some(before) = before {
        assert_eq!(
            principal_reads().await.unwrap() - before,
            2,
            "one live principal read per subscription"
        );
    }
    for (group, permission, resource, kind) in catalogs {
        join(&mut admin, group, 2).await;
        // Backup repository subscriptions also require a global read grant.
        let subscribed = permission != ResourceType::BackupRepository;
        if subscribed {
            join(&mut reader, group, 1).await;
        } else {
            assert!(invoke(&mut reader, "JoinGroup", group).await["error"].is_string());
        }
        for id in [a, b] {
            let event = if permission == ResourceType::BuildAgentPool && id == a {
                "connectionChanged"
            } else {
                kind
            };
            hub.publish_resource_change(resource, id, event);
            hub.publish_tag_usage_changed();
            let visible = read_catalog_changes(&mut admin).await;
            assert_eq!(visible.len(), 1, "{group}");
            assert_eq!(visible[0]["arguments"][0]["id"], json!(id), "{group}");
            let filtered = read_catalog_changes(&mut reader).await;
            assert_eq!(
                filtered.len(),
                usize::from(subscribed && id == b),
                "{group}"
            );
            if subscribed && id == b {
                assert_eq!(filtered[0]["arguments"][0]["id"], json!(id), "{group}");
            }
        }
        hub.publish_resource_change(resource, Uuid::nil(), "resourceChanged");
        hub.publish_tag_usage_changed();
        assert_eq!(read_catalog_changes(&mut admin).await.len(), 2, "{group}");
        assert_eq!(
            read_catalog_changes(&mut reader).await.len(),
            usize::from(subscribed),
            "{group}"
        );
    }
    admin.close(None).await.unwrap();
    reader.close(None).await.unwrap();
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}
