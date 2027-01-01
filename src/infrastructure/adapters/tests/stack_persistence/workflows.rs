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
        sqlx::query(
            "UPDATE operationreceipts SET status='Unconfirmed',finishedat=NULL WHERE id=$1",
        )
        .bind(&run.operation)
        .execute(&pool)
        .await
        .unwrap();
        assert!(matches!(
            workflows.settlement(&run).await,
            Err(WorkflowError::NotFound)
        ));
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
    sqlx::query("UPDATE scripts SET controlstate='Idle' WHERE id=$1")
        .bind(script)
        .execute(&pool)
        .await
        .unwrap();
    let child = scripts
        .enqueue_workflow(actor, script, 0, (id, 0), &args)
        .await
        .unwrap();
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
            .script_status(actor, script, child.id)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        workflows
            .script_status(other, script, child.id)
            .await
            .unwrap(),
        Some(citadel_workflows::Outcome::Unconfirmed)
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
            .script_status(actor, script, child.id)
            .await
            .unwrap(),
        Some(citadel_workflows::Outcome::Unconfirmed)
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
            .deployment_status(actor, deployment, &operation)
            .await
            .unwrap(),
        None
    );
    sqlx::query(
        "UPDATE operationreceipts SET status='Succeeded',finishedat=clock_timestamp() WHERE id=$1",
    )
    .bind(&operation)
    .execute(&pool)
    .await
    .unwrap();
    resumed.outcome = workflows
        .deployment_status(actor, deployment, &operation)
        .await
        .unwrap()
        .unwrap();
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
    grant_script(&pool, actor, script).await;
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
    let args = serde_json::json!({});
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
            sqlx::query("UPDATE scripts SET code='changed',rowversion=rowversion+1 WHERE id=$1")
                .bind(script)
                .execute(&pool)
                .await
                .unwrap();
        }
        let result = ScriptRunResult {
            status: ScriptRunStatus::Succeeded,
            exit_code: Some(0),
            logs: String::new(),
            error: None,
        };
        assert!(scripts.finish(&active, &result).await.unwrap());
        assert!(!scripts.finish(&active, &result).await.unwrap());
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
    workflows
        .discard_trigger(pending.request, pending.revision)
        .await
        .unwrap();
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
    definition.enabled = Some(false);
    definition = workflows.put(actor, definition).await.unwrap();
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
    sqlx::query("UPDATE scripts SET name='Original label',code='private script body' WHERE id=$1")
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
    sqlx::query("UPDATE scripts SET name='Renamed' WHERE id=$1")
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
            .any(|r| r["name"] == "Original label")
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
