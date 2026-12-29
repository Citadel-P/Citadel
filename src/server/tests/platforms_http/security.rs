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
            .contains("A workload operation is in progress")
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
    let scan = format!("{uri}/scan");
    let run = |actor| send_json(&fixture, Method::POST, &scan, actor, json!({}));
    assert_eq!(run(reader.clone()).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(run(admin.clone()).await.status(), StatusCode::ACCEPTED);
    let final_read = send(&fixture, &uri, Some(reader)).await;
    assert_eq!(final_read.status(), StatusCode::OK);
    let final_read = json_body(final_read).await;
    assert_eq!(final_read["policy"], saved["policy"]);
    assert_eq!(final_read["canManage"], false);
    let mut disabled = json!({"revision":saved["revision"],"policy":saved["policy"]});
    disabled["policy"]["mode"] = json!("Disabled");
    assert_eq!(
        send_json(&fixture, Method::PUT, &uri, admin.clone(), disabled)
            .await
            .status(),
        StatusCode::OK
    );
    let response = run(admin).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let problem: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    assert!(
        problem["detail"]
            .as_str()
            .unwrap()
            .contains("Enable Evaluate or Enforced")
    );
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
async fn policy_ceilings_respect_minimums_and_standalone_capacity() {
    let fixture = fixture().await;
    let mib: i64 = 1 << 20;
    sqlx::query("UPDATE platforms SET cpucount=2,memtotal=$2,platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(fixture.platform_id).bind(8192 * mib).execute(&fixture.pool).await.unwrap();
    let uri = format!("/api/v1/platforms/{}/security", fixture.platform_id);
    let admin = fixture.administrator.clone();
    let current = json_body(send(&fixture, &uri, Some(admin.clone())).await).await;
    let put = |revision: &Value, cpu: Option<i64>, memory: Option<i64>, mode: &str| {
        let mut policy = current["policy"].clone();
        policy["mode"] = json!(mode);
        policy["restrictLimits"] = json!(true);
        policy["maxNanoCpus"] = json!(cpu);
        policy["maxMemoryBytes"] = json!(memory);
        send_json(
            &fixture,
            Method::PUT,
            &uri,
            admin.clone(),
            json!({"revision":revision,"policy":policy}),
        )
    };
    let revision = current["revision"].clone();
    for (cpu, memory) in [
        (Some(1_000_000), None),
        (None, Some(mib)),
        (Some(3_000_000_000), None),
        (None, Some(9216 * mib)),
    ] {
        assert_eq!(
            put(&revision, cpu, memory, "Enforced").await.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let boundary = put(&revision, Some(2_000_000_000), Some(8192 * mib), "Enforced").await;
    assert_eq!(boundary.status(), StatusCode::OK);
    let boundary = json_body(boundary).await;
    assert_eq!(boundary["policy"]["maxNanoCpus"], 2_000_000_000_i64);
    let minimum = put(
        &boundary["revision"],
        Some(10_000_000),
        Some(6 * mib),
        "Enforced",
    )
    .await;
    assert_eq!(minimum.status(), StatusCode::OK);

    // A ceiling saved before these bounds, or above a host that later shrank, must not
    // block disabling the policy.
    sqlx::query("UPDATE platforms SET workloadpolicy=workloadpolicy || jsonb_build_object('maxMemoryBytes',$2::bigint) WHERE id=$1")
        .bind(fixture.platform_id).bind(mib).execute(&fixture.pool).await.unwrap();
    let saved = json_body(send(&fixture, &uri, Some(admin.clone())).await).await;
    assert_eq!(saved["policy"]["maxMemoryBytes"], mib);
    let disabled = put(&saved["revision"], Some(10_000_000), Some(mib), "Disabled").await;
    assert_eq!(disabled.status(), StatusCode::OK);
    assert_eq!(json_body(disabled).await["policy"]["mode"], "Disabled");
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn removed_exception_endpoint_cannot_create_a_grant() {
    let fixture = fixture().await;
    let url = format!(
        "/api/v1/platforms/{}/security/workloads/Deployment/{}/exceptions",
        fixture.platform_id,
        Uuid::now_v7()
    );
    let response = send_json(
        &fixture,
        Method::POST,
        &url,
        fixture.administrator.clone(),
        json!({}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn override_writes_check_the_license_target_and_workload_reader_separately() {
    for team in [false, true] {
        let f = fixture_with_license(String::new(), team).await;
        let id = Uuid::now_v7();
        let admin = f.administrator.clone();
        let base = format!("/api/v1/platforms/{}/security", f.platform_id);
        let path = format!("{base}/workloads/Deployment/{id}");
        let editor = format!("{path}/overrides");
        sqlx::query("INSERT INTO deployments(id,name,spec,status,createdbyactorid,platformid) VALUES($1,$2,'{}','Stopped',$3,$4)")
            .bind(id).bind(id.to_string()).bind(f.actor_id).bind(f.platform_id).execute(&f.pool).await.unwrap();
        sqlx::query("INSERT INTO workloadsecurityoverrides(id,deploymentid,platformid,settings) VALUES($1,$1,$2,$3)")
            .bind(id).bind(f.platform_id).bind(json!({"protections":{"NonRoot":"On"}})).execute(&f.pool).await.unwrap();
        let read = json_body(send(&f, &editor, Some(admin.clone())).await).await;
        assert_eq!(read["canEdit"], team);
        assert_eq!(read["canReset"], true);
        assert_eq!(read["overrides"]["protections"]["NonRoot"], "On");
        let body =
            json!({"revision":0,"overrides":{"protections":{"ReadOnlyRoot":"On","NonRoot":"On"}}});
        let write = |actor, body| send_json(&f, Method::PUT, &editor, actor, body);
        let reader = ActorPrincipal {
            roles: vec![],
            actor_id: ActorId::new(f.actor_id),
            subject_id: f.actor_id,
            ..admin.clone()
        };
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(gen_random_uuid(),$1,2,$2,1,0)")
            .bind(f.actor_id).bind(id).execute(&f.pool).await.unwrap();
        assert_eq!(
            send(&f, &path, Some(reader.clone())).await.status(),
            StatusCode::OK
        );
        assert_eq!(
            write(reader, body.clone()).await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            write(admin.clone(), body).await.status(),
            if team {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::FORBIDDEN
            }
        );
        let revision = i64::from(team);
        if team {
            for overrides in [
                json!({"mode":"Disabled"}),
                json!({"protections":{"EngineControlMount":"On"}}),
                json!({"memory":{"state":"Off","maximum":1}}),
            ] {
                assert_eq!(
                    write(
                        admin.clone(),
                        json!({"revision":revision,"overrides":overrides})
                    )
                    .await
                    .status(),
                    StatusCode::BAD_REQUEST
                );
            }
        }
        let reset = json!({"revision":revision,"overrides":{},"reason":"Restore Platform policy"});
        assert_eq!(write(admin, reset).await.status(), StatusCode::NO_CONTENT);
        let list = json_body(
            send(
                &f,
                &format!("{base}/overrides"),
                Some(f.administrator.clone()),
            )
            .await,
        )
        .await;
        assert_eq!(list["items"], json!([]));
        assert_eq!(list["revision"], revision + 1);
    }
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn manual_checks_require_platform_security_management() {
    use citadel_primitives::{PermissionLevel, ResourceType, SpecificPermission};

    for team in [false, true] {
        let f = fixture_with_license(String::new(), team).await;
        let base = format!("/api/v1/platforms/{}/security", f.platform_id);
        let mut cases = vec![(f.administrator.clone(), true)];
        for specific in [0, SpecificPermission::ManagePlatformSecurity as i32] {
            let actor = super::lookup::subject(&f).await;
            sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(gen_random_uuid(),$1,$2,$3,$4,$5)")
                .bind(actor.actor_id.value())
                .bind(PermissionLevel::Write as i32)
                .bind(f.platform_id)
                .bind(ResourceType::Platform as i32)
                .bind(specific)
                .execute(&f.pool).await.unwrap();
            cases.push((actor, team && specific != 0));
        }

        for (actor, allowed) in cases {
            let settings = json_body(send(&f, &base, Some(actor.clone())).await).await;
            assert_eq!(settings["canManage"], allowed);
            for (endpoint, status) in [
                ("scan", StatusCode::ACCEPTED),
                // The fixture has no Swarm nodes reporting PackageKit coverage.
                ("hostUpdates/check", StatusCode::CONFLICT),
            ] {
                let uri = format!("{base}/{endpoint}");
                let response = send_json(&f, Method::POST, &uri, actor.clone(), json!({})).await;
                assert_eq!(
                    response.status(),
                    if allowed {
                        status
                    } else {
                        StatusCode::FORBIDDEN
                    },
                    "{endpoint}, team={team}, allowed={allowed}",
                );
            }
        }
    }
}
