use super::*;
use citadel_adapters::persistence::postgres::identity::users::repository::PostgresUserRepository;
use citadel_adapters::persistence::postgres::platforms::containers::repository::PostgresContainerRepository;
use citadel_identity::{ResourceAccessInput, UserRepository};
use citadel_platforms::{RuntimeCapabilityError, RuntimeErrorKind, containers::*};
use citadel_primitives::{PermissionLevel, ResourceType};

async fn grant_access(
    f: &Fixture,
    actor: &ActorPrincipal,
    kind: ResourceType,
    resource: Uuid,
    old: Option<PermissionLevel>,
    level: PermissionLevel,
) {
    let users = PostgresUserRepository::new(f.pool.clone());
    let mut access = ResourceAccessInput {
        resource_type: kind,
        resource_id: resource,
        permission_level: level,
        specific_permissions: vec![],
    };
    if let Some(old) = old {
        access.permission_level = old;
        users
            .remove_resource_access(
                actor.subject_id,
                &access,
                f.administrator.actor_id,
                Utc::now(),
            )
            .await
            .unwrap();
        access.permission_level = level;
    }
    users
        .add_resource_access(
            actor.subject_id,
            &access,
            f.administrator.actor_id,
            Utc::now(),
            true,
        )
        .await
        .unwrap();
}
use futures_util::future::BoxFuture;
use tokio_util::sync::CancellationToken;

type RuntimeCall = (Uuid, String, Option<String>, ContainerAction);

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn evaluated_start_reports_both_findings_and_records_the_claim_once() {
    let f = fixture().await;
    let deployment = Uuid::now_v7();
    let policy = citadel_platforms::security::WorkloadPolicy {
        mode: citadel_platforms::security::PolicyMode::Evaluate,
        ..Default::default()
    };
    sqlx::query("UPDATE platforms SET platformdescriptor=jsonb_build_object('$type','Docker'),workloadpolicy=$2 WHERE id=$1")
        .bind(f.platform_id).bind(sqlx::types::Json(policy)).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,status,spec) VALUES($1,'evaluated-start',$2,$3,'Stopped','{}')")
        .bind(deployment).bind(f.platform_id).bind(f.administrator.actor_id.value()).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE containers SET deploymentid=$2,dockercontainerid='evaluated-start',dockernodeid=NULL,isswarmtask=false,state='Exited' WHERE platformid=$1")
        .bind(f.platform_id).bind(deployment).execute(&f.pool).await.unwrap();
    let response = send_json(
        &f,
        Method::POST,
        "/api/v1/deployments/start",
        f.administrator.clone(),
        json!([deployment]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let outcome: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 16384).await.unwrap()).unwrap();
    let reasons = outcome["policyFindings"][0]["violations"]
        .as_array()
        .unwrap();
    assert_eq!(reasons.len(), 2, "{outcome}");
    for message in [
        "This container shares its cgroup namespace with the host. Select Private under Config → Security, then redeploy.",
        "No-new-privileges is off. Enable Prevent privilege escalation under Config → Security, then redeploy.",
    ] {
        assert!(reasons.iter().any(|r| r["message"] == message), "{outcome}");
    }
    let history: Vec<Value> = sqlx::query_scalar("SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentPolicyEvaluated'")
        .bind(deployment).fetch_all(&f.pool).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["operation_id"], outcome["operationId"]);
    assert_eq!(history[0]["outcome"], "Command completed");
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT findings FROM containerpolicyfindings WHERE deploymentid=$1")
            .bind(deployment)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert!(stored.iter().all(|message| {
        reasons
            .iter()
            .any(|r| r["message"] == *message && r["affectedMembers"] == 1)
    }));
    let report = json_body(
        send(
            &f,
            &format!("/api/v1/platforms/{}/security/findings", f.platform_id),
            Some(f.administrator.clone()),
        )
        .await,
    )
    .await;
    let items = report["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{report}");
    assert_eq!(items[0]["resourceId"], deployment.to_string());
    assert_eq!(items[0]["reasons"].as_array().unwrap().len(), 2);
    for action in ["restart", "resume"] {
        if action == "resume" {
            sqlx::query("UPDATE containers SET state='Paused' WHERE deploymentid=$1")
                .bind(deployment)
                .execute(&f.pool)
                .await
                .unwrap();
        }
        let response = send_json(
            &f,
            Method::POST,
            &format!("/api/v1/deployments/{action}"),
            f.administrator.clone(),
            json!([deployment]),
        )
        .await;
        let status = response.status();
        let result = json_body(response).await;
        assert_eq!(status, StatusCode::OK, "{action}: {result}");
        assert_ne!(result["operationId"], outcome["operationId"]);
        assert_eq!(
            result["policyFindings"][0]["violations"],
            outcome["policyFindings"][0]["violations"]
        );
        let outcomes: Vec<String> = sqlx::query_scalar("SELECT info::jsonb->>'outcome' FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentPolicyEvaluated' AND info::jsonb->>'operation_id'=$2")
            .bind(deployment).bind(result["operationId"].as_str().unwrap()).fetch_all(&f.pool).await.unwrap();
        assert_eq!(outcomes, ["Command completed"]);
    }
    // Apply can reuse the Citadel inventory ID when Docker replaces a container.
    sqlx::query("UPDATE containers SET dockercontainerid='replacement' WHERE deploymentid=$1")
        .bind(deployment)
        .execute(&f.pool)
        .await
        .unwrap();
    let report = json_body(
        send(
            &f,
            &format!("/api/v1/platforms/{}/security/findings", f.platform_id),
            Some(f.administrator.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(report["items"], json!([]));
    let historical: i64 = sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentPolicyEvaluated'")
        .bind(deployment).fetch_one(&f.pool).await.unwrap();
    assert_eq!(historical, 3);
    f.docker_server.abort();
    f.pool.close().await;
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn denied_deployment_start_releases_its_claim_before_returning_the_policy_error() {
    let f = fixture().await;
    let deployment = Uuid::now_v7();
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,status,spec) VALUES($1,'blocked-start',$2,$3,'Stopped','{}')")
        .bind(deployment).bind(f.platform_id).bind(f.administrator.actor_id.value()).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE containers SET deploymentid=$2, dockercontainerid='rejected-start', dockernodeid=NULL, isswarmtask=false, state='Exited', healthstoprequestedat=123 WHERE platformid=$1")
        .bind(f.platform_id).bind(deployment).execute(&f.pool).await.unwrap();
    let skipped = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,status,spec) VALUES($1,'skipped-start',$2,$3,'Stopped','{}')")
        .bind(skipped).bind(f.platform_id).bind(f.administrator.actor_id.value()).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO containers(id,deploymentid,platformid,created,updated,dockercontainerid,dockerimageid,name,ports,state) VALUES($1,$2,$3,0,0,'allowed-start','image','allowed','[]','Exited')")
        .bind(Uuid::now_v7()).bind(skipped).bind(f.platform_id).execute(&f.pool).await.unwrap();
    for fail_findings_write in [false, true] {
        if fail_findings_write {
            // Constrain only this test's deployment; allow its existing findings row.
            sqlx::query(
                "ALTER TABLE containerpolicyfindings ADD CONSTRAINT fixture_reject_container_findings
                 CHECK (dockercontainerid <> 'rejected-start') NOT VALID",
            )
            .execute(&f.pool)
            .await
            .unwrap();
        }
        let response = send_json(
            &f,
            Method::POST,
            "/api/v1/deployments/start",
            f.administrator.clone(),
            json!([deployment, skipped]),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let problem: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert!(
            problem["detail"]
                .as_str()
                .unwrap()
                .contains("Select Redeploy to isolate it."),
            "{problem}"
        );
        let state: (String, String, String, String, Option<i64>, bool) = sqlx::query_as(
            "SELECT d.status,d.controlstate,c.state,c.controlstate,c.healthstoprequestedat,
                d.containeroperationid IS NULL AND c.containeroperationid IS NULL AND c.projectionstalesince IS NULL
             FROM deployments d JOIN containers c ON c.deploymentid=d.id WHERE d.id=$1")
            .bind(deployment).fetch_one(&f.pool).await.unwrap();
        assert_eq!(
            state,
            (
                "Stopped".into(),
                "Idle".into(),
                "Exited".into(),
                "Idle".into(),
                Some(123),
                true
            )
        );
    }
    sqlx::query(
        "ALTER TABLE containerpolicyfindings DROP CONSTRAINT fixture_reject_container_findings",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let findings: Vec<(Uuid, Vec<String>)> = sqlx::query_as(
        "SELECT deploymentid,findings FROM containerpolicyfindings WHERE deploymentid=ANY($1)",
    )
    .bind(&[deployment, skipped][..])
    .fetch_all(&f.pool)
    .await
    .unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].0, deployment);
    assert!(
        findings[0]
            .1
            .iter()
            .any(|message| message.contains("Select Redeploy to isolate it."))
    );
    let failures: Vec<(Uuid, Uuid, String, Value)> = sqlx::query_as(
        "SELECT resourceid, createdbyactorid, status, info::jsonb FROM activityevents
         WHERE resourceid=ANY($1) AND eventtype='DeploymentOperationRejected'",
    )
    .bind(&[deployment, skipped][..])
    .fetch_all(&f.pool)
    .await
    .unwrap();
    assert_eq!(failures.len(), 2);
    for (resource_id, actor_id, status, info) in failures {
        assert_eq!(resource_id, deployment);
        assert_eq!(actor_id, f.administrator.actor_id.value());
        assert_eq!(status, "Failure");
        assert_eq!(info["Action"], "Start");
        assert!(
            info["Reason"]
                .as_str()
                .unwrap()
                .contains("Select Redeploy to isolate it.")
        );
    }
    let started: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='DeploymentStarted'",
    )
    .bind(deployment)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(started, 0);
    f.docker_server.abort();
    f.pool.close().await;
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn lifecycle_admission_scopes_memory_grants_to_the_container_actor_and_expiry() {
    use citadel_adapters::connectors::{
        edge::EdgeTarget, routing::containers::ContainerRuntimeRouter,
    };
    use citadel_contracts::citadel::{
        containers::v1::{
            CheckAdmissionRequest, CheckAdmissionResponse, ContainerAdmissionDecision,
        },
        edge::v1::{EdgeCommandKind, core_envelope},
    };
    use citadel_platforms::security::WorkloadAdmission;
    use prost::Message;
    let f = fixture().await;
    let actor = f.administrator.actor_id;
    let platform = f.platform_id;
    let owner = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,status,spec) VALUES($1,'granted',$2,$3,'Healthy','{}')")
        .bind(owner).bind(platform).bind(actor.value()).execute(&f.pool).await.unwrap();
    let mut targets = Vec::new();
    for (name, deployment) in [("granted", Some(owner)), ("unrelated", None)] {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO containers(id,deploymentid,platformid,created,updated,dockercontainerid,dockerimageid,name,ports,state,dockernodeid) VALUES($1,$2,$3,0,0,$4,'image',$4,'[]','Exited','node-1')")
            .bind(id).bind(deployment).bind(platform).bind(name).execute(&f.pool).await.unwrap();
        targets.push(ContainerTarget {
            id,
            platform_id: platform,
            docker_id: name.into(),
            node_id: Some("node-1".into()),
        });
    }
    sqlx::query(r#"UPDATE platforms SET workloadpolicy=workloadpolicy || '{"restrictLimits":true,"maxMemoryBytes":1073741824}'::jsonb WHERE id=$1"#)
        .bind(platform).execute(&f.pool).await.unwrap();
    let grant = Uuid::now_v7();
    sqlx::query("INSERT INTO workloadlimitexceptions(id,platformid,deploymentid,metric,maximum,principalid,reason,createdby) VALUES($1,$2,$3,'Memory',2147483648,$4,'approved',$4)")
        .bind(grant).bind(platform).bind(owner).bind(actor.value()).execute(&f.pool).await.unwrap();
    let (session, mut commands) = f
        .edge
        .register(EdgeTarget::node(platform, "node-1".into()), Uuid::now_v7())
        .unwrap();
    let router = ContainerRuntimeRouter::new(
        f.pool.clone(),
        f.docker.clone(),
        f.agent.clone(),
        f.edge.clone(),
    );
    let cancel = CancellationToken::new();
    for (action, principal, active) in [
        (ContainerAction::Start, actor, true),
        (ContainerAction::Restart, actor, true),
        (ContainerAction::Unpause, actor, true),
        (ContainerAction::Restart, ActorId::new(f.actor_id), false),
        (ContainerAction::Start, actor, false),
    ] {
        if principal == actor && !active {
            sqlx::query("UPDATE workloadlimitexceptions SET expiresat=now() WHERE id=$1")
                .bind(grant)
                .execute(&f.pool)
                .await
                .unwrap();
        }
        let (result, ()) = tokio::join!(
            router.mutate_batch(principal, None, &targets, action, &cancel),
            async {
                let frame = tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
                    .await
                    .unwrap()
                    .unwrap();
                let command_id = Uuid::parse_str(&frame.command_id).unwrap();
                let Some(core_envelope::Body::Command(check)) = frame.body else {
                    panic!("expected admission")
                };
                assert_eq!(check.kind, EdgeCommandKind::ContainerCheckAdmission as i32);
                let request = CheckAdmissionRequest::decode(check.payload.as_slice()).unwrap();
                assert_eq!(request.targets.len(), 2);
                let decisions = request
                    .targets
                    .into_iter()
                    .map(|target| {
                        let policy: WorkloadAdmission =
                            serde_json::from_str(&target.policy_json).unwrap();
                        let limit = policy
                            .effective_policy(None, Utc::now())
                            .max_memory_bytes
                            .unwrap();
                        assert_eq!(
                            limit,
                            if active && target.id == "granted" {
                                2 << 30
                            } else {
                                1 << 30
                            }
                        );
                        ContainerAdmissionDecision {
                            id: target.id,
                            denial: (limit < 2 << 30)
                                .then(|| "Memory exceeds the Platform ceiling.".into()),
                            ..Default::default()
                        }
                    })
                    .collect();
                session.output(
                    command_id,
                    CheckAdmissionResponse { decisions }.encode_to_vec(),
                );
                session.complete(command_id, true);
            }
        );
        assert!(
            matches!(result,Err(ContainerBatchError::BeforeDispatch{target_id:Some(id),..}) if id==targets[usize::from(active)].id)
        );
        assert!(commands.try_recv().is_err());
    }
    // The local group sorts first. Pause the Edge group after it has loaded its
    // policy, then invalidate either decision before releasing the batch.
    let first = Uuid::from_u128(42);
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'unix:///platform-http/admission-first.sock','Local',0,0,0,'admission-first',0,jsonb_build_object('$type','Docker'),'Online',0)")
        .bind(first).execute(&f.pool).await.unwrap();
    let local_id = Uuid::now_v7();
    sqlx::query("INSERT INTO containers(id,platformid,created,updated,dockercontainerid,dockerimageid,name,ports,state) VALUES($1,$2,0,0,'allowed-start','image','allowed-start','[]','Exited')")
        .bind(local_id).bind(first).execute(&f.pool).await.unwrap();
    targets.push(ContainerTarget {
        id: local_id,
        platform_id: first,
        docker_id: "allowed-start".into(),
        node_id: None,
    });
    for changed in [platform, first] {
        sqlx::query("UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{mode}',to_jsonb('Disabled'::text)),policyrevision=policyrevision+1 WHERE id=ANY($1)")
            .bind(vec![first,platform]).execute(&f.pool).await.unwrap();
        let (result, ()) = tokio::join!(
            router.mutate_batch(actor, None, &targets, ContainerAction::Start, &cancel),
            async {
                let frame = tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
                    .await
                    .unwrap()
                    .unwrap();
                let id = Uuid::parse_str(&frame.command_id).unwrap();
                let Some(core_envelope::Body::Command(check)) = frame.body else {
                    panic!("expected container inspection")
                };
                assert_eq!(check.kind, EdgeCommandKind::ContainerCheckAdmission as i32);
                let request = CheckAdmissionRequest::decode(check.payload.as_slice()).unwrap();
                assert_eq!(request.targets.len(), 2);
                sqlx::query("UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{mode}',to_jsonb('Enforced'::text)),policyrevision=policyrevision+1 WHERE id=$1")
                .bind(changed).execute(&f.pool).await.unwrap();
                let decisions = request
                    .targets
                    .into_iter()
                    .map(|t| ContainerAdmissionDecision {
                        id: t.id,
                        ..Default::default()
                    })
                    .collect();
                session.output(id, CheckAdmissionResponse { decisions }.encode_to_vec());
                session.complete(id, true);
            }
        );
        assert!(
            matches!(result,Err(ContainerBatchError::BeforeDispatch{reason,..}) if reason.message.contains("protections changed"))
        );
        assert!(commands.try_recv().is_err());
    }
    f.docker_server.abort();
    f.pool.close().await;
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn six_container_http_selection_sends_one_edge_mutation_then_verifies_each_target() {
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_contracts::citadel::{
        containers::v1::{ContainerIds, InspectContainerRequest},
        edge::v1::{EdgeCommandKind as Kind, core_envelope},
        shared_models::v1::{ContainerState, ContainerStateType, InspectContainerResponse},
    };
    use prost::Message;
    let f = fixture().await;
    let mut inventory = snapshot(f.platform_id);
    let template = inventory.containers[0].clone();
    inventory.containers = (0..6)
        .map(|i| {
            let mut container = template.clone();
            container.id = format!("batch-{i}");
            container.name = format!("batch-{i}");
            container
        })
        .collect();
    PostgresInventoryProjectionStore::new(f.pool.clone())
        .persist(&inventory)
        .await
        .unwrap();
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE containers SET dockernodeid='node-1' WHERE platformid=$1 RETURNING id",
    )
    .bind(f.platform_id)
    .fetch_all(&f.pool)
    .await
    .unwrap();
    let store = PostgresContainerRepository::new(f.pool.clone());
    let references: Vec<_> = ids.iter().map(ToString::to_string).collect();
    assert_eq!(store.resolve_ids(&references).await.unwrap(), ids);
    let mut missing = references.clone();
    missing.push(Uuid::now_v7().to_string());
    // UUID resolution avoids a preliminary read; the atomic claim validates existence.
    let resolved = store.resolve_ids(&missing).await.unwrap();
    assert!(
        matches!(store.claim(f.administrator.actor_id, true, &resolved, ContainerAction::Start).await,
        Err(error) if error.kind == RuntimeErrorKind::NotFound)
    );
    let registry = &f.edge;
    let (session, mut commands) = registry
        .register(
            EdgeTarget::node(f.platform_id, "node-1".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let (wrong, mut wrong_commands) = registry
        .register(
            EdgeTarget::node(f.platform_id, "other-node".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let (response, ()) = tokio::join!(
        send_json(
            &f,
            Method::PATCH,
            "/api/v1/containers/stop",
            f.administrator.clone(),
            json!(ids)
        ),
        async {
            let mut inspected = std::collections::BTreeSet::new();
            for step in 0..7 {
                let envelope = tokio::time::timeout(StdDuration::from_secs(5), commands.recv())
                    .await
                    .unwrap()
                    .unwrap();
                let id = Uuid::parse_str(&envelope.command_id).unwrap();
                let Some(core_envelope::Body::Command(command)) = envelope.body else {
                    panic!("expected command")
                };
                if step == 0 {
                    assert_eq!(command.kind, Kind::ContainerStop as i32);
                    let mut targets = ContainerIds::decode(command.payload.as_slice())
                        .unwrap()
                        .ids;
                    targets.sort();
                    assert_eq!(
                        targets,
                        (0..6).map(|i| format!("batch-{i}")).collect::<Vec<_>>()
                    );
                } else {
                    assert_eq!(command.kind, Kind::ContainerInspect as i32);
                    let target = InspectContainerRequest::decode(command.payload.as_slice())
                        .unwrap()
                        .container_id;
                    assert!(inspected.insert(target.clone()));
                    session.output(
                        id,
                        InspectContainerResponse {
                            id: target,
                            state: Some(ContainerState {
                                status: ContainerStateType::Exited as i32,
                                ..Default::default()
                            }),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    );
                }
                session.complete(id, true);
            }
            assert_eq!(inspected.len(), 6);
        }
    );
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(commands.try_recv().is_err());
    assert!(wrong_commands.try_recv().is_err());
    let finished: i64 = sqlx::query_scalar("SELECT count(*) FROM containers WHERE id=ANY($1) AND state='Exited' AND controlstate='Idle'").bind(&ids).fetch_one(&f.pool).await.unwrap();
    assert_eq!(finished, 6);
    registry.remove(&session);
    registry.remove(&wrong);
    f.docker_server.abort();
    f.pool.close().await;
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn container_mutation_transactions_lock_platform_before_inventory_children() {
    let f = fixture().await;
    let store = PostgresContainerRepository::new(f.pool.clone());
    let actor = f.administrator.actor_id;
    let container: Uuid = sqlx::query_scalar("SELECT id FROM containers WHERE platformid=$1")
        .bind(f.platform_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let deployment = Uuid::now_v7();
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,status,spec) VALUES($1,'lock-order-deployment',$2,$3,'Healthy','{}')")
        .bind(deployment).bind(f.platform_id).bind(actor.value()).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'lock-order-stack',$2,'WebEditor','{}','{}')")
        .bind(stack).bind(actor.value()).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,status,spec,version) VALUES($1,$2,$3,$4,'Healthy','{}','1')")
        .bind(release).bind(stack).bind(f.platform_id).bind(actor.value()).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$2 WHERE id=$1")
        .bind(stack)
        .bind(release)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE containers SET deploymentid=$2,stackid=$3 WHERE id=$1")
        .bind(container)
        .bind(deployment)
        .bind(stack)
        .execute(&f.pool)
        .await
        .unwrap();

    for phase in ["finish", "observe", "claim", "deployment_claim", "abandon"] {
        let claim = if matches!(phase, "claim" | "deployment_claim") {
            None
        } else {
            Some(
                store
                    .claim(actor, true, &[container], ContainerAction::Start)
                    .await
                    .unwrap(),
            )
        };
        // Inventory takes the Platform lock before updating its containers and parents.
        let mut inventory = f.pool.begin().await.unwrap();
        let inventory_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *inventory)
            .await
            .unwrap();
        sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR UPDATE")
            .bind(f.platform_id)
            .fetch_one(&mut *inventory)
            .await
            .unwrap();
        let worker = store.clone();
        let operation = tokio::spawn(async move {
            match phase {
                "claim" => worker
                    .claim(actor, true, &[container], ContainerAction::Start)
                    .await
                    .map(|_| ()),
                "deployment_claim" => worker
                    .claim_selection(
                        actor,
                        true,
                        &[deployment],
                        ContainerAction::Start,
                        ContainerSelectionKind::Deployments,
                    )
                    .await
                    .map(|_| ()),
                "observe" => {
                    let claim = claim.unwrap();
                    worker
                        .observed(claim.operation_id, &claim.targets[0], Some("running"))
                        .await
                }
                "finish" => worker.finish(claim.unwrap().operation_id).await,
                "abandon" => worker.abandon(claim.unwrap().operation_id).await,
                _ => unreachable!(),
            }
        });
        // Wait for the actual database lock, rather than depending on task timing.
        tokio::time::timeout(StdDuration::from_secs(5), async {
            loop {
                let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))")
                    .bind(inventory_pid).fetch_one(&f.pool).await.unwrap();
                if waiting { break; }
                assert!(!operation.is_finished(), "{phase} bypassed the Platform lock");
                tokio::time::sleep(StdDuration::from_millis(10)).await;
            }
        }).await.unwrap();
        // A waiting mutation must not hold a child lock that inventory needs.
        for (table, id) in [
            ("deployments", deployment),
            ("stacks", stack),
            ("stackreleases", release),
            ("containers", container),
        ] {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT id FROM {table} WHERE id=$1 FOR UPDATE NOWAIT"
            )))
            .bind(id)
            .fetch_one(&mut *inventory)
            .await
            .unwrap_or_else(|error| panic!("{phase} locked {table} before its Platform: {error}"));
        }
        inventory.commit().await.unwrap();
        tokio::time::timeout(StdDuration::from_secs(5), operation)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let pending: Option<Uuid> =
            sqlx::query_scalar("SELECT containeroperationid FROM containers WHERE id=$1")
                .bind(container)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        if let Some(pending) = pending {
            store.finish(pending).await.unwrap();
        }
        for (table, id) in [
            ("deployments", deployment),
            ("stacks", stack),
            ("containers", container),
        ] {
            let idle: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT controlstate='Idle' AND containeroperationid IS NULL FROM {table} WHERE id=$1")))
                .bind(id).fetch_one(&f.pool).await.unwrap();
            assert!(idle, "{phase} left {table} processing");
        }
    }
    f.docker_server.abort();
}

#[derive(Default)]
struct Runtime {
    calls: Mutex<Vec<RuntimeCall>>,
    state: Mutex<Option<String>>,
    fail: std::sync::atomic::AtomicBool,
}
impl ContainerMutationRuntime for Runtime {
    fn mutate<'a>(
        &'a self,
        _: citadel_primitives::ActorId,
        target: &'a ContainerTarget,
        action: ContainerAction,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move {
            self.calls.lock().await.push((
                target.platform_id,
                target.docker_id.clone(),
                target.node_id.clone(),
                action,
            ));
            if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(RuntimeCapabilityError::new(
                    RuntimeErrorKind::Remote,
                    "Rejected by Docker.",
                    false,
                ));
            }
            *self.state.lock().await = match action {
                ContainerAction::Stop => Some("exited".into()),
                ContainerAction::Pause => Some("paused".into()),
                ContainerAction::Delete(_) => None,
                _ => Some("running".into()),
            };
            Ok(())
        })
    }
    fn observe<'a>(
        &'a self,
        _: &'a ContainerTarget,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<String>, RuntimeCapabilityError>> {
        Box::pin(async move { Ok(self.state.lock().await.clone()) })
    }
}

// Ports ContainerCommandEndpointTests: the existing public IDs, five actions,
// persisted observed state, and direct Swarm Task protection.
#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn container_scripts_preserve_ids_permissions_and_persist_observed_state() {
    let mut f = fixture().await;
    let runtime = Arc::new(Runtime::default());
    let service = Arc::new(ContainerMutationService::new(
        Arc::new(PostgresContainerRepository::new(f.pool.clone())),
        runtime.clone(),
        std::sync::Arc::new(
            citadel_server::tasks::platforms::TrackedContainerTasks::new(
                citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
            ),
        ),
    ));
    let mut state = f.lookup_state.platforms.clone();
    state.containers = service;
    f.app = platforms_http::router(state);
    let id: Uuid = sqlx::query_scalar("SELECT id FROM containers WHERE platformid=$1")
        .bind(f.platform_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let docker_id = "a".repeat(64);
    sqlx::query("UPDATE containers SET dockercontainerid=$2,dockernodeid='node-1' WHERE id=$1")
        .bind(id)
        .bind(&docker_id)
        .execute(&f.pool)
        .await
        .unwrap();
    let denied = super::lookup::subject(&f).await;
    grant_access(
        &f,
        &denied,
        ResourceType::Platform,
        f.platform_id,
        None,
        PermissionLevel::Read,
    )
    .await;
    for (route, action, expected) in [
        ("start", ContainerAction::Start, "Running"),
        ("stop", ContainerAction::Stop, "Exited"),
        ("pause", ContainerAction::Pause, "Paused"),
        ("unpause", ContainerAction::Unpause, "Running"),
        ("restart", ContainerAction::Restart, "Running"),
    ] {
        let url = format!("/api/v1/containers/{route}");
        let unauthenticated = Request::builder()
            .method(Method::PATCH)
            .uri(&url)
            .header("content-type", "application/json")
            .body(Body::from(json!([id]).to_string()))
            .unwrap();
        assert_eq!(
            f.app
                .clone()
                .oneshot(unauthenticated)
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send_json(&f, Method::PATCH, &url, denied.clone(), json!([id]))
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        // The endpoint accepts both its persisted UUID and the old short Docker ID.
        let response = send_json(
            &f,
            Method::PATCH,
            &url,
            f.administrator.clone(),
            json!([id, &docker_id[..12]]),
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::NO_CONTENT,
            "{route}: {:?}",
            to_bytes(response.into_body(), 4096).await.unwrap()
        );
        let stored: (String, String, Option<Uuid>) = sqlx::query_as(
            "SELECT state,controlstate,controltriggeredby FROM containers WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(stored, (expected.into(), "Idle".into(), None));
        assert_eq!(
            runtime.calls.lock().await.last().unwrap(),
            &(
                f.platform_id,
                docker_id.clone(),
                Some("node-1".into()),
                action
            )
        );
    }
    assert_eq!(
        runtime.calls.lock().await.len(),
        5,
        "duplicate selectors must dispatch only once"
    );
    for invalid in [
        json!([]),
        json!(["invalid"]),
        json!([Uuid::nil()]),
        json!(vec![id; 101]),
    ] {
        assert_eq!(
            send_json(
                &f,
                Method::PATCH,
                "/api/v1/containers/start",
                f.administrator.clone(),
                invalid
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
    }
    for column in ["isswarmtask", "issystem"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE containers SET {column}=true WHERE id=$1"
        )))
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
        assert_eq!(
            send_json(
                &f,
                Method::PATCH,
                "/api/v1/containers/restart",
                f.administrator.clone(),
                json!([id])
            )
            .await
            .status(),
            StatusCode::CONFLICT
        );
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE containers SET {column}=false WHERE id=$1"
        )))
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    }
    assert_eq!(runtime.calls.lock().await.len(), 5);
    // Execute implies Write, but Read alone did not grant it.
    grant_access(
        &f,
        &denied,
        ResourceType::Platform,
        f.platform_id,
        Some(PermissionLevel::Read),
        PermissionLevel::Execute,
    )
    .await;
    assert_eq!(
        send_json(
            &f,
            Method::PATCH,
            "/api/v1/containers/start",
            denied.clone(),
            json!([id])
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send_json(
            &f,
            Method::DELETE,
            "/api/v1/containers",
            denied,
            json!({"containerIds":[id],"force":true})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        runtime.calls.lock().await.last().unwrap().3,
        ContainerAction::Delete(DeleteContainerOptions {
            force: true,
            v: false,
            link: false
        })
    );
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM containers WHERE id=$1)")
            .bind(id)
            .fetch_one(&f.pool)
            .await
            .unwrap()
    );
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

// Ports ContainerCommandCompletionTests and ContainerProcessingConsistencyTests:
#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn deployment_state_routes_use_deployment_grants_and_preserve_atomic_claims() {
    let mut f = fixture().await;
    let runtime = Arc::new(Runtime::default());
    let mut state = f.lookup_state.platforms.clone();
    state.containers = Arc::new(ContainerMutationService::new(
        Arc::new(PostgresContainerRepository::new(f.pool.clone())),
        runtime.clone(),
        std::sync::Arc::new(
            citadel_server::tasks::platforms::TrackedContainerTasks::new(
                citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
            ),
        ),
    ));
    f.app = platforms_http::router(state);
    let container: Uuid = sqlx::query_scalar("SELECT id FROM containers WHERE platformid=$1")
        .bind(f.platform_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let deployment = Uuid::now_v7();
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,status,spec) VALUES($1,'state-actions',$2,$3,'Healthy','{}')")
        .bind(deployment).bind(f.platform_id).bind(f.administrator.actor_id.value()).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE containers SET deploymentid=$2,isswarmtask=false WHERE id=$1")
        .bind(container)
        .bind(deployment)
        .execute(&f.pool)
        .await
        .unwrap();
    let writer = super::lookup::subject(&f).await;
    assert_eq!(
        send_json(
            &f,
            Method::POST,
            "/api/v1/deployments/start",
            writer.clone(),
            json!([deployment])
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    grant_access(
        &f,
        &writer,
        ResourceType::Deployment,
        deployment,
        None,
        PermissionLevel::Write,
    )
    .await;
    for (name, action, status) in [
        ("start", ContainerAction::Start, "Healthy"),
        ("pause", ContainerAction::Pause, "Pending"),
        ("resume", ContainerAction::Unpause, "Healthy"),
        ("restart", ContainerAction::Restart, "Healthy"),
        ("stop", ContainerAction::Stop, "Stopped"),
    ] {
        let response = send_json(
            &f,
            Method::POST,
            &format!("/api/v1/deployments/{name}"),
            writer.clone(),
            json!([deployment]),
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::NO_CONTENT,
            "{name}: {}",
            json_body(response).await
        );
        assert_eq!(runtime.calls.lock().await.last().unwrap().3, action);
        let saved: (String, String) =
            sqlx::query_as("SELECT status,controlstate FROM deployments WHERE id=$1")
                .bind(deployment)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(saved, (status.into(), "Idle".into()));
    }
    let calls = runtime.calls.lock().await.len();
    for (ids, expected) in [
        (json!([]), StatusCode::BAD_REQUEST),
        (json!([Uuid::nil()]), StatusCode::BAD_REQUEST),
        (json!([deployment, Uuid::now_v7()]), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(
            send_json(
                &f,
                Method::POST,
                "/api/v1/deployments/start",
                writer.clone(),
                ids
            )
            .await
            .status(),
            expected
        );
    }
    sqlx::query(
        "UPDATE platforms SET platformdescriptor='{\"$type\":\"DockerSwarm\"}' WHERE id=$1",
    )
    .bind(f.platform_id)
    .execute(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        send_json(
            &f,
            Method::POST,
            "/api/v1/deployments/start",
            writer,
            json!([deployment])
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(runtime.calls.lock().await.len(), calls);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT controlstate FROM deployments WHERE id=$1")
            .bind(deployment)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        "Idle"
    );
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

// Ports ContainerCommandCompletionTests and ContainerProcessingConsistencyTests:
// all-or-nothing parent claims, inventory writes during commands, and a late
// completion from the same actor must not release a newer operation.
#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn container_claims_are_atomic_parent_aware_and_recovered_without_replaying_commands() {
    let f = fixture().await;
    let store = Arc::new(PostgresContainerRepository::new(f.pool.clone()));
    let actor = f.administrator.actor_id;
    let container: Uuid = sqlx::query_scalar("SELECT id FROM containers WHERE platformid=$1")
        .bind(f.platform_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let deployment = Uuid::now_v7();
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,createdbyactorid,status,spec) VALUES($1,'mutation-parent',$2,$3,'Healthy','{}')").bind(deployment).bind(f.platform_id).bind(actor.value()).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'mutation-stack',$2,'WebEditor','{}','{}')").bind(stack).bind(actor.value()).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,status,spec,version) VALUES($1,$2,$3,$4,'Healthy','{}','1')").bind(release).bind(stack).bind(f.platform_id).bind(actor.value()).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$2 WHERE id=$1")
        .bind(stack)
        .bind(release)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE containers SET deploymentid=$2,stackid=$3 WHERE id=$1")
        .bind(container)
        .bind(deployment)
        .bind(stack)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(
        store
            .claim(
                actor,
                true,
                &[container, Uuid::now_v7()],
                ContainerAction::Start
            )
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT controlstate FROM deployments WHERE id=$1")
            .bind(deployment)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        "Idle"
    );
    let old = store
        .claim(actor, true, &[container], ContainerAction::Start)
        .await
        .unwrap();
    assert!(
        matches!(store.claim(actor, true, &[container], ContainerAction::Stop).await, Err(e) if e.kind == RuntimeErrorKind::Conflict)
    );
    assert_eq!(old.deployment_ids, [deployment]);
    assert_eq!(old.stack_ids, [stack]);
    sqlx::query("UPDATE containers SET rowversion=rowversion+1 WHERE id=$1")
        .bind(container)
        .execute(&f.pool)
        .await
        .unwrap();
    store
        .observed(old.operation_id, &old.targets[0], Some("running"))
        .await
        .unwrap();
    store.finish(old.operation_id).await.unwrap();
    let current = store
        .claim(actor, true, &[container], ContainerAction::Stop)
        .await
        .unwrap();
    store
        .observed(old.operation_id, &old.targets[0], Some("dead"))
        .await
        .unwrap();
    store.finish(old.operation_id).await.unwrap();
    assert_eq!(
        sqlx::query_as::<_, (String, Option<Uuid>)>(
            "SELECT state,containeroperationid FROM containers WHERE id=$1"
        )
        .bind(container)
        .fetch_one(&f.pool)
        .await
        .unwrap(),
        ("Running".into(), Some(current.operation_id))
    );
    for table in ["containers", "deployments", "stacks"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET controlstartedat=0 WHERE containeroperationid=$1"
        )))
        .bind(current.operation_id)
        .execute(&f.pool)
        .await
        .unwrap();
    }
    let runtime = Arc::new(Runtime::default());
    *runtime.state.lock().await = Some("exited".into());
    let service = ContainerMutationService::new(
        store.clone(),
        runtime.clone(),
        std::sync::Arc::new(
            citadel_server::tasks::platforms::TrackedContainerTasks::new(
                citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
            ),
        ),
    );
    service
        .reconcile(&CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert!(
        runtime.calls.lock().await.is_empty(),
        "recovery must inspect, never replay stop/restart/delete"
    );
    assert_eq!(
        sqlx::query_as::<_, (String, String)>(
            "SELECT status,controlstate FROM deployments WHERE id=$1"
        )
        .bind(deployment)
        .fetch_one(&f.pool)
        .await
        .unwrap(),
        ("Stopped".into(), "Idle".into())
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM stackreleases WHERE id=$1")
            .bind(release)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        "Stopped"
    );
    // A runtime failure after dispatch retains the claim for recovery.
    runtime
        .fail
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        service
            .execute(
                actor,
                true,
                vec![container.to_string()],
                ContainerAction::Start
            )
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT controlstate FROM containers WHERE id=$1")
            .bind(container)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        "Processing"
    );
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn container_commands_use_the_owning_edge_node_and_confirm_deletion_without_a_manager_fallback()
 {
    use citadel_adapters::connectors::edge::EdgeTarget;
    use citadel_contracts::citadel::{
        containers::v1::{
            CheckAdmissionRequest, CheckAdmissionResponse, ContainerAdmissionDecision,
            ContainerIds, DeleteContainerRequest, InspectContainerRequest, ListContainersResponse,
        },
        edge::v1::{EdgeCommandKind as Kind, core_envelope},
        shared_models::v1::{ContainerState, ContainerStateType, InspectContainerResponse},
    };
    use prost::Message;
    let f = fixture().await;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM containers WHERE platformid=$1")
        .bind(f.platform_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE containers SET dockernodeid='node-1' WHERE id=$1")
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    let registry = &f.edge;
    let (session, mut commands) = registry
        .register(
            EdgeTarget::node(f.platform_id, "node-1".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    let (_, mut wrong_commands) = registry
        .register(
            EdgeTarget::node(f.platform_id, "another-node".into()),
            Uuid::now_v7(),
        )
        .unwrap();
    for (route, kind, result) in [
        ("start", Kind::ContainerStart, ContainerStateType::Running),
        ("stop", Kind::ContainerStop, ContainerStateType::Exited),
        (
            "restart",
            Kind::ContainerRestart,
            ContainerStateType::Running,
        ),
        ("pause", Kind::ContainerPause, ContainerStateType::Paused),
        (
            "unpause",
            Kind::ContainerUnpause,
            ContainerStateType::Running,
        ),
        ("delete", Kind::ContainerDelete, ContainerStateType::Unknown),
    ] {
        let (method, url, body) = if route == "delete" {
            (
                Method::DELETE,
                "/api/v1/containers".into(),
                json!({"containerIds":[id],"force":true}),
            )
        } else {
            (
                Method::PATCH,
                format!("/api/v1/containers/{route}"),
                json!([id]),
            )
        };
        let (response, ()) = tokio::join!(
            send_json(&f, method, &url, f.administrator.clone(), body),
            async {
                if matches!(route, "start" | "restart" | "unpause") {
                    let envelope = tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
                        .await
                        .unwrap()
                        .unwrap();
                    let command_id = Uuid::parse_str(&envelope.command_id).unwrap();
                    let Some(core_envelope::Body::Command(command)) = envelope.body else {
                        panic!("expected admission check");
                    };
                    assert_eq!(command.kind, Kind::ContainerCheckAdmission as i32);
                    let request =
                        CheckAdmissionRequest::decode(command.payload.as_slice()).unwrap();
                    assert_eq!(request.targets.len(), 1);
                    let target = &request.targets[0];
                    assert_eq!(target.id, "container-1");
                    serde_json::from_str::<citadel_platforms::security::WorkloadAdmission>(
                        &target.policy_json,
                    )
                    .unwrap();
                    session.output(
                        command_id,
                        CheckAdmissionResponse {
                            decisions: vec![ContainerAdmissionDecision {
                                id: target.id.clone(),
                                grant_deadline_ms: Some(i64::MAX),
                                ..Default::default()
                            }],
                        }
                        .encode_to_vec(),
                    );
                    session.complete(command_id, true);
                }
                for step in 0..if route == "delete" { 3 } else { 2 } {
                    let envelope = tokio::time::timeout(StdDuration::from_secs(3), commands.recv())
                        .await
                        .unwrap()
                        .unwrap();
                    let command_id = Uuid::parse_str(&envelope.command_id).unwrap();
                    let Some(core_envelope::Body::Command(command)) = envelope.body else {
                        panic!("expected command");
                    };
                    if step == 0 {
                        assert_eq!(command.kind, kind as i32);
                        if kind == Kind::ContainerDelete {
                            let request =
                                DeleteContainerRequest::decode(command.payload.as_slice()).unwrap();
                            assert_eq!(request.ids, ["container-1"]);
                            assert_eq!(
                                (request.v, request.force, request.link),
                                (Some(false), Some(true), Some(false))
                            );
                        } else {
                            let request = ContainerIds::decode(command.payload.as_slice()).unwrap();
                            assert_eq!(request.ids, ["container-1"]);
                            let expected = if matches!(route, "start" | "restart" | "unpause") {
                                std::collections::HashMap::from([(
                                    "container-1".to_owned(),
                                    i64::MAX,
                                )])
                            } else {
                                Default::default()
                            };
                            assert_eq!(request.grant_deadlines_ms, expected);
                        }
                        session.complete(command_id, true);
                    } else if step == 1 {
                        assert_eq!(command.kind, Kind::ContainerInspect as i32);
                        assert_eq!(
                            InspectContainerRequest::decode(command.payload.as_slice())
                                .unwrap()
                                .container_id,
                            "container-1"
                        );
                        if route == "delete" {
                            session.complete(command_id, false);
                        } else {
                            session.output(
                                command_id,
                                InspectContainerResponse {
                                    id: "container-1".into(),
                                    state: Some(ContainerState {
                                        status: result as i32,
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                }
                                .encode_to_vec(),
                            );
                            session.complete(command_id, true);
                        }
                    } else {
                        assert_eq!(command.kind, Kind::ContainerList as i32);
                        session.output(
                            command_id,
                            ListContainersResponse::default().encode_to_vec(),
                        );
                        session.complete(command_id, true);
                    }
                }
            }
        );
        assert_eq!(
            response.status(),
            StatusCode::NO_CONTENT,
            "{route}: {:?}",
            to_bytes(response.into_body(), 4096).await.unwrap()
        );
        assert!(wrong_commands.try_recv().is_err());
    }
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM containers WHERE id=$1)")
            .bind(id)
            .fetch_one(&f.pool)
            .await
            .unwrap()
    );
    registry.remove(&session);
    f.docker_server.abort();
    let _ = tokio::fs::remove_file(f.docker_socket).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn twenty_local_stops_are_bounded_and_partial_failure_recovers_without_replay_or_sync() {
    use citadel_adapters::connectors::routing::containers::ContainerRuntimeRouter;
    use std::sync::atomic::{AtomicUsize, Ordering};
    for (fail, cancel) in [(false, false), (true, false), (false, true)] {
        let mut f = fixture().await;
        let mut inventory = snapshot(f.platform_id);
        let template = inventory.containers[0].clone();
        inventory.containers = (0..20)
            .map(|i| RuntimeContainerSummary {
                id: format!("bulk-{i}"),
                name: format!("bulk-{i}"),
                ..template.clone()
            })
            .collect();
        PostgresInventoryProjectionStore::new(f.pool.clone())
            .persist(&inventory)
            .await
            .unwrap();
        sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}',connectortype='Local' WHERE id=$1").bind(f.platform_id).execute(&f.pool).await.unwrap();
        let ids: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM containers WHERE platformid=$1 ORDER BY id")
                .bind(f.platform_id)
                .fetch_all(&f.pool)
                .await
                .unwrap();
        assert_eq!(ids.len(), 20);
        let calls = Arc::new(AtomicUsize::new(0));
        let inspections = Arc::new(AtomicUsize::new(0));
        let unavailable = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(Mutex::new(std::collections::BTreeSet::<String>::new()));
        let path = std::env::temp_dir().join(format!("bulk-local-{}.sock", Uuid::now_v7()));
        let listener = UnixListener::bind(&path).unwrap();
        let server = tokio::spawn({
            let calls = calls.clone();
            let inspections = inspections.clone();
            let unavailable = unavailable.clone();
            let active = active.clone();
            let peak = peak.clone();
            let stopped = stopped.clone();
            async move {
                let mut tasks = tokio::task::JoinSet::new();
                loop {
                    tokio::select! {
                        accepted=listener.accept()=> {
                            let (mut socket,_)=accepted.unwrap();
                            let calls=calls.clone(); let inspections=inspections.clone(); let active=active.clone(); let peak=peak.clone(); let stopped=stopped.clone(); let unavailable=unavailable.clone();
                            tasks.spawn(async move {
                                let mut data=Vec::new(); let mut buf=[0;4096];
                                while !data.windows(4).any(|w|w==b"\r\n\r\n") { let n=socket.read(&mut buf).await.unwrap(); if n==0 { return; } data.extend_from_slice(&buf[..n]); }
                                let request=String::from_utf8_lossy(&data); let line=request.lines().next().unwrap();
                                let (status,body)=if line.starts_with("GET /version ") { (200,json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})) }
                                else {
                                    let url=line.split_whitespace().nth(1).unwrap();
                                    let parts:Vec<_>=url.split('/').collect();
                                    assert_eq!(parts[2],"containers","no unrelated enumeration: {line}");
                                    let id=parts[3].to_owned();
                                    if line.starts_with("POST ") {
                                        assert!(url.contains("/stop"));
                                        calls.fetch_add(1,Ordering::SeqCst);
                                        let count=active.fetch_add(1,Ordering::SeqCst)+1; peak.fetch_max(count,Ordering::SeqCst);
                                        tokio::time::sleep(StdDuration::from_millis(if cancel {500} else {80})).await;
                                        active.fetch_sub(1,Ordering::SeqCst);
                                        if fail && id=="bulk-0" { (500,json!({"message":"deliberate stop failure"})) }
                                        else { stopped.lock().await.insert(id); (204,json!(null)) }
                                    } else {
                                        assert!(url.ends_with("/json"),"no resource list: {line}");
                                        inspections.fetch_add(1,Ordering::SeqCst);
                                        let state=if stopped.lock().await.contains(&id) {"exited"} else {"running"};
                                        if unavailable.load(Ordering::SeqCst) { (503,json!({"message":"deliberate observation failure"})) }
                                        else { (200,json!({"Id":id,"State":{"Status":state}})) }
                                    }
                                };
                                let body=if status==204 {String::new()} else {body.to_string()};
                                let _ = socket.write_all(format!("HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await;
                            });
                        },
                        result=tasks.join_next(), if !tasks.is_empty()=> { result.unwrap().unwrap(); }
                    }
                }
            }
        });
        let runtime = ContainerRuntimeRouter::new(
            f.pool.clone(),
            DockerClient::new(&path, StdDuration::from_secs(2)).unwrap(),
            None,
            f.edge.clone(),
        );
        let service = Arc::new(runtime.into_service(Arc::new(
            citadel_server::tasks::platforms::TrackedContainerTasks::new(
                citadel_runtime::DynamicTasks::new(CancellationToken::new()),
            ),
        )));
        let mut state = f.lookup_state.platforms.clone();
        state.containers = service.clone();
        f.app = platforms_http::router(state);
        if cancel {
            let token = CancellationToken::new();
            let (result, ()) = tokio::join!(
                service.execute_background(
                    f.administrator.actor_id,
                    ids.iter().map(ToString::to_string).collect(),
                    ContainerAction::Stop,
                    token.clone()
                ),
                async {
                    tokio::time::timeout(StdDuration::from_secs(3), async {
                        while calls.load(Ordering::SeqCst) < CONTAINER_IO_CONCURRENCY {
                            tokio::task::yield_now().await;
                        }
                    })
                    .await
                    .unwrap();
                    token.cancel();
                }
            );
            assert!(matches!(result,Err(error) if error.kind==RuntimeErrorKind::Unavailable));
            tokio::time::sleep(StdDuration::from_millis(600)).await;
            assert_eq!(
                calls.load(Ordering::SeqCst),
                CONTAINER_IO_CONCURRENCY,
                "cancelled queued mutations must not reach Docker"
            );
            assert_eq!(inspections.load(Ordering::SeqCst), 0);
            sqlx::query("UPDATE containers SET controlstartedat=1 WHERE platformid=$1")
                .bind(f.platform_id)
                .execute(&f.pool)
                .await
                .unwrap();
            service
                .reconcile(&CancellationToken::new(), |_| {})
                .await
                .unwrap();
            assert_eq!(calls.load(Ordering::SeqCst), CONTAINER_IO_CONCURRENCY);
            assert_eq!(inspections.load(Ordering::SeqCst), 20);
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM containers WHERE platformid=$1 AND controlstate='Idle'"
                )
                .bind(f.platform_id)
                .fetch_one(&f.pool)
                .await
                .unwrap(),
                20
            );
            server.abort();
            f.docker_server.abort();
            let _ = tokio::fs::remove_file(path).await;
            f.pool.close().await;
            continue;
        }
        let response = send_json(
            &f,
            Method::PATCH,
            "/api/v1/containers/stop",
            f.administrator.clone(),
            json!(ids),
        )
        .await;
        assert_eq!(response.status().is_success(), !fail);
        if fail {
            let body = to_bytes(response.into_body(), 16384).await.unwrap();
            let problem: Value = serde_json::from_slice(&body).unwrap();
            assert!(
                problem["detail"]
                    .as_str()
                    .unwrap()
                    .contains("acknowledged 19 of 20"),
                "{problem}"
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 20);
        assert_eq!(inspections.load(Ordering::SeqCst), 20);
        assert_eq!(peak.load(Ordering::SeqCst), CONTAINER_IO_CONCURRENCY);
        let (exited,processing):(i64,i64)=sqlx::query_as("SELECT count(*) FILTER(WHERE state='Exited'),count(*) FILTER(WHERE controlstate='Processing') FROM containers WHERE platformid=$1").bind(f.platform_id).fetch_one(&f.pool).await.unwrap();
        assert_eq!(exited, if fail { 19 } else { 20 });
        assert_eq!(processing, if fail { 20 } else { 0 });
        if fail {
            sqlx::query("UPDATE containers SET controlstartedat=1 WHERE platformid=$1")
                .bind(f.platform_id)
                .execute(&f.pool)
                .await
                .unwrap();
            unavailable.store(true, Ordering::SeqCst);
            let unconfirmed = std::sync::Mutex::new(Vec::new());
            service
                .reconcile(&CancellationToken::new(), |claim| {
                    unconfirmed.lock().unwrap().push(claim.clone())
                })
                .await
                .unwrap();
            let unconfirmed = unconfirmed.into_inner().unwrap();
            assert_eq!(unconfirmed.len(), 1);
            assert!(!unconfirmed[0].operation_id.is_nil());
            assert_eq!(unconfirmed[0].targets.len(), ids.len());
            assert!(
                unconfirmed[0]
                    .targets
                    .iter()
                    .all(|target| target.platform_id == f.platform_id && ids.contains(&target.id))
            );
            assert_eq!(
                calls.load(Ordering::SeqCst),
                20,
                "recovery must never replay stop"
            );
            assert_eq!(inspections.load(Ordering::SeqCst), 40);
            let pending: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM containers WHERE platformid=$1 AND controlstate='Processing'",
            )
            .bind(f.platform_id)
            .fetch_one(&f.pool)
            .await
            .unwrap();
            assert_eq!(pending, 0);
        }
        server.abort();
        f.docker_server.abort();
        let _ = tokio::fs::remove_file(path).await;
        f.pool.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn observation_batch_rolls_back_all_targets_and_does_not_advance_the_generation() {
    use citadel_platforms::jobs::{ProjectionKind, ProjectionWrite, SnapshotGeneration};
    let f = fixture().await;
    let mut inventory = snapshot(f.platform_id);
    let template = inventory.containers[0].clone();
    inventory.containers = vec![
        RuntimeContainerSummary {
            id: "batch-good".into(),
            name: "batch-good".into(),
            ..template.clone()
        },
        RuntimeContainerSummary {
            id: "batch-bad".into(),
            name: "reject-batch".into(),
            ..template
        },
    ];
    PostgresInventoryProjectionStore::new(f.pool.clone())
        .persist(&inventory)
        .await
        .unwrap();
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM containers WHERE platformid=$1 ORDER BY id")
            .bind(f.platform_id)
            .fetch_all(&f.pool)
            .await
            .unwrap();
    let store = PostgresContainerRepository::new(f.pool.clone());
    let claim = store
        .claim(f.administrator.actor_id, true, &ids, ContainerAction::Stop)
        .await
        .unwrap();
    let stamp = SnapshotGeneration::capture(f.platform_id, None, ProjectionKind::Containers).await;
    sqlx::query("CREATE FUNCTION reject_batch_observation() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.name='reject-batch' AND NEW.state='Exited' THEN RAISE EXCEPTION 'deliberate batch failure'; END IF; RETURN NEW; END $$").execute(&f.pool).await.unwrap();
    sqlx::query("CREATE TRIGGER reject_batch_observation BEFORE UPDATE ON containers FOR EACH ROW EXECUTE FUNCTION reject_batch_observation()").execute(&f.pool).await.unwrap();
    let observations: Vec<_> = claim
        .targets
        .iter()
        .map(|target| ContainerObservation {
            generation: None,
            target: target.clone(),
            state: Some("exited".into()),
        })
        .collect();
    assert!(
        store
            .observed_batch(claim.operation_id, &observations)
            .await
            .is_err()
    );
    assert!(
        stamp.matches(
            &ProjectionWrite::begin(f.platform_id, None, ProjectionKind::Containers).await
        )
    );
    let running: i64 =
        sqlx::query_scalar("SELECT count(*) FROM containers WHERE id=ANY($1) AND state='Running'")
            .bind(&ids)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(running, 2);
    sqlx::query("DROP TRIGGER reject_batch_observation ON containers")
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("DROP FUNCTION reject_batch_observation()")
        .execute(&f.pool)
        .await
        .unwrap();
    store
        .observed_batch(claim.operation_id, &observations)
        .await
        .unwrap();
    let before: Vec<(Uuid, i64)> =
        sqlx::query_as("SELECT id,rowversion FROM containers WHERE id=ANY($1) ORDER BY id")
            .bind(&ids)
            .fetch_all(&f.pool)
            .await
            .unwrap();
    store
        .observed_batch(claim.operation_id, &observations)
        .await
        .unwrap();
    let after: Vec<(Uuid, i64)> =
        sqlx::query_as("SELECT id,rowversion FROM containers WHERE id=ANY($1) ORDER BY id")
            .bind(&ids)
            .fetch_all(&f.pool)
            .await
            .unwrap();
    assert_eq!(
        before, after,
        "semantic duplicates must not increment revisions"
    );
    let mut wrong: Vec<_> = claim
        .targets
        .iter()
        .map(|target| ContainerObservation {
            generation: None,
            target: target.clone(),
            state: None,
        })
        .collect();
    for value in &mut wrong {
        value.target.node_id = Some("another-node".into());
    }
    store
        .observed_batch(claim.operation_id, &wrong)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM containers WHERE id=ANY($1)")
            .bind(&ids)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        2,
        "wrong node must not delete a claimed UUID"
    );
    store.finish(claim.operation_id).await.unwrap();
    store
        .observed_batch(
            claim.operation_id,
            &claim
                .targets
                .iter()
                .map(|target| ContainerObservation {
                    generation: None,
                    target: target.clone(),
                    state: None,
                })
                .collect::<Vec<_>>(),
        )
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM containers WHERE id=ANY($1)")
            .bind(&ids)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        2,
        "finished claims cannot delete observations"
    );
    f.docker_server.abort();
    f.pool.close().await;
}
