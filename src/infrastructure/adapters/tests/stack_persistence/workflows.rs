use super::*;
use citadel_adapters::persistence::postgres::workflows::PostgresWorkflows;
use citadel_primitives::ResourceType;
use citadel_workflows::{
    Definition, EventOutcome, Node, Outcome, OutcomeRules, Plan, Schedule, ScriptEvent, Step,
    Targets, WorkflowAlerts, WorkflowDefinitions, WorkflowError, WorkflowRepository,
    WorkflowTarget, WorkflowTriggers,
};

fn definition_fixture(name: &str, targets: Targets) -> Definition {
    Definition {
        id: Uuid::now_v7(),
        name: name.into(),
        version: 0,
        targets,
        graph: vec![],
        tag_ids: vec![],
        positions: vec![],
        nodes: vec![],
        description: None,
        parallelism: None,
        enabled: None,
        schedule: None,
        event: None,
    }
}

async fn insert_script(pool: &sqlx::PgPool, actor: ActorId) -> Uuid {
    let script = Uuid::now_v7();
    sqlx::query("INSERT INTO scripts(id,name,createdbyactorid,runasactorid,alertonfailure,code,enabled,scheduleenabled,scheduletimezone,timeoutseconds)
        VALUES($1,$2,$3,$3,false,'',true,false,'UTC',60)").bind(script).bind(script.to_string()).bind(actor.value()).execute(pool).await.unwrap();
    script
}

async fn grant_script(pool: &sqlx::PgPool, actor: ActorId, script: Uuid) {
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(uuidv7(),$1,4,$2,$3,0)")
        .bind(actor.value()).bind(script).bind(ResourceType::Script as i32).execute(pool).await.unwrap();
}

async fn stack_targets(pool: &sqlx::PgPool, actor: ActorId, stack: Uuid) -> (Targets, Uuid) {
    let policy = Uuid::now_v7();
    let repo = Uuid::now_v7();
    let secret = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,$2,'InternalEncrypted')",
    )
    .bind(secret)
    .bind(secret.to_string())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO backuprepositories(id,name,normalizedname,createdbyactorid,type,spec,status,passwordsecretid)
        VALUES($1,$2,$2,$3,'FileSystem','{}','Healthy',$4)").bind(repo).bind(repo.to_string()).bind(actor.value()).bind(secret).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO backuppolicies(id,name,normalizedname,createdbyactorid,runasactorid,source,backuprepositoryid)
        VALUES($1,$2,$2,$3,$3,$4,$5)").bind(policy).bind(policy.to_string()).bind(actor.value())
        .bind(json!({"$type":"Stack","stackId":stack})).bind(repo).execute(pool).await.unwrap();
    (
        Targets {
            stack: Some(stack),
            policy: Some(policy),
            rules: Default::default(),
        },
        repo,
    )
}

#[derive(Clone, Copy)]
enum HealthScenario {
    NoContainers,
    Unchanged,
    ImageChecks,
    Edit,
    Reapply,
}

async fn verify_stack_health_commit(
    workflows: &PostgresWorkflows,
    store: &PostgresStackRepository,
    run: &citadel_workflows::Run,
    receipt: &citadel_workflows::Settlement,
    scenario: HealthScenario,
) {
    let (id, actor, stack_id) = (run.id, run.actor, run.targets.stack.unwrap());
    let pool = &workflows.0;
    let applied_release = receipt.release.unwrap();
    let current = async || store.get_authorized(actor, true, stack_id).await.unwrap();
    let reload = async || workflows.find(actor, id).await.unwrap().unwrap();
    let applied = current().await;
    assert_eq!(applied.row_version, receipt.version);
    // Apply commits before the automatic image refresh. Its metadata
    // write must not look like a different deployment to Check health.
    let check = applied.stack_update_state.clone().into();
    let mut refreshed = applied;
    let checks = if matches!(scenario, HealthScenario::Unchanged) {
        0
    } else {
        2
    };
    for _ in 0..checks {
        sqlx::query("UPDATE workflowruns SET nextcheck=now()+interval '1 minute' WHERE id=$1")
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
        let before = refreshed.row_version;
        store
            .save_update_check(actor, true, &refreshed, &check, None)
            .await
            .unwrap();
        refreshed = current().await;
        assert_eq!(refreshed.row_version, before + 1);
        assert_eq!(refreshed.current_stack_release_id, applied_release);
        let observed = workflows.settlement(run).await.unwrap().unwrap();
        assert_eq!(observed.version, refreshed.row_version);
        assert_eq!(observed.containers, receipt.containers);
        assert!(!workflows.save(run).await.unwrap());
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT nextcheck<=clock_timestamp() FROM workflowruns WHERE id=$1"
            )
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
        );
    }
    // The probe read and the worker's save are separate operations.
    let mut checking = reload().await;
    assert_eq!(checking.stack_version, run.stack_version);
    checking.step = Step::Health;
    checking.release = receipt.release;
    checking.health_after = Some(receipt.finished_at);
    assert!(workflows.save(&checking).await.unwrap());
    let mut verified = reload().await;
    verified.healthy_at = Some(chrono::Utc::now());
    verified.outcome = Outcome::Succeeded;
    if matches!(
        scenario,
        HealthScenario::ImageChecks | HealthScenario::Unchanged
    ) {
        let mut wrong_release = verified.clone();
        wrong_release.release = Some(Uuid::now_v7());
        assert!(!workflows.save(&wrong_release).await.unwrap());
        assert!(workflows.save(&verified).await.unwrap());
        assert_eq!(reload().await.outcome, Outcome::Succeeded);
        return;
    }

    // Another write, even on the same release, breaks continuity.
    // A subsequent image check cannot make the changed Stack valid.
    if matches!(scenario, HealthScenario::Reapply) {
        let other = store
            .claim_apply(actor, true, stack_id, None, None)
            .await
            .unwrap();
        assert!(!workflows.save(&verified).await.unwrap());
        store
            .complete_apply(
                actor,
                &other,
                &StackRuntimeResult {
                    status: StackReleaseStatus::Healthy,
                    messages: vec![],
                },
                &[],
                None,
                None,
            )
            .await
            .unwrap();
    } else {
        sqlx::query("UPDATE stacks SET description='Edited',rowversion=rowversion+1 WHERE id=$1")
            .bind(stack_id)
            .execute(pool)
            .await
            .unwrap();
    }
    let edited = current().await;
    store
        .save_update_check(actor, true, &edited, &check, None)
        .await
        .unwrap();
    assert_eq!(
        workflows.settlement(run).await.unwrap().unwrap().version,
        refreshed.row_version
    );
    assert_ne!(current().await.row_version, refreshed.row_version);
    assert!(!workflows.save(&verified).await.unwrap());
    assert!(reload().await.healthy_at.is_none());
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_reconnects_to_exact_native_claims_and_fences_stale_evidence() {
    use citadel_adapters::persistence::postgres::backups::PostgresBackupPersistence;
    use citadel_backups::BackupPersistence;
    use citadel_stacks::{StackApplyOptions, StackCaller};

    for scenario in [
        HealthScenario::NoContainers,
        HealthScenario::Unchanged,
        HealthScenario::ImageChecks,
        HealthScenario::Edit,
        HealthScenario::Reapply,
    ] {
        let captured = !matches!(scenario, HealthScenario::NoContainers);
        let (pool, store, actor, stack) = concurrency_fixture().await;
        let workflows = PostgresWorkflows(pool.clone());
        let backups = PostgresBackupPersistence::new(pool.clone());
        let id = Uuid::now_v7();
        let (t, repo) = stack_targets(&pool, actor, stack.id).await;
        let start = async |key| workflows.insert(key, actor, t, stack.row_version, 0).await;
        // A cancellation must roll back the entire native enqueue, even with no alert configured.
        {
            let key = Uuid::now_v7();
            start(key).await.unwrap();
            let mut denied = workflows.cancel(actor, key).await.unwrap();
            assert_eq!(
                denied.version,
                workflows.cancel(actor, key).await.unwrap().version
            );
            assert!(
                backups
                    .enqueue_workflow_backup(actor, t.policy.unwrap(), 0, key)
                    .await
                    .is_err()
            );
            assert!(
                workflows
                    .find(actor, key)
                    .await
                    .unwrap()
                    .unwrap()
                    .backup
                    .is_none()
            );
            denied.outcome = citadel_workflows::Outcome::Cancelled;
            assert!(workflows.save(&denied).await.unwrap());
            assert!(
                workflows
                    .list(actor, true, None, t.stack)
                    .await
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                workflows
                    .list(actor, true, Some(key), None)
                    .await
                    .unwrap()
                    .len(),
                1
            );
        }
        let original = start(id).await.unwrap();
        assert_eq!(
            workflows.list(actor, true, None, t.stack).await.unwrap()[0].id,
            id
        );
        assert_eq!(
            workflows
                .list(actor, true, Some(id), t.stack)
                .await
                .unwrap()[0]
                .id,
            id
        );
        assert!(
            workflows
                .list(actor, true, Some(Uuid::now_v7()), t.stack)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            workflows
                .list(actor, true, Some(Uuid::now_v7()), None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            workflows
                .insert(id, actor, t, stack.row_version + 1, 0)
                .await,
            Err(WorkflowError::Conflict)
        ));
        assert_eq!(start(id).await.unwrap().id, id);
        assert!(matches!(
            start(Uuid::now_v7()).await,
            Err(WorkflowError::Conflict)
        ));
        assert!(
            workflows
                .list(actor, true, None, None)
                .await
                .unwrap()
                .iter()
                .any(|r| r.id == id)
        );
        assert!(
            workflows
                .list(ActorId::new(Uuid::now_v7()), true, Some(id), None)
                .await
                .unwrap()
                .is_empty()
        );
        let backup = backups
            .enqueue_workflow_backup(actor, t.policy.unwrap(), 0, id)
            .await
            .unwrap();
        let reload = async || {
            PostgresWorkflows(pool.clone())
                .find(actor, id)
                .await
                .unwrap()
                .unwrap()
        };
        let mut run = reload().await;
        assert_eq!(run.backup, Some(backup.id));
        assert!(!workflows.save(&original).await.unwrap());
        sqlx::query("UPDATE backuppolicies SET controlstate='Idle',currentrunid=NULL WHERE id=$1")
            .bind(t.policy)
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            backups
                .enqueue_workflow_backup(actor, t.policy.unwrap(), 1, id)
                .await
                .is_err()
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM backupruns WHERE backuppolicyid=$1")
                .bind(t.policy)
                .fetch_one(&pool)
                .await
                .unwrap(),
            1
        );
        sqlx::query("UPDATE backupruns SET status='Succeeded',snapshotavailability='Expired',completedat=now() WHERE id=$1").bind(backup.id).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO backuprunitems(id,backuprunid,platformid,volumename,status,resticsnapshotid,completedat) VALUES($1,$2,$3,'data','Succeeded','exact',now())")
        .bind(Uuid::now_v7()).bind(backup.id).bind(stack.platform_id).execute(&pool).await.unwrap();
        run.step = Step::Deploy;
        run.snapshots = vec!["exact".into()];
        assert!(workflows.save(&run).await.unwrap());
        let claim = async || {
            store
                .claim_apply_versioned(
                    actor,
                    true,
                    t.stack.unwrap(),
                    None,
                    None,
                    StackApplyOptions {
                        expected_version: Some(stack.row_version),
                        caller: Some(StackCaller::Workflow { actor, run: id }),
                        ..Default::default()
                    },
                )
                .await
        };
        assert!(claim().await.is_err());
        assert!(reload().await.operation.is_none());
        sqlx::query("UPDATE backupruns SET snapshotavailability='Available' WHERE id=$1")
            .bind(backup.id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO backuprepositoryleases(backuprepositoryid,ownerrunid,operationtype,createdat,expiresat)
         VALUES($1,$2,'Backup',now(),now()+interval '10 minutes')")
        .bind(repo).bind(backup.id).execute(&pool).await.unwrap();
        assert!(claim().await.is_err());
        sqlx::query("DELETE FROM backuprepositoryleases WHERE backuprepositoryid=$1")
            .bind(repo)
            .execute(&pool)
            .await
            .unwrap();
        let admitted = claim().await.unwrap();
        assert!(claim().await.is_err());
        let run = reload().await;
        assert_eq!(
            run.operation,
            Some(format!("stack-{}-{}", stack.id, admitted.row_version))
        );
        assert!(workflows.settlement(&run).await.unwrap().is_none());
        let containers = captured.then(|| citadel_stacks::AppliedStackContainers {
            observed: vec!["exact-container".into()],
            applied: vec!["exact-container".into()],
            service_mounts: vec![],
        });
        store
            .complete_apply(
                actor,
                &admitted,
                &StackRuntimeResult {
                    status: StackReleaseStatus::Healthy,
                    messages: vec![],
                },
                &[],
                None,
                containers.as_ref(),
            )
            .await
            .unwrap();
        let receipt = workflows.settlement(&run).await.unwrap().unwrap();
        assert!(receipt.success);
        assert_eq!(receipt.release, Some(admitted.release_id));
        let mut unrelated = run.clone();
        unrelated.id = Uuid::now_v7();
        assert!(matches!(
            workflows.settlement(&unrelated).await,
            Err(WorkflowError::NotFound)
        ));
        let expected = containers.map(|items| items.applied).unwrap_or_default();
        assert_eq!(receipt.containers, expected);
        if captured {
            verify_stack_health_commit(&workflows, &store, &run, &receipt, scenario).await;
            if matches!(
                scenario,
                HealthScenario::Unchanged | HealthScenario::ImageChecks
            ) {
                continue;
            }
        }
        sqlx::query("UPDATE stacks SET lastappliedcontainers=ARRAY['unrelated'] WHERE id=$1")
            .bind(stack.id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            workflows
                .settlement(&run)
                .await
                .unwrap()
                .unwrap()
                .containers,
            expected
        );
        for status in ["Succeeded", "Unconfirmed"] {
            sqlx::query("UPDATE operationreceipts SET status=$2,finishedat=NULL WHERE id=$1")
                .bind(&run.operation)
                .bind(status)
                .execute(&pool)
                .await
                .unwrap();
            assert!(matches!(
                workflows.settlement(&run).await,
                Err(WorkflowError::NotFound)
            ));
        }
        let cancelled = workflows.cancel(actor, id).await.unwrap();
        assert!(cancelled.cancel_requested);
        assert!(!workflows.save(&run).await.unwrap());
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_outcome_uses_exact_rule_and_atomic_channel_fanout() {
    use citadel_adapters::persistence::postgres::{
        alerts::PostgresAlertRepository, identity::authentication::store::StaticEntitlementService,
    };
    use citadel_alerts::{AlertRepository, AlertType};
    let (pool, _, actor, stack) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let alerts = PostgresAlertRepository::new(pool.clone())
        .with_entitlements(std::sync::Arc::new(StaticEntitlementService::new(true)));
    let community = PostgresAlertRepository::new(pool.clone())
        .with_entitlements(std::sync::Arc::new(StaticEntitlementService::new(false)));
    let rule_id = async |kind: &str| {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM alertrules WHERE type=$1 AND createdbyactorid=$2",
        )
        .bind(kind)
        .bind(actor.value())
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let failure = rule_id("WorkflowFailed").await;
    let success_template = rule_id("WorkflowSucceeded").await;
    let success = Uuid::now_v7();
    let custom = Uuid::now_v7();
    let user = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    // Give this fixture private channel associations, including on repeat runs.
    sqlx::query(
        "INSERT INTO alertrules(id,name,type,status,severity,createdbyactorid,limitedto,quiethours)
        SELECT $1,$2,type,status,severity,$3,limitedto,quiethours FROM alertrules WHERE id=$4",
    )
    .bind(success)
    .bind(success.to_string())
    .bind(user)
    .bind(success_template)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO alertrules(id,name,type,status,severity,createdbyactorid,limitedto,quiethours) VALUES($1,$2,'WorkflowFailed','Enabled','Warning',$3,$4,'[]')")
        .bind(custom).bind(custom.to_string()).bind(user).bind(serde_json::json!([{"resourceType":"Stack","resourceId":stack.id}])).execute(&pool).await.unwrap();
    assert!(
        alerts
            .validate(custom, AlertType::WorkflowFailed, None)
            .await
            .is_err()
    );
    assert!(
        alerts
            .validate(
                rule_id("BuildRunFailed").await,
                AlertType::WorkflowFailed,
                Some(stack.id)
            )
            .await
            .is_err()
    );
    assert!(
        alerts
            .validate(success, AlertType::WorkflowFailed, Some(stack.id))
            .await
            .is_err()
    );
    assert!(
        alerts
            .validate(custom, AlertType::WorkflowFailed, Some(Uuid::now_v7()))
            .await
            .is_err()
    );
    assert!(
        community
            .validate(custom, AlertType::WorkflowFailed, Some(stack.id))
            .await
            .is_err()
    );
    community
        .validate(failure, AlertType::WorkflowFailed, Some(stack.id))
        .await
        .unwrap();
    alerts
        .validate(custom, AlertType::WorkflowFailed, Some(stack.id))
        .await
        .unwrap();
    for _ in 0..2 {
        let channel = Uuid::now_v7();
        sqlx::query("INSERT INTO alertchannels(id,name,createdbyactorid,url,alertdestination) VALUES($1,$2,$3,'unused','Webhook')")
            .bind(channel).bind(channel.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO alertrulechannels(alertruleid,alertchannelid) VALUES($1,$3),($2,$3)",
        )
        .bind(custom)
        .bind(success)
        .bind(channel)
        .execute(&pool)
        .await
        .unwrap();
    }
    let (mut t, _) = stack_targets(&pool, actor, stack.id).await;
    t.rules = OutcomeRules {
        success: Some(success),
        failure: Some(custom),
        ..Default::default()
    };
    let finish = async |outcome| {
        let mut r = workflows
            .insert(Uuid::now_v7(), actor, t, stack.row_version, 0)
            .await
            .unwrap();
        r.outcome = outcome;
        assert!(workflows.save(&r).await.unwrap());
        workflows.find(actor, r.id).await.unwrap().unwrap()
    };
    let cancelled = finish(Outcome::Cancelled).await;
    assert!(cancelled.alert_status.is_none());
    let unknown = finish(Outcome::Unconfirmed).await;
    for run in [&cancelled, &unknown] {
        let events = sqlx::query_as::<_, (String, String)>(
            "SELECT eventtype, status FROM activityevents WHERE resourcetype='Workflow' AND resourceid=$1 AND createdbyactorid=$2 AND info::jsonb->>'RunId'=$1::uuid::text"
        ).bind(run.id).bind(actor.value()).fetch_all(&pool).await.unwrap();
        assert_eq!(
            events,
            vec![(
                format!("WorkflowRun{}", run.outcome.as_str()),
                "Warning".to_owned()
            )]
        );
    }
    let mut created_failure = None;
    for (outcome, expected) in [(Outcome::Failed, custom), (Outcome::Succeeded, success)] {
        let run = finish(outcome).await;
        assert_eq!(run.alert_status.as_deref(), Some("Pending"));
        alerts.evaluate(&run, true).await.unwrap();
        alerts.evaluate(&run, true).await.unwrap();
        let finished = workflows.find(actor, run.id).await.unwrap().unwrap();
        let statuses = sqlx::query_scalar::<_, String>(
            "SELECT status FROM activityevents WHERE resourcetype='Workflow' AND resourceid=$1 AND eventtype=$2"
        ).bind(run.id).bind(format!("WorkflowRun{}",outcome.as_str())).fetch_all(&pool).await.unwrap();
        assert_eq!(
            statuses,
            [if outcome == Outcome::Succeeded {
                "Success"
            } else {
                "Failure"
            }]
        );
        if outcome == Outcome::Failed {
            created_failure = Some(run.id);
        }
        assert_eq!(finished.outcome, outcome);
        assert_eq!(finished.alert_status.as_deref(), Some("Created"));
        let event = alerts
            .get_event(finished.alert_event_id.unwrap())
            .await
            .unwrap();
        assert_eq!(event.alert_rule_id, expected);
        assert_eq!(event.resolved_at.is_some(), outcome == Outcome::Succeeded);
        assert_eq!(event.info["WorkflowRunId"], run.id.to_string());
        assert!(event.message.contains(&stack.name));
        let deliveries: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM alertdeliveryoutbox WHERE alerteventid=$1")
                .bind(event.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(deliveries, 2);
        let events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM alertevents WHERE resourceid=$1 AND info->>'WorkflowRunId'=$2",
        )
        .bind(stack.id)
        .bind(run.id.to_string())
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(events, 1);
    }
    for (statement, allowed, result) in [
        (
            "UPDATE alertrules SET cooldownseconds=600 WHERE id=$1",
            true,
            "Suppressed",
        ),
        (
            "UPDATE alertrules SET status='Disabled' WHERE id=$1",
            true,
            "Suppressed",
        ),
        (
            "UPDATE alertrules SET status='Enabled' WHERE id=$1",
            false,
            "Failed",
        ),
        (
            r#"UPDATE alertrules SET cooldownseconds=NULL,quiethours='[{"$type":"Daily","name":"AM","startTime":"00:00","endTime":"12:00","timezone":"UTC"},{"$type":"Daily","name":"PM","startTime":"12:00","endTime":"00:00","timezone":"UTC"}]' WHERE id=$1"#,
            true,
            "Suppressed",
        ),
        ("DELETE FROM alertrules WHERE id=$1", true, "Failed"),
    ] {
        let r = finish(Outcome::Failed).await;
        sqlx::query(statement)
            .bind(custom)
            .execute(&pool)
            .await
            .unwrap();
        alerts.evaluate(&r, allowed).await.unwrap();
        let updated = workflows.find(actor, r.id).await.unwrap().unwrap();
        assert_eq!(updated.alert_status.as_deref(), Some(result));
        assert_eq!(updated.outcome, Outcome::Failed);
        assert!(updated.alert_event_id.is_none());
    }
    let previous = workflows
        .find(actor, created_failure.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(previous.alert_status.as_deref(), Some("Created"));
    assert!(previous.alert_event_id.is_none());
    assert_eq!(previous.outcome, Outcome::Failed);

    // Migration 0017 marks the old channel-only runs before Core resumes them.
    let key = Uuid::now_v7();
    let mut legacy = workflows
        .insert(
            key,
            actor,
            Targets {
                rules: Default::default(),
                ..t
            },
            stack.row_version,
            0,
        )
        .await
        .unwrap();
    sqlx::query("UPDATE workflowruns SET alertstatus='SkippedOnUpgrade' WHERE id=$1")
        .bind(key)
        .execute(&pool)
        .await
        .unwrap();
    legacy.outcome = Outcome::Succeeded;
    assert!(workflows.save(&legacy).await.unwrap());
    let saved = workflows.find(actor, key).await.unwrap().unwrap();
    assert_eq!(saved.alert_status.as_deref(), Some("SkippedOnUpgrade"));
    assert_eq!(saved.outcome, Outcome::Succeeded);
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_definition_revision_and_native_script_claim_are_durable() {
    use citadel_adapters::persistence::postgres::scripts::PostgresScriptRepository;
    use citadel_scripts::ScriptRepository;
    let (pool, _, actor, stack) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let scripts = PostgresScriptRepository::new(pool.clone());
    let script = insert_script(&pool, actor).await;
    use citadel_adapters::persistence::postgres::deployments::PostgresDeploymentRepository;
    use citadel_deployments::{
        DeploymentImageInfo, DeploymentRepository, DeploymentSpec, UpdateBehavior,
    };
    let deployments = PostgresDeploymentRepository::new(pool.clone());
    let deployment = Uuid::now_v7();
    let spec = DeploymentSpec {
        image: DeploymentImageInfo::Local {
            image_id: "sha256:test".to_owned(),
        },
        update_behavior: UpdateBehavior::Disabled,
        life_cycle_spec: None,
        resource_spec: None,
        security_spec: None,
        labels: None,
        ports: None,
        volumes: None,
        networks: None,
        command: None,
        config_files: None,
        sops: None,
        environment_import: Vec::new(),
        environment_variables: None,
    };
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,$2,$3,$4,'Healthy',$5)")
        .bind(deployment).bind(deployment.to_string()).bind(stack.platform_id).bind(spec.to_storage_value().unwrap()).bind(actor.value()).execute(&pool).await.unwrap();
    let (t, _) = stack_targets(&pool, actor, stack.id).await;
    let tag = Uuid::now_v7();
    sqlx::query("INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,$2,'#113355',$3)")
        .bind(tag).bind(tag.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
    let d = workflows
        .put(
            actor,
            Definition {
                tag_ids: vec![tag],
                nodes: vec![
                    Node::Script { script_id: script },
                    Node::Deployment {
                        deployment_id: deployment,
                    },
                    Node::Delay { seconds: 60 },
                    Node::Backup {},
                ],
                ..definition_fixture("Safe deploy", t)
            },
        )
        .await
        .unwrap();
    assert_eq!(
        workflows.definition(actor, true, d.id).await.unwrap(),
        Some(d.clone())
    );
    let other = ActorId::new(Uuid::now_v7());
    assert!(
        workflows
            .catalog(other, true, None, &[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(workflows.remove(other, d.id, 1).await.is_err());
    use citadel_adapters::persistence::postgres::tags::PostgresTagRepository;
    use citadel_tags::TagRepository;
    let catalog = PostgresTagRepository::new(pool.clone());
    let usage = async |viewer| {
        catalog
            .list_tags(viewer, true)
            .await
            .unwrap()
            .into_iter()
            .find(|t| t.id == tag)
            .unwrap()
            .usage_count
    };
    assert_eq!(usage(actor).await, 1);
    assert_eq!(usage(other).await, 0);
    let name = tag.to_string().to_uppercase();
    let tagged = workflows
        .catalog(actor, true, None, std::slice::from_ref(&name))
        .await
        .unwrap();
    assert_eq!(tagged.len(), 1);
    assert_eq!(tagged[0].id, d.id);
    assert_eq!(tagged[0].step_count, 4);
    assert_eq!(tagged[0].tag_ids, [tag]);
    assert!(tagged[0].last_run.is_none());
    for target in [
        WorkflowTarget::Stack(stack.id),
        WorkflowTarget::Deployment(deployment),
        WorkflowTarget::BackupPolicy(t.policy.unwrap()),
        WorkflowTarget::Script(script),
    ] {
        let linked = workflows
            .catalog(actor, true, Some(target), &[])
            .await
            .unwrap();
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].id, d.id);
    }
    assert!(
        workflows
            .catalog(
                actor,
                true,
                Some(WorkflowTarget::Deployment(Uuid::now_v7())),
                &[]
            )
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        workflows
            .catalog(other, true, None, std::slice::from_ref(&name))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        workflows
            .catalog(actor, true, None, &[name, "missing".into()])
            .await
            .unwrap()
            .is_empty()
    );
    let plan = Plan {
        steps: vec![],
        trigger: None,
        definition: d.clone(),
        revisions: [(0, 0), (1, 0)].into(),
    };
    let id = Uuid::now_v7();
    let run = workflows
        .insert_plan(id, actor, t, stack.row_version, 0, Some(plan.clone()))
        .await
        .unwrap();
    assert_eq!(
        workflows
            .insert_plan(id, actor, t, stack.row_version, 0, Some(plan.clone()))
            .await
            .unwrap()
            .id,
        id
    );
    let mut create_retry = d.clone();
    create_retry.version = 0;
    assert_eq!(workflows.put(actor, create_retry.clone()).await.unwrap(), d);
    let mut invalid_tag = d.clone();
    invalid_tag.tag_ids = vec![Uuid::now_v7()];
    assert!(workflows.put(actor, invalid_tag).await.is_err());
    assert_eq!(
        workflows.definition(actor, true, d.id).await.unwrap(),
        Some(d.clone())
    );
    let mut edit = d.clone();
    edit.name = "Edited".into();
    edit.targets.stack = None;
    edit.targets.policy = None;
    edit.nodes.pop();
    let updated = workflows.put(actor, edit).await.unwrap();
    assert_eq!(updated.version, 2);
    // Removing the Stack must not let the same definition dispatch its
    // Script and Deployment again while the old snapshot is still active.
    let revised = Plan {
        steps: vec![],
        trigger: None,
        definition: updated.clone(),
        revisions: plan.revisions,
    };
    assert!(matches!(
        workflows
            .insert_plan(Uuid::now_v7(), actor, updated.targets, 0, 0, Some(revised))
            .await,
        Err(WorkflowError::Conflict)
    ));
    assert!(matches!(
        workflows.put(actor, d.clone()).await,
        Err(WorkflowError::Changed)
    ));
    assert!(workflows.remove(actor, d.id, 1).await.is_err());
    workflows.remove(actor, d.id, 2).await.unwrap();
    assert_eq!(usage(actor).await, 0);
    let events=sqlx::query_scalar::<_,String>("SELECT eventtype FROM activityevents WHERE resourceid=$1 AND resourcetype='Workflow' ORDER BY eventtype")
        .bind(d.id).fetch_all(&pool).await.unwrap();
    assert_eq!(
        events,
        ["WorkflowCreated", "WorkflowDeleted", "WorkflowUpdated"]
    );
    assert!(
        !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM resourcetags WHERE resourceid=$1)"
        )
        .bind(d.id)
        .fetch_one(&pool)
        .await
        .unwrap()
    );
    assert!(
        workflows
            .definition(actor, true, d.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(workflows.put(actor, create_retry).await.is_err());
    assert!(workflows.put(actor, updated).await.is_err());
    assert!(workflows.put(actor, d.clone()).await.is_err());
    let args = serde_json::json!({});
    assert!(
        scripts
            .enqueue_workflow(actor, script, 0, (id, 1), &args)
            .await
            .is_err()
    );
    assert!(
        scripts
            .enqueue_workflow(actor, script, 1, (id, 0), &args)
            .await
            .is_err()
    );
    // A grant can disappear between worker authorization and native admission.
    assert!(
        scripts
            .enqueue_workflow(actor, script, 0, (id, 0), &args)
            .await
            .is_err()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
      VALUES(gen_random_uuid(),$1,4,$2,13,0),(gen_random_uuid(),$1,1,$3,1,0),
      (gen_random_uuid(),$1,1,$4,2,0),(gen_random_uuid(),$1,4,$5,16,0)")
      .bind(actor.value()).bind(script).bind(deployment).bind(t.stack).bind(t.policy).execute(&pool).await.unwrap();
    assert_eq!(
        workflows
            .list(actor, false, Some(id), None)
            .await
            .unwrap()
            .len(),
        1
    );
    // Supplying the new Script version must not bypass the pinned revision.
    sqlx::query("UPDATE scripts SET rowversion=1 WHERE id=$1")
        .bind(script)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        scripts
            .enqueue_workflow(actor, script, 1, (id, 0), &args)
            .await
            .is_err()
    );
    sqlx::query("UPDATE scripts SET rowversion=0,controlstate='Running' WHERE id=$1")
        .bind(script)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        scripts
            .enqueue_workflow(actor, script, 0, (id, 0), &args)
            .await
            .is_err()
    );
    assert!(
        !workflows
            .find(actor, id)
            .await
            .unwrap()
            .unwrap()
            .awaiting_child()
    );
    let defaults = serde_json::json!({"config": {"version": 42}});
    sqlx::query("UPDATE scripts SET controlstate='Idle', defaultargsjson=$2 WHERE id=$1")
        .bind(script)
        .bind(&defaults)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        scripts
            .enqueue_workflow(actor, script, 0, (id, 0), &defaults)
            .await,
        Err(citadel_scripts::ScriptError::Validation(_))
    ));
    let child = scripts
        .enqueue_workflow(actor, script, 0, (id, 0), &args)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&child.args_json).unwrap(),
        defaults
    );
    assert!(!workflows.save(&run).await.unwrap());
    let mut reloaded = workflows
        .list(actor, true, Some(id), None)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(reloaded.awaiting_child());
    assert_eq!(reloaded.children[&0], child.id.to_string());
    // Tags describe the catalog entry and must never become part of a run plan.
    let expected = Definition {
        tag_ids: vec![],
        ..d
    };
    assert_eq!(run.plan.as_ref().unwrap().definition, expected);
    assert_eq!(reloaded.plan.as_ref().unwrap().definition, expected);
    assert_eq!(child.trigger, "Workflow");
    assert_eq!(
        workflows
            .script_result(actor, script, child.id)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        workflows
            .script_result(other, script, child.id)
            .await
            .unwrap(),
        Some(citadel_workflows::Completion::without_output(
            Outcome::Unconfirmed
        ))
    );
    // A status without a committed finish time is not a usable Script result.
    sqlx::query("UPDATE scriptruns SET status='Succeeded',exitcode=0 WHERE id=$1")
        .bind(child.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        workflows
            .script_result(actor, script, child.id)
            .await
            .unwrap(),
        Some(citadel_workflows::Completion::without_output(
            Outcome::Unconfirmed
        ))
    );
    sqlx::query(
        "UPDATE scriptruns SET status='Failed',finishedat=now(),outcomeuncertain=true WHERE id=$1",
    )
    .bind(child.id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        workflows
            .script_result(actor, script, child.id)
            .await
            .unwrap(),
        Some(citadel_workflows::Completion::without_output(
            Outcome::Unconfirmed
        ))
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM scriptruns WHERE scriptid=$1")
            .bind(script)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );

    let claim = async |index| {
        deployments
            .claim_workflow_apply(
                actor,
                true,
                deployment,
                citadel_primitives::auto_update::ApplyVersion {
                    row_version: 0,
                    observation: None,
                },
                (id, index),
            )
            .await
    };
    assert!(claim(1).await.is_err());
    reloaded.outcome = citadel_workflows::Outcome::Succeeded;
    reloaded.advance_node(citadel_workflows::Step::Script);
    assert!(workflows.save(&reloaded).await.unwrap());
    // Even a stale administrator hint cannot override current Apply access.
    assert!(claim(1).await.is_err());
    sqlx::query(
        "UPDATE resourceaccesses SET specificpermissions=$1 WHERE actorid=$2 AND resourceid=$3",
    )
    .bind(citadel_primitives::SpecificPermission::Apply as i32)
    .bind(actor.value())
    .bind(deployment)
    .execute(&pool)
    .await
    .unwrap();
    let receipt = claim(1).await.unwrap();
    let operation = format!("deployment-{deployment}-{}", receipt.row_version);
    let mut resumed = workflows.find(actor, id).await.unwrap().unwrap();
    assert_eq!(resumed.children[&1], operation);
    assert_eq!(
        workflows
            .deployment_result(actor, deployment, &operation)
            .await
            .unwrap(),
        None
    );
    // Recovery may record uncertainty without a finish timestamp. Only the
    // original Running receipt can still be polled.
    for status in ["Unconfirmed", "Succeeded"] {
        sqlx::query("UPDATE operationreceipts SET status=$2 WHERE id=$1")
            .bind(&operation)
            .bind(status)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            workflows
                .deployment_result(actor, deployment, &operation)
                .await
                .unwrap(),
            Some(citadel_workflows::Completion::without_output(
                Outcome::Unconfirmed
            ))
        );
    }
    sqlx::query("UPDATE operationreceipts SET status='Running' WHERE id=$1")
        .bind(&operation)
        .execute(&pool)
        .await
        .unwrap();
    deployments
        .complete_apply(
            actor,
            &receipt,
            &citadel_deployments::RuntimeDeploymentResult {
                docker_container_id: Uuid::now_v7().simple().to_string().repeat(2),
                docker_image_id: format!(
                    "sha256:{}",
                    Uuid::now_v7().simple().to_string().repeat(2)
                ),
                state: citadel_deployments::RuntimeContainerState::Running,
                start_error: None,
            },
            None,
            &[],
        )
        .await
        .unwrap();
    assert!(!workflows.save(&resumed).await.unwrap());
    resumed = workflows.find(actor, id).await.unwrap().unwrap();
    let result = workflows
        .deployment_result(actor, deployment, &operation)
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(result.output,Some(citadel_workflows::StepOutput::Deployment{deployment_id,activity_id:Some(_)}) if deployment_id==deployment)
    );
    resumed.outcome = result.outcome;
    resumed.advance_node(citadel_workflows::Step::Deployment);
    assert_eq!(resumed.step, citadel_workflows::Step::Delay);
    resumed.resume_at = Some(chrono::Utc::now() + chrono::Duration::minutes(1));
    assert!(workflows.save(&resumed).await.unwrap());
    assert!(
        workflows
            .find(actor, id)
            .await
            .unwrap()
            .unwrap()
            .resume_at
            .is_some()
    );
    let mut stopped = workflows.cancel(actor, id).await.unwrap();
    assert!(!stopped.awaiting_child());
    assert!(stopped.cancel_requested);
    stopped.stop_remaining();
    assert!(workflows.save(&stopped).await.unwrap());
    assert!(!workflows.save(&stopped).await.unwrap());
    // Deleting or renaming the workflow does not change the pinned run identity.
    let events = sqlx::query_as::<_, (String, String, serde_json::Value)>(
        "SELECT resourcename,eventtype,info::jsonb FROM activityevents WHERE resourcetype='Workflow' AND resourceid=$1 AND createdbyactorid=$2 AND eventtype LIKE 'WorkflowRun%'"
    ).bind(d.id).bind(actor.value()).fetch_all(&pool).await.unwrap();
    assert_eq!(
        events,
        vec![(
            expected.name,
            "WorkflowRunCancelled".into(),
            json!({"$type":"WorkflowRunCancelled","RunId":id,"Revision":1})
        )]
    );
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_without_stack_reserves_the_definition_and_checks_script_access() {
    let (pool, _, actor, _) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let script = insert_script(&pool, actor).await;
    use citadel_adapters::persistence::postgres::{
        alerts::PostgresAlertRepository, identity::authentication::store::StaticEntitlementService,
    };
    use citadel_alerts::{AlertRepository, AlertType};
    let alerts = PostgresAlertRepository::new(pool.clone())
        .with_entitlements(std::sync::Arc::new(StaticEntitlementService::new(false)));
    let rule = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM alertrules WHERE type='WorkflowCancelled' AND createdbyactorid=$1",
    )
    .bind(actor.value())
    .fetch_one(&pool)
    .await
    .unwrap();
    alerts
        .validate(rule, AlertType::WorkflowCancelled, None)
        .await
        .unwrap();
    let t = Targets {
        policy: None,
        stack: None,
        rules: OutcomeRules {
            cancellation: Some(rule),
            ..Default::default()
        },
    };
    let d = workflows
        .put(
            actor,
            Definition {
                nodes: vec![Node::Script { script_id: script }],
                positions: vec![[100, 0], [0, 0]],
                ..definition_fixture("Check", t)
            },
        )
        .await
        .unwrap();
    let plan = Plan {
        steps: vec![],
        trigger: None,
        definition: d.clone(),
        revisions: [(0, 0)].into(),
    };
    assert!(
        workflows
            .insert(Uuid::now_v7(), actor, t, 0, 0)
            .await
            .is_err()
    );
    let start = async |id| {
        workflows
            .insert_plan(id, actor, t, 0, 0, Some(plan.clone()))
            .await
    };
    let id = Uuid::now_v7();
    let run = start(id).await.unwrap();
    assert_eq!(start(id).await.unwrap().id, id);
    assert!(matches!(
        start(Uuid::now_v7()).await,
        Err(WorkflowError::Conflict)
    ));
    assert!(
        workflows
            .list(actor, false, Some(id), None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        workflows
            .definition(actor, false, d.id)
            .await
            .unwrap()
            .is_none()
    );
    grant_script(&pool, actor, script).await;
    assert_eq!(
        workflows.definition(actor, false, d.id).await.unwrap(),
        Some(d)
    );
    let read = workflows
        .list(actor, false, Some(id), None)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(read.targets, t);
    assert_eq!(read.current_node(), run.current_node());
    assert!(
        workflows
            .list(actor, false, Some(id), Some(Uuid::now_v7()))
            .await
            .unwrap()
            .is_empty()
    );
    let mut cancelled = workflows.cancel(actor, id).await.unwrap();
    cancelled.stop_remaining();
    assert!(workflows.save(&cancelled).await.unwrap());
    let finished = workflows.find(actor, id).await.unwrap().unwrap();
    alerts.evaluate(&finished, true).await.unwrap();
    let notified = workflows.find(actor, id).await.unwrap().unwrap();
    let event = alerts
        .get_event(notified.alert_event_id.unwrap())
        .await
        .unwrap();
    assert_eq!(event.resource_type, "Script");
    assert_eq!(event.resource_id, Some(script));
    assert_eq!(event.info["WorkflowRunId"], id.to_string());
    start(Uuid::now_v7()).await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_repeated_script_only_accepts_its_own_version_changes() {
    use citadel_adapters::persistence::postgres::scripts::PostgresScriptRepository;
    use citadel_scripts::{ScriptRepository, ScriptRunResult, ScriptRunStatus};

    let (pool, _, actor, _) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let scripts = PostgresScriptRepository::new(pool.clone());
    let script = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO scripts(id,name,createdbyactorid,runasactorid,alertonfailure,code,enabled,scheduleenabled,scheduletimezone,timeoutseconds,executor)
        VALUES($1,$2,$3,$3,false,'',true,false,'UTC',60,'{"kind":"Automatic"}')"#)
        .bind(script).bind(script.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
    sqlx::query("UPDATE scripts SET contract=$2,defaultargsjson=$3 WHERE id=$1")
        .bind(script).bind(serde_json::json!({"inputs":{"dryRun":"boolean","threshold":"number"},"outputs":{"passed":"boolean"}}))
        .bind(serde_json::json!({"dryRun":true})).execute(&pool).await.unwrap();
    grant_script(&pool, actor, script).await;
    let specs = scripts
        .execution_specs(&[script, script, Uuid::now_v7()])
        .await
        .unwrap();
    assert_eq!(specs.len(), 1);
    let spec = &specs[&script];
    assert!(spec.enabled);
    assert_eq!(spec.timeout_seconds, 60);
    assert_eq!(spec.executor, citadel_scripts::ScriptExecutor::Automatic);
    assert_eq!(spec.defaults, ["dryRun".into()].into());
    assert_eq!(
        spec.contract.inputs["threshold"],
        citadel_scripts::ScriptValueType::Number
    );
    assert_eq!(
        spec.contract.outputs["passed"],
        citadel_scripts::ScriptValueType::Boolean
    );
    assert_eq!(
        spec.row_version,
        scripts.get(script).await.unwrap().row_version
    );
    let summary = scripts
        .list(actor, true, &[], None)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.id == script)
        .unwrap();
    assert_eq!(summary.defaults, ["dryRun"]);
    assert_eq!(
        summary.contract.inputs["threshold"],
        citadel_scripts::ScriptValueType::Number
    );
    let targets = Targets {
        stack: None,
        policy: None,
        rules: Default::default(),
    };
    let definition = workflows
        .put(
            actor,
            Definition {
                nodes: vec![Node::Script { script_id: script }; 3],
                ..definition_fixture("Repeat check", targets)
            },
        )
        .await
        .unwrap();
    let id = Uuid::now_v7();
    let plan = Plan {
        steps: vec![],
        trigger: None,
        definition,
        revisions: [(0, 0), (1, 0), (2, 0)].into(),
    };
    workflows
        .insert_plan(id, actor, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    let args = serde_json::json!({"threshold":3});
    assert!(matches!(
        scripts
            .enqueue_workflow(
                actor,
                script,
                0,
                (id, 0),
                &serde_json::json!({"threshold":"bad"})
            )
            .await,
        Err(citadel_scripts::ScriptError::Validation(_))
    ));
    let claim = async || {
        scripts
            .claim_next(chrono::Utc::now() - chrono::Duration::minutes(10), true)
            .await
            .unwrap()
            .claim
            .unwrap()
    };
    for index in 0..2 {
        let version = scripts.get(script).await.unwrap().row_version;
        let child = scripts
            .enqueue_workflow(actor, script, version, (id, index), &args)
            .await
            .unwrap();
        // A worker is observing the just-queued Script when its native
        // start advances the revision pin. Its pending save must lose the
        // CAS, but dispatch of other ready branches must not be delayed.
        sqlx::query("UPDATE workflowruns SET nextcheck=now()+interval '5 seconds' WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let stale = workflows.find(actor, id).await.unwrap().unwrap();
        let mut active = claim().await;
        assert_eq!(active.run.id, child.id);
        assert!(!workflows.save(&stale).await.unwrap());
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT nextcheck<=clock_timestamp() FROM workflowruns WHERE id=$1"
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        );
        if index == 0 {
            scripts.defer(&active).await.unwrap();
            sqlx::query("UPDATE scriptruns SET nexteligibleat=now() WHERE id=$1")
                .bind(child.id)
                .execute(&pool)
                .await
                .unwrap();
            active = claim().await;
            assert_eq!(active.run.id, child.id);
        } else {
            // An edit during execution must not be hidden by the final Idle transition.
            sqlx::query("UPDATE scripts SET code='changed',contract='{}',rowversion=rowversion+1 WHERE id=$1")
                .bind(script)
                .execute(&pool)
                .await
                .unwrap();
        }
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&active.run.args_json).unwrap(),
            serde_json::json!({"dryRun": true, "threshold":3})
        );
        assert_eq!(active.run.contract, summary.contract);
        let result = ScriptRunResult {
            outputs: [("passed".into(), serde_json::json!(true))].into(),
            status: ScriptRunStatus::Succeeded,
            exit_code: Some(0),
            logs: String::new(),
            error: None,
        };
        assert!(scripts.finish(&active, &result).await.unwrap());
        assert!(!scripts.finish(&active, &result).await.unwrap());
        let completion = workflows
            .script_result(actor, script, child.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            completion.output,
            Some(citadel_workflows::StepOutput::Script {
                script_run_id: child.id,
                exit_code: Some(0),
                outputs: result.outputs,
            })
        );
        let mut run = workflows.find(actor, id).await.unwrap().unwrap();
        assert_eq!(run.children[&index], child.id.to_string());
        assert_eq!(run.plan.as_ref().unwrap().revisions[&index], version);
        run.outcome = Outcome::Succeeded;
        run.advance_node(Step::Script);
        assert!(workflows.save(&run).await.unwrap());
    }
    let run = workflows.find(actor, id).await.unwrap().unwrap();
    assert_ne!(run.children[&0], run.children[&1]);
    let pin = run.plan.unwrap().revisions[&2];
    let actual = scripts.get(script).await.unwrap().row_version;
    assert_ne!(pin, actual);
    for version in [pin, actual] {
        assert!(
            scripts
                .enqueue_workflow(actor, script, version, (id, 2), &args)
                .await
                .is_err()
        );
    }
    assert_eq!(scripts.list_runs(script, 10).await.unwrap().len(), 2);
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_trigger_admission_is_private_durable_and_fenced_by_definition_revision() {
    use citadel_adapters::persistence::postgres::instance::PostgresSchedules;
    use citadel_instance::{SchedulePurpose, ScheduleReader};
    use citadel_workflows::TriggerRefusal;
    let (pool, _, actor, _) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let source = insert_script(&pool, actor).await;
    let target = insert_script(&pool, actor).await;
    grant_script(&pool, actor, target).await;
    let targets = Targets {
        stack: None,
        policy: None,
        rules: Default::default(),
    };
    let mut definition = workflows
        .put(
            actor,
            Definition {
                enabled: Some(true),
                nodes: vec![Node::Script { script_id: target }],
                event: Some(ScriptEvent {
                    script_id: source,
                    outcome: EventOutcome::Failed,
                }),
                ..definition_fixture("Watch script", targets)
            },
        )
        .await
        .unwrap();
    let id = definition.id;
    assert!(
        workflows
            .definition(actor, false, id)
            .await
            .unwrap()
            .is_none()
    );
    grant_script(&pool, actor, source).await;
    assert_eq!(
        workflows.definition(actor, false, id).await.unwrap(),
        Some(definition.clone())
    );

    let finish = async |trigger: &str, status: &str, uncertain: bool| {
        let run = Uuid::now_v7();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("INSERT INTO scriptruns(id,scriptid,scriptname,codehash,codesnapshot,runasactorid,status,timeoutseconds,trigger)
            VALUES($1,$2,'test','','',$3,'Running',60,$4)")
            .bind(run).bind(source).bind(actor.value()).bind(trigger).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "UPDATE scriptruns SET status=$2,outcomeuncertain=$3,finishedat=now() WHERE id=$1",
        )
        .bind(run)
        .bind(status)
        .bind(uncertain)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    };
    finish("Manual", "Failed", true).await;
    finish("Workflow", "Failed", false).await;
    finish("Manual", "Succeeded", false).await;
    assert!(workflows.claim_trigger().await.unwrap().is_none());
    finish("Schedule", "Failed", false).await;
    let pending = workflows.claim_trigger().await.unwrap().unwrap();
    assert_eq!(pending.definition, definition);
    assert!(!pending.scheduled);
    // Simulate an existing pending occurrence whose source was marked
    // unconfirmed by migration after an interrupted execution.
    sqlx::query("UPDATE scriptruns SET outcomeuncertain=true WHERE id=(SELECT sourcerunid FROM workflowpending WHERE requestid=$1)")
        .bind(pending.request).execute(&pool).await.unwrap();
    let interrupted = Plan {
        definition: definition.clone(),
        trigger: Some("Event".into()),
        steps: vec![],
        revisions: [(0, 0)].into(),
    };
    assert!(matches!(
        workflows
            .insert_plan(pending.request, actor, targets, 0, 0, Some(interrupted))
            .await,
        Err(citadel_workflows::WorkflowError::Changed)
    ));
    finish("Webhook", "Failed", false).await;
    let pending_key = async || {
        sqlx::query_scalar::<_, Uuid>("SELECT requestid FROM workflowpending WHERE definitionid=$1")
            .bind(id)
            .fetch_optional(&pool)
            .await
            .unwrap()
    };
    assert_eq!(pending_key().await, Some(pending.request));
    definition.name = "Renamed".into();
    definition = workflows.put(actor, definition).await.unwrap();
    let summary = async || {
        workflows
            .catalog(actor, false, None, &[])
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
    };
    assert!(
        !workflows
            .reject_trigger(pending.request, pending.revision, TriggerRefusal::Changed)
            .await
            .unwrap()
    );
    assert!(summary().await.unwrap().last_trigger_rejection.is_none());
    assert_eq!(pending_key().await, Some(pending.request));
    // A failed attempt defers the same key across a restart. Another
    // workflow can progress even if the first request keeps failing.
    let restarted = PostgresWorkflows(pool.clone());
    let mut second = definition.clone();
    second.id = Uuid::now_v7();
    second.version = 0;
    let second = workflows.put(actor, second).await.unwrap();
    finish("Manual", "Failed", false).await;
    let next = restarted.claim_trigger().await.unwrap().unwrap();
    assert_eq!(next.definition.id, second.id);
    workflows
        .remove(actor, second.id, second.version)
        .await
        .unwrap();
    assert!(restarted.next_trigger().await.unwrap().is_some());
    sqlx::query("UPDATE workflowpending SET queuedat=now() WHERE requestid=$1")
        .bind(pending.request)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        restarted.claim_trigger().await.unwrap().unwrap().request,
        pending.request
    );
    // A definitive refusal consumes only this request. A replay cannot
    // change the reason, create a run or change the workflow revision.
    assert!(
        workflows
            .reject_trigger(pending.request, definition.version, TriggerRefusal::Changed)
            .await
            .unwrap()
    );
    assert!(
        !workflows
            .reject_trigger(pending.request, definition.version, TriggerRefusal::Busy)
            .await
            .unwrap()
    );
    assert!(pending_key().await.is_none());
    let rejected = summary().await.unwrap();
    assert_eq!(rejected.version, definition.version);
    assert!(rejected.last_run.is_none());
    let rejection = rejected.last_trigger_rejection.unwrap();
    assert_eq!(rejection.reason, TriggerRefusal::Changed);
    definition.description = Some("Metadata only".into());
    definition = workflows.put(actor, definition).await.unwrap();
    assert_eq!(
        summary()
            .await
            .unwrap()
            .last_trigger_rejection
            .unwrap()
            .rejected_at,
        rejection.rejected_at
    );
    sqlx::query("DELETE FROM resourceaccesses WHERE actorid=$1 AND resourceid=$2")
        .bind(actor.value())
        .bind(source)
        .execute(&pool)
        .await
        .unwrap();
    assert!(summary().await.is_none());
    grant_script(&pool, actor, source).await;

    // A manual run cannot clear a diagnostic about automation.
    let mut plan = Plan {
        definition: definition.clone(),
        trigger: None,
        steps: vec![],
        revisions: [(0, 0)].into(),
    };
    let mut manual = workflows
        .insert_plan(Uuid::now_v7(), actor, targets, 0, 0, Some(plan.clone()))
        .await
        .unwrap();
    manual.stop_remaining();
    assert!(workflows.save(&manual).await.unwrap());
    assert!(summary().await.unwrap().last_trigger_rejection.is_some());
    finish("Manual", "Failed", false).await;
    let valid = workflows.claim_trigger().await.unwrap().unwrap();
    assert!(valid.has_rejection);
    plan.trigger = Some("Event".into());
    let mut accepted = workflows
        .insert_plan(valid.request, actor, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    assert!(summary().await.unwrap().last_trigger_rejection.is_none());
    accepted.stop_remaining();
    assert!(workflows.save(&accepted).await.unwrap());
    finish("Manual", "Failed", false).await;
    let refused = workflows.claim_trigger().await.unwrap().unwrap();
    assert!(
        workflows
            .reject_trigger(refused.request, refused.revision, TriggerRefusal::Access)
            .await
            .unwrap()
    );
    assert!(summary().await.unwrap().last_trigger_rejection.is_some());
    definition.enabled = Some(false);
    definition = workflows.put(actor, definition).await.unwrap();
    assert!(summary().await.unwrap().last_trigger_rejection.is_none());
    finish("Manual", "Failed", false).await;
    assert!(pending_key().await.is_none());

    definition.enabled = Some(true);
    definition.event = None;
    definition.schedule = Some(Schedule {
        cron: "* * * * *".into(),
        time_zone: "UTC".into(),
    });
    definition = workflows.put(actor, definition).await.unwrap();
    let schedules = PostgresSchedules::new(pool.clone(), Default::default());
    let purpose = SchedulePurpose::Workflow;
    let clock = schedules.one(purpose, id).await.unwrap().unwrap();
    assert!(clock.enabled);
    assert_eq!(clock.cron.as_deref(), Some("* * * * *"));
    assert!(
        schedules
            .page(&[purpose], "", 0, 10, &Default::default())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        schedules
            .counts("Watch script", &Default::default())
            .await
            .unwrap()
            .iter()
            .all(|count| count.purpose != purpose)
    );
    assert!(
        schedules
            .upcoming(
                &[],
                10,
                chrono::Utc::now(),
                Default::default(),
                &Default::default()
            )
            .await
            .unwrap()
            .iter()
            .all(|item| item.purpose != purpose)
    );
    assert!(!workflows.schedule(id, clock.anchor.unwrap()).await.unwrap());
    // Simulate a saved definition predating the current UTC minute.
    sqlx::query(
        "UPDATE workflowdefinitions SET lastscheduledrunat=now()-interval '2 minutes' WHERE id=$1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    let minute = async || {
        sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>("SELECT date_trunc('minute',now())")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    definition.description = Some("Scheduled".into());
    definition = workflows.put(actor, definition).await.unwrap();
    let now = minute().await;
    let (a, b) = tokio::join!(workflows.schedule(id, now), restarted.schedule(id, now));
    let accepted = [a.unwrap(), b.unwrap()];
    if !accepted.contains(&true) {
        let next = minute().await;
        assert!(next > now);
        assert!(workflows.schedule(id, next).await.unwrap());
    } else {
        assert_ne!(accepted[0], accepted[1]);
    }
    let request = workflows.claim_trigger().await.unwrap().unwrap();
    assert!(request.scheduled);
    definition.positions = vec![[1, 2], [3, 4]];
    definition = workflows.put(actor, definition).await.unwrap();
    assert_eq!(pending_key().await, Some(request.request));
    let mut plan = Plan {
        definition,
        trigger: Some("Event".into()),
        steps: vec![],
        revisions: [(0, 0)].into(),
    };
    assert!(
        workflows
            .insert_plan(request.request, actor, targets, 0, 0, Some(plan.clone()))
            .await
            .is_err()
    );
    // Failed consumption must roll back, leaving the original key usable.
    plan.trigger = Some("Schedule".into());
    let run = workflows
        .insert_plan(request.request, actor, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    assert_eq!(run.id, request.request);
    assert!(pending_key().await.is_none());
    assert!(!workflows.schedule(id, now).await.unwrap());
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_history_limits_visible_runs_after_authorization_and_keeps_old_active_runs() {
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    sqlx::query("SET plan_cache_mode = force_generic_plan")
        .execute(&pool)
        .await
        .unwrap();
    let store = PostgresWorkflows(pool.clone());
    let owner = ActorId::new(Uuid::now_v7());
    let script = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(owner.value())
        .execute(&pool)
        .await
        .unwrap();
    grant_script(&pool, owner, script).await;

    // All rows in each batch tie on start time. A page of newer inaccessible
    // runs must not hide the older completed or even older active runs.
    let insert = async |count: i32, days: i32, active: bool, target: Uuid| {
        let plan = json!({
            "definition":{
                "id":Uuid::now_v7(), "version":1, "name":"Check",
                "targets":{"stack":null,"policy":null,"rules":{}},
                "nodes":[{"kind":"Script","scriptId":target}]
            },
            "revisions":{"0":0}
        });
        let mut ids = sqlx::query_scalar::<_,Uuid>(
            "INSERT INTO workflowruns(id, actorid, stackversion, policyversion, stage, plan, startedat, status, finishedat)
             SELECT uuidv7(),$1,0,0,'Script',jsonb_set($5::jsonb,'{definition,id}',to_jsonb(uuidv7())),
                    now()-$3::integer*interval '1 day',
                    CASE WHEN $4::boolean THEN 'Running' ELSE 'Succeeded' END,
                    CASE WHEN NOT $4 THEN now() END
             FROM generate_series(1,$2::integer) RETURNING id")
            .bind(owner.value()).bind(count).bind(days).bind(active).bind(plan)
            .fetch_all(&pool).await.unwrap();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        ids
    };
    let restricted = Uuid::now_v7();
    let hidden_active = insert(1, 4, true, restricted).await;
    let active = insert(2, 3, true, script).await;
    let visible = insert(110, 2, false, script).await;
    let hidden = insert(105, 1, false, restricted).await;
    // The conflict check excludes historical and inaccessible runs, and
    // summary reads must not copy bindings or outputs into the table.
    sqlx::query("UPDATE workflowruns SET plan=jsonb_set(plan,'{definition,graph}', $2) || $3::jsonb WHERE id=$1")
        .bind(active[0])
        .bind(json!([{"id":"a","needs":[],"condition":"Success","inputs":{"version":42}}]))
        .bind(json!({"steps":[{"id":"a","status":"Succeeded","withinHealthWindow":false,
          "output":{"kind":"Script","scriptRunId": Uuid::now_v7(),"exitCode":0,"outputs":{"ready":true}}}]}))
        .execute(&pool).await.unwrap();
    let compact = store.summaries(owner, false, None).await.unwrap();
    assert_eq!(compact.iter().map(|r| r.id).collect::<Vec<_>>(), active);
    let plan = compact[0].plan.as_ref().unwrap();
    assert!(plan.definition.graph.is_empty());
    assert!(plan.steps[0].output.is_none());
    assert_eq!(
        plan.steps[0].status,
        citadel_workflows::StepStatus::Succeeded
    );
    let exact = store
        .list(owner, false, Some(active[0]), None)
        .await
        .unwrap();
    let plan = exact[0].plan.as_ref().unwrap();
    assert!(plan.steps[0].output.is_some());
    assert_eq!(plan.definition.graph[0].inputs["version"], 42);
    let recent = async |admin| {
        store
            .list(owner, admin, None, None)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(recent(false).await, [&active[..], &visible[..98]].concat());
    assert_eq!(
        recent(true).await,
        [&active[..], &hidden_active[..], &hidden[..97]].concat()
    );
    let outside_page = visible[109];
    // A previous revision can have a different target. Pick the latest
    // authorized run even beyond the global window and exclude hidden rows.
    sqlx::query("INSERT INTO workflowdefinitions(id,actorid,rowversion,definition)
        SELECT (plan->'definition'->>'id')::uuid,actorid,1,plan->'definition' FROM workflowruns WHERE id=$1")
        .bind(outside_page).execute(&pool).await.unwrap();
    sqlx::query("UPDATE workflowruns SET plan=jsonb_set(plan,'{definition,id}',(SELECT plan->'definition'->'id' FROM workflowruns WHERE id=$1)) WHERE id=$2")
        .bind(outside_page).bind(hidden[0]).execute(&pool).await.unwrap();
    for (admin, expected) in [(false, outside_page), (true, hidden[0])] {
        let catalog = store.catalog(owner, admin, None, &[]).await.unwrap();
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].last_run.as_ref().unwrap().id, expected);
    }
    for (run_id, allowed) in [(outside_page, true), (hidden[1], false)] {
        let definition = sqlx::query_scalar::<_, Uuid>(
            "SELECT (plan->'definition'->>'id')::uuid FROM workflowruns WHERE id=$1",
        )
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let summaries = store
            .summaries(owner, false, Some(definition))
            .await
            .unwrap();
        assert_eq!(
            summaries.into_iter().map(|r| r.id).collect::<Vec<_>>(),
            allowed.then_some(run_id).into_iter().collect::<Vec<_>>()
        );
        let runs = store
            .definition_runs(owner, false, definition)
            .await
            .unwrap();
        assert_eq!(
            runs.into_iter().map(|r| r.id).collect::<Vec<_>>(),
            allowed.then_some(run_id).into_iter().collect::<Vec<_>>()
        );
    }
    assert_eq!(
        store
            .list(owner, false, Some(outside_page), None)
            .await
            .unwrap()[0]
            .id,
        outside_page
    );
    assert!(
        store
            .list(owner, false, Some(hidden[0]), None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .list(
                ActorId::new(SYSTEM_ACTOR_ID),
                true,
                Some(outside_page),
                None
            )
            .await
            .unwrap()
            .is_empty()
    );
    // A type-wide read grant can make the newer revision visible, but
    // granting access to a different resource type must have no effect.
    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO roles(id,name,roletype) VALUES($1,$1::text,'Custom')")
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(owner.value())
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    for (kind, expected) in [
        (ResourceType::Deployment, outside_page),
        (ResourceType::Script, hidden[0]),
    ] {
        sqlx::query(
            "INSERT INTO permissions(id,permissionlevel,resourcetype,roleid,specificpermissions)
            VALUES(uuidv7(),1,$1,$2,0)",
        )
        .bind(kind as i32)
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
        let catalog = store.catalog(owner, false, None, &[]).await.unwrap();
        assert_eq!(catalog[0].last_run.as_ref().unwrap().id, expected);
    }
    assert_eq!(recent(false).await, recent(true).await);
    sqlx::query("UPDATE actors SET isenabled=false WHERE id=$1")
        .bind(owner.value())
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .catalog(owner, false, None, &[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(recent(true).await.is_empty());
    assert!(
        store
            .list(owner, true, Some(outside_page), None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_dispatch_excludes_busy_runs_and_preserves_a_short_delay() {
    let (pool, _, actor, _) = concurrency_fixture().await;
    let store = PostgresWorkflows(pool.clone());
    let mut busy = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM workflowruns WHERE finishedat IS NULL OR alertstatus='Pending'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let first = Uuid::now_v7();
    let second = Uuid::now_v7();
    for id in [first, second] {
        let plan = json!({
            "definition":{"id":id,"version":1,"name":"Queue",
                "targets":{"rules":{}},
                "nodes":[{"kind":"Script","scriptId":Uuid::now_v7()},{"kind":"Delay","seconds":3}]},
            "steps":[{"id":"one","status":"Running","withinHealthWindow":false},
                {"id":"two","status":"Running","withinHealthWindow":false}],
            "revisions":{"0":1}
        });
        sqlx::query("INSERT INTO workflowruns(id, actorid, stackversion,policyversion,stage,plan,nextcheck)
            VALUES($1,$2,0,0,'Script',jsonb_set($3,'{steps,1,resumeAt}',to_jsonb(clock_timestamp()+interval '3 seconds')),now()-interval '1 minute')")
            .bind(id).bind(actor.value()).bind(plan).execute(&pool).await.unwrap();
    }
    let pending = Uuid::now_v7();
    let failed = json!({
        "definition": {"id":pending,"version":1,"name":"Alert queue",
            "targets":{"rules":{"failure":Uuid::now_v7()}},
            "nodes":[{"kind":"Script","scriptId":Uuid::now_v7()}]},
        "steps":[{"id":"one","status":"Failed","withinHealthWindow":false}],
        "revisions":{"0":1}
    });
    let deadline = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>(
        "INSERT INTO workflowruns(id,actorid,stackversion,policyversion,stage,status,plan,finishedat,alertstatus,nextcheck)
        VALUES($1,$2,0,0,'Script','Failed',$3,now(),'Pending',now()-interval '2 minutes') RETURNING nextcheck"
    )
    .bind(pending)
    .bind(actor.value())
    .bind(failed)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(store.next_check(&busy).await.unwrap(), Some(deadline));
    // A locked alert cannot stall unrelated active work. Once available,
    // the older alert must still win over the other ready run.
    let mut held = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM workflowruns WHERE id=$1 FOR UPDATE")
        .bind(pending)
        .execute(&mut *held)
        .await
        .unwrap();
    let a = tokio::time::timeout(std::time::Duration::from_secs(2), store.due(&busy))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(a.id, first);
    held.rollback().await.unwrap();
    assert_eq!(store.due(&busy).await.unwrap().unwrap().id, pending);
    busy.push(pending);
    busy.push(a.id);
    // Cancellation resets the deadline even if a controller is still reconciling.
    store.cancel(actor, a.id).await.unwrap();
    assert!(!store.save(&a).await.unwrap());
    let b = store.due(&busy).await.unwrap().unwrap();
    assert_eq!(b.id, second);
    assert_eq!(
        store.next_check(&busy).await.unwrap(),
        b.plan.as_ref().unwrap().steps[1].resume_at
    );
    busy.push(b.id);
    assert!(store.due(&busy).await.unwrap().is_none());
    assert!(store.next_check(&busy).await.unwrap().is_none());
    busy.retain(|id| *id != first);
    let cancelled = store.due(&busy).await.unwrap().unwrap();
    assert_eq!(cancelled.id, first);
    assert!(cancelled.cancel_requested);
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_activity_retains_authorized_revisions_without_exposing_other_targets() {
    use citadel_activities::{
        ActivityAccess, ActivityQueryStore, ActivityResourceType, ValidatedActivityFilter,
    };
    use citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore;
    let (pool, _, actor, _) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let history = PostgresActivityStore::new(pool.clone());
    let first = insert_script(&pool, actor).await;
    let second = insert_script(&pool, actor).await;
    grant_script(&pool, actor, first).await;
    grant_script(&pool, actor, second).await;
    sqlx::query(
        "UPDATE scripts SET name='Original '||id::text,code='private script body' WHERE id=$1",
    )
    .bind(first)
    .execute(&pool)
    .await
    .unwrap();
    let mut def = definition_fixture(
        "Before",
        Targets {
            stack: None,
            policy: None,
            rules: OutcomeRules::default(),
        },
    );
    def.nodes = vec![Node::Script { script_id: first }];
    def.description = Some("password=private-value".into());
    let tag = Uuid::now_v7();
    sqlx::query("INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,$2,'#113355',$3)")
        .bind(tag).bind(tag.to_string()).bind(actor.value()).execute(&pool).await.unwrap();
    def.tag_ids = vec![tag];
    let mut edit = workflows.put(actor, def).await.unwrap();
    edit.name = "After".into();
    edit.description = Some("Release notes\n".into());
    edit.tag_ids.clear();
    edit.positions = vec![[1, 2], [3, 4]];
    edit.nodes = vec![Node::Script { script_id: second }];
    let saved = workflows.put(actor, edit.clone()).await.unwrap();
    assert_eq!(workflows.put(actor, edit).await.unwrap(), saved);
    workflows
        .remove(actor, saved.id, saved.version)
        .await
        .unwrap();
    sqlx::query("UPDATE scripts SET name='Renamed '||id::text WHERE id=$1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();

    let access = ActivityAccess {
        actor_id: actor,
        administrator: false,
    };
    let page = history
        .list_authorized(
            &access,
            ValidatedActivityFilter {
                resource_id: Some(saved.id),
                resource_type: Some(ActivityResourceType::Workflow),
                event_type: None,
                status: None,
                page: 1,
                page_size: 10,
            },
        )
        .await
        .unwrap();
    assert_eq!(page.total_count, 3);
    assert!(
        page.items
            .iter()
            .all(|item| !item.info_json.contains("Snapshot"))
    );
    let detail = async |id| {
        let row = history.get_authorized(&access, id).await.unwrap().unwrap();
        assert!(!row.info_json.contains("private-value"));
        assert!(!row.info_json.contains("private script body"));
        serde_json::from_str::<serde_json::Value>(&row.info_json).unwrap()
    };
    let created = detail(page.items[2].id).await;
    assert_eq!(created["Snapshot"]["definition"]["name"], "Before");
    let deleted = detail(page.items[0].id).await;
    assert_eq!(deleted["Snapshot"]["definition"]["name"], "After");
    let id = page.items[1].id;
    let changed = detail(id).await;
    assert_eq!(changed["Revision"], 2);
    let snap = &changed["Snapshot"];
    assert_eq!(snap["definition"]["description"], "Release notes\n");
    assert_eq!(snap["previous"]["tagIds"], serde_json::json!([tag]));
    assert_eq!(snap["definition"]["tagIds"], serde_json::json!([]));
    assert_eq!(snap["previous"]["nodes"][0]["scriptId"], first.to_string());
    assert_eq!(
        snap["definition"]["nodes"][0]["scriptId"],
        second.to_string()
    );
    assert_eq!(snap["layoutChanged"], true);
    assert!(snap["definition"].get("positions").is_none());
    assert!(
        snap["references"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == format!("Original {first}"))
    );
    sqlx::query("DELETE FROM resourceaccesses WHERE actorid=$1 AND resourceid=$2")
        .bind(actor.value())
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    let restricted = detail(id).await;
    assert_eq!(restricted["Revision"], 2);
    assert!(restricted.get("Snapshot").is_none());
    assert!(
        history
            .get_authorized(
                &ActivityAccess {
                    actor_id: ActorId::new(Uuid::now_v7()),
                    administrator: true
                },
                id
            )
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_references_follow_edits_but_history_keeps_its_own_grants() {
    let (pool, _, _, stack) = concurrency_fixture().await;
    let owner = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(owner.value())
        .execute(&pool)
        .await
        .unwrap();
    let workflows = PostgresWorkflows(pool.clone());
    let source = insert_script(&pool, owner).await;
    let script = insert_script(&pool, owner).await;
    let targets = Targets {
        stack: None,
        policy: None,
        rules: Default::default(),
    };
    let action = Node::StackAction {
        stack_id: stack.id,
        action: citadel_stacks::StackAction::Restart,
    };
    let definition = workflows
        .put(
            owner,
            Definition {
                event: Some(ScriptEvent {
                    script_id: source,
                    outcome: EventOutcome::Failed,
                }),
                nodes: vec![action, Node::Script { script_id: script }, action],
                ..definition_fixture("Restart", targets)
            },
        )
        .await
        .unwrap();
    let id = Uuid::now_v7();
    let plan = Plan {
        definition: definition.clone(),
        steps: vec![],
        trigger: None,
        revisions: [(0, stack.row_version), (1, 0), (2, stack.row_version)].into(),
    };
    let mut run = workflows
        .insert_plan(id, owner, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    let catalog = async |filter| workflows.catalog(owner, false, filter, &[]).await.unwrap();
    let history = async || {
        workflows
            .definition_runs(owner, false, definition.id)
            .await
            .unwrap()
    };
    grant_script(&pool, owner, script).await;
    assert!(history().await.is_empty());
    assert!(catalog(None).await.is_empty());
    grant_script(&pool, owner, source).await;
    assert!(history().await.is_empty());
    assert!(catalog(None).await.is_empty());
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(uuidv7(),$1,1,$2,$3,0)")
        .bind(owner.value()).bind(stack.id).bind(ResourceType::Stack as i32).execute(&pool).await.unwrap();
    assert_eq!(history().await[0].id, id);
    for filter in [
        WorkflowTarget::Stack(stack.id),
        WorkflowTarget::Script(source),
        WorkflowTarget::Script(script),
    ] {
        let linked = catalog(Some(filter)).await;
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].last_run.as_ref().unwrap().id, id);
    }
    assert!(
        catalog(Some(WorkflowTarget::Deployment(stack.id)))
            .await
            .is_empty()
    );
    assert_eq!(
        workflows
            .list(owner, false, Some(id), Some(stack.id))
            .await
            .unwrap()[0]
            .id,
        id
    );

    let mut edit = definition.clone();
    edit.event = None;
    edit.nodes = vec![Node::Script { script_id: script }];
    let updated = workflows.put(owner, edit).await.unwrap();
    assert!(
        catalog(Some(WorkflowTarget::Stack(stack.id)))
            .await
            .is_empty()
    );
    assert!(
        catalog(Some(WorkflowTarget::Script(source)))
            .await
            .is_empty()
    );
    assert_eq!(catalog(None).await[0].last_run.as_ref().unwrap().id, id);
    sqlx::query("DELETE FROM resourceaccesses WHERE actorid=$1 AND resourceid=$2")
        .bind(owner.value())
        .bind(source)
        .execute(&pool)
        .await
        .unwrap();
    assert!(catalog(None).await[0].last_run.is_none());
    assert!(history().await.is_empty());
    grant_script(&pool, owner, source).await;
    workflows
        .remove(owner, updated.id, updated.version)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM workflowdefinitionreferences WHERE definitionid=$1"
        )
        .bind(updated.id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    run.outcome = Outcome::Succeeded;
    assert!(workflows.save(&run).await.unwrap());
    assert_eq!(history().await[0].outcome, Outcome::Succeeded);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workflowrunreferences WHERE runid=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        3
    );
    sqlx::query("DELETE FROM workflowruns WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workflowrunreferences WHERE runid=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_stack_actions_and_protected_backups_reserve_the_same_stack_until_settlement() {
    let (pool, _, owner, stack) = concurrency_fixture().await;
    let (_, _, _, second_stack) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let (protected, _) = stack_targets(&pool, owner, stack.id).await;
    let targets = Targets {
        stack: None,
        policy: None,
        rules: Default::default(),
    };
    let definition = workflows
        .put(
            owner,
            Definition {
                nodes: vec![
                    Node::StackAction {
                        stack_id: second_stack.id,
                        action: citadel_stacks::StackAction::Stop,
                    },
                    Node::StackAction {
                        stack_id: stack.id,
                        action: citadel_stacks::StackAction::Stop,
                    },
                ],
                ..definition_fixture("Stop", targets)
            },
        )
        .await
        .unwrap();
    let plan = Plan {
        definition,
        steps: vec![],
        trigger: None,
        revisions: [(0, second_stack.row_version), (1, stack.row_version)].into(),
    };
    let action = async |id| {
        workflows
            .insert_plan(id, owner, targets, 0, 0, Some(plan.clone()))
            .await
    };
    let backup = async |id| {
        workflows
            .insert(id, owner, protected, stack.row_version, 0)
            .await
    };
    let active = async |target| {
        workflows
            .list(owner, true, None, Some(target))
            .await
            .unwrap()
    };
    let action_id = Uuid::now_v7();
    let backup_id = Uuid::now_v7();
    // A one-time backup and a workflow action contend for the same Stack,
    // even though only the backup uses the run's stackid column.
    let (first, second) = tokio::join!(action(action_id), backup(backup_id));
    let mut winner = match (first, second) {
        (Ok(run), Err(WorkflowError::Conflict)) | (Err(WorkflowError::Conflict), Ok(run)) => run,
        _ => panic!("expected exactly one Stack reservation"),
    };
    assert_eq!(active(stack.id).await[0].id, winner.id);
    let winner_is_action = winner.id == action_id;
    assert_eq!(!active(second_stack.id).await.is_empty(), winner_is_action);
    let retry = if winner_is_action {
        action(action_id).await
    } else {
        backup(backup_id).await
    };
    assert_eq!(retry.unwrap().id, winner.id);
    winner.outcome = Outcome::Cancelled;
    assert!(workflows.save(&winner).await.unwrap());
    assert!(active(stack.id).await.is_empty());
    assert!(active(second_stack.id).await.is_empty());
    let mut second = if winner_is_action {
        backup(backup_id).await
    } else {
        action(action_id).await
    }
    .unwrap();
    assert_eq!(active(stack.id).await[0].id, second.id);
    let conflict = if winner_is_action {
        action(Uuid::now_v7()).await
    } else {
        backup(Uuid::now_v7()).await
    };
    assert!(matches!(conflict, Err(WorkflowError::Conflict)));
    assert_eq!(active(second_stack.id).await.is_empty(), winner_is_action);
    second.outcome = Outcome::Failed;
    assert!(workflows.save(&second).await.unwrap());
    assert!(active(second_stack.id).await.is_empty());
    assert!(active(stack.id).await.is_empty());
    assert_eq!(
        workflows
            .list(owner, true, Some(action_id), None)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_state_claim_reloads_exact_result_and_advances_only_its_own_revision() {
    use citadel_stacks::{StackAction, StackStateOutcome};
    let (pool, store, owner, stack) = concurrency_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(uuidv7(),$1,4,$2,$3,0)")
        .bind(owner.value()).bind(stack.id).bind(ResourceType::Stack as i32).execute(&pool).await.unwrap();
    let targets = Targets {
        policy: None,
        stack: None,
        rules: Default::default(),
    };
    let definition = workflows
        .put(
            owner,
            Definition {
                nodes: vec![
                    Node::StackAction {
                        stack_id: stack.id,
                        action: StackAction::Stop,
                    },
                    Node::StackAction {
                        stack_id: stack.id,
                        action: StackAction::Start,
                    },
                ],
                ..definition_fixture("Cycle", targets)
            },
        )
        .await
        .unwrap();
    let id = Uuid::now_v7();
    let version = stack.row_version;
    let plan = Plan {
        definition,
        steps: vec![],
        trigger: None,
        revisions: [(0, version), (1, version)].into(),
    };
    let original = workflows
        .insert_plan(id, owner, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    let claim = async |action, index, expected| {
        store
            .claim_workflow_state(owner, true, stack.id, action, expected, (id, index))
            .await
    };
    assert!(claim(StackAction::Start, 0, version).await.is_err());
    assert!(claim(StackAction::Stop, 0, version + 1).await.is_err());
    assert!(
        workflows
            .find(owner, id)
            .await
            .unwrap()
            .unwrap()
            .children
            .is_empty()
    );
    let first = claim(StackAction::Stop, 0, version)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let op = first.operation_id.unwrap().to_string();
    assert!(!workflows.save(&original).await.unwrap());
    assert_eq!(
        workflows
            .state_status(owner, id, 0, stack.id, &op)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        workflows
            .state_status(owner, id, 1, stack.id, &op)
            .await
            .unwrap(),
        Some(Outcome::Unconfirmed)
    );
    store
        .complete_state(
            owner,
            &first,
            StackReleaseStatus::Stopped,
            &[],
            StackStateOutcome::Completed,
        )
        .await
        .unwrap();
    let mut resumed = workflows.find(owner, id).await.unwrap().unwrap();
    assert_eq!(resumed.children[&0], op);
    assert_eq!(
        workflows
            .state_status(owner, id, 0, stack.id, &op)
            .await
            .unwrap(),
        Some(Outcome::Succeeded)
    );
    assert_eq!(resumed.plan.as_ref().unwrap().revisions[&1], version + 2);
    resumed.outcome = Outcome::Succeeded;
    resumed.advance_node(Step::StackAction);
    assert!(workflows.save(&resumed).await.unwrap());
    sqlx::query("UPDATE stacks SET rowversion=rowversion+1 WHERE id=$1")
        .bind(stack.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(claim(StackAction::Start, 1, version + 2).await.is_err());
    assert!(claim(StackAction::Start, 1, version + 3).await.is_err());
    let resumed = workflows.find(owner, id).await.unwrap().unwrap();
    assert_eq!(resumed.children.len(), 1);
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_mixed_target_alerts_follow_the_historical_grants_and_tags() {
    use citadel_adapters::persistence::postgres::alerts::PostgresAlertRepository;
    use citadel_alerts::{AlertEventFilter, AlertRepository};
    let (pool, _, admin, _) = concurrency_fixture().await;
    let owner = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(owner.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO actorroles(actorid,roleid) VALUES($1,'30000000-0000-0000-0000-000000000002')",
    )
    .bind(owner.value())
    .execute(&pool)
    .await
    .unwrap();
    let workflows = PostgresWorkflows(pool.clone());
    let alerts = PostgresAlertRepository::new(pool.clone());
    let first = insert_script(&pool, owner).await;
    let second = insert_script(&pool, owner).await;
    grant_script(&pool, owner, first).await;
    grant_script(&pool, owner, second).await;
    let tag = Uuid::now_v7();
    sqlx::query("INSERT INTO tags(id,name,normalizedname,color,createdbyactorid) VALUES($1,$2,$2,'#113355',$3)")
        .bind(tag).bind(tag.to_string()).bind(owner.value()).execute(&pool).await.unwrap();
    let success = sqlx::query_scalar(
        "SELECT id FROM alertrules WHERE type='WorkflowSucceeded' AND createdbyactorid=$1",
    )
    .bind(admin.value())
    .fetch_one(&pool)
    .await
    .unwrap();
    let targets = Targets {
        stack: None,
        policy: None,
        rules: OutcomeRules {
            success: Some(success),
            ..Default::default()
        },
    };
    let definition = workflows
        .put(
            owner,
            Definition {
                tag_ids: vec![tag],
                nodes: vec![
                    Node::Script { script_id: first },
                    Node::Script { script_id: second },
                ],
                ..definition_fixture("Mixed", targets)
            },
        )
        .await
        .unwrap();
    let id = Uuid::now_v7();
    let plan = Plan {
        definition: definition.clone(),
        steps: vec![],
        trigger: None,
        revisions: [(0, 0), (1, 0)].into(),
    };
    let mut run = workflows
        .insert_plan(id, owner, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    run.outcome = Outcome::Succeeded;
    assert!(workflows.save(&run).await.unwrap());
    let run = workflows.find(owner, id).await.unwrap().unwrap();
    alerts.evaluate(&run, true).await.unwrap();
    let count = async |viewer, tags| {
        alerts
            .list_events(
                viewer,
                false,
                &AlertEventFilter {
                    resource_type: Some("Workflow".into()),
                    resource_id: Some(definition.id),
                    tags,
                    page_size: 10,
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .total_count
    };
    assert_eq!(count(owner, vec![]).await, 1);
    assert_eq!(count(owner, vec![tag.to_string()]).await, 1);
    assert_eq!(count(owner, vec![Uuid::now_v7().to_string()]).await, 0);
    sqlx::query("DELETE FROM resourceaccesses WHERE actorid=$1 AND resourceid=$2")
        .bind(owner.value())
        .bind(second)
        .execute(&pool)
        .await
        .unwrap();
    // The Operator role still grants Script read access independently.
    assert_eq!(count(owner, vec![]).await, 1);
    let other = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(other.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE actorroles SET actorid=$2 WHERE actorid=$1")
        .bind(owner.value())
        .bind(other.value())
        .execute(&pool)
        .await
        .unwrap();
    // An unrelated Operator has read access to both Scripts but not this run.
    assert_eq!(count(other, vec![]).await, 0);
    assert_eq!(count(owner, vec![]).await, 0);
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_build_claim_is_atomic_authorized_and_recovers_exact_artifacts() {
    use citadel_adapters::persistence::postgres::builds::PostgresBuildRepository;
    use citadel_builds::BuildRepository;
    use citadel_primitives::SpecificPermission;
    use citadel_workflows::StepOutput;

    let (pool, actor, _, project, targets) = build_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let builds = PostgresBuildRepository::new(pool.clone());
    let node = Node::Build {
        build_project_id: project,
    };
    let mut definition = definition_fixture("Build", targets);
    definition.nodes = vec![node, node];
    assert!(definition.validate().is_err());
    definition.nodes.pop();
    definition.validate().unwrap();
    let saved = workflows.put(actor, definition).await.unwrap();
    let plan = Plan {
        definition: saved.clone(),
        steps: vec![],
        revisions: [(0, 0)].into(),
        trigger: None,
    };
    let id = Uuid::now_v7();
    let initial = workflows
        .insert_plan(id, actor, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    assert_eq!(initial.step, Step::Build);
    assert!(
        workflows
            .definition(actor, false, saved.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        workflows
            .list(actor, false, Some(id), None)
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(uuidv7(),$1,1,$2,$3,0)")
        .bind(actor.value()).bind(project).bind(ResourceType::Build as i32).execute(&pool).await.unwrap();
    let linked = workflows
        .catalog(actor, false, Some(WorkflowTarget::Build(project)), &[])
        .await
        .unwrap();
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].id, saved.id);
    assert!(
        builds
            .enqueue_workflow(actor, project, 0, (id, 0))
            .await
            .is_err()
    );
    sqlx::query("UPDATE resourceaccesses SET specificpermissions=$2 WHERE resourceid=$1")
        .bind(project)
        .bind(SpecificPermission::Apply as i32)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        builds
            .enqueue_workflow(actor, project, 1, (id, 0))
            .await
            .is_err()
    );
    assert!(
        builds
            .enqueue_workflow(actor, project, 0, (id, 1))
            .await
            .is_err()
    );
    assert!(
        workflows
            .find(actor, id)
            .await
            .unwrap()
            .unwrap()
            .children
            .is_empty()
    );
    let child = builds
        .enqueue_workflow(actor, project, 0, (id, 0))
        .await
        .unwrap();
    assert_eq!(child.trigger, "Workflow");
    assert!(
        builds
            .enqueue_workflow(actor, project, 0, (id, 0))
            .await
            .is_err()
    );
    let resumed = workflows.find(actor, id).await.unwrap().unwrap();
    assert!(resumed.awaiting_child());
    assert_eq!(resumed.children[&0], child.id.to_string());
    assert!(
        workflows
            .build_result(actor, id, project, child.id)
            .await
            .unwrap()
            .is_none()
    );
    let observe = async || {
        workflows
            .build_result(actor, id, project, child.id)
            .await
            .unwrap()
            .unwrap()
    };
    // A scheduled plan must also have a matching trigger in its snapshot.
    let claim_next = async || {
        builds
            .claim_next(chrono::Utc::now() - chrono::Duration::minutes(10))
            .await
            .unwrap()
            .claim
            .unwrap()
    };
    let mut claim = claim_next().await;
    assert_eq!(claim.run.id, child.id);
    assert_eq!(claim.run.trigger, "Workflow");
    assert!(claim.community_workflow);
    for (trigger, scheduled) in [("Schedule", false), ("Schedule", true), ("Event", true)] {
        sqlx::query("UPDATE workflowruns SET plan=(CASE WHEN $3 THEN jsonb_set(plan,'{definition,schedule}',jsonb_build_object('cron','0 2 * * *','timeZone','UTC')) ELSE plan END) || jsonb_build_object('trigger',$2::text),nextcheck=now()+interval '1 hour' WHERE id=$1")
            .bind(id).bind(trigger).bind(scheduled).execute(&pool).await.unwrap();
        sqlx::query(
            "UPDATE buildruns SET status='Queued',startedat=NULL,attemptid=NULL WHERE id=$1",
        )
        .bind(child.id)
        .execute(&pool)
        .await
        .unwrap();
        claim = claim_next().await;
        assert_eq!(claim.run.id, child.id);
        assert_eq!(claim.run.trigger, "Workflow");
        assert_eq!(claim.community_workflow, scheduled && trigger == "Schedule");
    }
    let success = citadel_builds::BuildExecutionResult {
        status: citadel_builds::BuildRunStatus::Succeeded,
        exit_code: Some(0),
        image_digest: None,
        resolved_commit_sha: Some("abc".into()),
        image_references: vec!["app:abc".into(), "app:latest".into()],
        error_code: None,
        error_message: None,
        logs: vec![],
    };
    assert!(builds.finish(&claim, &success, None).await.unwrap());
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT nextcheck<=now() FROM workflowruns WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "Build completion should wake the workflow"
    );
    for error in ["build.cleanup", "build.cleanup_pending"] {
        sqlx::query("UPDATE buildruns SET status='Failed',errorcode=$2 WHERE id=$1")
            .bind(child.id)
            .bind(error)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(observe().await.outcome, Outcome::Unconfirmed);
    }
    sqlx::query("UPDATE buildruns SET errorcode=NULL WHERE id=$1")
        .bind(child.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(observe().await.outcome, Outcome::Failed);
    sqlx::query("UPDATE buildruns SET status='Succeeded',imagereferences=$2,resolvedcommitsha='abc' WHERE id=$1")
        .bind(child.id).bind(json!(["app:abc","app:latest"])).execute(&pool).await.unwrap();
    let result = observe().await;
    assert_eq!(result.outcome, Outcome::Succeeded);
    assert_eq!(
        result.output,
        Some(StepOutput::Build {
            build_run_id: child.id,
            image: Some("app:abc".into()),
            image_references: Some(vec!["app:abc".into(), "app:latest".into()]),
            image_digest: None,
            commit_sha: Some("abc".into())
        })
    );
    assert_eq!(
        workflows
            .build_result(actor, Uuid::now_v7(), project, child.id)
            .await
            .unwrap()
            .unwrap()
            .outcome,
        Outcome::Unconfirmed
    );

    // A faster second build and global cleanup must both preserve the result
    // until the dispatcher has settled the workflow.
    sqlx::query("UPDATE buildruns SET completedat=now()-interval '2 days' WHERE id=$1")
        .bind(child.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE buildprojects SET retentionruncount=1 WHERE id=$1")
        .bind(project)
        .execute(&pool)
        .await
        .unwrap();
    builds.enqueue(actor, project, "Manual").await.unwrap();
    let later = claim_next().await;
    assert!(builds.finish(&later, &success, None).await.unwrap());
    assert_eq!(observe().await.outcome, Outcome::Succeeded);
    citadel_adapters::persistence::postgres::maintenance::cleanup(&pool, Some(1))
        .await
        .unwrap();
    assert_eq!(observe().await.outcome, Outcome::Succeeded);
    // Matching project, owner and trigger alone cannot prove the step owns this build.
    sqlx::query("UPDATE workflowstepclaims SET operationid=uuidv7()::text WHERE runid=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(observe().await.outcome, Outcome::Unconfirmed);
    sqlx::query("UPDATE workflowstepclaims SET operationid=$2::uuid::text WHERE runid=$1")
        .bind(id)
        .bind(child.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE workflowruns SET status='Succeeded',finishedat=now() WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    citadel_adapters::persistence::postgres::maintenance::cleanup(&pool, Some(1))
        .await
        .unwrap();
    assert!(matches!(
        builds.get_run(child.id).await,
        Err(citadel_builds::BuildError::NotFound)
    ));
}

async fn build_fixture() -> (sqlx::PgPool, ActorId, Uuid, Uuid, Targets) {
    let (pool, _, actor, stack) = concurrency_fixture().await;
    let project = Uuid::now_v7();
    let repo = Uuid::now_v7();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url) VALUES($1,$2,'main',$1::uuid::text,'Healthy','Manual','https://example.invalid/repo')")
        .bind(repo).bind(actor.value()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO buildprojects(id,branch,createdbyactorid,gitrepositoryid,imagerepository,name,normalizedname,platformid,pushtoregistry) VALUES($1,'main',$2,$3,'team/app',$1::uuid::text,upper($1::uuid::text),$4,false)")
        .bind(project).bind(actor.value()).bind(repo).bind(stack.resource.platform_id).execute(&pool).await.unwrap();
    let targets = Targets {
        stack: None,
        policy: None,
        rules: Default::default(),
    };

    (pool, actor, repo, project, targets)
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_git_sync_pins_the_observed_commit_for_a_direct_build() {
    use citadel_adapters::persistence::postgres::{
        builds::PostgresBuildRepository,
        git::repositories::PostgresGitRepositoryExecutionPersistence,
    };
    use citadel_builds::BuildRepository;
    use citadel_git::{GitRepositoryExecutionPersistence, SyncResult};
    use citadel_workflows::StepOutput;

    let (pool, actor, repo, project, targets) = build_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let git = PostgresGitRepositoryExecutionPersistence::new(pool.clone());
    let builds = PostgresBuildRepository::new(pool.clone());
    let node = Node::GitSync {
        git_repository_id: repo,
    };
    let mut definition = definition_fixture("Sync-and-build", targets);
    definition.nodes = vec![node, node];
    assert!(definition.validate().is_err());
    definition.nodes[1] = Node::Build {
        build_project_id: project,
    };
    definition.graph = serde_json::from_value(json!([
        {"id":"source","needs":[],"condition":"Success"},
        {"id":"build","needs":["source"],"condition":"Success"}
    ]))
    .unwrap();
    let saved = workflows.put(actor, definition).await.unwrap();
    let id = Uuid::now_v7();
    let version = workflows.git_revision(repo).await.unwrap();
    let plan = Plan {
        definition: saved.clone(),
        steps: vec![],
        revisions: [(0, version), (1, 0)].into(),
        trigger: None,
    };
    let run = workflows
        .insert_plan(id, actor, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    assert_eq!(run.step, Step::GitSync);
    use citadel_activities::{ActivityAccess, ActivityQueryStore};
    use citadel_adapters::persistence::postgres::activities::store::PostgresActivityStore;
    let history = PostgresActivityStore::new(pool.clone());
    let activity_id = sqlx::query_scalar(
        "SELECT id FROM activityevents WHERE resourceid=$1 AND eventtype='WorkflowCreated'",
    )
    .bind(saved.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let access = ActivityAccess {
        actor_id: actor,
        administrator: false,
    };
    let has_snapshot = async || {
        history
            .get_authorized(&access, activity_id)
            .await
            .unwrap()
            .unwrap()
            .info_json
            .contains("Snapshot")
    };
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(uuidv7(),$1,1,$2,$3,$4)")
        .bind(actor.value()).bind(project).bind(ResourceType::Build as i32).bind(citadel_primitives::SpecificPermission::Apply as i32).execute(&pool).await.unwrap();
    assert!(
        workflows
            .definition(actor, false, saved.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(!has_snapshot().await);
    assert!(
        git.enqueue_workflow(actor, repo, version, (id, 0))
            .await
            .is_err()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(uuidv7(),$1,4,$2,$3,0)")
        .bind(actor.value()).bind(repo).bind(ResourceType::GitRepository as i32).execute(&pool).await.unwrap();
    assert!(has_snapshot().await);
    let linked = workflows
        .catalog(actor, false, Some(WorkflowTarget::GitRepository(repo)), &[])
        .await
        .unwrap();
    assert_eq!(linked[0].id, saved.id);
    assert!(
        git.enqueue_workflow(actor, repo, version + 1, (id, 0))
            .await
            .is_err()
    );
    git.enqueue_workflow(actor, repo, version, (id, 0))
        .await
        .unwrap();
    assert!(
        git.enqueue_workflow(actor, repo, version, (id, 0))
            .await
            .is_err()
    );
    let run = workflows.find(actor, id).await.unwrap().unwrap();
    assert!(run.awaiting_child());
    let result = || workflows.git_result(actor, id, 0, repo, &run.children[&0]);
    assert!(result().await.unwrap().is_none());
    let claim = git
        .claim_next(chrono::Utc::now() - chrono::Duration::minutes(10))
        .await
        .unwrap()
        .unwrap();
    // A worker restarted before the fetch finished. Only its new attempt
    // can publish this workflow's result.
    let retry = PostgresGitRepositoryExecutionPersistence::new(pool.clone())
        .claim_next(claim.started_at + chrono::Duration::seconds(1))
        .await
        .unwrap()
        .unwrap();
    assert!(git.fail(&claim, "stale worker").await.is_err());
    assert!(result().await.unwrap().is_none());
    let claim = retry;
    assert_eq!(claim.branch, "main");
    let commit = "a".repeat(40);
    git.complete(
        &claim,
        &SyncResult {
            commit: commit.clone(),
            cloned: true,
        },
    )
    .await
    .unwrap();
    // A later poll moving the ref cannot rewrite the recorded result.
    sqlx::query("UPDATE gitrepositoryrefs SET resolvedcommitsha=$2 WHERE id=$1")
        .bind(claim.reference_id)
        .bind("b".repeat(40))
        .execute(&pool)
        .await
        .unwrap();
    let completed = result().await.unwrap().unwrap();
    assert_eq!(completed.outcome, Outcome::Succeeded);
    assert_eq!(
        completed.output,
        Some(StepOutput::GitSync {
            branch: "main".into(),
            commit_sha: commit.clone(),
            changed: true
        })
    );
    let mut resumed = workflows.find(actor, id).await.unwrap().unwrap();
    resumed.step = Step::Build;
    resumed.cursor = 1;
    let now = chrono::Utc::now();
    resumed.plan.as_mut().unwrap().steps = serde_json::from_value(json!([
        {"id":"source","status":"Succeeded","withinHealthWindow":false,"output":completed.output,
         "startedAt":resumed.started_at,"finishedAt":now},
        {"id":"build","status":"Running","withinHealthWindow":false,"startedAt":now}
    ]))
    .unwrap();
    assert!(workflows.save(&resumed).await.unwrap());
    let build = builds
        .enqueue_workflow(actor, project, 0, (id, 1))
        .await
        .unwrap();
    assert_eq!(build.resolved_commit_sha.as_deref(), Some(commit.as_str()));
    use citadel_adapters::persistence::postgres::discovery::lookup::PostgresLookupStore;
    use citadel_discovery::{
        LookupCaller, LookupReader,
        lookup::targets::{TargetKind, TargetQuery},
    };
    let lookup = PostgresLookupStore::new(pool.clone());
    let caller = LookupCaller {
        actor_id: actor,
        user_id: actor.value(),
        administrator: false,
        service_accounts_enabled: false,
    };
    for (kind, target, status) in [
        (TargetKind::GitSync, repo, "Healthy"),
        (TargetKind::Build, project, "Queued"),
    ] {
        let query = TargetQuery {
            kind,
            platform_id: None,
            search: String::new(),
            offset: 0,
            references: vec![target.to_string()],
        };
        let items = lookup.targets(&caller, &query).await.unwrap();
        assert_eq!(items[0].status.as_deref(), Some(status));
        assert_eq!(
            items[0].status_at.is_some(),
            matches!(kind, TargetKind::GitSync)
        );
    }
}

#[tokio::test]
#[ignore = "requires disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_git_sync_interrupted_hook_requires_review() {
    use citadel_adapters::persistence::postgres::git::repositories::PostgresGitRepositoryExecutionPersistence;
    use citadel_git::GitRepositoryExecutionPersistence;
    let (pool, actor, repo, _, targets) = build_fixture().await;
    let workflows = PostgresWorkflows(pool.clone());
    let git = PostgresGitRepositoryExecutionPersistence::new(pool.clone());
    sqlx::query("UPDATE gitrepositories SET onpull=$2 WHERE id=$1")
        .bind(repo)
        .bind(json!({"commands":["echo hook"]}).to_string())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(uuidv7(),$1,4,$2,$3,0)")
        .bind(actor.value()).bind(repo).bind(ResourceType::GitRepository as i32).execute(&pool).await.unwrap();
    let mut definition = definition_fixture("Sync-hook", targets);
    definition.nodes = vec![Node::GitSync {
        git_repository_id: repo,
    }];
    let version = workflows.git_revision(repo).await.unwrap();
    let plan = Plan {
        definition: workflows.put(actor, definition).await.unwrap(),
        steps: vec![],
        revisions: [(0, version)].into(),
        trigger: None,
    };
    let id = Uuid::now_v7();
    workflows
        .insert_plan(id, actor, targets, 0, 0, Some(plan))
        .await
        .unwrap();
    git.enqueue_workflow(actor, repo, version, (id, 0))
        .await
        .unwrap();
    let claim = git
        .claim_next(chrono::Utc::now() - chrono::Duration::minutes(10))
        .await
        .unwrap()
        .unwrap();
    let recovered = PostgresGitRepositoryExecutionPersistence::new(pool.clone());
    assert!(
        recovered
            .claim_next(claim.started_at + chrono::Duration::seconds(1))
            .await
            .unwrap()
            .is_none()
    );
    let run = workflows.find(actor, id).await.unwrap().unwrap();
    let result = workflows
        .git_result(actor, id, 0, repo, &run.children[&0])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.outcome, Outcome::Unconfirmed);
    assert!(result.output.is_none());
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn workflow_lifecycle_scopes_search_claim_and_observed_result() {
    use citadel_adapters::persistence::postgres::{
        discovery::lookup::PostgresLookupStore,
        platforms::containers::repository::PostgresContainerRepository,
    };
    use citadel_discovery::{
        LookupCaller, LookupReader,
        lookup::targets::{TargetKind, TargetQuery},
    };
    use citadel_platforms::containers::{
        ContainerAction, ContainerCompletionEvidence, ContainerRepository, ContainerSelectionKind,
        WorkflowSelection,
    };
    use citadel_stacks::StackAction;
    let (pool, _, actor, stack) = concurrency_fixture().await;
    let platform = stack.platform_id.unwrap();
    let deployment = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,$2,$3,'{}','Healthy',$4)").bind(deployment).bind(deployment.to_string()).bind(platform).bind(actor.value()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,deploymentid,state,updated,controlstate)
 SELECT uuidv7(),0,uuidv7()::text,'image','web-'||n,$1,'[]',CASE WHEN n=1 THEN $2::uuid END,'running',0,'Idle' FROM generate_series(1,24) n").bind(platform).bind(deployment).execute(&pool).await.unwrap();
    let lookup = PostgresLookupStore::new(pool.clone());
    let caller = LookupCaller {
        actor_id: actor,
        user_id: actor.value(),
        administrator: false,
        service_accounts_enabled: false,
    };
    let mut query = TargetQuery {
        kind: TargetKind::ContainerAction,
        platform_id: None,
        search: "web".into(),
        offset: 0,
        references: vec![],
    };
    assert!(lookup.targets(&caller, &query).await.is_err());
    query.platform_id = Some(platform);
    assert!(lookup.targets(&caller, &query).await.unwrap().is_empty());
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(uuidv7(),$1,2,$2,0,0),(uuidv7(),$1,2,$3,1,0)").bind(actor.value()).bind(platform).bind(deployment).execute(&pool).await.unwrap();
    let page = lookup.targets(&caller, &query).await.unwrap();
    assert_eq!(page.len(), 21);
    assert_eq!(page[0].status.as_deref(), Some("running"));
    query.offset = 20;
    let more = lookup.targets(&caller, &query).await.unwrap();
    assert_eq!(more.len(), 4);
    let container = more[0].id;
    query.offset = 0;
    query.search.clear();
    query.platform_id = None;
    query.kind = TargetKind::Platform;
    query.references = vec![platform.to_string()];
    assert_eq!(
        lookup.targets(&caller, &query).await.unwrap()[0]
            .status
            .as_deref(),
        Some("Online")
    );
    query.kind = TargetKind::StackAction;
    query.references = vec![stack.id.to_string()];
    sqlx::query("UPDATE stacks SET lastappliedspec=sr.spec FROM stackreleases sr WHERE stacks.id=$1 AND sr.id=stacks.currentstackreleaseid")
        .bind(stack.id).execute(&pool).await.unwrap();
    sqlx::query("UPDATE stackreleases SET status='Paused' WHERE stackid=$1")
        .bind(stack.id)
        .execute(&pool)
        .await
        .unwrap();
    let admin = LookupCaller {
        administrator: true,
        ..caller
    };
    let stacks = lookup.targets(&admin, &query).await.unwrap();
    assert_eq!(stacks[0].status.as_deref(), Some("Paused"));
    assert_eq!(stacks[0].platform_id, Some(platform));
    query.kind = TargetKind::ContainerAction;
    let stale = page.iter().find(|r| r.name == "web-10").unwrap().id;
    sqlx::query("UPDATE containers SET projectionstalesince=1 WHERE id=$1")
        .bind(stale)
        .execute(&pool)
        .await
        .unwrap();
    query.references = vec![container.to_string(), stale.to_string()];
    let containers = lookup.targets(&caller, &query).await.unwrap();
    assert_eq!(containers.len(), 2);
    assert_eq!(containers[0].status.as_deref(), Some("Unknown"));
    query.kind = TargetKind::Deployment;
    query.references = vec![deployment.to_string()];
    assert!(lookup.targets(&caller, &query).await.unwrap().is_empty());
    let script = insert_script(&pool, actor).await;
    grant_script(&pool, actor, script).await;
    sqlx::query("UPDATE scripts SET contract=$1, defaultargsjson=$2 WHERE id=$3")
        .bind(serde_json::json!({"inputs":{"tag":"string"},"outputs":{"ready":"boolean"}}))
        .bind(serde_json::json!({"tag":"stable","unrelated":"ignore"}))
        .bind(script)
        .execute(&pool)
        .await
        .unwrap();
    query.kind = TargetKind::Script;
    query.references = vec![script.to_string()];
    let scripts = lookup.targets(&caller, &query).await.unwrap();
    assert_eq!(scripts[0].status, None);
    assert_eq!(scripts[0].defaults, ["tag"]);
    assert!(
        scripts[0]
            .contract
            .as_ref()
            .unwrap()
            .outputs
            .contains_key("ready")
    );
    query.references.clear();
    query.search = script.to_string();
    sqlx::query("INSERT INTO scriptruns(id,scriptid,scriptname,codehash,codesnapshot,runasactorid,status,timeoutseconds,trigger,queuedat,finishedat)
        VALUES(uuidv7(),$1,'test','','',$2,'Succeeded',60,'Manual',now()-interval '1 hour',now()),
              (uuidv7(),$1,'test','','',$2,'Failed',60,'Manual',now(),now())")
        .bind(script).bind(actor.value()).execute(&pool).await.unwrap();
    let latest = lookup.targets(&caller, &query).await.unwrap();
    assert_eq!(latest[0].status.as_deref(), Some("Failed"));
    assert!(latest[0].status_at.is_some());
    assert!(
        lookup.targets(&caller, &query).await.unwrap()[0]
            .contract
            .is_none()
    );
    query.search.clear();
    query.references = vec![deployment.to_string()];
    query.kind = TargetKind::DeploymentAction;
    let deployments = lookup.targets(&caller, &query).await.unwrap();
    assert_eq!(deployments.len(), 1);
    assert_eq!(deployments[0].status.as_deref(), Some("Healthy"));
    let workflows = PostgresWorkflows(pool.clone());
    let store = PostgresContainerRepository::new(pool.clone());
    for (target, platform_id, kind, node) in [
        (
            container,
            Some(platform),
            ContainerSelectionKind::Containers,
            Node::ContainerAction {
                platform_id: platform,
                container_id: container,
                action: StackAction::Stop,
            },
        ),
        (
            deployment,
            None,
            ContainerSelectionKind::Deployments,
            Node::DeploymentAction {
                deployment_id: deployment,
                action: StackAction::Stop,
            },
        ),
    ] {
        let targets = Targets {
            policy: None,
            stack: None,
            rules: Default::default(),
        };
        let definition = workflows
            .put(
                actor,
                Definition {
                    nodes: vec![node, node],
                    ..definition_fixture(&target.to_string(), targets)
                },
            )
            .await
            .unwrap();
        let revision = workflows
            .lifecycle_revision(target, platform_id)
            .await
            .unwrap();
        let plan = Plan {
            definition,
            steps: vec![],
            trigger: None,
            revisions: [(0, revision), (1, revision)].into(),
        };
        let run = Uuid::now_v7();
        workflows
            .insert_plan(run, actor, targets, 0, 0, Some(plan))
            .await
            .unwrap();
        let step = WorkflowSelection {
            run,
            index: 0,
            revision,
            platform_id,
        };
        let claim = async |step, action| {
            store
                .claim_scoped(actor, false, &[target], action, (kind, Some(step)))
                .await
        };
        assert!(claim(step, ContainerAction::Start).await.is_err());
        assert!(
            claim(
                WorkflowSelection {
                    revision: revision + 1,
                    ..step
                },
                ContainerAction::Stop
            )
            .await
            .is_err()
        );
        let child = claim(step, ContainerAction::Stop).await.unwrap();
        let op = child.operation_id.to_string();
        assert_eq!(
            workflows
                .state_status(actor, run, 0, target, &op)
                .await
                .unwrap(),
            None
        );
        store
            .observed(child.operation_id, &child.targets[0], Some("exited"))
            .await
            .unwrap();
        store
            .finish_claim(&child, ContainerCompletionEvidence::Clean)
            .await
            .unwrap();
        assert_eq!(
            workflows
                .state_status(actor, run, 0, target, &op)
                .await
                .unwrap(),
            Some(Outcome::Succeeded)
        );
        let saved = workflows.find(actor, run).await.unwrap().unwrap();
        assert_eq!(
            saved.plan.unwrap().revisions[&1],
            if platform_id.is_none() {
                revision + 2
            } else {
                revision
            }
        );
        assert!(claim(step, ContainerAction::Stop).await.is_err());
    }
}
