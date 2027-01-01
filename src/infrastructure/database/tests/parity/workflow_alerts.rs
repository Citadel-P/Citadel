use super::*;

async fn through_workflow_runs() -> (Database, PgConnection) {
    let db = Database::create().await;
    let mut conn = PgConnection::connect(&db.url).await.unwrap();
    for sql in [
        include_str!("../../generated/0001_initial.sql"),
        include_str!("../../generated/0002_secret_credentials.sql"),
        include_str!("../../generated/0003_viewer_binding_read.sql"),
        include_str!("../../generated/0004_external_secret_providers.sql"),
        include_str!("../../generated/0005_host_stack_sources.sql"),
        include_str!("../../generated/0006_adoption_monitoring.sql"),
        include_str!("../../generated/0007_image_update_details.sql"),
        include_str!("../../generated/0008_sops_credentials.sql"),
        include_str!("../../generated/0009_host_editor_files.sql"),
        include_str!("../../generated/0010_platform_maintenance.sql"),
        include_str!("../../generated/0011_operation_receipts.sql"),
        include_str!("../../generated/0012_stack_receipt_claim.sql"),
        include_str!("../../generated/0013_operation_logs.sql"),
        include_str!("../../generated/0014_operation_log_metadata.sql"),
        include_str!("../../generated/0015_workflow_runs.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    (db, conn)
}

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn workflow_upgrade_records_skipped_notifications_and_repairs_dangling_links() {
    let (db, mut conn) = through_workflow_runs().await;
    sqlx::query("INSERT INTO workflowruns(id, actorid, stackid, policyid, channelid, channelversion, stackversion, policyversion, stage)
        SELECT gen_random_uuid(), gen_random_uuid(), gen_random_uuid(), gen_random_uuid(), gen_random_uuid(), '1', 1, 1, step
        FROM unnest(ARRAY['Backup','Deploy','Health','Notify','Delivering']) step")
        .execute(&mut conn).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../generated/0016_workflow_alert_rules.sql"
    ))
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query("INSERT INTO workflowruns(id,actorid,stackid,policyid,stackversion,policyversion,stage,status,finishedat,alertstatus,alerteventid)
        VALUES(gen_random_uuid(),gen_random_uuid(),gen_random_uuid(),gen_random_uuid(),1,1,'Health','Succeeded',now(),'Created',gen_random_uuid())")
        .execute(&mut conn).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../generated/0017_workflow_alert_history.sql"
    ))
    .execute(&mut conn)
    .await
    .unwrap();
    let running: Vec<String> = sqlx::query_scalar("SELECT stage FROM workflowruns
        WHERE status='Running' AND delivery='Skipped' AND alertstatus='SkippedOnUpgrade' AND finishedat IS NULL ORDER BY stage")
        .fetch_all(&mut conn).await.unwrap();
    assert_eq!(running, ["Backup", "Deploy", "Health"]);
    let settled: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflowruns WHERE finishedat IS NOT NULL AND
        ((stage='Notify' AND delivery='Skipped') OR (stage='Delivering' AND delivery='Unknown')
        OR (alertstatus='Created' AND alerteventid IS NULL))",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(settled, 3);
    conn.close().await.unwrap();
    db.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn workflow_upgrade_distinguishes_interruption_and_unconfirmed_cleanup_from_failure() {
    let (db, mut conn) = through_workflow_runs().await;
    for sql in [
        include_str!("../../generated/0016_workflow_alert_rules.sql"),
        include_str!("../../generated/0017_workflow_alert_history.sql"),
        include_str!("../../generated/0018_workflow_definitions.sql"),
        include_str!("../../generated/0019_workflow_optional_stack.sql"),
        include_str!("../../generated/0020_workflow_triggers.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    let script = action(&mut conn).await;
    let failed = insert_run(&mut conn, script, "Failed").await.unwrap();
    let interrupted = insert_run(&mut conn, script, "Failed").await.unwrap();
    let pending = insert_run(&mut conn, script, "Failed").await.unwrap();
    sqlx::query("UPDATE scriptruns SET errormessage='Script run was interrupted by a Core restart.' WHERE id=$1")
        .bind(interrupted).execute(&mut conn).await.unwrap();
    sqlx::query("WITH executor AS (
        INSERT INTO buildexecutors(daemonid,authorityid,buildcapacity) VALUES('fixture',gen_random_uuid(),1) RETURNING *)
        INSERT INTO scriptexecutorreservations(attemptid,runid,daemonid,authorityid,admissiongeneration,agentid,agenttype)
        SELECT gen_random_uuid(),$1,daemonid,authorityid,1,gen_random_uuid(),1 FROM executor")
        .bind(pending).execute(&mut conn).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../generated/0021_workflow_reconciliation.sql"
    ))
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query("DELETE FROM scriptexecutorreservations WHERE runid=$1")
        .bind(pending)
        .execute(&mut conn)
        .await
        .unwrap();
    for (id, expected) in [(failed, false), (interrupted, true), (pending, true)] {
        let uncertain: bool =
            sqlx::query_scalar("SELECT outcomeuncertain FROM scriptruns WHERE id=$1")
                .bind(id)
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert_eq!(uncertain, expected);
    }
    conn.close().await.unwrap();
    db.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_TEST_DATABASE_URL with CREATE DATABASE permission"]
async fn workflow_upgrade_backfills_each_revision_and_reserves_only_unfinished_stacks() {
    let (db, mut conn) = through_workflow_runs().await;
    for sql in [
        include_str!("../../generated/0016_workflow_alert_rules.sql"),
        include_str!("../../generated/0017_workflow_alert_history.sql"),
        include_str!("../../generated/0018_workflow_definitions.sql"),
        include_str!("../../generated/0019_workflow_optional_stack.sql"),
        include_str!("../../generated/0020_workflow_triggers.sql"),
        include_str!("../../generated/0021_workflow_reconciliation.sql"),
        include_str!("../../generated/0022_workflow_health_version.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    let [id, run, script, source, deployment, stack, policy, child] =
        std::array::from_fn(|_| Uuid::now_v7());
    let latest = serde_json::json!({
        "id": id, "version": 2, "name": "Deploy", "targets": {"rules": {}},
        "nodes": [{"kind": "Deployment", "deploymentId": deployment}]
    });
    let plan = serde_json::json!({
        "definition": {
            "id": id, "version": 1, "name": "Check", "targets": {"rules": {}},
            "event": {"scriptId": source, "outcome": "Succeeded"},
            "nodes": [{"kind": "Script", "scriptId": script}]
        },
        "revisions": {"0": 7}
    });
    sqlx::query(
        "INSERT INTO workflowdefinitions(id,actorid,rowversion,definition)
        VALUES($1,'00000000-0000-0000-0000-000000000001',2,$2)",
    )
    .bind(id)
    .bind(latest)
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query("INSERT INTO workflowruns(id,actorid,stage,stackversion,policyversion,plan,children,status,finishedat)
        VALUES($1,'00000000-0000-0000-0000-000000000001','Script',0,0,$2,$3,'Succeeded',now())")
        .bind(run).bind(plan).bind(serde_json::json!({"0": child})).execute(&mut conn).await.unwrap();
    sqlx::query("INSERT INTO workflowruns(id,actorid,stage,stackversion,policyversion,stackid,policyid,status,finishedat)
        SELECT gen_random_uuid(),'00000000-0000-0000-0000-000000000001','Backup',1,1,$1,$2,status,
        CASE WHEN status='Succeeded' THEN now() END FROM unnest(ARRAY['Running','Succeeded']) status")
        .bind(stack).bind(policy).execute(&mut conn).await.unwrap();

    sqlx::raw_sql(include_str!(
        "../../generated/0023_workflow_step_claims.sql"
    ))
    .execute(&mut conn)
    .await
    .unwrap();
    assert_eq!(
        sqlx::query_as::<_, (i32, Uuid)>(
            "SELECT resourcetype, resourceid FROM workflowdefinitionreferences"
        )
        .fetch_all(&mut conn)
        .await
        .unwrap(),
        [(1, deployment)]
    );
    let mut scripts = [script, source];
    scripts.sort_unstable();
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>(
            "SELECT resourceid FROM workflowrunreferences
            WHERE runid=$1 AND resourcetype=13 ORDER BY resourceid"
        )
        .bind(run)
        .fetch_all(&mut conn)
        .await
        .unwrap(),
        scripts
    );
    assert_eq!(
        sqlx::query_as::<_, (String, Uuid, i64)>(
            "SELECT operationid,targetid,revision FROM workflowstepclaims WHERE runid=$1"
        )
        .bind(run)
        .fetch_one(&mut conn)
        .await
        .unwrap(),
        (child.to_string(), script, 7)
    );
    assert_eq!(
        sqlx::query_as::<_, (Uuid, bool)>(
            "SELECT resourceid,activestack FROM workflowrunreferences
            WHERE resourcetype IN (2,16) ORDER BY resourcetype,activestack"
        )
        .fetch_all(&mut conn)
        .await
        .unwrap(),
        [
            (stack, false),
            (stack, true),
            (policy, false),
            (policy, false)
        ]
    );
    let legacy = action(&mut conn).await;
    let queued = insert_run(&mut conn, legacy, "Queued").await.unwrap();
    sqlx::raw_sql(include_str!("../../generated/0024_script_contracts.sql"))
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../../generated/0025_workflow_build.sql"))
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../../generated/0026_workflow_git_sync.sql"))
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../../generated/0027_workflow_lifecycle.sql"))
        .execute(&mut conn)
        .await
        .unwrap();
    let platform = Uuid::now_v7();
    let deployment = Uuid::now_v7();
    let actions = serde_json::json!({"nodes":[{"kind":"DeploymentAction","deploymentId":deployment},{"kind":"ContainerAction","containerId":Uuid::now_v7(),"platformId":platform}]});
    assert_eq!(
        sqlx::query_as::<_, (i32, Uuid)>(
            "SELECT * FROM workflow_resource_references($1,NULL,NULL) ORDER BY resourcetype"
        )
        .bind(actions)
        .fetch_all(&mut conn)
        .await
        .unwrap(),
        [(0, platform), (1, deployment)]
    );
    // Changing the reference extractor must preserve earlier claims and grants.
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>("SELECT targetid FROM workflowstepclaims WHERE runid=$1")
            .bind(run)
            .fetch_one(&mut conn)
            .await
            .unwrap(),
        script
    );
    let project = Uuid::now_v7();
    let repository = Uuid::now_v7();
    let doc = serde_json::json!({"nodes":[{"kind":"GitSync","gitRepositoryId":repository},{"kind":"Build","buildProjectId":project},{"kind":"Script","scriptId":script}]});
    assert_eq!(
        sqlx::query_as::<_, (i32, Uuid)>(
            "SELECT * FROM workflow_resource_references($1,NULL,NULL) ORDER BY resourcetype"
        )
        .bind(doc)
        .fetch_all(&mut conn)
        .await
        .unwrap(),
        [(4, repository), (13, script), (18, project)]
    );
    assert!(sqlx::query_scalar::<_,bool>("SELECT s.contract='{}'::jsonb AND r.contract='{}'::jsonb AND r.outputs='{}'::jsonb AND r.argsjson='{}'::jsonb FROM scripts s JOIN scriptruns r ON r.scriptid=s.id WHERE r.id=$1").bind(queued).fetch_one(&mut conn).await.unwrap());
    conn.close().await.unwrap();
    db.close().await;
}
