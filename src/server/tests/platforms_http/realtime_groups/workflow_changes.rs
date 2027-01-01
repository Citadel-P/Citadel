use super::scoped_fixture::*;
use super::*;

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn workflow_snapshot_reads_only_the_changed_run_and_checks_target_access() {
    let f = fixture().await;
    let owner = super::super::lookup::subject(&f).await;
    let [visible, hidden, allowed, denied] = std::array::from_fn(|_| Uuid::now_v7());
    for (run, script) in [(visible, allowed), (hidden, denied)] {
        sqlx::query("INSERT INTO scripts(id,name,code,createdbyactorid,runasactorid,alertonfailure,enabled,scheduleenabled,scheduletimezone,timeoutseconds) VALUES($1,$1::text,'fixture',$2,$2,false,true,false,'UTC',30)")
            .bind(script).bind(SYSTEM_ACTOR_ID).execute(&f.pool).await.unwrap();
        let plan = json!({
            "definition": {
                "id": Uuid::now_v7(), "version": 1, "name": "Nightly", "targets": {"rules": {}},
                "nodes": [{"kind": "Script", "scriptId": script}]
            },
            "revisions": {"0": 1}
        });
        sqlx::query("INSERT INTO workflowruns(id,actorid,stackversion,policyversion,stage,plan) VALUES($1,$2,0,0,'Script',$3)")
            .bind(run).bind(owner.actor_id.value()).bind(plan).execute(&f.pool).await.unwrap();
    }
    grant(&f, owner.actor_id.value(), ResourceType::Script, allowed, 0).await;
    let (hub, reads, address, cancellation, server) = serve(&f).await;
    let mut socket = connect(&f, &owner, address).await;
    let mut other = connect(&f, &f.administrator, address).await;
    join(&mut socket, "workflow-runs", 1).await;
    join(&mut other, "workflow-runs", 1).await;
    sqlx::query("UPDATE workflowruns SET status='Succeeded',finishedat=now() WHERE id=$1")
        .bind(visible)
        .execute(&f.pool)
        .await
        .unwrap();
    hub.publish_workflow_run(owner.actor_id, visible, None);
    barrier(&hub);
    let events = read_until_barrier(&mut socket).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["target"], "WorkflowRunUpdated");
    let row = &events[0]["arguments"][0];
    assert_eq!(row["id"], json!(visible));
    assert_eq!(row["status"], "Succeeded");
    assert_eq!(row["definition"]["name"], "Nightly");
    assert!(read_until_barrier(&mut other).await.is_empty());
    assert_eq!(reads.take(), ["workflow-runs"]);

    hub.publish_workflow_run(owner.actor_id, hidden, None);
    barrier(&hub);
    let events = read_until_barrier(&mut socket).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["target"], "WorkflowRunsChanged");
    assert_eq!(events[0]["arguments"], json!(["WorkflowRun"]));
    assert!(read_until_barrier(&mut other).await.is_empty());
    socket.close(None).await.unwrap();
    other.close(None).await.unwrap();
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_PLATFORM_DATABASE_URL"]
async fn workflow_history_follows_only_the_owner_and_selected_definition() {
    let f = fixture().await;
    let owner = super::super::lookup::subject(&f).await;
    let id = Uuid::now_v7();
    let (hub, reads, address, cancellation, server) = serve(&f).await;
    let mut socket = connect(&f, &owner, address).await;
    let mut other = connect(&f, &f.administrator, address).await;
    let group = format!("activity:Workflow:{id}");
    join(&mut socket, &group, 0).await;
    let event = Uuid::now_v7();
    sqlx::query("INSERT INTO activityevents(id,resourceid,resourcename,resourcetype,eventtype,info,createdbyactorid,status) VALUES($1,$2,'Nightly','Workflow','WorkflowUpdated',$3,$4,'Success')")
        .bind(event).bind(id).bind(r#"{"$type":"WorkflowUpdated","Revision":2}"#)
        .bind(owner.actor_id.value()).execute(&f.pool).await.unwrap();
    join(&mut other, &group, 0).await;
    barrier(&hub);
    assert!(read_until_barrier(&mut other).await.is_empty());
    assert!(read_until_barrier(&mut socket).await.is_empty());
    reads.take();
    hub.publish_workflow_definition(owner.actor_id, Uuid::now_v7());
    hub.publish_workflow_definition(owner.actor_id, id);
    barrier(&hub);
    let events = read_until_barrier(&mut socket).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["target"], "ActivityEventReceived");
    assert_eq!(events[0]["arguments"][0]["id"], json!(event));
    assert!(read_until_barrier(&mut other).await.is_empty());
    assert_eq!(reads.take(), [group.clone()]);
    let run = Uuid::now_v7();
    let finished = Uuid::now_v7();
    sqlx::query("INSERT INTO activityevents(id,resourceid,resourcename,resourcetype,eventtype,info,createdbyactorid,status) VALUES($1,$2,'Nightly','Workflow','WorkflowRunSucceeded',$3,$4,'Success')")
        .bind(finished).bind(id).bind(json!({"$type":"WorkflowRunSucceeded","Revision":2,"RunId":run}).to_string())
        .bind(owner.actor_id.value()).execute(&f.pool).await.unwrap();
    hub.publish_workflow_run(owner.actor_id, run, None);
    hub.publish_workflow_run(owner.actor_id, run, Some(Uuid::now_v7()));
    hub.publish_workflow_run(owner.actor_id, run, Some(id));
    barrier(&hub);
    let events = read_until_barrier(&mut socket).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["arguments"][0]["id"], json!(finished));
    assert!(read_until_barrier(&mut other).await.is_empty());
    assert_eq!(reads.take(), [group]);
    socket.close(None).await.unwrap();
    other.close(None).await.unwrap();
    cancellation.cancel();
    server.await.unwrap();
    cleanup(f).await;
}
