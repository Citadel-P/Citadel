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
