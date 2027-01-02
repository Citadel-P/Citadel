use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use citadel_adapters::persistence::postgres::{
    dashboards::PostgresDashboardRepository,
    identity::authentication::store::{PostgresIdentityStore, StaticEntitlementService},
};
use citadel_adapters::security::identity::crypto::{
    Argon2PasswordHasher, JwtSessionTokenCodec, OpaqueServiceAccountTokenCodec,
};
use citadel_identity::{
    ActorPrincipal, AuthenticatedPrincipalType, CredentialWork, IdentityService,
    NoopServiceAccountLastUsedTracker, SystemClock,
};
use citadel_primitives::{ActorId, PermissionLevel, ResourceType};
use citadel_server::api::routes::dashboards::{DashboardsHttpState, router};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

fn identity(
    pool: &sqlx::PgPool,
    shared_user_ids: impl IntoIterator<Item = Uuid>,
) -> Arc<IdentityService> {
    Arc::new(
        IdentityService::new(
            Arc::new(PostgresIdentityStore::new(pool.clone())),
            Arc::new(CredentialWork::new(Arc::new(
                Argon2PasswordHasher::default(),
            ))),
            Arc::new(
                JwtSessionTokenCodec::new(&[7; 32], "fixture".into(), "fixture".into()).unwrap(),
            ),
            Arc::new(OpaqueServiceAccountTokenCodec),
            Arc::new(StaticEntitlementService::new(true)),
            Arc::new(SystemClock),
            Arc::new(NoopServiceAccountLastUsedTracker),
            chrono::Duration::minutes(15),
            chrono::Duration::days(30),
        )
        .with_shared_user_ids(shared_user_ids),
    )
}

async fn actor(pool: &sqlx::PgPool, admin: bool) -> ActorPrincipal {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,type,isenabled) VALUES($1,'User',true)")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    ActorPrincipal {
        actor_id: ActorId::new(id),
        subject_id: id,
        name: format!("reader-{id}"),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: if admin { vec!["Admin".into()] } else { vec![] },
    }
}

async fn send(
    app: &Router,
    who: &ActorPrincipal,
    method: Method,
    path: &str,
    body: Value,
) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/v1/{path}"))
                .header("content-type", "application/json")
                .extension(who.clone())
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn call(
    app: &Router,
    who: &ActorPrincipal,
    method: Method,
    path: &str,
    body: Value,
    status: StatusCode,
) -> Value {
    let response = send(app, who, method, path, body).await;
    let actual = response.status();
    let bytes = to_bytes(response.into_body(), 200_000).await.unwrap();
    assert_eq!(
        actual,
        status,
        "{path}: {}",
        String::from_utf8_lossy(&bytes)
    );
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn dashboard_visibility_revisions_and_defaults_follow_the_viewer() {
    let db = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&db)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&db).await.unwrap();
    let repository = Arc::new(PostgresDashboardRepository::new(pool.clone()));
    let app = |team| {
        router(DashboardsHttpState {
            dashboards: repository.clone(),
            entitlements: Arc::new(StaticEntitlementService::new(team)),
            identity: identity(&pool, []),
        })
    };
    let (community, team) = (app(false), app(true));
    let owner = actor(&pool, false).await;
    let admin = actor(&pool, true).await;
    let other = actor(&pool, false).await;
    for (actor, role) in [(&other, "Viewer"), (&owner, "Operator")] {
        let grant = sqlx::query(
            "INSERT INTO actorroles(actorid, roleid) SELECT $1,id FROM roles WHERE name=$2",
        )
        .bind(actor.actor_id.value())
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(grant.rows_affected(), 1);
    }
    let examples = call(
        &community,
        &other,
        Method::GET,
        "dashboards?search=Overview",
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let example = &examples["dashboards"][0];
    assert_eq!(example["name"], "Overview");
    assert_eq!(example["visibility"], "InstanceShared");
    assert_eq!(example["canEdit"], false);
    assert_eq!(example["canDelete"], false);
    let example_id = example["id"].as_str().unwrap();
    let example_path = format!("dashboards/{example_id}");
    sqlx::query(r#"UPDATE dashboards SET configuration=jsonb_set(configuration,'{widgets,1,settings,tab}','"Coverage"') WHERE id=$1"#)
        .bind(Uuid::parse_str(example_id).unwrap()).execute(&pool).await.unwrap();
    let saved_example = call(
        &community,
        &admin,
        Method::GET,
        &example_path,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved_example["summary"]["canEdit"], true);
    assert_eq!(saved_example["summary"]["canDelete"], true);
    let mut example_configuration = saved_example["configuration"].clone();
    assert_eq!(
        example_configuration["widgets"][1]["settings"]["tab"],
        "Security"
    );
    let kinds: Vec<_> = example_configuration["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|widget| widget["settings"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "FleetSummary",
            "NeedsAttention",
            "ResourceState",
            "RecentActivity"
        ]
    );
    example_configuration["rangeMinutes"] = json!(360);
    let updated_example = call(
        &community,
        &admin,
        Method::PUT,
        &example_path,
        json!({"revision":1,"name":"Edited Overview","configuration":example_configuration}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(updated_example["summary"]["id"], json!(example_id));
    assert_eq!(updated_example["summary"]["name"], "Edited Overview");
    assert_eq!(updated_example["summary"]["revision"], 2);
    call(
        &community,
        &admin,
        Method::PUT,
        "instance/dashboard-default",
        json!({"dashboardId":example_id}),
        StatusCode::NO_CONTENT,
    )
    .await;
    call(
        &community,
        &admin,
        Method::DELETE,
        &format!("{example_path}?revision=2"),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        citadel_database::MigrationRunner::migrate(&db)
            .await
            .unwrap()
            .applied,
        0
    );
    assert_eq!(
        call(
            &community,
            &other,
            Method::GET,
            "profile/dashboard-default",
            Value::Null,
            StatusCode::OK
        )
        .await,
        json!({"dashboardId":null})
    );

    let private = Uuid::now_v7();
    let shared = Uuid::now_v7();
    let restricted = Uuid::now_v7();
    let config = json!({"schemaVersion":2,"description":"**On call**","rangeMinutes":60,"tags":[],"widgets":[]});
    let board = |id, visibility| json!({"id":id,"name":format!("System {visibility}"),"visibility":visibility,"configuration":config});
    let private_path = format!("dashboards/{private}");
    let restricted_path = format!("dashboards/{restricted}");
    let saved = call(
        &community,
        &owner,
        Method::POST,
        "dashboards",
        board(private, "Private"),
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved["configuration"]["description"], "**On call**");
    assert_eq!(saved["summary"]["revision"], 1);
    let container_pin = json!({"kind":"Container","id":Uuid::now_v7(),"platformId":Uuid::now_v7()});
    for settings in [
        json!({"kind":"Watchlist","pins":[container_pin]}),
        json!({"kind":"Metrics","source":container_pin,"metric":"Cpu","presentation":"Area","color":"Blue","legend":false}),
        json!({"kind":"ResourceSummary"}),
        json!({"kind":"Platforms","limit":5}),
        json!({"kind":"Workloads","resourceKind":"Deployment","limit":5}),
    ] {
        let mut retired = config.clone();
        retired["widgets"] = json!([{"id":Uuid::now_v7(),"title":"Old widget","layout":{"x":0,"y":0,"w":6,"h":4},"settings":settings}]);
        call(
            &community,
            &owner,
            Method::PUT,
            &private_path,
            json!({"revision":1,"name":"System Private","configuration":retired}),
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    assert_eq!(
        call(
            &community,
            &owner,
            Method::GET,
            &private_path,
            Value::Null,
            StatusCode::OK
        )
        .await,
        saved
    );
    assert_eq!(
        call(
            &community,
            &owner,
            Method::POST,
            "dashboards",
            board(private, "Private"),
            StatusCode::OK
        )
        .await,
        saved
    );
    for viewer in [&other, &admin] {
        call(
            &community,
            viewer,
            Method::GET,
            &private_path,
            Value::Null,
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    call(
        &community,
        &other,
        Method::POST,
        "dashboards",
        board(shared, "InstanceShared"),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &community,
        &admin,
        Method::POST,
        "dashboards",
        board(shared, "InstanceShared"),
        StatusCode::OK,
    )
    .await;
    let denied = call(
        &community,
        &admin,
        Method::POST,
        "dashboards",
        board(restricted, "Restricted"),
        StatusCode::FORBIDDEN,
    )
    .await;
    assert_eq!(denied["capability"], "CustomAccessControl");
    call(
        &team,
        &admin,
        Method::POST,
        "dashboards",
        board(restricted, "Restricted"),
        StatusCode::OK,
    )
    .await;
    let picker = call(
        &community,
        &other,
        Method::GET,
        "dashboards",
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(picker["dashboards"].as_array().unwrap().len(), 1);
    assert_eq!(picker["dashboards"][0]["id"], json!(shared));
    assert!(picker["dashboards"][0].get("configuration").is_none());
    // A private name is reserved instance-wide even for someone who cannot read the board.
    let mut duplicate = board(Uuid::now_v7(), "Private");
    duplicate["name"] = json!("  system private  ");
    let rejected = call(
        &community,
        &other,
        Method::POST,
        "dashboards",
        duplicate,
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert_eq!(
        rejected["detail"],
        "That dashboard name is already in use. Choose a different name."
    );
    call(
        &community,
        &other,
        Method::GET,
        &restricted_path,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES ($1,$2,$3,$4,$5,0)")
        .bind(Uuid::now_v7()).bind(other.actor_id.value()).bind(restricted)
        .bind(ResourceType::Dashboard as i32).bind(PermissionLevel::Write as i32).execute(&pool).await.unwrap();
    call(
        &community,
        &owner,
        Method::GET,
        &restricted_path,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let rejected = call(
        &community,
        &other,
        Method::PUT,
        &restricted_path,
        json!({"revision":1,"name":"SYSTEM INSTANCESHARED","configuration":config}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert_eq!(
        rejected["detail"],
        "That dashboard name is already in use. Choose a different name."
    );
    let mut patch = json!({"name":"Updated","revision":1,"configuration":config});
    patch["visibility"] = json!("InstanceShared");
    call(
        &community,
        &other,
        Method::PUT,
        &restricted_path,
        patch.clone(),
        StatusCode::BAD_REQUEST,
    )
    .await;
    patch.as_object_mut().unwrap().remove("visibility");
    let updated = call(
        &community,
        &other,
        Method::PUT,
        &restricted_path,
        patch.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(updated["summary"]["revision"], 2);
    call(
        &community,
        &admin,
        Method::PUT,
        &restricted_path,
        patch,
        StatusCode::CONFLICT,
    )
    .await;
    let concurrent = |name| json!({"name":name,"revision":2,"configuration":config});
    let (first, second) = tokio::join!(
        send(
            &community,
            &admin,
            Method::PUT,
            &restricted_path,
            concurrent("Admin change")
        ),
        send(
            &community,
            &other,
            Method::PUT,
            &restricted_path,
            concurrent("Writer change")
        ),
    );
    let mut statuses = [first.status(), second.status()];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    // An older client may still read a newer definition, but saving must preserve it.
    sqlx::query("UPDATE dashboards SET configuration=jsonb_set(configuration,'{schemaVersion}','3') WHERE id=$1")
        .bind(restricted).execute(&pool).await.unwrap();
    call(
        &community,
        &other,
        Method::PUT,
        &restricted_path,
        json!({"name":"Old editor","revision":3,"configuration":config}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let newer = call(
        &community,
        &other,
        Method::GET,
        &restricted_path,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(newer["configuration"]["schemaVersion"], 3);
    assert_eq!(newer["summary"]["revision"], 3);
    call(
        &community,
        &other,
        Method::DELETE,
        &format!("{restricted_path}?revision=2"),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &community,
        &admin,
        Method::PUT,
        "instance/dashboard-default",
        json!({"dashboardId":shared}),
        StatusCode::NO_CONTENT,
    )
    .await;
    call(
        &community,
        &owner,
        Method::PUT,
        "instance/dashboard-default",
        json!({"dashboardId":private}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &community,
        &owner,
        Method::PUT,
        "profile/dashboard-default",
        json!({"dashboardId":private}),
        StatusCode::NO_CONTENT,
    )
    .await;
    let default = |id| json!({"dashboardId":id});
    assert_eq!(
        call(
            &community,
            &owner,
            Method::GET,
            "profile/dashboard-default",
            Value::Null,
            StatusCode::OK
        )
        .await,
        default(private)
    );
    call(
        &community,
        &owner,
        Method::DELETE,
        &format!("{private_path}?revision=1"),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        call(
            &community,
            &owner,
            Method::GET,
            "profile/dashboard-default",
            Value::Null,
            StatusCode::OK
        )
        .await,
        default(shared)
    );
    call(
        &community,
        &other,
        Method::PUT,
        "profile/dashboard-default",
        default(restricted),
        StatusCode::NO_CONTENT,
    )
    .await;
    sqlx::query("DELETE FROM resourceaccesses WHERE actorid=$1 AND resourceid=$2")
        .bind(other.actor_id.value())
        .bind(restricted)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        call(
            &community,
            &other,
            Method::GET,
            "profile/dashboard-default",
            Value::Null,
            StatusCode::OK
        )
        .await,
        default(shared)
    );
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn dashboard_sharing_enforces_visibility_revision_and_entitlement() {
    let db = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&db)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&db).await.unwrap();
    let app = |team| {
        router(DashboardsHttpState {
            dashboards: Arc::new(PostgresDashboardRepository::new(pool.clone())),
            entitlements: Arc::new(StaticEntitlementService::new(team)),
            identity: identity(&pool, []),
        })
    };
    let (team, community) = (app(true), app(false));
    let admin = actor(&pool, true).await;
    let editor = actor(&pool, false).await;
    let viewer = actor(&pool, false).await;
    let id = Uuid::now_v7();
    let path = format!("dashboards/{id}");
    let sharing = format!("{path}/visibility");
    let settings = json!({"schemaVersion":2,"rangeMinutes":60,"tags":[],"widgets":[]});
    let board = |id, mode| json!({"id":id,"name":format!("{mode} operations"),"visibility":mode,"configuration":settings});
    let change = |revision, mode| json!({"revision":revision,"visibility":mode});
    let share = |app, actor, revision, mode, status| {
        call(
            app,
            actor,
            Method::PUT,
            &sharing,
            change(revision, mode),
            status,
        )
    };
    let default_for_viewer = || {
        call(
            &community,
            &viewer,
            Method::GET,
            "profile/dashboard-default",
            Value::Null,
            StatusCode::OK,
        )
    };
    call(
        &team,
        &admin,
        Method::POST,
        "dashboards",
        board(id, "InstanceShared"),
        StatusCode::OK,
    )
    .await;
    let original_default = default_for_viewer().await;
    call(
        &team,
        &viewer,
        Method::PUT,
        "profile/dashboard-default",
        json!({"dashboardId":id}),
        StatusCode::NO_CONTENT,
    )
    .await;
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES ($1,$2,$3,$4,$5,0)")
        .bind(Uuid::now_v7()).bind(editor.actor_id.value()).bind(id).bind(ResourceType::Dashboard as i32)
        .bind(PermissionLevel::Write as i32).execute(&pool).await.unwrap();
    share(&team, &editor, 1, "Restricted", StatusCode::FORBIDDEN).await;
    let denied = share(&community, &admin, 1, "Restricted", StatusCode::FORBIDDEN).await;
    assert_eq!(denied["capability"], "CustomAccessControl");
    let saved = share(&team, &admin, 1, "Restricted", StatusCode::OK).await;
    assert_eq!(saved["revision"], 2);
    assert_eq!(saved["visibility"], "Restricted");
    let noop = share(&community, &admin, 2, "Restricted", StatusCode::OK).await;
    assert_eq!(noop, saved);
    call(
        &community,
        &viewer,
        Method::GET,
        &path,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let fallback = default_for_viewer().await;
    assert_eq!(fallback, original_default);
    let retained = call(
        &community,
        &editor,
        Method::GET,
        &path,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(retained["summary"]["canEdit"], true);
    assert_eq!(retained["configuration"], settings);
    share(&team, &admin, 1, "InstanceShared", StatusCode::CONFLICT).await;
    share(&team, &admin, 2, "Private", StatusCode::BAD_REQUEST).await;
    share(&community, &admin, 2, "InstanceShared", StatusCode::OK).await;
    let restored = default_for_viewer().await;
    assert_eq!(restored["dashboardId"], json!(id));
    for owner in [&admin, &editor] {
        let private = Uuid::now_v7();
        call(
            &community,
            owner,
            Method::POST,
            "dashboards",
            board(private, "Private"),
            StatusCode::OK,
        )
        .await;
        let status = if owner.actor_id == admin.actor_id {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::NOT_FOUND
        };
        call(
            &team,
            &admin,
            Method::PUT,
            &format!("dashboards/{private}/visibility"),
            change(1, "InstanceShared"),
            status,
        )
        .await;
        let own = call(
            &community,
            owner,
            Method::PUT,
            &format!("dashboards/{private}"),
            json!({"revision":1,"name":"My private notes","configuration":settings}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(own["summary"]["visibility"], "Private");
        assert_eq!(own["summary"]["name"], "My private notes");
        assert_eq!(own["summary"]["revision"], 2);
        call(
            &community,
            owner,
            Method::DELETE,
            &format!("dashboards/{private}?revision=2"),
            Value::Null,
            StatusCode::NO_CONTENT,
        )
        .await;
    }
    call(
        &community,
        &admin,
        Method::DELETE,
        &format!("{path}?revision=3"),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn widget_sources_enforce_access_and_upcoming_orders_enabled_schedules() {
    use citadel_adapters::persistence::postgres::instance::PostgresSchedules;
    use citadel_instance::{ScheduleCatalogPolicy, SchedulePurpose, ScheduleReader};
    let db = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&db)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&db).await.unwrap();
    let app = router(DashboardsHttpState {
        dashboards: Arc::new(PostgresDashboardRepository::new(pool.clone())),
        entitlements: Arc::new(StaticEntitlementService::new(false)),
        identity: identity(&pool, []),
    });
    let viewer = actor(&pool, false).await;
    let admin = actor(&pool, true).await;
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,platformdescriptor,status,volumecount) VALUES($1,'Dashboard source','','Local',1,0,1024,0,'{}','Online',0)").bind(id).execute(&pool).await.unwrap();
    let path = format!("dashboards/sources?kind=Platform&ids={id}");
    assert_eq!(
        call(
            &app,
            &viewer,
            Method::GET,
            &path,
            Value::Null,
            StatusCode::OK
        )
        .await,
        json!([])
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES ($1,$2,$3,$4,$5,0)").bind(Uuid::now_v7()).bind(viewer.actor_id.value()).bind(id).bind(ResourceType::Platform as i32).bind(PermissionLevel::Read as i32).execute(&pool).await.unwrap();
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    for read in ["Attention", "Summary", "States", "Members"] {
        let result = call(
            &app,
            &viewer,
            Method::GET,
            &format!("dashboards/fleet?read={read}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        if read == "Attention" {
            assert_eq!(result["problems"], 1);
            assert_eq!(result["rows"][0]["id"], json!(id));
            assert_eq!(result["rows"][0]["reasons"][0]["code"], "Offline");
        } else if read == "Members" {
            assert_eq!(result["total"], 1);
        } else {
            assert_eq!(
                result["states"],
                json!([{"kind":"Platform","state":"Offline","count":1}])
            );
        }
    }
    for query in ["tab=Updates", "tags=unassigned"] {
        let result = call(
            &app,
            &viewer,
            Method::GET,
            &format!("dashboards/fleet?read=Attention&{query}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(result["rows"], json!([]));
    }
    sqlx::query("UPDATE platforms SET status='Online' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let tagged = call(
        &app,
        &viewer,
        Method::GET,
        &format!("{path}&tags=missing"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(tagged[0]["id"], json!(id));
    assert_eq!(tagged[0]["matchesTags"], false);
    for kind in ["Platform", "Deployment", "Stack", "SwarmService"] {
        let rows = call(
            &app,
            &admin,
            Method::GET,
            &format!("dashboards/sources?kind={kind}&tags=missing"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(rows, json!([]));
    }
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,driftpolicy,stacksource,stackupdatestate) VALUES ($1,'Source budget',$2,'{}','Inline','{}')")
        .bind(stack).bind(admin.actor_id.value()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,spec,status,version) VALUES ($1,$2,$3,$4,'{}','Running','1')")
        .bind(release).bind(stack).bind(id).bind(admin.actor_id.value()).execute(&pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$1 WHERE id=$2")
        .bind(release)
        .bind(stack)
        .execute(&pool)
        .await
        .unwrap();
    let physical: i64 = sqlx::query_scalar(
        "INSERT INTO statisticssources(platformid,containerid) VALUES ($1,$2) RETURNING id",
    )
    .bind(id)
    .bind(Uuid::now_v7())
    .fetch_one(&pool)
    .await
    .unwrap();
    call(
        &app,
        &admin,
        Method::GET,
        "dashboards/sources?kind=Container",
        Value::Null,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let deployment = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,createdbyactorid,name,platformid,spec,status) VALUES ($1,$2,'Pinned deployment',$3,'{}','Healthy')")
        .bind(deployment).bind(admin.actor_id.value()).bind(id).execute(&pool).await.unwrap();
    let source_path = format!("dashboards/sources?kind=Deployment&ids={deployment}");
    for container in [Uuid::now_v7(), Uuid::now_v7()] {
        sqlx::query("INSERT INTO containers(id,name,platformid,deploymentid,dockercontainerid,dockerimageid,state,created,updated,ports) VALUES($1,'Fixture workload',$2,$3,$1::uuid::text,'image','Running',0,0,'[]')")
            .bind(container).bind(id).bind(deployment).execute(&pool).await.unwrap();
        let source = call(
            &app,
            &admin,
            Method::GET,
            &source_path,
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(source[0]["id"], json!(deployment));
        assert_eq!(source[0]["containerProjectionId"], json!(container));
        let states = call(
            &app,
            &viewer,
            Method::GET,
            "dashboards/fleet?read=States&kinds=Container",
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            states["states"],
            json!([{"kind":"Container","state":"Running","count":1}])
        );
        sqlx::query("DELETE FROM containers WHERE id=$1")
            .bind(container)
            .execute(&pool)
            .await
            .unwrap();
    }
    let stack_path = format!("dashboards/sources?kind=Stack&ids={stack}");
    for (first, last, exceeds) in [(1_i32, 8_i32, false), (9, 9, true)] {
        sqlx::query("INSERT INTO statisticsowners(sourceid,stackid,kind,servicename,replicakey) SELECT $1,$2,'Workload','service-'||n,'replica' FROM generate_series($3::integer,$4::integer)n")
            .bind(physical).bind(stack).bind(first).bind(last).execute(&pool).await.unwrap();
        let rows = call(
            &app,
            &admin,
            Method::GET,
            &stack_path,
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(rows[0]["exceedsChartSeriesLimit"], exceeds);
    }
    let now = "2026-11-24T09:00:00Z".parse().unwrap();
    for (name, cron, enabled) in [
        ("Later", "0 12 * * *", true),
        ("Earlier", "0 10 * * *", true),
        ("Disabled", "1 9 * * *", false),
    ] {
        sqlx::query("INSERT INTO scripts(id,name,alertonfailure,code,createdbyactorid,runasactorid,enabled,scheduleenabled,schedulecron,scheduletimezone,timeoutseconds) VALUES($1,$2,false,'',$3,$3,$4,true,$5,'UTC',30)").bind(Uuid::now_v7()).bind(name).bind(viewer.actor_id.value()).bind(enabled).bind(cron).execute(&pool).await.unwrap();
    }
    let store = PostgresSchedules::new(pool, Default::default());
    let fixed = SchedulePurpose::ALL
        .into_iter()
        .filter(|p| p.fixed_interval().is_some())
        .map(|p| (p, now))
        .collect();
    let policy = ScheduleCatalogPolicy {
        blockers: Default::default(),
        max_script_timeout: 300,
        automated_operations: Some(false),
        attention_only: false,
    };
    let rows = store.upcoming(&[], 1, now, fixed, &policy).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "Earlier");
    assert!(
        store
            .upcoming(&["missing".into()], 1, now, Default::default(), &policy)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn fleet_ranks_before_limiting_and_counts_only_visible_owners() {
    let url = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, true).await;
    let reader = actor(&pool, false).await;
    let platform = Uuid::now_v7();
    let app = router(DashboardsHttpState {
        dashboards: Arc::new(PostgresDashboardRepository::new(pool.clone())),
        entitlements: Arc::new(StaticEntitlementService::new(false)),
        identity: identity(&pool, []),
    });
    sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,platformdescriptor,status,volumecount) VALUES($1,'Scale fixture',$1::uuid::text,'Local',1,0,1024,0,'{}','Online',0)").bind(platform).execute(&pool).await.unwrap();
    let problem = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO deployments(id,createdbyactorid,name,platformid,spec,status,autoupdatestate_status,autoupdatestate_currentdigest,autoupdatestate_remotedigest) VALUES($1,$2,'zz-last',$3,'{"Image":{"ResolvedDigest":"sha256:applied"}}','Failed','UpdateAvailable','sha256:applied','sha256:new')"#).bind(problem).bind(admin.actor_id.value()).bind(platform).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES (gen_random_uuid(),$1,$2,$3,$4,0)").bind(reader.actor_id.value()).bind(problem).bind(ResourceType::Deployment as i32).bind(PermissionLevel::Read as i32).execute(&pool).await.unwrap();
    let member_query = "dashboards/fleet?read=Members&kinds=Deployment&state=Failed";
    let member = call(
        &app,
        &reader,
        Method::GET,
        member_query,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(member["total"], 1);
    assert_eq!(member["rows"][0]["id"], json!(problem));
    assert!(member["rows"][0].get("platformName").is_none());
    let platform_search = format!("{member_query}&search=Scale%20Fixture");
    assert_eq!(
        call(
            &app,
            &reader,
            Method::GET,
            &platform_search,
            Value::Null,
            StatusCode::OK
        )
        .await["total"],
        0,
    );
    let visible_platform = call(
        &app,
        &admin,
        Method::GET,
        &platform_search,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(visible_platform["rows"][0]["platformName"], "Scale fixture");

    let running = Uuid::now_v7();
    let stopped = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO containers(id,name,platformid,dockercontainerid,dockerimageid,state,created,updated,ports)
        VALUES($1,'Web container',$3,$1::uuid::text,'sha256:public-web','Running',1700000000,1700000000,'{"80/tcp":[{"hostIP":"::","hostPort":"8080"},{"hostIP":"0.0.0.0","hostPort":"8080"}],"443/tcp":[],"53/udp":[{"HostPort":"5353"}]}'),
              ($2,'Legacy container',$3,$2::uuid::text,'sha256:public-old','Exited',1700000000,1700000000,'[{"PrivatePort":80,"PublicPort":8181,"Type":"tcp"},{"PrivatePort":443,"Type":"tcp"}]')"#)
        .bind(running).bind(stopped).bind(platform).execute(&pool).await.unwrap();
    let containers = "dashboards/fleet?read=Members&kinds=Container&search=SHA256%3APUBLIC&limit=1";
    let first = call(
        &app,
        &admin,
        Method::GET,
        containers,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(first["total"], 2);
    assert_eq!(first["rows"][0]["id"], json!(stopped));
    assert_eq!(first["rows"][0]["publishedPorts"], json!(["8181/tcp"]));
    let second = call(
        &app,
        &admin,
        Method::GET,
        &format!("{containers}&state=Running"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(second["total"], 1);
    assert_eq!(second["rows"][0]["id"], json!(running));
    assert_eq!(second["rows"][0]["image"], "sha256:public-web");
    assert!(second["rows"][0]["createdAt"].is_string());
    assert_eq!(
        second["rows"][0]["publishedPorts"],
        json!(["5353/udp", "8080/tcp"])
    );
    let forbidden_rows = call(
        &app,
        &reader,
        Method::GET,
        containers,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(forbidden_rows["total"], 0);
    let literal = call(
        &app,
        &admin,
        Method::GET,
        &format!("{member_query}&search=%25"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(literal["total"], 0);
    let mut previous = 1;
    for size in [10, 1_000, 10_000] {
        sqlx::query("INSERT INTO deployments(id,createdbyactorid,name,platformid,spec,status) SELECT gen_random_uuid(),$1,'app-'||i,$2,'{}','Healthy' FROM generate_series($3::int+1,$4::int) i").bind(admin.actor_id.value()).bind(platform).bind(previous).bind(size).execute(&pool).await.unwrap();
        previous = size;
        for viewer in [&admin, &reader] {
            for tab in ["All", "Updates"] {
                let result = call(
                    &app,
                    viewer,
                    Method::GET,
                    &format!("dashboards/fleet?read=Attention&kinds=Deployment&tab={tab}&limit=1"),
                    Value::Null,
                    StatusCode::OK,
                )
                .await;
                assert!(
                    serde_json::to_vec(&result).unwrap().len() < 1024,
                    "One preview owner should have a bounded payload at fleet size {size}"
                );
                assert_eq!(result["rows"][0]["id"], json!(problem));
                assert_eq!(result["problems"], 1);
                assert_eq!(result["updates"], 1);
                let pending = if viewer.is_administrator() { size } else { 1 };
                assert_eq!(result["securityTotal"], pending);
                assert_eq!(result["total"], pending);
                assert_eq!(result["rows"][0]["reasons"].as_array().unwrap().len(), 3);
                assert_eq!(
                    result["rows"][0]["reasons"][2]["code"],
                    "Security check pending"
                );
            }
            let states = call(
                &app,
                viewer,
                Method::GET,
                "dashboards/fleet?read=States&kinds=Deployment",
                Value::Null,
                StatusCode::OK,
            )
            .await;
            let total: i64 = states["states"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["count"].as_i64().unwrap())
                .sum();
            assert_eq!(
                total,
                if viewer.is_administrator() {
                    i64::from(size)
                } else {
                    1
                }
            );
        }
    }
    sqlx::query("UPDATE deployments SET spec='{}',status='Stopped' WHERE id=$1")
        .bind(problem)
        .execute(&pool)
        .await
        .unwrap();
    let result = call(
        &app,
        &reader,
        Method::GET,
        "dashboards/fleet?read=Attention",
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["total"], 1);
    assert_eq!(result["problems"], 0);
    assert_eq!(result["updates"], 0);
    assert_eq!(result["securityTotal"], 1);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT set_config('fixture.actor',$1,true),set_config('fixture.platform',$2,true),set_config('fixture.deployment',$3,true)").bind(admin.actor_id.value().to_string()).bind(platform.to_string()).bind(problem.to_string()).execute(&mut *tx).await.unwrap();
    sqlx::raw_sql(include_str!("fixtures/dashboard_attention.sql"))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let get =
        |path: &'static str| call(&app, &admin, Method::GET, path, Value::Null, StatusCode::OK);
    let all = get("dashboards/fleet?read=Attention").await;
    // Platform outages are listed under Problems.
    assert_eq!(all["securityTotal"], 0);
    assert_eq!(all["backups"], 1);
    assert_eq!(
        (&all["total"], &all["problems"], &all["updates"]),
        (&json!(14), &json!(4), &json!(12))
    );
    let rows = all["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0]["kind"], "Platform");
    assert_eq!(rows[1]["id"], json!(problem));
    let backup = rows.iter().find(|r| r["name"] == "payments-daily").unwrap();
    assert_eq!(backup["reasons"][0]["evidence"], "Repository unavailable.");
    assert!(backup["reasons"][0]["target"].is_string());
    let summary = get("dashboards/fleet?read=Summary").await;
    let alerts = get("dashboards/fleet?read=OpenAlerts").await;
    assert_eq!(summary["alerts"], 3);
    assert_eq!(alerts["total"], summary["alerts"]);
    let alert_rows = alerts["rows"].as_array().unwrap();
    assert_eq!(alert_rows.len(), 3);
    for alert in alert_rows {
        let event = &alert["reasons"][0];
        assert_eq!(event["target"], alert["id"]);
        assert!(event["code"].as_str().is_some_and(|code| !code.is_empty()));
        assert!(event["observedAt"].is_string());
    }
    let last = get("dashboards/fleet?read=Attention&tab=Updates&limit=25").await;
    assert!(
        last["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "web-stack" && r["reasons"][0]["target"].is_string())
    );
    let stack = last["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "web-stack")
        .unwrap();
    let images: Vec<_> = stack["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["code"] == "Image update")
        .map(|r| {
            if r["service"] == "web" {
                assert_eq!(
                    r["imageDetails"],
                    json!([{"os":"linux","architecture":"arm64","currentVersion":"1.27.1","availableVersion":"1.27.2","rebuilt":false}])
                );
            } else {
                assert!(r.get("imageDetails").is_none());
            }
            (
                r["service"].as_str().unwrap(),
                r["image"].as_str().unwrap(),
                r["currentEvidence"].as_str().unwrap(),
                r["evidence"].as_str().unwrap(),
                r["occurrences"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        images,
        [
            ("cache", "redis:7", "old-cache", "new-cache", 1),
            ("web", "nginx:1.27", "old", "new", 1)
        ]
    );
    let deployment = &rows[1];
    assert_eq!(deployment["platformName"], "Scale fixture");
    let update = deployment["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["code"] == "Image update")
        .unwrap();
    assert_eq!(
        (&update["currentEvidence"], &update["evidence"]),
        (&json!("current"), &json!("remote"))
    );
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM tags t JOIN resourcetags rt ON rt.tagid=t.id WHERE rt.resourceid=$1",
    )
    .bind(problem)
    .fetch_all(&pool)
    .await
    .unwrap();
    let scoped = call(
        &app,
        &reader,
        Method::GET,
        &format!(
            "dashboards/fleet?read=Attention&tags={}&tags={}",
            tags[0], tags[1]
        ),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(scoped["total"], 1);
    assert!(scoped["rows"][0].get("platformName").is_none());
    assert_eq!(scoped["rows"][0]["reasons"].as_array().unwrap().len(), 3);
    assert_eq!(
        scoped["rows"][0]["reasons"][2]["code"],
        "Security check offline"
    );
    sqlx::query("INSERT INTO backupruns(id,backuppolicyid,backuprepositoryid,policynamesnapshot,repositorytypesnapshot,snapshotavailability,sourcesnapshot,status,trigger,triggeredbyactorid,completedat) SELECT gen_random_uuid(),id,backuprepositoryid,name,'Local','Available','{}','Succeeded','Scheduled',runasactorid,now() FROM backuppolicies WHERE normalizedname='r4-payments-daily'").execute(&pool).await.unwrap();
    assert_eq!(
        get("dashboards/fleet?read=Attention&kinds=BackupPolicy").await["total"],
        0
    );
    history_plans::compare(&admin, &reader, &tags[0]).await;
}

#[path = "dashboards_http/history_plans.rs"]
mod history_plans;

#[path = "dashboards_http/activity.rs"]
mod activity;

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn shared_accounts_can_read_dashboards_but_cannot_change_them() {
    let url = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let mut user = actor(&pool, false).await;
    user.subject_id = Uuid::now_v7();
    let administrator = actor(&pool, true).await;
    let dashboard = Uuid::now_v7();
    let name = format!("Shared account board {dashboard}");
    let config = json!({"schemaVersion":2,"rangeMinutes":60,"tags":[],"widgets":[]});
    let app = |shared| {
        router(DashboardsHttpState {
            dashboards: Arc::new(PostgresDashboardRepository::new(pool.clone())),
            entitlements: Arc::new(StaticEntitlementService::new(true)),
            identity: identity(&pool, shared),
        })
    };
    let regular = app(vec![]);
    let payload =
        json!({"id": dashboard, "name": name, "visibility": "Private", "configuration": config});
    let created = call(
        &regular,
        &user,
        Method::POST,
        "dashboards",
        payload.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(created["summary"]["canEdit"], true);
    let revision = created["summary"]["revision"].as_i64().unwrap();
    let path = format!("dashboards/{dashboard}");
    let shared = app(vec![user.subject_id]);
    let summary = call(
        &shared,
        &user,
        Method::GET,
        &path,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(summary["summary"]["canEdit"], false);
    assert_eq!(summary["summary"]["canDelete"], false);
    let list = call(
        &shared,
        &user,
        Method::GET,
        "dashboards",
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let listed = list["dashboards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == dashboard.to_string())
        .unwrap();
    assert_eq!(listed["canEdit"], false);
    assert_eq!(listed["canDelete"], false);

    for (method, route, body) in [
        (
            Method::POST,
            "dashboards".into(),
            json!({"id":Uuid::now_v7(),"name":"Blocked create","visibility":"Private","configuration":config}),
        ),
        (
            Method::PUT,
            path.clone(),
            json!({"revision":revision,"name":"Blocked update","configuration":config}),
        ),
        (
            Method::DELETE,
            format!("{path}?revision={revision}"),
            Value::Null,
        ),
        (
            Method::PUT,
            "profile/dashboard-default".into(),
            json!({"dashboardId":dashboard}),
        ),
    ] {
        call(&shared, &user, method, &route, body, StatusCode::FORBIDDEN).await;
    }
    // A configured account remains read-only even if it has the administrator role.
    user.roles = vec!["Admin".into()];
    for (route, body) in [
        (
            format!("{path}/visibility"),
            json!({"revision":revision,"visibility":"Restricted"}),
        ),
        (
            "instance/dashboard-default".into(),
            json!({"dashboardId":null}),
        ),
    ] {
        call(
            &shared,
            &user,
            Method::PUT,
            &route,
            body,
            StatusCode::FORBIDDEN,
        )
        .await;
    }
    let persisted = call(
        &shared,
        &user,
        Method::GET,
        &path,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(persisted, summary);
    let other = Uuid::now_v7();
    call(&shared,&administrator, Method::POST,"dashboards",
        json!({"id":other,"name":format!("Admin board {other}"),"visibility":"InstanceShared","configuration":config}),
        StatusCode::OK,
    ).await;
}

#[path = "dashboards_http/attention.rs"]
mod attention;

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn attention_tracks_current_security_checks_for_visible_workloads() {
    let url = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, true).await;
    let reader = actor(&pool, false).await;
    let app = router(DashboardsHttpState {
        dashboards: Arc::new(PostgresDashboardRepository::new(pool.clone())),
        entitlements: Arc::new(StaticEntitlementService::new(false)),
        identity: identity(&pool, []),
    });
    let platform = Uuid::now_v7();
    let deployment = Uuid::now_v7();
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,platformdescriptor,status,volumecount,workloadpolicy)
        VALUES($1,'Security fixture','','Local',1,0,1024,0,'{"$type":"DockerStandalone"}','Online',0,'{"mode":"Disabled"}')"#)
        .bind(platform).execute(&pool).await.unwrap();
    sqlx::query(r#"INSERT INTO deployments(id,createdbyactorid,name,platformid,spec,status,autoupdatestate_status,autoupdatestate_currentdigest,autoupdatestate_remotedigest)
        VALUES($1,$2,'Web',$3,'{"Image":{"ResolvedDigest":"sha256:one"}}','Failed','UpdateAvailable','sha256:one','sha256:two')"#)
        .bind(deployment).bind(admin.actor_id.value()).bind(platform).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,driftpolicy,stacksource,stackupdatestate) VALUES ($1,'Private Stack',$2,'{}','Inline','{}')")
        .bind(stack).bind(admin.actor_id.value()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,spec,status,version) VALUES ($1,$2,$3,$4,'{}','Running','1')")
        .bind(release).bind(stack).bind(platform).bind(admin.actor_id.value()).execute(&pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$1 WHERE id=$2")
        .bind(release)
        .bind(stack)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES (gen_random_uuid(),$1,$2,$3,1,0)")
        .bind(reader.actor_id.value()).bind(deployment).bind(ResourceType::Deployment as i32).execute(&pool).await.unwrap();
    let security = "dashboards/fleet?read=Attention&tab=Security";
    let get =
        |path: &'static str| call(&app, &admin, Method::GET, path, Value::Null, StatusCode::OK);
    let limited = || {
        call(
            &app,
            &reader,
            Method::GET,
            security,
            Value::Null,
            StatusCode::OK,
        )
    };
    let disabled = get(security).await;
    assert_eq!(disabled["securityState"], "Disabled");
    assert!(disabled["securityValidUntil"].is_null());
    assert_eq!(disabled["securityPlatformId"], json!(platform));
    assert_eq!(disabled["canConfigureSecurity"], true);
    let stacks_only = get("dashboards/fleet?read=Attention&kinds=Stack").await;
    assert_eq!(stacks_only["securityState"], "Disabled");
    assert_eq!(stacks_only["securityPlatformId"], json!(platform));
    let read_only = limited().await;
    assert_eq!(read_only["canConfigureSecurity"], false);
    assert!(read_only.get("securityPlatformId").is_none());
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES (gen_random_uuid(),$1,$2,$3,2,0)")
        .bind(reader.actor_id.value()).bind(platform).bind(ResourceType::Platform as i32).execute(&pool).await.unwrap();
    assert_eq!(limited().await["canConfigureSecurity"], false);
    sqlx::query(
        "UPDATE resourceaccesses SET specificpermissions=$1 WHERE actorid=$2 AND resourceid=$3",
    )
    .bind(citadel_primitives::SpecificPermission::ManagePlatformSecurity as i32)
    .bind(reader.actor_id.value())
    .bind(platform)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(limited().await["canConfigureSecurity"], true);

    sqlx::query(r#"UPDATE platforms SET workloadpolicy='{"mode":"Evaluate"}' WHERE id=$1"#)
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let pending = get(security).await;
    assert_eq!(pending["securityState"], "Pending");
    assert_eq!(pending["securityTotal"], 2);
    assert_eq!(pending["security"], 0);
    sqlx::query("UPDATE workloadsecuritychecks c SET outcome='Complete',revision=p.policyrevision,acknowledged=c.generation,
        observedat=now(),completedat=now(),validuntil=now()+interval '30 min',findings=ARRAY['First','Second']
        FROM platforms p WHERE p.id=c.platformid").execute(&pool).await.unwrap();
    sqlx::query("UPDATE workloadsecuritychecks SET outcome='Unverified',lastattemptat=now(),attemptissue='Missing container' WHERE id=$1")
        .bind(stack).execute(&pool).await.unwrap();
    let all = get("dashboards/fleet?read=Attention").await;
    assert_eq!(all["total"], 2);
    assert_eq!(all["problems"], 1);
    assert_eq!(all["security"], 1);
    assert_eq!(all["securityTotal"], 2);
    assert_eq!(all["updates"], 1);
    let page = get("dashboards/fleet?read=Attention&tab=Security&limit=1&offset=1").await;
    assert_eq!(page["rows"][0]["id"], json!(stack));
    assert_eq!(
        page["rows"][0]["reasons"][0]["findings"],
        json!(["Missing container"])
    );
    let visible = limited().await;
    assert_eq!(visible["security"], 1);
    assert_eq!(
        visible["rows"][0]["reasons"][1]["findings"],
        json!(["First", "Second"])
    );
    assert_eq!(
        get("dashboards/fleet?read=Attention&tab=Security&tags=missing").await["security"],
        0
    );
    let unverified = get("dashboards/fleet?read=Attention&tab=Security&kinds=Stack").await;
    assert_eq!(unverified["security"], 0);
    assert_eq!(unverified["securityTotal"], 1);
    sqlx::query("UPDATE workloadsecuritychecks SET validuntil=now() WHERE id=$1")
        .bind(deployment)
        .execute(&pool)
        .await
        .unwrap();
    let stale = limited().await;
    assert_eq!(stale["securityState"], "Incomplete");
    assert_eq!(stale["securityTotal"], 1);
    assert!(stale["securityValidUntil"].is_null());
    assert_eq!(stale["security"], 0);
    assert_eq!(stale["rows"][0]["id"], json!(deployment));
    assert!(stale["rows"].to_string().contains("Security check stale"));
    sqlx::query("UPDATE workloadsecuritychecks SET findings='{}',validuntil=now()+interval '30 min' WHERE id=$1")
        .bind(deployment).execute(&pool).await.unwrap();
    let clean = limited().await;
    assert_eq!(clean["securityState"], "Checked");
    assert_eq!(clean["securityTotal"], 0);
    assert_eq!(clean["security"], 0);
    // A clean workload is insufficient when the host result is stale, unavailable
    // or unclassified. The host can also expire before a clean workload does.
    let update_host = |report: Value| {
        sqlx::query("UPDATE platforms SET platformdescriptor=json_build_object('$type','Docker','hostUpdates',$2::jsonb) WHERE id=$1")
            .bind(platform).bind(report).execute(&pool)
    };
    let now = chrono::Utc::now();
    let refresh = now - chrono::Duration::minutes(359);
    let host = json!({"checking":false, "unavailable":false,"securityCount":0,"total":3,
        "queriedAt":now,"refreshedAt":refresh});
    update_host(host.clone()).await.unwrap();
    let host_clean = limited().await;
    assert_eq!(host_clean["securityState"], "Checked");
    assert_eq!(host_clean["securityTotal"], 0);
    let host_expiry =
        chrono::DateTime::parse_from_rfc3339(host_clean["securityValidUntil"].as_str().unwrap())
            .unwrap();
    assert_eq!(
        host_expiry.timestamp(),
        (refresh + chrono::Duration::hours(6)).timestamp()
    );
    for (field, value) in [
        ("refreshedAt", json!(now - chrono::Duration::hours(7))),
        ("unavailable", json!(true)),
        ("securityCount", Value::Null),
    ] {
        let mut report = host.clone();
        report[field] = value;
        update_host(report).await.unwrap();
        let incomplete = limited().await;
        assert_eq!(incomplete["securityState"], "Incomplete", "{field}");
        assert_eq!(incomplete["securityTotal"], 1);
        assert_eq!(incomplete["security"], 0);
        assert_eq!(
            get("dashboards/fleet?read=Attention&kinds=Deployment").await["securityState"],
            "Checked"
        );
    }
    sqlx::query(
        r#"UPDATE platforms SET platformdescriptor='{"$type":"DockerStandalone"}' WHERE id=$1"#,
    )
    .bind(platform)
    .execute(&pool)
    .await
    .unwrap();
    // A clean Stack outside the preview still determines the deadline, but only
    // for readers with access to it and only when it matches the filter.
    assert!(clean["securityValidUntil"].is_string());
    let earlier: Value = sqlx::query_scalar("UPDATE workloadsecuritychecks SET outcome='Complete',findings='{}',validuntil=now()+interval '5 min' WHERE id=$1 RETURNING to_jsonb(validuntil)")
        .bind(stack).fetch_one(&pool).await.unwrap();
    let empty = get(security).await;
    assert_eq!(empty["rows"], json!([]));
    assert_eq!(empty["securityValidUntil"], earlier);
    assert_ne!(earlier, clean["securityValidUntil"]);
    assert_eq!(
        limited().await["securityValidUntil"],
        clean["securityValidUntil"]
    );
    assert_eq!(
        get("dashboards/fleet?read=Attention&kinds=Deployment").await["securityValidUntil"],
        clean["securityValidUntil"]
    );
    assert!(
        get("dashboards/fleet?read=Attention&tags=missing").await["securityValidUntil"].is_null()
    );
    // Incomplete coverage ignores the next clean expiry, but still tracks a
    // later finding even if the current page does not include that workload.
    let expired = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,createdbyactorid,name,platformid,spec,status) VALUES($1,$2,'Expired',$3,'{}','Running')")
        .bind(expired).bind(admin.actor_id.value()).bind(platform).execute(&pool).await.unwrap();
    sqlx::query("UPDATE workloadsecuritychecks c SET outcome='Complete',revision=p.policyrevision,acknowledged=c.generation,
        observedat=now()-interval '31 min',completedat=now()-interval '31 min',validuntil=now()-interval '1 min'
        FROM platforms p WHERE p.id=c.platformid AND c.id=$1")
        .bind(expired).execute(&pool).await.unwrap();
    sqlx::query("UPDATE workloadsecuritychecks SET findings=ARRAY['Missing limit'] WHERE id=$1")
        .bind(deployment)
        .execute(&pool)
        .await
        .unwrap();
    let incomplete = get("dashboards/fleet?read=Attention&tab=Security&limit=1&offset=1").await;
    assert_eq!(incomplete["securityState"], "Incomplete");
    assert_eq!(incomplete["rows"][0]["id"], json!(expired));
    assert_eq!(incomplete["securityTotal"], 2);
    assert_eq!(incomplete["security"], 1);
    assert_eq!(
        incomplete["securityValidUntil"],
        clean["securityValidUntil"]
    );
    // Adding pending workloads must preserve the finding and its deadline
    // when the scope grows from three workloads to 32 and then 33.
    let preview = "dashboards/fleet?read=Attention&tab=Security&limit=1";
    let mut finding = get(preview).await;
    assert_eq!(finding["rows"][0]["id"], json!(deployment));
    assert_eq!(finding["securityTotal"], 2);
    for (first, last) in [(1, 29), (30, 30)] {
        sqlx::query("INSERT INTO deployments(id,createdbyactorid,name,platformid,spec,status)
            SELECT gen_random_uuid(),$1,'Pending check '||n,$2,'{}','Running' FROM generate_series($3::int,$4::int) n")
            .bind(admin.actor_id.value()).bind(platform).bind(first).bind(last)
            .execute(&pool).await.unwrap();
        finding["securityTotal"] = json!(2 + last);
        finding["total"] = json!(2 + last);
        assert_eq!(get(preview).await, finding);
    }
    sqlx::query("UPDATE workloadsecuritychecks SET findings='{}' WHERE id=$1")
        .bind(deployment)
        .execute(&pool)
        .await
        .unwrap();
    let incomplete = get(security).await;
    assert_eq!(incomplete["securityState"], "Incomplete");
    assert_eq!(incomplete["security"], 0);
    assert!(incomplete["securityValidUntil"].is_null());
    sqlx::query(r#"UPDATE platforms SET workloadpolicy='{"mode":"Disabled"}' WHERE id=$1"#)
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(get(security).await["security"], 0);

    let swarm = Uuid::now_v7();
    let service = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,platformdescriptor,status,volumecount,workloadpolicy)
        VALUES($1,'Swarm fixture','swarm','Local',1,0,1024,0,'{"$type":"DockerSwarm"}','Online',0,'{"mode":"Enforced"}')"#)
        .bind(swarm).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmservices(id,name,dockername,dockerserviceid,platformid,createdbyactorid,desiredspechash,health,spec,synchronizationstate,updatedat)
        VALUES($1,'Worker','worker','worker-1',$2,$3,'hash','Healthy','{}','InSync',now())")
        .bind(service).bind(swarm).bind(admin.actor_id.value()).execute(&pool).await.unwrap();
    sqlx::query(
        "UPDATE workloadsecuritychecks SET outcome='Unverified',lastattemptat=now() WHERE id=$1",
    )
    .bind(service)
    .execute(&pool)
    .await
    .unwrap();
    let mixed = get(security).await;
    assert_eq!(mixed["security"], 0);
    assert_eq!(mixed["securityTotal"], 2);
    let rows = mixed["rows"].as_array().unwrap();
    let worker = rows.iter().find(|row| row["id"] == json!(service)).unwrap();
    assert_eq!(worker["reasons"][0]["findings"], json!([]));
    assert_eq!(limited().await["securityState"], "Disabled");
}
