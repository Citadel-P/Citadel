use chrono::{Duration, Utc};
use citadel_adapters::persistence::postgres::alerts::PostgresAlertRepository;
use citadel_alerts::{
    AlertChannelConfiguration, AlertError, AlertEventFilter, AlertObservation, AlertRepository,
    AlertRuleConfiguration, NewAlertEvent,
};
use citadel_database::MigrationRunner;
use citadel_primitives::ActorId;
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use uuid::Uuid;

#[path = "alert_persistence/update_resolution.rs"]
mod update_resolution;

#[path = "alert_persistence/tag_filter.rs"]
mod tag_filter;

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn durable_observation_recovers_missed_wakes_and_does_not_evaluate_twice_after_ack_failure() {
    use citadel_adapters::persistence::postgres::alerts::observations::enqueue;
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    let resource = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    let store = PostgresAlertRepository::new(pool.clone()).with_entitlements(Arc::new(
        citadel_adapters::persistence::postgres::identity::authentication::store::StaticEntitlementService::new(true),
    ));
    let rule = store
        .create_rule(
            actor,
            &AlertRuleConfiguration {
                name: format!("durable-{resource}"),
                description: None,
                alert_type: "PlatformCpuHigh".into(),
                severity: citadel_alerts::AlertSeverity::Critical,
                cooldown_seconds: None,
                required_matches: Some(2),
                threshold: Some(80.0),
                status: citadel_alerts::AlertRuleStatus::Enabled,
                channel_ids: vec![],
                quiet_hours: vec![],
                limited_to: vec![json!({"resourceId":resource,"resourceType":"Platform"})],
            },
        )
        .await
        .unwrap();
    let observation = AlertObservation {
        alert_type: "PlatformCpuHigh".into(),
        info: json!({}),
        resource_id: resource,
        resource_name: "durable-probe".into(),
        resource_type: "Platform".into(),
        deduplication_component: "cpu".into(),
        observed_at: Utc::now(),
        value: Some(85.0),
        matched: true,
    };
    let mut tx = pool.begin().await.unwrap();
    enqueue(&mut tx, &observation).await.unwrap();
    tx.rollback().await.unwrap();
    assert!(
        !store
            .process_pending_observation(Uuid::now_v7())
            .await
            .unwrap()
    );
    // No listener exists when the transaction commits: persisted work must suffice.
    let mut tx = pool.begin().await.unwrap();
    enqueue(&mut tx, &observation).await.unwrap();
    tx.commit().await.unwrap();
    sqlx::raw_sql("CREATE FUNCTION audit_reject_observation_ack() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected ack failure'; END $$; CREATE TRIGGER audit_reject_ack BEFORE DELETE ON alertobservations FOR EACH ROW EXECUTE FUNCTION audit_reject_observation_ack();").execute(&pool).await.unwrap();
    assert!(
        store
            .process_pending_observation(Uuid::now_v7())
            .await
            .is_err()
    );
    let matches: i32 = sqlx::query_scalar(
        "SELECT consecutivematches FROM alertrulestates WHERE alertruleid=$1 AND resourceid=$2",
    )
    .bind(rule.id)
    .bind(resource)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(matches, 1);
    sqlx::raw_sql("DROP TRIGGER audit_reject_ack ON alertobservations; DROP FUNCTION audit_reject_observation_ack(); UPDATE alertobservations SET availableat=CURRENT_TIMESTAMP;").execute(&pool).await.unwrap();
    assert!(
        store
            .process_pending_observation(Uuid::now_v7())
            .await
            .unwrap()
    );
    let matches: i32 = sqlx::query_scalar(
        "SELECT consecutivematches FROM alertrulestates WHERE alertruleid=$1 AND resourceid=$2",
    )
    .bind(rule.id)
    .bind(resource)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(matches, 1, "retry must not count the observation twice");
    let mut tx = pool.begin().await.unwrap();
    enqueue(&mut tx, &observation).await.unwrap();
    tx.commit().await.unwrap();
    assert!(
        store
            .process_pending_observation(Uuid::now_v7())
            .await
            .unwrap()
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM alertevents WHERE alertruleid=$1 AND resourceid=$2",
    )
    .bind(rule.id)
    .bind(resource)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    sqlx::query("DELETE FROM alertrules WHERE id=$1")
        .bind(rule.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

// AlertService.ProcessAsync chooses the highest-severity matching rule before
// applying cooldown. A suppressed winner must not fall back to a lower rule.
#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn matching_rules_choose_one_severity_winner_without_cooldown_fallback() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&url)
        .await
        .unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    // Isolate the two competing rules from the seeded global Build failure rule.
    let builtin_ids: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE alertrules SET status='Disabled' WHERE type='BuildRunFailed' AND status='Enabled' AND createdbyactorid=$1 RETURNING id",
    ).bind(Uuid::from_u128(1)).fetch_all(&pool).await.unwrap();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    let store = PostgresAlertRepository::new(pool.clone()).with_entitlements(Arc::new(
        citadel_adapters::persistence::postgres::identity::authentication::store::StaticEntitlementService::new(true),
    ));
    let resource = Uuid::now_v7();
    let mut ids = Vec::new();
    for severity in ["Warning", "Critical"] {
        let rule = store
            .create_rule(
                actor,
                &AlertRuleConfiguration {
                    name: format!("severity-{severity}-{resource}"),
                    description: None,
                    alert_type: "BuildRunFailed".into(),
                    severity: severity.parse().unwrap(),
                    cooldown_seconds: Some(60),
                    required_matches: None,
                    threshold: None,
                    status: citadel_alerts::AlertRuleStatus::Enabled,
                    channel_ids: vec![],
                    quiet_hours: vec![],
                    limited_to: vec![json!({"resourceId":resource,"resourceType":"Build"})],
                },
            )
            .await
            .unwrap();
        ids.push(rule.id);
    }
    let observation = AlertObservation {
        alert_type: "BuildRunFailed".into(),
        info: json!({"HumanMessage":"Build failed."}),
        resource_id: resource,
        resource_name: "severity-test".into(),
        resource_type: "Build".into(),
        deduplication_component: "first".into(),
        observed_at: Utc::now(),
        value: None,
        matched: true,
    };
    let event = store.process_event(&observation).await.unwrap().unwrap();
    assert_eq!(event.alert_rule_id, ids[1]);
    let emitted: Vec<Uuid> =
        sqlx::query_scalar("SELECT alertruleid FROM alertevents WHERE alertruleid=ANY($1)")
            .bind(&ids)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        emitted,
        vec![ids[1]],
        "one observation must not emit lower-severity duplicates"
    );
    assert!(
        store
            .process_event(&AlertObservation {
                observed_at: observation.observed_at + Duration::seconds(1),
                deduplication_component: "second".into(),
                ..observation
            })
            .await
            .unwrap()
            .is_none()
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM alertevents WHERE alertruleid=ANY($1)")
            .bind(&ids)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        count, 1,
        "cooldown does not fall through to the Warning rule"
    );
    store.delete_rules(&ids).await.unwrap();
    sqlx::query("UPDATE alertrules SET status='Enabled' WHERE id=ANY($1)")
        .bind(&builtin_ids)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn alert_mutations_are_atomic_and_incidents_are_deduplicated() {
    let database_url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&database_url)
        .await
        .unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    let notifications = Arc::new(AtomicUsize::new(0));
    let changes = notifications.clone();
    let store = PostgresAlertRepository::new(pool.clone())
        .with_protector(std::sync::Arc::new(citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17;32]).unwrap()))
        .with_entitlements(Arc::new(
            citadel_adapters::persistence::postgres::identity::authentication::store::StaticEntitlementService::new(true),
        ))
        .with_change_notifier(Arc::new(move || {
            changes.fetch_add(1, Ordering::SeqCst);
        }));
    let channel = store
        .create_channel(
            actor,
            &AlertChannelConfiguration {
                name: format!("execution-channel-{}", Uuid::now_v7().simple()),
                alert_destination: "Generic".into(),
                url: "https://alerts.example.test/hook".into(),
                is_active: true,
            },
        )
        .await
        .unwrap();

    let input = |channel_ids| AlertRuleConfiguration {
        name: format!("execution-rule-{}", Uuid::now_v7().simple()),
        description: None,
        alert_type: "BuildRunFailed".into(),
        severity: citadel_alerts::AlertSeverity::Critical,
        cooldown_seconds: Some(60),
        required_matches: None,
        threshold: None,
        status: citadel_alerts::AlertRuleStatus::Enabled,
        channel_ids,
        limited_to: vec![],
        quiet_hours: vec![],
    };
    assert!(matches!(
        store.create_rule(actor, &input(vec![Uuid::now_v7()])).await,
        Err(AlertError::Validation(_))
    ));
    let rule = store
        .create_rule(actor, &input(vec![channel.id]))
        .await
        .unwrap();
    let event = NewAlertEvent {
        alert_rule_id: rule.id,
        alert_type: rule.alert_type.clone(),
        severity: rule.severity,
        info: json!({"humanMessage":"Build failed."}),
        resource_id: Some(Uuid::now_v7()),
        resource_name: "build".into(),
        resource_type: "Build".into(),
        deduplication_key: format!("execution-incident-{}", Uuid::now_v7()),
    };
    let mut delivery_wake = sqlx::postgres::PgListener::connect_with(&pool)
        .await
        .unwrap();
    delivery_wake
        .listen(citadel_runtime::RuntimeSignal::AlertDelivery.channel())
        .await
        .unwrap();
    let raised = store.raise(&event).await.unwrap().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), delivery_wake.recv())
        .await
        .expect("enqueue commits a worker wakeup")
        .unwrap();
    assert!(store.raise(&event).await.unwrap().is_none());
    assert_eq!(
        notifications.load(Ordering::SeqCst),
        1,
        "deduplicated incidents do not notify twice"
    );
    let owner = Uuid::now_v7();
    let (left, right) = tokio::join!(
        store.claim_delivery(owner, Utc::now() - Duration::minutes(2)),
        store.claim_delivery(owner, Utc::now() - Duration::minutes(2))
    );
    let claims = [left.unwrap(), right.unwrap()];
    assert_eq!(claims.iter().filter(|claim| claim.is_some()).count(), 1);
    let claim = claims.into_iter().flatten().next().unwrap();
    assert_eq!(claim.event.id, raised.id);
    assert_eq!(claim.channel_id, channel.id);
    assert_eq!(claim.url.unwrap(), "https://alerts.example.test/hook");
    let claimed_at: chrono::DateTime<Utc> =
        sqlx::query_scalar("SELECT claimedat FROM alertdeliveryoutbox WHERE id=$1")
            .bind(claim.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let stale_deadline = store
        .next_delivery_deadline(Duration::minutes(2))
        .await
        .unwrap()
        .unwrap();
    assert!(
        (stale_deadline - (claimed_at + Duration::minutes(2)))
            .num_seconds()
            .abs()
            <= 1
    );
    sqlx::query("UPDATE alertdeliveryoutbox SET claimedat=now()-interval '3 minutes' WHERE id=$1")
        .bind(claim.id)
        .execute(&pool)
        .await
        .unwrap();
    let recovery_owner = Uuid::now_v7();
    let recovered = store
        .claim_delivery(recovery_owner, Utc::now() - Duration::minutes(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        recovered.id, claim.id,
        "expired delivery claims are recoverable"
    );
    let retry_at = Utc::now() + Duration::seconds(45);
    assert!(
        store
            .retry_delivery(
                recovered.id,
                recovery_owner,
                retry_at,
                false,
                "temporary failure"
            )
            .await
            .unwrap()
    );
    let next_deadline = store
        .next_delivery_deadline(Duration::minutes(2))
        .await
        .unwrap()
        .unwrap();
    assert!((next_deadline - retry_at).num_seconds().abs() <= 1);
    sqlx::query("UPDATE alertdeliveryoutbox SET nextattemptat=now() WHERE id=$1")
        .bind(claim.id)
        .execute(&pool)
        .await
        .unwrap();
    // A damaged URL must not break the catalog or leave a claim stuck in Delivering.
    sqlx::query("UPDATE alertchannels SET url='broken-test-envelope' WHERE id=$1")
        .bind(channel.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .list_rules(actor, true)
            .await
            .unwrap()
            .iter()
            .any(|r| r.rule.id == rule.id)
    );
    store.get_channel(channel.id).await.unwrap();
    let worker = citadel_alerts::AlertDeliveryService::new(
        Arc::new(store.clone()),
        Arc::new(
            citadel_adapters::external::alerts::shoutrrr::ShoutrrrAlertDelivery::new(
                "/unused-shoutrrr",
                std::time::Duration::from_secs(1),
            ),
        ),
    );
    assert!(
        worker
            .process_one(&tokio_util::sync::CancellationToken::new())
            .await
            .unwrap()
    );
    let error: String = sqlx::query_scalar(
        "SELECT lasterror FROM alertdeliveryoutbox WHERE id=$1 AND status='Pending' AND claimowner IS NULL AND attemptcount=2",
    )
    .bind(claim.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(error.contains("stored credential"));
    assert!(!error.contains("broken-test-envelope"));
    store
        .update_channel(
            channel.id,
            &json!({"url":"https://alerts.example.test/replaced"}),
        )
        .await
        .unwrap();
    sqlx::query("UPDATE alertdeliveryoutbox SET nextattemptat=now() WHERE id=$1")
        .bind(claim.id)
        .execute(&pool)
        .await
        .unwrap();
    let retried = store
        .claim_delivery(owner, Utc::now() - Duration::minutes(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retried.attempt_count, 2);
    assert_eq!(retried.url.unwrap(), "https://alerts.example.test/replaced");
    assert!(store.complete_delivery(retried.id, owner).await.unwrap());
    let pending: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM alertdeliveryoutbox WHERE alerteventid=$1")
            .bind(raised.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pending, 0);

    let evaluated_rule = store
        .create_rule(
            actor,
            &AlertRuleConfiguration {
                name: format!("execution-evaluated-rule-{}", Uuid::now_v7().simple()),
                description: None,
                alert_type: "EvaluationProbe".into(),
                severity: citadel_alerts::AlertSeverity::Warning,
                cooldown_seconds: Some(60),
                required_matches: None,
                threshold: None,
                status: citadel_alerts::AlertRuleStatus::Enabled,
                channel_ids: vec![channel.id],
                limited_to: vec![],
                quiet_hours: vec![],
            },
        )
        .await
        .unwrap();
    let observed_resource = Uuid::now_v7();
    let observation = AlertObservation {
        alert_type: "EvaluationProbe".into(),
        info: json!({"HumanMessage":"Evaluation matched."}),
        resource_id: observed_resource,
        resource_name: "probe".into(),
        resource_type: "Build".into(),
        deduplication_component: "first".into(),
        observed_at: Utc::now(),
        value: None,
        matched: true,
    };
    let evaluated = store.process_event(&observation).await.unwrap().unwrap();
    assert_eq!(evaluated.alert_rule_id, evaluated_rule.id);
    let within_cooldown = AlertObservation {
        deduplication_component: "different-incident".into(),
        observed_at: observation.observed_at + Duration::seconds(1),
        ..observation
    };
    assert!(
        store
            .process_event(&within_cooldown)
            .await
            .unwrap()
            .is_none()
    );
    let evaluated_claim = store
        .claim_delivery(owner, Utc::now() - Duration::minutes(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(evaluated_claim.event.id, evaluated.id);
    assert!(
        store
            .complete_delivery(evaluated_claim.id, owner)
            .await
            .unwrap()
    );
    // Exercise this rule's two-match threshold independently from the seeded
    // Critical CPU rule, which correctly wins during normal combined evaluation.
    let cpu_builtin_ids: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE alertrules SET status='Disabled' WHERE type='PlatformCpuHigh' AND status='Enabled' AND createdbyactorid=$1 RETURNING id",
    ).bind(Uuid::from_u128(1)).fetch_all(&pool).await.unwrap();
    let threshold_rule = store
        .create_rule(
            actor,
            &AlertRuleConfiguration {
                name: format!("execution-threshold-rule-{}", Uuid::now_v7().simple()),
                description: None,
                alert_type: "PlatformCpuHigh".into(),
                severity: citadel_alerts::AlertSeverity::Warning,
                cooldown_seconds: None,
                required_matches: Some(2),
                threshold: Some(80.0),
                status: citadel_alerts::AlertRuleStatus::Enabled,
                channel_ids: vec![],
                limited_to: vec![],
                quiet_hours: vec![],
            },
        )
        .await
        .unwrap();
    let metric = AlertObservation {
        alert_type: "PlatformCpuHigh".into(),
        info: json!({"HumanMessage":"CPU is high."}),
        resource_id: observed_resource,
        resource_name: "probe".into(),
        resource_type: "Platform".into(),
        deduplication_component: "utilization".into(),
        observed_at: Utc::now(),
        value: Some(90.0),
        matched: true,
    };
    let before = notifications.load(Ordering::SeqCst);
    assert!(store.process_event(&metric).await.unwrap().is_none());
    assert_eq!(notifications.load(Ordering::SeqCst), before);
    let threshold_event = store
        .process_event(&AlertObservation {
            observed_at: metric.observed_at + Duration::seconds(1),
            ..metric.clone()
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(threshold_event.alert_rule_id, threshold_rule.id);
    assert_eq!(notifications.load(Ordering::SeqCst), before + 1);
    assert!(
        store
            .process_event(&AlertObservation {
                observed_at: metric.observed_at + Duration::seconds(2),
                value: Some(10.0),
                ..metric
            })
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store.get_event(threshold_event.id).await.unwrap().status,
        citadel_alerts::AlertEventStatus::Resolved
    );
    assert_eq!(
        notifications.load(Ordering::SeqCst),
        before + 2,
        "automatic resolution also notifies"
    );
    store.acknowledge(actor, &[raised.id]).await.unwrap();
    assert_eq!(
        store.get_event(raised.id).await.unwrap().status,
        citadel_alerts::AlertEventStatus::Acknowledged
    );
    store
        .resolve(actor, &[raised.id], Some("recovered"))
        .await
        .unwrap();
    assert_eq!(
        store.get_event(raised.id).await.unwrap().status,
        citadel_alerts::AlertEventStatus::Resolved
    );
    assert_eq!(
        store
            .list_events(
                actor,
                true,
                &AlertEventFilter {
                    page: 1,
                    page_size: 10,
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .total_count,
        3
    );

    // AlertService.ProcessAsync: a license downgrade skips custom rules, but
    // built-in rules continue. Reconstruct the store to exercise persisted state.
    let free_store = PostgresAlertRepository::new(pool.clone()).with_entitlements(Arc::new(
        citadel_adapters::persistence::postgres::identity::authentication::store::StaticEntitlementService::new(false),
    ));
    let after_downgrade = AlertObservation {
        deduplication_component: "after-downgrade".into(),
        observed_at: within_cooldown.observed_at + Duration::minutes(2),
        ..within_cooldown
    };
    assert!(
        free_store
            .process_event(&after_downgrade)
            .await
            .unwrap()
            .is_none()
    );
    let state_time: chrono::DateTime<Utc> = sqlx::query_scalar(
        "SELECT lasttriggeredat FROM alertrulestates WHERE alertruleid=$1 AND resourceid=$2",
    )
    .bind(evaluated_rule.id)
    .bind(observed_resource)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(state_time < after_downgrade.observed_at);
    sqlx::query("UPDATE alertrules SET createdbyactorid=$2 WHERE id=$1")
        .bind(evaluated_rule.id)
        .bind(Uuid::from_u128(1))
        .execute(&pool)
        .await
        .unwrap();
    // This fixture edits configuration directly; production mutations publish
    // committed invalidation. Simulate receipt of that notification here.
    free_store.invalidate_configuration();
    let builtin = free_store
        .process_event(&after_downgrade)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(builtin.alert_rule_id, evaluated_rule.id);
    sqlx::query("UPDATE alertrules SET createdbyactorid=$2 WHERE id=$1")
        .bind(evaluated_rule.id)
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();

    let missing = Uuid::now_v7();
    assert!(matches!(
        store.delete_channels(&[channel.id, missing]).await,
        Err(AlertError::NotFound)
    ));
    assert_eq!(store.get_channel(channel.id).await.unwrap().id, channel.id);
    assert!(matches!(
        store.delete_rules(&[rule.id, missing]).await,
        Err(AlertError::NotFound)
    ));
    assert_eq!(store.get_rule(rule.id).await.unwrap().id, rule.id);

    store
        .delete_rules(&[rule.id, evaluated_rule.id, threshold_rule.id])
        .await
        .unwrap();
    sqlx::query("UPDATE alertrules SET status='Enabled' WHERE id=ANY($1)")
        .bind(&cpu_builtin_ids)
        .execute(&pool)
        .await
        .unwrap();
    store.delete_channels(&[channel.id]).await.unwrap();
    // Audit history intentionally retains its actor after resource deletion.
    // Remove this fixture's audit rows before deleting its synthetic actor.
    let audit_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE createdbyactorid=$1 AND eventtype='AlertRuleCreated'",
    ).bind(actor.value()).fetch_one(&pool).await.unwrap();
    assert_eq!(audit_count, 3);
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn threshold_job_policy_requires_fresh_matches_and_respects_suppression_and_severity() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    let store = PostgresAlertRepository::new(pool.clone()).with_entitlements(Arc::new(
        citadel_adapters::persistence::postgres::identity::authentication::store::StaticEntitlementService::new(true),
    ));
    let builtins:Vec<Uuid>=sqlx::query_scalar("UPDATE alertrules SET status='Disabled' WHERE type='PlatformCpuHigh' AND status='Enabled' RETURNING id").fetch_all(&pool).await.unwrap();
    for case in [
        "matches", "broken", "below", "resolved", "disabled", "scope", "quiet", "severity",
    ] {
        let resource = Uuid::now_v7();
        let rule=store.create_rule(actor,&AlertRuleConfiguration {
            name:format!("parity-{case}-{resource}"),description:None,alert_type:"PlatformCpuHigh".into(),severity: citadel_alerts::AlertSeverity::Warning,cooldown_seconds:Some(60),required_matches:Some(if case=="severity" {1} else {3}),threshold:Some(80.0),status:if case=="disabled" {citadel_alerts::AlertRuleStatus::Disabled} else {citadel_alerts::AlertRuleStatus::Enabled},channel_ids:vec![],
            limited_to:vec![json!({"resourceId":if case=="scope" {Uuid::now_v7()} else {resource},"resourceType":"Platform"})],
            quiet_hours:if case=="quiet" {vec![json!({"$type":"Daily","timezone":"UTC","startTime":"00:00:00","endTime":"23:59:59"})]} else {vec![]},
        }).await.unwrap();
        let critical = if case == "severity" {
            Some(
                store
                    .create_rule(
                        actor,
                        &AlertRuleConfiguration {
                            name: format!("critical-{resource}"),
                            description: None,
                            alert_type: "PlatformCpuHigh".into(),
                            severity: citadel_alerts::AlertSeverity::Critical,
                            cooldown_seconds: Some(60),
                            required_matches: Some(1),
                            threshold: Some(95.0),
                            status: citadel_alerts::AlertRuleStatus::Enabled,
                            channel_ids: vec![],
                            limited_to: vec![
                                json!({"resourceId":resource,"resourceType":"Platform"}),
                            ],
                            quiet_hours: vec![],
                        },
                    )
                    .await
                    .unwrap(),
            )
        } else {
            None
        };
        let values: Vec<f64> = match case {
            "broken" => vec![90., 90., 10., 90., 90.],
            "resolved" => vec![90., 90., 90., 10., 10.],
            "below" => vec![10., 20., 30.],
            "severity" => vec![85., 99.],
            _ => vec![90., 90., 90., 90.],
        };
        let mut events = vec![];
        let mut healthy_state = None;
        for (index, value) in values.into_iter().enumerate() {
            let observation = AlertObservation {
                alert_type: "PlatformCpuHigh".into(),
                info: json!({"HumanMessage":"threshold fixture"}),
                resource_id: resource,
                resource_name: case.into(),
                resource_type: "Platform".into(),
                deduplication_component: "utilization".into(),
                observed_at: Utc::now() + Duration::seconds(index as i64),
                value: Some(value),
                matched: true,
            };
            if let Some(event) = store.process_event(&observation).await.unwrap() {
                events.push(event.alert_rule_id);
            }
            if case == "matches" && index == 2 {
                let consecutive:i32=sqlx::query_scalar("SELECT consecutivematches FROM alertrulestates WHERE alertruleid=$1 AND resourceid=$2").bind(rule.id).bind(resource).fetch_one(&pool).await.unwrap();
                assert_eq!(consecutive, 0, "a trigger consumes its consecutive matches");
            }
            if case == "below" || (case == "resolved" && index >= 3) {
                let state: (String, i32, Option<chrono::DateTime<Utc>>) = sqlx::query_as(
                    "SELECT xmin::text,consecutivematches,lasttriggeredat FROM alertrulestates WHERE alertruleid=$1 AND resourceid=$2",
                ).bind(rule.id).bind(resource).fetch_one(&pool).await.unwrap();
                assert_eq!(state.1, 0);
                if let Some(previous) = &healthy_state {
                    assert_eq!(
                        &state, previous,
                        "healthy repeats must preserve the tuple and cooldown timestamp"
                    );
                }
                healthy_state = Some(state);
                let open: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM alertevents WHERE alertruleid=$1 AND resourceid=$2 AND resolvedat IS NULL",
                ).bind(rule.id).bind(resource).fetch_one(&pool).await.unwrap();
                assert_eq!(
                    open, 0,
                    "a healthy sample still resolves an incident whose counter was already reset"
                );
            }
        }
        match case {
            "matches" | "resolved" => assert_eq!(
                events,
                vec![rule.id],
                "three high samples create exactly one incident"
            ),
            "severity" => assert_eq!(
                events,
                vec![rule.id, critical.as_ref().unwrap().id],
                "lower severity fires when higher threshold does not match; only critical fires when both match"
            ),
            _ => assert!(events.is_empty(), "unexpected alert for {case}"),
        }
        let mut ids = vec![rule.id];
        if let Some(critical) = critical {
            ids.push(critical.id);
        }
        store.delete_rules(&ids).await.unwrap();
    }
    sqlx::query("UPDATE alertrules SET status='Enabled' WHERE id=ANY($1)")
        .bind(builtins)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM activityevents WHERE createdbyactorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn recurring_offline_observations_survive_cooldown_and_expose_responsible_actor() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let store = PostgresAlertRepository::new(pool.clone()).with_protector(Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    ));
    let actor = ActorId::new(Uuid::now_v7());
    let resource = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO users(id,actorid,name,createdbyactorid) VALUES($1,$1,'Alert reviewer',$1)",
    )
    .bind(actor.value())
    .execute(&pool)
    .await
    .unwrap();
    let mut observation = AlertObservation {
        alert_type: "PlatformUnreachable".into(),
        info: json!({"HumanMessage":"Offline"}),
        resource_id: resource,
        resource_name: "offline-recheck".into(),
        resource_type: "Platform".into(),
        deduplication_component: "inventory".into(),
        observed_at: Utc::now(),
        value: None,
        matched: true,
    };
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES ($1,$1::text,'Agent',0,0,0,$1::text,0,'{}','Disabled',0)")
        .bind(resource).execute(&pool).await.unwrap();
    assert!(store.process_event(&observation).await.unwrap().is_none());
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(resource)
        .execute(&pool)
        .await
        .unwrap();
    let first = store.process_event(&observation).await.unwrap().unwrap();
    let channel = store
        .create_channel(
            actor,
            &AlertChannelConfiguration {
                name: format!("paused-{resource}"),
                alert_destination: "Generic".into(),
                url: "https://alerts.example.test/hook".into(),
                is_active: true,
            },
        )
        .await
        .unwrap();
    let delivery = Uuid::now_v7();
    sqlx::query("INSERT INTO alertdeliveryoutbox(id,alerteventid,alertchannelid,nextattemptat) VALUES ($1,$2,$3,'-infinity')")
        .bind(delivery).bind(first.id).bind(channel.id).execute(&pool).await.unwrap();
    sqlx::query("UPDATE platforms SET status='Maintenance' WHERE id=$1")
        .bind(resource)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .claim_delivery(Uuid::now_v7(), Utc::now() - Duration::minutes(2))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM alertdeliveryoutbox WHERE id=$1)"
        )
        .bind(delivery)
        .fetch_one(&pool)
        .await
        .unwrap()
    );
    sqlx::query("UPDATE platforms SET status='Online' WHERE id=$1")
        .bind(resource)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(first.actor_id, None);
    store.acknowledge(actor, &[first.id]).await.unwrap();
    let acknowledged = store.get_event(first.id).await.unwrap();
    assert_eq!(acknowledged.actor_id, Some(actor.value()));
    assert_eq!(acknowledged.actor_name.as_deref(), Some("Alert reviewer"));
    assert_eq!(acknowledged.actor_type.as_deref(), Some("User"));

    observation.observed_at += Duration::seconds(20);
    observation.matched = false;
    store.process_event(&observation).await.unwrap();
    let recovered = store.get_event(first.id).await.unwrap();
    assert_eq!(recovered.status, citadel_alerts::AlertEventStatus::Resolved);
    assert_eq!(recovered.resolved_by_actor_id, Some(Uuid::from_u128(1)));
    assert_eq!(recovered.actor_name.as_deref(), Some("System"));
    assert_eq!(recovered.actor_type.as_deref(), Some("System"));
    // Existing automatic resolutions must not attribute resolution to their acknowledger.
    sqlx::query("UPDATE alertevents SET resolvedbyactorid=NULL WHERE id=$1")
        .bind(first.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_event(first.id)
            .await
            .unwrap()
            .actor_name
            .as_deref(),
        Some("System")
    );

    observation.observed_at += Duration::seconds(20);
    observation.matched = true;
    assert!(store.process_event(&observation).await.unwrap().is_none());
    observation.observed_at += Duration::minutes(10);
    let second = store.process_event(&observation).await.unwrap().unwrap();
    assert_ne!(first.id, second.id);
    observation.observed_at += Duration::seconds(30);
    assert!(
        store.process_event(&observation).await.unwrap().is_none(),
        "rechecks do not duplicate an open incident"
    );
    store.resolve(actor, &[second.id], None).await.unwrap();
    let page = store
        .list_events(
            actor,
            true,
            &AlertEventFilter {
                resource_id: Some(resource),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let resolved = page
        .items
        .iter()
        .find(|event| event.id == second.id)
        .unwrap();
    assert_eq!(resolved.actor_id, Some(actor.value()));
    assert_eq!(resolved.actor_name.as_deref(), Some("Alert reviewer"));
    assert_eq!(resolved.actor_type.as_deref(), Some("User"));
    store.delete_channels(&[channel.id]).await.unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(resource)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM alertevents WHERE resourceid=$1")
        .bind(resource)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM alertrulestates WHERE resourceid=$1")
        .bind(resource)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE actorid=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
}

#[path = "alert_persistence/instance_updates.rs"]
mod instance_updates;

#[path = "alert_persistence/platform_flush.rs"]
mod platform_flush;
#[path = "alert_persistence/platform_replay.rs"]
mod platform_replay;
