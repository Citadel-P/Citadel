use crate::composition::{ServerComponents, background::BackgroundServices};
use citadel_server::config::Config;
use citadel_workflows::{Definition, EventOutcome, Schedule, ScriptEvent, WorkflowError};
use uuid::Uuid;

pub(crate) async fn isolated_core(
    test: &str,
) -> Option<(Config, ServerComponents, BackgroundServices)> {
    // Parse configuration with an isolated data root and no inherited credentials.
    if std::env::var_os("CITADEL_TEST_CORE_CHILD").is_none() {
        let root = std::env::temp_dir().join(format!("citadel-core-{}", Uuid::now_v7()));
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([test, "--ignored", "--nocapture"])
            .env_clear()
            .env("CITADEL_TEST_CORE_CHILD", "1")
            .env("CITADEL_DATA_ROOT", &root)
            .env("CITADEL_DOCKER_SOCKET", root.join("unused.sock"))
            .env(
                "CITADEL_DATABASE_URL",
                std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap(),
            )
            .env("CITADEL_TRANSPORT_MODE", "Disabled")
            .env("CITADEL_PUBLIC_URL", "http://localhost:8000")
            .status()
            .unwrap();
        let _ = std::fs::remove_dir_all(root);
        assert!(status.success());
        return None;
    }
    let config = Config::from_env().unwrap();
    citadel_database::MigrationRunner::migrate(&config.database_url)
        .await
        .unwrap();
    let (core, jobs) = ServerComponents::build(&config).await.unwrap();
    Some((config, core, jobs))
}

#[tokio::test]
#[ignore = "requires an empty, disposable CITADEL_WORKLOAD_DATABASE_URL"]
async fn community_workflow_schedules_dispatch_but_script_events_require_team() {
    let Some((_config, core, _jobs)) =
        isolated_core("community_workflow_schedules_dispatch_but_script_events_require_team").await
    else {
        return;
    };
    let actor = core
        .identity
        .initialize_user(citadel_identity::InitializeCitadel {
            name: "Operator".into(),
            email: "operator@example.test".into(),
            password: format!("Aa1!{}", Uuid::now_v7()),
            update_checks_enabled: Some(false),
            mfa_policy: None,
        })
        .await
        .unwrap()
        .actor_id;
    let action = Uuid::now_v7();
    let source = Uuid::now_v7();
    for script in [action, source] {
        sqlx::query("INSERT INTO scripts(id,name,createdbyactorid,runasactorid,alertonfailure,code,enabled,scheduleenabled,scheduletimezone,timeoutseconds)
            VALUES($1,$1::text,$2,$2,false,'console.log(1)',true,false,'UTC',60)")
            .bind(script).bind(actor.value()).execute(&core.pool).await.unwrap();
    }
    let workflows = core.workflows;
    let id = Uuid::now_v7();
    let mut definition: Definition = serde_json::from_value(serde_json::json!({
        "id": id, "version": 0, "name": "nightly", "targets": {"rules": {}},
        "nodes": [{"kind":"Script","scriptId":action}]
    }))
    .unwrap();
    definition.event = Some(ScriptEvent {
        script_id: source,
        outcome: EventOutcome::Succeeded,
    });
    assert!(matches!(
        workflows.save_definition(actor, definition.clone()).await,
        Err(WorkflowError::Forbidden)
    ));
    definition.event = None;
    definition.schedule = Some(Schedule {
        cron: "* * * * *".into(),
        time_zone: "Europe/Paris".into(),
    });
    workflows.save_definition(actor, definition).await.unwrap();
    // Simulate saving in a previous minute without waiting for a real timer.
    sqlx::query(
        "UPDATE workflowdefinitions SET lastscheduledrunat=now()-interval '2 minutes' WHERE id=$1",
    )
    .bind(id)
    .execute(&core.pool)
    .await
    .unwrap();
    let minute =
        chrono::DateTime::from_timestamp(chrono::Utc::now().timestamp().div_euclid(60) * 60, 0)
            .unwrap();
    assert!(workflows.accept_occurrence(id, minute).await.unwrap());
    assert!(!workflows.accept_occurrence(id, minute).await.unwrap());
    assert!(workflows.admit_pending().await.unwrap());
    let mut runs = workflows
        .list(actor, None, None, Some(id), false)
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    let run = runs.remove(0);
    assert_eq!(
        run.plan.as_ref().unwrap().trigger.as_deref(),
        Some("Schedule")
    );
    workflows.advance(run, &core.cancellation).await.unwrap();
    let child = core
        .scripts
        .store()
        .list_runs(action, 1)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(child.trigger, "Workflow");
    assert_eq!(child.run_as_actor_id, actor.value());
    assert_eq!(child.status, citadel_scripts::ScriptRunStatus::Queued);
}
