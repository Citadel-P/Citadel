use super::*;
use citadel_alerts::AlertRepository;
use citadel_updates::ReleaseCheckRepository;

#[tokio::test]
#[ignore = "requires a fresh disposable CITADEL_EXECUTION_DATABASE_URL"]
async fn update_notices_require_an_administrator_even_with_alert_permissions() {
    let _fixture = FIXTURE_LOCK.lock().await;
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_update_test_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let admin = seed_administrator(&pool).await;
    let reader = seed_regular_user(&pool).await;
    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO roles(id,name,roletype) VALUES($1,'Alert manager','Custom')")
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(reader.actor_id.value())
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO permissions(id,permissionlevel,resourcetype,roleid,specificpermissions) VALUES($1,2,$2,$3,0)")
        .bind(Uuid::now_v7()).bind(ResourceType::Alert as i32).bind(role).execute(&pool).await.unwrap();
    let identity = alert_identity(&pool);
    let store = Arc::new(PostgresAlertRepository::new(pool.clone()));
    let updates = citadel_adapters::persistence::postgres::updates::PostgresUpdateRepository::new(
        pool.clone(),
    );
    updates
        .record_check(Ok(None), chrono::Utc::now())
        .await
        .unwrap();
    updates
        .observe_core_availability("0.1.0", Some("0.1.1"))
        .await
        .unwrap();
    while store
        .process_pending_observation(Uuid::now_v7())
        .await
        .unwrap()
    {}
    let id: Uuid =
        sqlx::query_scalar("SELECT id FROM alertevents WHERE type='CoreUpdateAvailable'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let app = alerts_http::router(AlertsHttpState {
        identity,
        store: store.clone(),
        delivery: Arc::new(FakeAlertDelivery),
    });
    for (method, path, body) in [
        (Method::GET, format!("/api/v1/alertEvents/{id}"), None),
        (
            Method::POST,
            "/api/v1/alertEvents/acknowledge".into(),
            Some(json!({"ids":[id]})),
        ),
        (
            Method::POST,
            "/api/v1/alertEvents/resolve".into(),
            Some(json!({"ids":[id],"resolutionNote":"test"})),
        ),
    ] {
        assert_eq!(
            request(&app, method, &path, Some(reader.clone()), body)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let event = store.get_event(id).await.unwrap();
    assert!(event.acknowledged_at.is_none() && event.resolved_at.is_none());
    assert_eq!(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/alertEvents/{}", Uuid::now_v7()),
            Some(reader.clone()),
            None
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    for (actor, count) in [(reader.clone(), 0), (admin.clone(), 1)] {
        let page = response_json(
            request(
                &app,
                Method::GET,
                "/api/v1/alertEvents",
                Some(actor.clone()),
                None,
            )
            .await,
        )
        .await;
        assert_eq!(page["pagedResult"]["totalCount"], count);
        let unresolved = response_json(
            request(
                &app,
                Method::GET,
                "/api/v1/alertEvents/unresolved-count",
                Some(actor),
                None,
            )
            .await,
        )
        .await;
        assert_eq!(unresolved["count"], count);
    }
    let event = response_json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/alertEvents/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(event["severity"], "Info");
    assert_eq!(event["resourcePath"], "/updates");
    assert_eq!(
        request(
            &app,
            Method::POST,
            "/api/v1/alertEvents/acknowledge",
            Some(admin),
            Some(json!({"ids":[id]}))
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert!(store.get_event(id).await.unwrap().acknowledged_at.is_some());
    pool.close().await;
}

fn alert_identity(pool: &sqlx::PgPool) -> Arc<IdentityService> {
    Arc::new(IdentityService::new(
        Arc::new(PostgresIdentityStore::new(pool.clone())),
        Arc::new(citadel_identity::CredentialWork::new(Arc::new(
            Argon2PasswordHasher::default(),
        ))),
        Arc::new(
            JwtSessionTokenCodec::new(&[83_u8; 32], "fixture".into(), "fixture".into()).unwrap(),
        ),
        Arc::new(OpaqueServiceAccountTokenCodec),
        Arc::new(StaticEntitlementService::new(false)),
        Arc::new(SystemClock),
        Arc::new(NoopServiceAccountLastUsedTracker),
        Duration::minutes(15),
        Duration::days(30),
    ))
}

#[tokio::test]
#[ignore = "requires a fresh disposable CITADEL_EXECUTION_DATABASE_URL"]
async fn viewer_and_operator_see_only_alerts_with_readable_owners_and_cannot_manage_them() {
    let _fixture = FIXTURE_LOCK.lock().await;
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_update_test_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let reader = seed_regular_user(&pool).await;
    let owner = seed_dependencies(&pool, reader.actor_id).await.platform;
    let rule: Uuid = sqlx::query_scalar(
        "SELECT id FROM alertrules WHERE type='PlatformHostSecurityUpdatesAvailable'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let visible = Uuid::now_v7();
    let hidden = Uuid::now_v7();
    sqlx::query("INSERT INTO alertevents(id,alertruleid,deduplicationkey,info,resourceid,resourcename,resourcetype,severity,type) VALUES
        ($1,$3,'current','{}',$4,'Host','Platform','Warning','PlatformHostSecurityUpdatesAvailable'),
        ($2,$3,'removed','{}',gen_random_uuid(),'Removed','Platform','Warning','PlatformHostSecurityUpdatesAvailable'),
        (gen_random_uuid(),$3,'instance','{}',NULL,'Instance','Updates','Warning','CoreUpdateAvailable')")
        .bind(visible).bind(hidden).bind(rule).bind(owner).execute(&pool).await.unwrap();
    sqlx::query("WITH tag AS (INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES(gen_random_uuid(),'Ops','ops','#445566',$1) RETURNING id)
        INSERT INTO resourcetags(resourcetype,resourceid,tagid,createdbyactorid) SELECT 'Platform',$2,id,$1 FROM tag")
        .bind(SYSTEM_ACTOR_ID).bind(owner).execute(&pool).await.unwrap();
    for (name, role) in [
        ("Viewers", "30000000-0000-0000-0000-000000000003"),
        ("Operators", "30000000-0000-0000-0000-000000000002"),
    ] {
        check_team_alert_access(
            &pool,
            reader.clone(),
            name,
            Uuid::parse_str(role).unwrap(),
            rule,
            visible,
            hidden,
        )
        .await;
    }
}

async fn check_team_alert_access(
    pool: &sqlx::PgPool,
    reader: ActorPrincipal,
    name: &str,
    role: Uuid,
    rule: Uuid,
    visible: Uuid,
    hidden: Uuid,
) {
    let team = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,type,isenabled) VALUES ($1,'Team',true)")
        .bind(team)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO teams(id,actorid,name) VALUES ($1,$1,$2)")
        .bind(team)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorteammemberships(teamid,memberactorid) VALUES ($1,$2)")
        .bind(team)
        .bind(reader.actor_id.value())
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES ($1,$2)")
        .bind(team)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
    let store = Arc::new(PostgresAlertRepository::new(pool.clone()));
    let app = alerts_http::router(AlertsHttpState {
        identity: alert_identity(pool),
        store: store.clone(),
        delivery: Arc::new(FakeAlertDelivery),
    });
    let count = || store.unresolved_count(reader.actor_id, false);
    assert_eq!(count().await.unwrap(), 1);
    for suffix in ["", "?tags=Ops", "?tags=missing"] {
        let response = request(
            &app,
            Method::GET,
            &format!("/api/v1/alertEvents{suffix}"),
            Some(reader.clone()),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let page = response_json(response).await;
        if suffix == "?tags=missing" {
            assert_eq!(page["pagedResult"]["totalCount"], 0);
        } else {
            assert_eq!(page["pagedResult"]["totalCount"], 1);
            assert_eq!(page["pagedResult"]["items"][0]["id"], visible.to_string());
        }
    }
    for (id, status) in [(visible, StatusCode::OK), (hidden, StatusCode::FORBIDDEN)] {
        assert_eq!(
            request(
                &app,
                Method::GET,
                &format!("/api/v1/alertEvents/{id}"),
                Some(reader.clone()),
                None
            )
            .await
            .status(),
            status
        );
    }
    assert_eq!(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/alertRules/{rule}"),
            Some(reader.clone()),
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    for action in ["acknowledge", "resolve"] {
        assert_eq!(
            request(
                &app,
                Method::POST,
                &format!("/api/v1/alertEvents/{action}"),
                Some(reader.clone()),
                Some(json!({"ids":[visible]}))
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
    }
    sqlx::query("UPDATE actors SET isenabled=false WHERE id=$1")
        .bind(team)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(count().await.unwrap(), 0);
    assert_eq!(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/alertEvents/{visible}"),
            Some(reader),
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
}
