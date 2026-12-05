use super::*;

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn policy_reads_and_writes_preserve_authorization_and_revision() {
    let fixture = fixture().await;
    let uri = format!("/api/v1/platforms/{}/security", fixture.platform_id);
    let admin = fixture.administrator.clone();
    let reader = ActorPrincipal {
        roles: vec![],
        actor_id: ActorId::new(fixture.actor_id),
        subject_id: fixture.actor_id,
        ..admin.clone()
    };
    let initial = send(&fixture, &uri, Some(admin.clone())).await;
    assert_eq!(initial.status(), StatusCode::OK);
    let initial = json_body(initial).await;
    assert_eq!(initial["policy"]["mode"], "Enforced");
    assert_eq!(initial["policy"]["restrictLimits"], false);
    assert_eq!(initial["canManage"], true);
    let mut body = json!({"revision":initial["revision"],"policy":initial["policy"]});
    body["policy"]["mode"] = json!("Evaluate");
    assert_eq!(
        send_json(&fixture, Method::PUT, &uri, reader.clone(), body.clone())
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    let mut tx = fixture.pool.begin().await.unwrap();
    sqlx::query("INSERT INTO stacks(id,currentstackreleaseid,name,stacksource,stackupdatestate,driftpolicy,createdat,createdbyactorid,controlstate,rowversion) VALUES($1,$2,$3,'WebEditor','{}','{}',now(),$4,'Processing',0)")
        .bind(stack).bind(release).bind(stack.to_string()).bind(fixture.actor_id).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid) VALUES($1,$2,$3,'Applying','1',$4,now(),$5)")
        .bind(release).bind(stack).bind(fixture.platform_id).bind(json!({"PreDeploy":{"Commands":["true"]}})).bind(fixture.actor_id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let busy = send_json(&fixture, Method::PUT, &uri, admin.clone(), body.clone()).await;
    assert_eq!(busy.status(), StatusCode::CONFLICT);
    let problem: Value =
        serde_json::from_slice(&to_bytes(busy.into_body(), 1024 * 1024).await.unwrap()).unwrap();
    assert!(
        problem["detail"]
            .as_str()
            .unwrap()
            .contains("pre-deploy command")
    );
    sqlx::query("UPDATE stacks SET controlstate='Idle' WHERE id=$1")
        .bind(stack)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let saved = send_json(&fixture, Method::PUT, &uri, admin.clone(), body.clone()).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let saved = json_body(saved).await;
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["changedBy"], admin.actor_id.value().to_string());
    assert_eq!(
        send_json(&fixture, Method::PUT, &uri, admin.clone(), body)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let final_read = send(&fixture, &uri, Some(reader)).await;
    assert_eq!(final_read.status(), StatusCode::OK);
    let final_read = json_body(final_read).await;
    assert_eq!(final_read["policy"], saved["policy"]);
    assert_eq!(final_read["canManage"], false);
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn workload_reader_sees_only_inherited_policy_for_its_actual_platform() {
    let fixture = fixture().await;
    let workload = Uuid::now_v7();
    let actor = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,spec,status) VALUES($1,$2,$3,$4,'{}','Created')")
        .bind(workload).bind(workload.to_string()).bind(fixture.platform_id).bind(fixture.actor_id).execute(&fixture.pool).await.unwrap();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(actor)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,1,$3,1,0)")
        .bind(Uuid::now_v7()).bind(actor).bind(workload).execute(&fixture.pool).await.unwrap();
    sqlx::query("INSERT INTO workloadassessments(platformid,deploymentid,policyrevision,evaluatedat,findings) VALUES($1,$2,0,now(),ARRAY['Set a finite memory limit.'])")
        .bind(fixture.platform_id).bind(workload).execute(&fixture.pool).await.unwrap();
    let unassessed = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,spec,status) VALUES($1,$2,$3,$4,'{}','Created')")
        .bind(unassessed).bind(unassessed.to_string()).bind(fixture.platform_id).bind(fixture.actor_id).execute(&fixture.pool).await.unwrap();
    let list = format!(
        "/api/v1/platforms/{}/security/findings",
        fixture.platform_id
    );
    let response = send(&fixture, &list, Some(fixture.administrator.clone())).await;
    assert_eq!(response.status(), StatusCode::OK);
    let rows = json_body(response).await;
    assert_eq!(rows["unevaluated"], 1);
    assert_eq!(rows["items"][0]["resourceId"], workload.to_string());
    let platform_only = ActorPrincipal {
        roles: vec![],
        actor_id: ActorId::new(fixture.actor_id),
        subject_id: fixture.actor_id,
        ..fixture.administrator.clone()
    };
    let response = send(&fixture, &list, Some(platform_only)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let visible = json_body(response).await;
    assert_eq!(visible["items"], json!([]));
    assert_eq!(visible["unevaluated"], 0);
    let reader = ActorPrincipal {
        roles: vec![],
        actor_id: ActorId::new(actor),
        subject_id: actor,
        ..fixture.administrator.clone()
    };
    let path =
        |platform, id| format!("/api/v1/platforms/{platform}/security/workloads/Deployment/{id}");
    let res = send(
        &fixture,
        &path(fixture.platform_id, workload),
        Some(reader.clone()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(value["policy"]["mode"], "Enforced");
    assert!(value.get("changedBy").is_none());
    assert_eq!(
        send(
            &fixture,
            &path(Uuid::now_v7(), workload),
            Some(reader.clone())
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &fixture,
            &path(fixture.platform_id, Uuid::now_v7()),
            Some(reader.clone())
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &fixture,
            &format!("/api/v1/platforms/{}/security", fixture.platform_id),
            Some(reader)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn finite_workload_exception_is_authorized_scoped_and_revocable() {
    let fixture = fixture().await;
    let admin = fixture.administrator.clone();
    let workload = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,spec,status) VALUES($1,$2,$3,$4,'{}','Created')")
        .bind(workload).bind(workload.to_string()).bind(fixture.platform_id).bind(fixture.actor_id).execute(&fixture.pool).await.unwrap();
    let policy_url = format!("/api/v1/platforms/{}/security", fixture.platform_id);
    let inherited = format!("{policy_url}/workloads/Deployment/{workload}");
    let exceptions = format!("{inherited}/exceptions");
    let mut policy =
        json_body(send(&fixture, &policy_url, Some(admin.clone())).await).await["policy"].clone();
    policy["restrictLimits"] = json!(true);
    policy["maxMemoryBytes"] = json!(1024);
    assert_eq!(
        send_json(
            &fixture,
            Method::PUT,
            &policy_url,
            admin.clone(),
            json!({"revision":0,"policy":policy})
        )
        .await
        .status(),
        StatusCode::OK
    );
    let grant = json!({"revision":1,"metric":"Memory","maximum":2048,"scope":"AuthorizedWorkloadExecutions","reason":"Import window"});
    let reader = ActorPrincipal {
        roles: vec![],
        actor_id: ActorId::new(fixture.actor_id),
        subject_id: fixture.actor_id,
        ..admin.clone()
    };
    assert_eq!(
        send_json(&fixture, Method::POST, &exceptions, reader, grant.clone())
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send_json(
            &fixture,
            Method::POST,
            &exceptions,
            admin.clone(),
            grant.clone()
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send_json(&fixture, Method::POST, &exceptions, admin.clone(), grant)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let data = json_body(send(&fixture, &inherited, Some(admin.clone())).await).await;
    assert_eq!(data["policy"]["maxMemoryBytes"], 1024);
    assert_eq!(data["exceptions"][0]["maximum"], 2048);
    let id = data["exceptions"][0]["id"].as_str().unwrap();
    let url = format!("{exceptions}/{id}?revision=2");
    assert_eq!(
        send_json(&fixture, Method::DELETE, &url, admin.clone(), json!({}))
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let data = json_body(send(&fixture, &inherited, Some(admin.clone())).await).await;
    assert_eq!(data["exceptions"], json!([]));
    let history = json_body(send(&fixture, &exceptions, Some(admin)).await).await;
    assert!(history["items"][0]["revokedAt"].is_string());
    assert_eq!(history["revision"], 3);
}
