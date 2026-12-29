use super::*;
use citadel_adapters::persistence::postgres::{
    deployments::PostgresDeploymentRepository,
    identity::authentication::store::StaticEntitlementService, stacks::PostgresStackRepository,
};
use citadel_deployments::DeploymentRepository;
use citadel_stacks::{
    ImageUpdateState, RecreateStackOnNewImageState, StackRepository, StackUpdateState,
};

#[path = "update_supersession.rs"]
mod supersession;

struct Fixture {
    pool: sqlx::PgPool,
    alerts: PostgresAlertRepository,
    actor: ActorId,
    platform: Uuid,
    notifications: Arc<AtomicUsize>,
}
impl Fixture {
    async fn new() -> Self {
        let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
        MigrationRunner::migrate(&url).await.unwrap();
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(&url)
            .await
            .unwrap();
        let actor = ActorId::new(Uuid::from_u128(1));
        let platform = Uuid::now_v7();
        sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',0,0,0,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
            .bind(platform).bind(format!("http://alert-updates-{platform}.test")).execute(&pool).await.unwrap();
        let notifications = Arc::new(AtomicUsize::new(0));
        let counter = notifications.clone();
        let alerts = PostgresAlertRepository::new(pool.clone())
            .with_protector(std::sync::Arc::new(
                citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
                    .unwrap(),
            ))
            .with_entitlements(Arc::new(StaticEntitlementService::new(true)))
            .with_change_notifier(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }));
        Self {
            pool,
            alerts,
            actor,
            platform,
            notifications,
        }
    }
    async fn deployment(
        &self,
        deployments: &PostgresDeploymentRepository,
    ) -> citadel_deployments::Deployment {
        let spec = json!({"image":{"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx:alpine"}});
        deployments
            .create(
                self.actor,
                true,
                &citadel_deployments::CreateDeployment {
                    name: format!("update-deployment-{}", Uuid::now_v7()),
                    platform_id: self.platform,
                    description: None,
                    spec: serde_json::from_value(spec).unwrap(),
                    tag_ids: vec![],
                    duplicate_source: None,
                },
            )
            .await
            .unwrap()
            .resource
    }
    async fn web_stack(&self, stacks: &PostgresStackRepository) -> citadel_stacks::Stack {
        let compose = "services:\n  web:\n    image: web:latest\n  db:\n    image: db:latest\n";
        stacks
            .create(
                self.actor,
                true,
                &citadel_stacks::CreateStack {
                    name: format!("updates-{}", Uuid::now_v7()),
                    platform_id: self.platform,
                    description: None,
                    stack_source: citadel_stacks::StackSource::WebEditor,
                    spec: serde_json::from_value(
                        json!({"$type":"WebEditor", "composeFile":compose}),
                    )
                    .unwrap(),
                    drift_policy: None,
                    tag_ids: vec![],
                    duplicate_source: None,
                },
            )
            .await
            .unwrap()
            .resource
    }
    async fn rule(&self, id: Uuid, kind: &str) -> Uuid {
        self.alerts
            .create_rule(
                self.actor,
                &AlertRuleConfiguration {
                    name: format!("{kind}-{}", Uuid::now_v7()),
                    description: None,
                    alert_type: kind.into(),
                    severity: citadel_alerts::AlertSeverity::Critical,
                    cooldown_seconds: None,
                    required_matches: None,
                    threshold: None,
                    status: citadel_alerts::AlertRuleStatus::Enabled,
                    channel_ids: vec![],
                    quiet_hours: vec![],
                    limited_to: vec![json!({"resourceId":id})],
                },
            )
            .await
            .unwrap()
            .id
    }
    async fn event(
        &self,
        id: Uuid,
        kind: &str,
        component: &str,
        info: serde_json::Value,
    ) -> (citadel_alerts::AlertEvent, AlertObservation) {
        let observation = AlertObservation {
            alert_type: kind.into(),
            resource_id: id,
            resource_name: "fixture".into(),
            resource_type: if kind.starts_with("Stack") {
                "Stack"
            } else {
                "Deployment"
            }
            .into(),
            deduplication_component: component.into(),
            observed_at: Utc::now(),
            value: None,
            matched: true,
            info,
        };
        let event = self
            .alerts
            .process_event(&observation)
            .await
            .unwrap()
            .expect("pending update should raise an alert");
        (event, observation)
    }
    async fn drain(&self) {
        // The queue is durable; evaluation does not need the original repository instance.
        let resumed = PostgresAlertRepository::new(self.pool.clone()).with_change_notifier({
            let counter = self.notifications.clone();
            Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })
        });
        for _ in 0..100 {
            if !resumed
                .process_pending_observation(Uuid::now_v7())
                .await
                .unwrap()
            {
                return;
            }
        }
        panic!("observation queue did not drain");
    }
    // Recovery must still handle overlapping events persisted before supersession
    // was introduced. Seed those through the low-level event API so these tests
    // retain their exact-target and partial-apply coverage independently.
    async fn historical_event(
        &self,
        previous: &citadel_alerts::AlertEvent,
        component: &str,
        info: serde_json::Value,
    ) -> (citadel_alerts::AlertEvent, AlertObservation) {
        let observation = AlertObservation {
            alert_type: previous.alert_type.clone(),
            resource_id: previous.resource_id.unwrap(),
            resource_name: previous.resource_name.clone(),
            resource_type: previous.resource_type.clone(),
            deduplication_component: component.into(),
            observed_at: Utc::now(),
            value: None,
            matched: true,
            info: info.clone(),
        };
        let event = self
            .alerts
            .raise(&NewAlertEvent {
                alert_rule_id: previous.alert_rule_id,
                alert_type: previous.alert_type.clone(),
                severity: previous.severity,
                info,
                resource_id: previous.resource_id,
                resource_name: previous.resource_name.clone(),
                resource_type: previous.resource_type.clone(),
                deduplication_key: format!(
                    "{}:{}:{component}",
                    previous.alert_rule_id, observation.resource_id
                ),
            })
            .await
            .unwrap()
            .unwrap();
        (event, observation)
    }
    async fn resolved(&self, id: Uuid, expected: bool) {
        let event = self.alerts.get_event(id).await.unwrap();
        assert_eq!(event.resolved_at.is_some(), expected);
        if expected {
            assert_eq!(event.resolved_by_actor_id, Some(Uuid::from_u128(1)));
            assert_eq!(
                event.resolution_note.as_deref(),
                Some("Update applied successfully.")
            );
        }
    }
}
fn image_details() -> Vec<citadel_primitives::auto_update::ImageUpdateTarget> {
    serde_json::from_value(json!([{
        "os":"linux","architecture":"amd64","rebuilt":false,
        "currentVersion":"1.0","availableVersion":"2.0",
        "release":{"repository":"example/image","tag":"v2.0","url":"https://github.com/example/image/releases/tag/v2.0"}
    }])).unwrap()
}

fn state(web: &str, db: &str) -> StackUpdateState {
    StackUpdateState::WebEditor {
        recreate_stack_on_new_image_state: RecreateStackOnNewImageState {
            auto_update_states: [("web", web), ("db", db)]
                .into_iter()
                .map(|(service, digest)| ImageUpdateState {
                    image_details: if digest == "sha256:new" {
                        Vec::new()
                    } else {
                        image_details()
                    },
                    service_name: service.into(),
                    image_name: format!("{service}:latest"),
                    current_digest: digest.into(),
                    remote_digest: Some("sha256:new".into()),
                    last_checked_at: Utc::now(),
                    update_available: digest != "sha256:new",
                })
                .collect(),
        },
    }
}
#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn stack_apply_invalidates_only_the_target_services_image_details() {
    let f = Fixture::new().await;
    let stacks = PostgresStackRepository::new(f.pool.clone());
    let stack = f.web_stack(&stacks).await;
    let pending = state("sha256:old", "sha256:old");
    stacks
        .save_update_check(f.actor, true, &stack, &pending.clone().into(), None)
        .await
        .unwrap();
    let read = || stacks.get_authorized(f.actor, true, stack.id);
    assert_eq!(read().await.unwrap().stack_update_state, pending);
    for (services, db_expected) in [(vec!["web".to_owned()], image_details()), (vec![], vec![])] {
        let claim = stacks
            .claim_apply_versioned(
                f.actor,
                true,
                stack.id,
                None,
                None,
                citadel_stacks::StackApplyOptions {
                    service_names: services,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        stacks
            .complete_apply(
                f.actor,
                &claim,
                &citadel_stacks::StackRuntimeResult {
                    status: citadel_stacks::StackReleaseStatus::Healthy,
                    messages: vec![],
                },
                &[],
                None,
                None,
            )
            .await
            .unwrap();
        let StackUpdateState::WebEditor {
            recreate_stack_on_new_image_state: images,
        } = read().await.unwrap().resource.stack_update_state
        else {
            unreachable!()
        };
        assert!(images.auto_update_states[0].image_details.is_empty());
        assert_eq!(images.auto_update_states[1].image_details, db_expected);
    }
}
fn target(web: &str, db: &str) -> serde_json::Value {
    json!({"Updates":[{"ServiceName":"web","ImageName":"web:latest","LatestDigest":web},{"ServiceName":"db","ImageName":"db:latest","LatestDigest":db}]})
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn first_deployment_digest_commit_fences_a_concurrent_notification() {
    let f = Fixture::new().await;
    let deployments = PostgresDeploymentRepository::new(f.pool.clone());
    let deployment = f.deployment(&deployments).await;
    let kind = "DeploymentImageUpdateAvailable";
    f.rule(deployment.id, kind).await;
    let observation = AlertObservation {
        alert_type: kind.into(),
        resource_id: deployment.id,
        resource_name: deployment.name,
        resource_type: "Deployment".into(),
        deduplication_component: "sha256:new".into(),
        observed_at: Utc::now(),
        value: None,
        matched: true,
        info: json!({"LatestImage":"sha256:new"}),
    };
    let mut tx = f.pool.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("UPDATE deployments SET autoupdatestate_currentdigest='sha256:new' WHERE id=$1 AND autoupdatestate_currentdigest IS NULL RETURNING pg_backend_pid()")
        .bind(deployment.id).fetch_one(&mut *tx).await.unwrap();
    let mut delivery = f.alerts.process_event(&observation);
    let waiting = async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))",
        )
        .bind(pid)
        .fetch_one(&f.pool)
        .await
        .unwrap()
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        result = &mut delivery => panic!("notification raced the first Apply: {result:?}"),
        result = tokio::time::timeout(std::time::Duration::from_secs(5), waiting) => result.unwrap(),
    }
    tx.commit().await.unwrap();
    assert!(delivery.await.unwrap().is_none());
    f.pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn delayed_resolution_cannot_close_a_stack_image_that_is_pending_again() {
    let f = Fixture::new().await;
    let stacks = PostgresStackRepository::new(f.pool.clone());
    let stack = f.web_stack(&stacks).await;
    let kind = "StackImageUpdateAvailable";
    f.rule(stack.id, kind).await;
    let (event, mut repeat) = f
        .event(stack.id, kind, "update", target("sha256:new", "sha256:new"))
        .await;
    // The same incident key is still open when a rollback reintroduces the update.
    for digest in ["sha256:new", "sha256:old"] {
        let current = stacks
            .get_authorized(f.actor, true, stack.id)
            .await
            .unwrap();
        stacks
            .save_update_check(
                f.actor,
                true,
                &current,
                &state(digest, "sha256:new").into(),
                None,
            )
            .await
            .unwrap();
    }
    repeat.observed_at = Utc::now();
    assert!(f.alerts.process_event(&repeat).await.unwrap().is_none());
    f.drain().await;
    f.resolved(event.id, false).await;
    let current = stacks
        .get_authorized(f.actor, true, stack.id)
        .await
        .unwrap();
    stacks
        .save_update_check(
            f.actor,
            true,
            &current,
            &state("sha256:new", "sha256:new").into(),
            None,
        )
        .await
        .unwrap();
    f.drain().await;
    f.resolved(event.id, true).await;
    f.pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn stack_redeploy_after_a_tag_moves_again_retires_the_obsolete_alert() {
    let f = Fixture::new().await;
    let stacks = PostgresStackRepository::new(f.pool.clone());
    let stack = f.web_stack(&stacks).await;
    let kind = "StackImageUpdateAvailable";
    f.rule(stack.id, kind).await;
    let info = json!({"Updates":[
        {"ServiceName":"web","ImageName":"web:latest","CurrentDigest":"sha256:old","LatestDigest":"sha256:intermediate"},
        {"ServiceName":"db","ImageName":"db:latest","CurrentDigest":"sha256:old","LatestDigest":"sha256:new"}
    ]});
    let (event, delayed) = f.event(stack.id, kind, "intermediate", info).await;
    stacks
        .save_update_check(
            f.actor,
            true,
            &stack,
            &state("sha256:new", "sha256:new").into(),
            None,
        )
        .await
        .unwrap();
    f.drain().await;
    let resolved = f.alerts.get_event(event.id).await.unwrap();
    assert!(resolved.resolved_at.is_some());
    assert_eq!(
        resolved.resolution_note.as_deref(),
        Some("Stack images updated after an image tag changed again.")
    );
    assert!(f.alerts.process_event(&delayed).await.unwrap().is_none());
    f.pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn stack_equivalent_content_resolves_only_after_all_advertised_images_match() {
    let f = Fixture::new().await;
    let stacks = PostgresStackRepository::new(f.pool.clone());
    let stack = f.web_stack(&stacks).await;
    let kind = "StackImageUpdateAvailable";
    f.rule(stack.id, kind).await;
    let (event, delayed) = f
        .event(stack.id, kind, "update", target("sha256:new", "sha256:new"))
        .await;
    for (db, resolved) in [("sha256:old", false), ("sha256:new", true)] {
        let current = stacks
            .get_authorized(f.actor, true, stack.id)
            .await
            .unwrap();
        let mut checked = state("sha256:platform", db);
        let StackUpdateState::WebEditor {
            recreate_stack_on_new_image_state,
        } = &mut checked
        else {
            unreachable!()
        };
        // The registry index differs, but the web service's platform content matches.
        recreate_stack_on_new_image_state.auto_update_states[0].update_available = false;
        stacks
            .save_update_check(f.actor, true, &current, &checked.into(), None)
            .await
            .unwrap();
        f.drain().await;
        f.resolved(event.id, resolved).await;
    }
    assert!(f.alerts.process_event(&delayed).await.unwrap().is_none());
    f.pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn stack_update_resolution_is_durable_exact_and_does_not_reopen() {
    let f = Fixture::new().await;
    let stacks = PostgresStackRepository::new(f.pool.clone());
    let stack = f.web_stack(&stacks).await;
    let rule = f.rule(stack.id, "StackImageUpdateAvailable").await;
    f.rule(stack.id, "StackAutoDeployFailed").await;
    let (old, delayed) = f
        .event(
            stack.id,
            "StackImageUpdateAvailable",
            "target-old",
            target("sha256:new", "sha256:new"),
        )
        .await;
    let (newer, newer_observation) = f
        .historical_event(&old, "target-newer", target("sha256:newer", "sha256:newer"))
        .await;
    let (failed, _) = f
        .event(stack.id, "StackAutoDeployFailed", "failed", json!({}))
        .await;
    f.alerts.acknowledge(f.actor, &[old.id]).await.unwrap();
    stacks
        .save_update_check(
            f.actor,
            true,
            &stack,
            &state("sha256:new", "sha256:old").into(),
            None,
        )
        .await
        .unwrap();
    f.drain().await;
    f.resolved(old.id, false).await; // A partial update cannot close an aggregate alert.
    assert!(
        stacks
            .save_update_check(
                f.actor,
                true,
                &stack,
                &state("sha256:new", "sha256:new").into(),
                None
            )
            .await
            .is_err()
    );
    f.drain().await;
    f.resolved(old.id, false).await; // Rejected CAS must not enqueue a clearing observation.
    let current = stacks
        .get_authorized(f.actor, true, stack.id)
        .await
        .unwrap();
    let StackUpdateState::WebEditor {
        recreate_stack_on_new_image_state: images,
    } = &current.stack_update_state
    else {
        unreachable!()
    };
    assert_eq!(images.auto_update_states[1].image_details, image_details());
    stacks
        .save_update_check(
            f.actor,
            true,
            &current,
            &state("sha256:new", "sha256:new").into(),
            None,
        )
        .await
        .unwrap();
    f.resolved(old.id, false).await; // Only the committed queue worker resolves it.
    f.alerts
        .update_rule(f.actor, rule, &json!({"status":"Disabled"}))
        .await
        .unwrap();
    let before = f.notifications.load(Ordering::SeqCst);
    f.drain().await;
    assert!(f.notifications.load(Ordering::SeqCst) > before);
    f.resolved(old.id, true).await;
    assert_eq!(
        f.alerts
            .get_event(old.id)
            .await
            .unwrap()
            .acknowledged_by_actor_id,
        Some(f.actor.value())
    );
    f.resolved(newer.id, false).await;
    f.resolved(failed.id, false).await;
    f.alerts
        .update_rule(f.actor, rule, &json!({"status":"Enabled"}))
        .await
        .unwrap();
    assert!(f.alerts.process_event(&delayed).await.unwrap().is_none());
    f.resolved(old.id, true).await;

    // A clearing observation can be delayed while the same target becomes
    // pending again (for example after a rollback). Preserve the new incident.
    let current = stacks
        .get_authorized(f.actor, true, stack.id)
        .await
        .unwrap();
    stacks
        .save_update_check(
            f.actor,
            true,
            &current,
            &state("sha256:newer", "sha256:newer").into(),
            None,
        )
        .await
        .unwrap();
    f.alerts
        .resolve(f.actor, &[newer.id], Some("Reviewed"))
        .await
        .unwrap();
    let current = stacks
        .get_authorized(f.actor, true, stack.id)
        .await
        .unwrap();
    stacks
        .save_update_check(
            f.actor,
            true,
            &current,
            &state("sha256:new", "sha256:new").into(),
            None,
        )
        .await
        .unwrap();
    let reopened = f
        .alerts
        .process_event(&newer_observation)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(reopened.id, newer.id);
    // PostgreSQL timestamps an event at transaction start. A transaction that
    // waited on a workload lock can predate the clearing observation even
    // though it inserts the new occurrence afterwards.
    sqlx::query("UPDATE alertevents SET createdat=CURRENT_TIMESTAMP-INTERVAL '1 hour' WHERE id=$1")
        .bind(reopened.id)
        .execute(&f.pool)
        .await
        .unwrap();
    f.drain().await;
    f.resolved(reopened.id, false).await;
    assert_eq!(
        f.alerts
            .get_event(newer.id)
            .await
            .unwrap()
            .resolution_note
            .as_deref(),
        Some("Reviewed")
    );
    f.pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn deployment_apply_resolves_only_its_installed_digest() {
    let f = Fixture::new().await;
    let deployments = PostgresDeploymentRepository::new(f.pool.clone());
    let deployment = f.deployment(&deployments).await;
    f.rule(deployment.id, "DeploymentImageUpdateAvailable")
        .await;
    let (old, delayed) = f
        .event(
            deployment.id,
            "DeploymentImageUpdateAvailable",
            "sha256:new",
            json!({"LatestImage":"sha256:new"}),
        )
        .await;
    let (newer, _) = f
        .historical_event(&old, "sha256:newer", json!({"LatestImage":"sha256:newer"}))
        .await;
    let claim = deployments
        .claim_apply(f.actor, true, deployment.id)
        .await
        .unwrap();
    deployments
        .fail_apply(f.actor, &claim, "Docker failed", None, &[])
        .await
        .unwrap();
    f.drain().await;
    f.resolved(old.id, false).await;
    let claim = deployments
        .claim_apply(f.actor, true, deployment.id)
        .await
        .unwrap();
    let result = citadel_deployments::RuntimeDeploymentResult {
        docker_container_id: format!("container-{}", Uuid::now_v7()),
        docker_image_id: "image".into(),
        state: citadel_deployments::RuntimeContainerState::Running,
        start_error: None,
    };
    deployments
        .complete_apply(f.actor, &claim, &result, Some("sha256:new"), &[])
        .await
        .unwrap();
    f.drain().await;
    f.resolved(old.id, true).await;
    f.resolved(newer.id, false).await;
    assert!(f.alerts.process_event(&delayed).await.unwrap().is_none());
    // Reconciliation can also verify an applied target. Failed and cancelled
    // checks must leave the pending alert untouched.
    for status in [
        Some(citadel_primitives::AutoUpdateStatus::UpdateAvailable),
        None,
        Some(citadel_primitives::AutoUpdateStatus::Failed),
        Some(citadel_primitives::AutoUpdateStatus::UpToDate),
    ] {
        let current = deployments
            .get_authorized(f.actor, true, deployment.id)
            .await
            .unwrap();
        let check = deployments
            .begin_update_check(f.actor, true, &current)
            .await
            .unwrap();
        let state = status.map(|status| citadel_primitives::AutoUpdateState {
            image_details: image_details(),
            status,
            ..citadel_primitives::AutoUpdateState::checked(
                if status == citadel_primitives::AutoUpdateStatus::UpdateAvailable {
                    "sha256:new"
                } else {
                    "sha256:newer"
                },
                "sha256:newer",
                Utc::now(),
            )
        });
        deployments
            .complete_update_check(&check, state.as_ref())
            .await
            .unwrap();
        let stored = deployments
            .get_authorized(f.actor, true, deployment.id)
            .await
            .unwrap()
            .resource
            .auto_update_state
            .unwrap();
        assert_eq!(
            stored.image_details,
            if status.is_none()
                || status == Some(citadel_primitives::AutoUpdateStatus::UpdateAvailable)
            {
                image_details()
            } else {
                vec![]
            }
        );
        f.drain().await;
        f.resolved(
            newer.id,
            status == Some(citadel_primitives::AutoUpdateStatus::UpToDate),
        )
        .await;
    }

    let (equivalent, delayed) = f
        .event(
            deployment.id,
            "DeploymentImageUpdateAvailable",
            "sha256:index",
            json!({"LatestImage":"sha256:index"}),
        )
        .await;
    for changed in [true, false] {
        let current = deployments
            .get_authorized(f.actor, true, deployment.id)
            .await
            .unwrap();
        let check = deployments
            .begin_update_check(f.actor, true, &current)
            .await
            .unwrap();
        let state = citadel_primitives::AutoUpdateState::compared_content(
            "sha256:newer",
            "sha256:index",
            changed,
            Utc::now(),
        );
        deployments
            .complete_update_check(&check, Some(&state))
            .await
            .unwrap();
        f.drain().await;
        f.resolved(equivalent.id, !changed).await;
    }
    assert!(f.alerts.process_event(&delayed).await.unwrap().is_none());
    f.pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn git_apply_resolves_matching_commit_but_not_newer_or_failed_update() {
    let f = Fixture::new().await;
    let repo = Uuid::now_v7();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/repo.git','Idle')")
        .bind(repo).bind(f.actor.value()).bind(repo.to_string()).execute(&f.pool).await.unwrap();
    let stacks = PostgresStackRepository::new(f.pool.clone());
    let stack=stacks.create(f.actor,true,&citadel_stacks::CreateStack {
        name:format!("git-updates-{}",Uuid::now_v7()),platform_id:f.platform,description:None,
        stack_source:citadel_stacks::StackSource::Git,
        spec:serde_json::from_value(json!({"$type":"Git","gitRepoId":repo,"branch":"main","composePaths":["compose.yml"]})).unwrap(),
        drift_policy:None,tag_ids:vec![],duplicate_source:None,
    }).await.unwrap();
    f.rule(stack.id, "StackGitUpdateAvailable").await;
    let (old, delayed) = f
        .event(
            stack.id,
            "StackGitUpdateAvailable",
            "commit-a",
            json!({"RemoteCommitSha":"a".repeat(40)}),
        )
        .await;
    let (newer, _) = f
        .historical_event(&old, "commit-b", json!({"RemoteCommitSha":"b".repeat(40)}))
        .await;
    let (blocked, delayed_blocked) = f
        .historical_event(
            &old,
            "broken",
            json!({"RemoteCommitSha":"d".repeat(40),"GitSourceUnavailable":true}),
        )
        .await;
    let claim = stacks
        .claim_apply(f.actor, true, stack.id, None, None)
        .await
        .unwrap();
    stacks
        .fail_apply(f.actor, &claim, "Git failed", false)
        .await
        .unwrap();
    f.drain().await;
    f.resolved(old.id, false).await;
    f.resolved(blocked.id, false).await;
    let claim = stacks
        .claim_apply(f.actor, true, stack.id, None, None)
        .await
        .unwrap();
    let source=serde_json::from_value(json!({"sourceType":"Git","gitRepositoryId":repo,"branch":"main","resolvedCommitSha":"a".repeat(40),"composePaths":["compose.yml"]})).unwrap();
    stacks
        .complete_apply(
            f.actor,
            &claim,
            &citadel_stacks::StackRuntimeResult {
                status: citadel_stacks::StackReleaseStatus::Healthy,
                messages: vec![],
            },
            &[],
            Some(&source),
            None,
        )
        .await
        .unwrap();
    f.drain().await;
    f.resolved(old.id, true).await;
    let recovered = f.alerts.get_event(blocked.id).await.unwrap();
    assert!(recovered.resolved_at.is_some());
    assert_eq!(
        recovered.resolution_note.as_deref(),
        Some("The unavailable Git revision is no longer pending.")
    );
    assert!(
        f.alerts
            .process_event(&delayed_blocked)
            .await
            .unwrap()
            .is_none()
    );
    f.resolved(newer.id, false).await;
    assert!(f.alerts.process_event(&delayed).await.unwrap().is_none());
    // A branch reset queues recovery. If the broken revision returns before
    // the queue drains, keep the same incident open until the next reset.
    let (recurring, _) = f
        .historical_event(&old, "recurring", delayed_blocked.info)
        .await;
    for pending in [false, true, false] {
        let view = stacks
            .get_authorized(f.actor, true, stack.id)
            .await
            .unwrap();
        let mut state = view.stack_update_state.clone();
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state: commit,
            ..
        } = &mut state
        else {
            unreachable!()
        };
        commit.last_checked_at = Utc::now();
        commit.remote_commit_sha = pending.then(|| "d".repeat(40));
        commit.change = pending.then_some(citadel_stacks::StackGitChange::UnsupportedSource);
        stacks
            .save_update_check(f.actor, true, &view, &state.into(), None)
            .await
            .unwrap();
        if pending {
            f.drain().await;
            f.resolved(recurring.id, false).await;
        }
    }
    f.drain().await;
    assert!(
        f.alerts
            .get_event(recurring.id)
            .await
            .unwrap()
            .resolved_at
            .is_some()
    );
    f.resolved(newer.id, false).await;
    f.pool.close().await;
}
