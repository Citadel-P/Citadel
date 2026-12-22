use super::scoped_fixture::*;
use super::*;
use citadel_adapters::persistence::postgres::tags::PostgresTagRepository;
use citadel_server::api::routes::tags::{TagsHttpState, router};

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn registry_patches_preserve_visibility_filters_and_full_reconciliation() {
    let mut f = fixture().await;
    let [a, b] = std::array::from_fn(|_| Uuid::now_v7());
    for id in [a, b] {
        sqlx::query(
            r#"INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status)
            VALUES($1,'{"$type":"Custom"}',$2,$1::text,$1::text || '.example.test','Active')"#,
        )
        .bind(id)
        .bind(SYSTEM_ACTOR_ID)
        .execute(&f.pool)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO resourcetags(resourcetype, resourceid, tagid, createdbyactorid) VALUES ('Registry',$1,$2,$3)")
        .bind(a).bind(f.tag_id).bind(SYSTEM_ACTOR_ID).execute(&f.pool).await.unwrap();
    let restricted = super::super::lookup::subject(&f).await;
    grant(
        &f,
        restricted.actor_id.value(),
        ResourceType::Registry,
        b,
        0,
    )
    .await;
    let (hub, _, address, cancellation, server) = serve(&f).await;
    let mut admin = connect(&f, &f.administrator, address).await;
    let mut reader = connect(&f, &restricted, address).await;
    join(&mut admin, "registries", 3).await; // Includes the default Docker Hub registry.
    join(&mut reader, "registries", 1).await;
    let scope = Uuid::now_v7();
    let args = json!([{"subscriptionId":scope,"group":"registries","includeDisabled":true,
        "tags":[format!("platform-http-{}",f.tag_id.simple())]}]);
    assert!(invoke_args(&mut admin, "JoinGroup", args).await["error"].is_null());
    assert_eq!(
        receive(&mut admin).await["target"],
        "CollectionSnapshotStarted"
    );
    assert_eq!(receive(&mut admin).await["arguments"][0]["id"], json!(a));

    let notify = |id| {
        hub.publish_resource_change("Registry", id, "registryChanged");
        barrier(&hub);
    };
    notify(b);
    for socket in [&mut admin, &mut reader] {
        let changes = read_until_barrier(socket).await;
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["arguments"][0]["id"], json!(b));
        assert_eq!(changes[0]["arguments"][1], "update");
    }
    sqlx::query("UPDATE registries SET status='Disabled' WHERE id=$1")
        .bind(a)
        .execute(&f.pool)
        .await
        .unwrap();
    notify(a);
    let changes = read_until_barrier(&mut admin).await;
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().any(|e| e["subscriptionId"] == json!(scope)
        && e["arguments"][0]["id"] == json!(a)
        && e["arguments"][1] == "update"));
    assert!(
        changes
            .iter()
            .any(|e| e.get("subscriptionId").is_none()
                && e["arguments"] == json!([{"id":a},"delete"]))
    );
    assert!(read_until_barrier(&mut reader).await.is_empty());

    f.app = f.app.clone().merge(router(TagsHttpState {
        identity: f.lookup_state.platforms.identity.clone(),
        tags: Arc::new(PostgresTagRepository::new(f.pool.clone())),
        realtime: Some(hub.clone()),
    }));
    let response = send_json(
        &f,
        Method::PUT,
        &format!("/api/v1/registries/{a}/tags"),
        f.administrator.clone(),
        json!({"tagIds":[]}),
    )
    .await;
    assert_eq!(json_body(response).await["tags"], json!([]));
    barrier(&hub);
    for socket in [&mut admin, &mut reader] {
        let hint = receive(socket).await;
        assert_eq!(hint["target"], "TagCatalogChanged");
        assert_eq!(hint["arguments"], json!([]));
    }
    let changes = read_until_barrier(&mut admin).await;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["subscriptionId"], json!(scope));
    assert_eq!(changes[0]["arguments"], json!([{"id":a},"delete"]));
    assert!(read_until_barrier(&mut reader).await.is_empty());

    notify(Uuid::nil());
    assert_eq!(read_until_barrier(&mut admin).await.len(), 2);
    assert_eq!(read_until_barrier(&mut reader).await.len(), 1);
    admin.close(None).await.unwrap();
    reader.close(None).await.unwrap();
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}
