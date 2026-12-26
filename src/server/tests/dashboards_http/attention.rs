use super::*;

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn attention_matches_image_digests_without_repository_prefixes() {
    let url = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, true).await;
    let app = router(DashboardsHttpState {
        dashboards: Arc::new(PostgresDashboardRepository::new(pool.clone())),
        entitlements: Arc::new(StaticEntitlementService::new(false)),
        identity: identity(&pool, []),
    });
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,platformdescriptor,status,volumecount) VALUES($1,'Host','','Local',1,0,1024,0,'{}','Online',0)")
        .bind(platform).execute(&pool).await.unwrap();
    // Docker can return a repository-qualified reference. The update checker stores bare digests.
    sqlx::query(r#"INSERT INTO deployments(id,createdbyactorid,name,platformid,spec,status,autoupdatestate_status,autoupdatestate_currentdigest,autoupdatestate_remotedigest)
        VALUES (gen_random_uuid(),$1,'forgejo',$2,'{"Image":{"ResolvedDigest":"codeberg.org/forgejo/forgejo@sha256:abc"}}','Healthy','UpdateAvailable','sha256:abc','sha256:def'),
               (gen_random_uuid(),$1,'stale',$2,'{"Image":{"ResolvedDigest":"other@sha256:123"}}','Healthy','UpdateAvailable','sha256:abc','sha256:def'),
               (gen_random_uuid(),$1,'same',$2,'{"Image":{"ResolvedDigest":"sha256:abc"}}','Healthy','UpdateAvailable','sha256:abc','sha256:ABC')"#)
        .bind(admin.actor_id.value()).bind(platform).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmservices(id,platformid,createdbyactorid,name,dockername,spec,desiredspechash,health,synchronizationstate,updatedat,
        appliedimagedigest,autoupdatestate_status,autoupdatestate_currentdigest,autoupdatestate_remotedigest)
        VALUES (gen_random_uuid(),$1,$2,'worker','worker','{}','desired','Healthy','Synchronized',now(),
                'registry.example/worker@sha256:ABC','UpdateAvailable','sha256:abc','sha256:def')")
        .bind(platform).bind(admin.actor_id.value()).execute(&pool).await.unwrap();
    let result = call(
        &app,
        &admin,
        Method::GET,
        "dashboards/fleet?read=Attention&tab=Updates",
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["updates"], 2);
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for name in ["forgejo", "worker"] {
        let row = rows.iter().find(|row| row["name"] == name).unwrap();
        assert_eq!(row["reasons"][0]["code"], "Image update");
        assert_eq!(row["reasons"][0]["currentEvidence"], "sha256:abc");
        assert_eq!(row["reasons"][0]["evidence"], "sha256:def");
    }
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn attention_shows_only_current_visible_workload_diagnostics() {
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
    let service = Uuid::now_v7();
    let actor = admin.actor_id.value();
    sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,platformdescriptor,status,volumecount) VALUES($1,'Host','','Local',1,0,1024,0,'{}','Online',0)")
        .bind(platform).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO deployments(id,createdbyactorid,name,platformid,spec,status) VALUES($1,$2,'nginx-01',$3,'{}','Degraded')")
        .bind(deployment).bind(actor).bind(platform).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES (gen_random_uuid(),$1,$2,$3,1,0)")
        .bind(reader.actor_id.value()).bind(deployment).bind(ResourceType::Deployment as i32).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,driftpolicy,stacksource,stackupdatestate) VALUES ($1,'counter-2',$2,'{}','WebEditor','{}')")
        .bind(stack).bind(actor).execute(&pool).await.unwrap();
    sqlx::query("WITH release AS (INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,spec,status,version) VALUES (gen_random_uuid(),$1,$2,$3,'{}','Failed','1') RETURNING id)
        UPDATE stacks SET currentstackreleaseid=release.id FROM release WHERE stacks.id=$1")
        .bind(stack).bind(platform).bind(actor).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmservices(id,platformid,createdbyactorid,name,dockername,spec,desiredspechash,health,synchronizationstate,updatedat,
        operationid,operationkind,operationstate,targetdesiredspechash,targetrowversion,preparedat,completedat,operationclusterid,operationactorid,resultmessage)
        VALUES ($1,$2,$3,'worker','worker','{}','desired','Failed','DesiredChangesPending',now(),
        gen_random_uuid(),'Apply','Rejected','desired',1,now(),now(),'cluster',$3,'Service port is occupied.')")
        .bind(service).bind(platform).bind(actor).execute(&pool).await.unwrap();
    sqlx::query(r#"INSERT INTO activityevents(id,platformid,resourceid,resourcename,resourcetype,eventtype,info,createdbyactorid,status,createdat) VALUES
        (gen_random_uuid(),$1,$2,'nginx','Deployment','DeploymentApplied','{"Result":{"Message":"Container name in use."},"Deployment":{"Spec":"private"}}',$4,'Failure',now()-interval '1 minute'),
        (gen_random_uuid(),$1,$2,'nginx-01','Deployment','DeploymentRenamed','{}',$4,'Success',now()),
        (gen_random_uuid(),$1,$3,'counter-2','Stack','StackApplied','{"Result":{"Message":"Host port already allocated."}}',$4,'Failure',now()-interval '1 minute'),
        (gen_random_uuid(),$1,$3,'counter-2','Stack','StackUpdated','{}',$4,'Success',now()),
        (gen_random_uuid(),$1,$2,'nginx-01','Deployment','DeploymentRuntimeFindingsChanged','{}',$4,'Warning',now()),
        (gen_random_uuid(),$1,$3,'counter-2','Stack','StackWebhookReceived','{}',$4,'Success',now())"#)
        .bind(platform).bind(deployment).bind(stack).bind(actor).execute(&pool).await.unwrap();

    let path = "dashboards/fleet?read=Attention&tab=Problems";
    let visible = call(
        &app,
        &reader,
        Method::GET,
        path,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(visible["total"], 1);
    let reason = &visible["rows"][0]["reasons"][0];
    assert_eq!(reason["code"], "Degraded");
    assert_eq!(reason["evidence"], "Container name in use.");
    assert!(reason["observedAt"].is_string());
    assert!(!visible.to_string().contains("private"));

    let get = || call(&app, &admin, Method::GET, path, Value::Null, StatusCode::OK);
    let all = get().await;
    assert_eq!(all["total"], 3);
    for (id, message) in [
        (stack, "Host port already allocated."),
        (service, "Service port is occupied."),
    ] {
        let row = all["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == json!(id))
            .unwrap();
        assert_eq!(row["reasons"][0]["evidence"], message);
    }
    // A bad text payload must neither take down the fleet page nor revive an older failure.
    sqlx::query("INSERT INTO activityevents(id,platformid,resourceid,resourcename,resourcetype,eventtype,info,createdbyactorid,status,createdat)
        VALUES(gen_random_uuid(),$1,$2,'nginx-01','Deployment','DeploymentApplied','{',$3,'Failure',now()-interval '10 seconds')")
        .bind(platform).bind(deployment).bind(actor).execute(&pool).await.unwrap();
    let malformed = get().await;
    assert_eq!(malformed["total"], 3);
    assert!(!malformed.to_string().contains("Container name in use."));
    assert!(
        malformed
            .to_string()
            .contains("Host port already allocated.")
    );

    sqlx::query(r#"INSERT INTO activityevents(id,platformid,resourceid,resourcename,resourcetype,eventtype,info,createdbyactorid,status,createdat) VALUES
        (gen_random_uuid(),$1,$2,'nginx-01','Deployment','DeploymentDegraded','{"Reason":"The container is missing."}',$4,'Warning',now()),
        (gen_random_uuid(),$1,$3,'counter-2','Stack','StackApplied','{}',$4,'Success',now())"#)
        .bind(platform).bind(deployment).bind(stack).bind(actor).execute(&pool).await.unwrap();
    sqlx::query("UPDATE swarmservices SET dockerserviceid='service' WHERE id=$1")
        .bind(service)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO swarmserviceprojections(platformid,dockerserviceid,configids,desiredtaskcount,image,labels,mode,name,networkids,observedat,ports,runningtaskcount,secretids,swarmserviceid,updatestate,versionindex,ownership)
        VALUES($1,'service','[]',3,'nginx','{}','replicated','worker','[]',now(),'[]',2,'[]',$2,'completed',1,'CitadelService')")
        .bind(platform).bind(service).execute(&pool).await.unwrap();
    let updated = get().await;
    assert!(updated.to_string().contains("2 of 3 tasks are running."));
    assert!(!updated.to_string().contains("Service port is occupied."));
    assert!(updated.to_string().contains("The container is missing."));
    assert!(!updated.to_string().contains("Container name in use."));
    assert!(!updated.to_string().contains("Host port already allocated."));
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_DASHBOARD_DATABASE_URL"]
async fn host_security_uses_readable_reports_independently_of_alerts() {
    let url = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let reader = actor(&pool, false).await;
    let app = router(DashboardsHttpState {
        dashboards: Arc::new(PostgresDashboardRepository::new(pool.clone())),
        entitlements: Arc::new(StaticEntitlementService::new(false)),
        identity: identity(&pool, []),
    });
    let platform = Uuid::now_v7();
    let report = json!({"checking":false,"unavailable":false,"total":41,"securityCount":2,"queriedAt":chrono::Utc::now(),"refreshedAt":chrono::Utc::now()});
    sqlx::query("INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,platformdescriptor,status,volumecount,workloadpolicy) VALUES($1,'Host','','Local',1,0,1024,0,$2,'Online',0,'{\"mode\":\"Disabled\"}')")
        .bind(platform).bind(json!({"$type":"Docker","hostUpdates":report})).execute(&pool).await.unwrap();
    let get = |path| {
        call(
            &app,
            &reader,
            Method::GET,
            path,
            Value::Null,
            StatusCode::OK,
        )
    };
    let security = "dashboards/fleet?read=Attention&tab=Security";
    assert_eq!(get(security).await["security"], 0);
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,0,1,0)").bind(reader.actor_id.value()).bind(platform).execute(&pool).await.unwrap();
    let current = get(security).await;
    assert_eq!(current["security"], 1);
    assert_eq!(
        current["rows"][0]["reasons"][0]["code"],
        "Host security updates"
    );
    assert_eq!(current["rows"][0]["reasons"][0]["evidence"], "2");
    assert!(current["securityValidUntil"].is_string());
    assert_eq!(
        get("dashboards/fleet?read=Attention&tab=Security&tags=missing").await["security"],
        0
    );
    for changes in [
        json!({"securityCount":0}),
        json!({"securityCount":null}),
        json!({"unavailable":true}),
        json!({"refreshedAt":chrono::Utc::now()-chrono::Duration::hours(7)}),
    ] {
        sqlx::query("UPDATE platforms SET platformdescriptor=json_build_object('hostUpdates',$2::jsonb || $3::jsonb) WHERE id=$1").bind(platform).bind(&report).bind(changes).execute(&pool).await.unwrap();
        assert_eq!(get(security).await["security"], 0);
    }
    sqlx::query("UPDATE platforms SET platformdescriptor=$2 WHERE id=$1")
        .bind(platform)
        .bind(json!({"$type":"DockerSwarm","nodeID":"manager","hostUpdates":report}))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO swarmnodeprojections(platformid,dockernodeid,address,architecture,availability,desiredtaskcount,engineversion,hostname,isleader,labels,observedat,operatingsystem,reachability,role,runningtaskcount,status,versionindex)
        SELECT $1,id,'','amd64','active',0,'',id,false,'{}',now(),'linux','reachable','worker',0,'ready',1 FROM unnest(ARRAY['manager','worker','stale']) id").bind(platform).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmnoderuntimeprojectionstates(platformid,dockernodeid,isstale,lastsuccessfulreconciliationat,hostupdates)
        SELECT platformid,dockernodeid,dockernodeid='stale',now(),$2 FROM swarmnodeprojections WHERE platformid=$1")
        .bind(platform).bind(&report).execute(&pool).await.unwrap();
    // A runtime projection can outlive its node Agent binding. Only the manager
    // counts before a current worker connects.
    assert_eq!(
        get(security).await["rows"][0]["reasons"][0]["evidence"],
        "2"
    );
    sqlx::query("INSERT INTO edgeagentbindings(id,platformid,resourceid,agentid,agentfingerprint,agentpublickey,dockernodeid,connectionstatus,protocolversion,lastheartbeatatutc)
        SELECT gen_random_uuid(),platformid,platformid,gen_random_uuid(),dockernodeid,'test',dockernodeid,'Connected',$2,now()
        FROM swarmnodeprojections WHERE platformid=$1 AND dockernodeid<>'manager'")
        .bind(platform).bind(citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION).execute(&pool).await.unwrap();
    let swarm = get(security).await;
    assert_eq!(swarm["security"], 1);
    assert_eq!(swarm["rows"][0]["reasons"][0]["evidence"], "4");
    for (status, protocol, age, revoked) in [
        (
            "Offline",
            citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION,
            0,
            false,
        ),
        ("Connected", 0, 0, false),
        (
            "Connected",
            citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION,
            180,
            false,
        ),
        (
            "Connected",
            citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION,
            0,
            true,
        ),
    ] {
        sqlx::query("UPDATE edgeagentbindings SET connectionstatus=$2,protocolversion=$3,lastheartbeatatutc=now()-make_interval(secs=>$4),revokedatutc=CASE WHEN $5 THEN now() END WHERE platformid=$1")
            .bind(platform).bind(status).bind(protocol).bind(f64::from(age)).bind(revoked).execute(&pool).await.unwrap();
        assert_eq!(
            get(security).await["rows"][0]["reasons"][0]["evidence"],
            "2"
        );
    }
    sqlx::query("INSERT INTO alertevents(id,alertruleid,deduplicationkey,info,resourceid,resourcename,resourcetype,severity,type) SELECT gen_random_uuid(),id,'host','{}',$1,'Host','Platform','Warning',type FROM alertrules WHERE type='PlatformHostSecurityUpdatesAvailable'")
        .bind(platform).execute(&pool).await.unwrap();
    let summary = "dashboards/fleet?read=Summary";
    assert_eq!(get(summary).await["alerts"], 0);
    sqlx::query(
        "INSERT INTO actorroles(actorid,roleid) VALUES($1,'30000000-0000-0000-0000-000000000003')",
    )
    .bind(reader.actor_id.value())
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(get(summary).await["alerts"], 1);
    assert_eq!(get(security).await["total"], 1);
}
