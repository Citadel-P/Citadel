use super::evidence::{covers, snapshots};
use crate::{Outcome, Run, Step, Targets};
use chrono::Utc;
use citadel_backups::{
    BackupRun, BackupRunItem, BackupRunItemStatus, BackupRunStatus, BackupSnapshotAvailability,
    policies::read_models::{BackupPreviewResource, BackupSourcePreview, BackupVolumePreview},
    spec::BackupSourceSpec,
};
use citadel_primitives::{ActorId, PlatformStatus};
use uuid::Uuid;

fn run() -> Run {
    Run {
        id: Uuid::now_v7(),
        actor: ActorId::new(Uuid::now_v7()),
        targets: Targets {
            stack: Uuid::now_v7(),
            policy: Uuid::now_v7(),
            rules: crate::OutcomeRules {
                failure: Some(Uuid::now_v7()),
                ..Default::default()
            },
        },
        stack_version: 2,
        policy_version: 4,
        version: 1,
        step: Step::Backup,
        outcome: Outcome::Running,
        cancel_requested: false,
        backup: Some(Uuid::now_v7()),
        snapshots: vec![],
        operation: None,
        release: None,
        health_after: None,
        healthy_at: None,
        failed_step: None,
        reason: None,
        alert_status: None,
        alert_event_id: None,
        started_at: Utc::now(),
        finished_at: None,
    }
}

#[test]
fn only_complete_warning_free_snapshots_with_unchanged_coverage_allow_deployment() {
    let r = run();
    let platform = Uuid::now_v7();
    let item = BackupRunItem {
        id: Uuid::now_v7(),
        backup_run_id: r.backup.unwrap(),
        platform_id: platform,
        volume_name: "data".into(),
        host_path: None,
        docker_node_id: None,
        node_hostname: None,
        status: BackupRunItemStatus::Succeeded,
        restic_snapshot_id: Some("snapshot".into()),
        parent_snapshot_id: None,
        files_processed: None,
        bytes_processed: None,
        bytes_added: None,
        started_at: None,
        completed_at: Some(Utc::now()),
        exit_code: Some(0),
        error_code: None,
        error_message: None,
    };
    let mut b = BackupRun {
        id: r.backup.unwrap(),
        backup_policy_id: r.targets.policy,
        policy_name_snapshot: "policy".into(),
        backup_repository_id: Uuid::now_v7(),
        repository_type_snapshot: "FileSystem".into(),
        source_snapshot: BackupSourceSpec::Stack {
            stack_id: r.targets.stack,
        },
        trigger: "Manual".into(),
        status: BackupRunStatus::Succeeded,
        snapshot_availability: BackupSnapshotAvailability::Available,
        restic_snapshot_id: None,
        parent_snapshot_id: None,
        files_processed: None,
        bytes_processed: None,
        bytes_added: None,
        warnings: vec![],
        queued_at: Utc::now(),
        started_at: None,
        completed_at: Some(Utc::now()),
        exit_code: Some(0),
        error_code: None,
        error_message: None,
        triggered_by_actor_id: r.actor.value(),
        items: vec![item],
    };
    let mut preview = BackupSourcePreview {
        resource: BackupPreviewResource::Stack {
            id: r.targets.stack,
            name: "stack".into(),
        },
        platform_id: platform,
        platform_name: "local".into(),
        platform_status: PlatformStatus::Online,
        volumes: vec![BackupVolumePreview {
            name: "data".into(),
            kind: "DockerVolume".into(),
            is_external: false,
            is_shared: false,
            has_backup_coverage: true,
            docker_node_id: None,
            node_hostname: None,
        }],
        warnings: vec![],
    };
    assert_eq!(snapshots(&b, &r).unwrap(), ["snapshot"]);
    assert!(covers(&b, &preview));
    b.items[0].completed_at = None;
    assert!(snapshots(&b, &r).is_none());
    b.items[0].completed_at = Some(Utc::now());
    b.items[0].exit_code = Some(3);
    assert!(snapshots(&b, &r).is_none());
    b.items[0].exit_code = Some(0);
    let mut second = b.items[0].clone();
    second.volume_name = "other".into();
    b.items.push(second);
    preview.volumes.push(BackupVolumePreview {
        name: "data".into(),
        kind: "DockerVolume".into(),
        is_external: false,
        is_shared: false,
        has_backup_coverage: true,
        docker_node_id: None,
        node_hostname: None,
    });
    assert!(!covers(&b, &preview));
    preview.volumes[1].name = "other".into();
    assert!(covers(&b, &preview));
    preview.resource = BackupPreviewResource::Stack {
        id: Uuid::now_v7(),
        name: "stack".into(),
    };
    assert!(!covers(&b, &preview));
    preview.resource = BackupPreviewResource::Stack {
        id: r.targets.stack,
        name: "stack".into(),
    };
    preview.volumes[0].name = "replaced".into();
    assert!(!covers(&b, &preview));
    b.warnings.push("partial".into());
    assert!(snapshots(&b, &r).is_none());
    b.warnings.clear();
    b.snapshot_availability = BackupSnapshotAvailability::Expired;
    assert!(snapshots(&b, &r).is_none());
    b.snapshot_availability = BackupSnapshotAvailability::Available;
    let mut other = r.clone();
    other.backup = Some(Uuid::now_v7());
    assert!(snapshots(&b, &other).is_none());
    b.items[0].status = BackupRunItemStatus::Failed;
    assert!(snapshots(&b, &r).is_none());
    b.items[0].status = BackupRunItemStatus::Succeeded;
    b.items[0].restic_snapshot_id = None;
    assert!(snapshots(&b, &r).is_none());
}

#[test]
fn selects_only_the_terminal_outcome_and_links_the_exact_run() {
    let mut r = run();
    assert!(r.selected_rule().is_none());
    let failure = r.targets.rules.failure.unwrap();
    r.block("No snapshot.");
    assert_eq!(r.selected_rule(), Some(failure));
    assert_eq!(r.failed_step, Some(Step::Backup));
    let observation = r.observation(
        "counter".into(),
        r.outcome.alert_type().unwrap(),
        Utc::now(),
    );
    assert_eq!(observation.alert_type, "WorkflowFailed");
    assert!(
        observation.info["HumanMessage"]
            .as_str()
            .unwrap()
            .contains("counter")
    );
    assert_eq!(observation.info["WorkflowRunId"], r.id.to_string());
    assert_eq!(observation.resource_id, r.targets.stack);
    for outcome in [Outcome::Cancelled, Outcome::Succeeded, Outcome::Unconfirmed] {
        r.outcome = outcome;
        assert!(r.selected_rule().is_none());
    }
}

#[test]
fn retry_requires_the_reviewed_versions_and_targets() {
    let r = run();
    assert!(r.matches_request(r.targets, 2, 4));
    assert!(!r.matches_request(r.targets, 3, 4));
    assert!(!r.matches_request(r.targets, 2, 5));
    assert!(!r.matches_request(
        Targets {
            rules: crate::OutcomeRules {
                failure: Some(Uuid::now_v7()),
                ..Default::default()
            },
            ..r.targets
        },
        2,
        4
    ));
}

#[test]
fn stopping_at_a_boundary_preserves_a_known_failure_and_successful_children() {
    let mut r = run();
    assert!(r.awaiting_child());
    r.step = Step::Deploy;
    assert!(!r.awaiting_child());
    r.operation = Some("operation".into());
    assert!(r.awaiting_child());
    let mut failed = r.clone();
    failed.block("Apply failed.");
    assert!(!failed.awaiting_child());
    failed.stop_remaining();
    assert_eq!(failed.outcome, Outcome::Failed);
    assert_eq!(failed.failed_step, Some(Step::Deploy));
    failed.deny_execution();
    assert_eq!(failed.reason.as_deref(), Some("Apply failed."));
    r.step = Step::Health;
    assert!(!r.awaiting_child());
    r.stop_remaining();
    assert_eq!(r.outcome, Outcome::Cancelled);
    assert!(r.failed_step.is_none());
}

#[test]
fn notification_summaries_follow_the_committed_workflow_boundary() {
    let mut r = run();
    r.outcome = Outcome::Cancelled;
    let observe = |run: &Run| {
        run.observation(
            "counter".into(),
            run.outcome.alert_type().unwrap(),
            run.started_at + chrono::Duration::milliseconds(12500),
        )
        .info
    };
    let backup = observe(&r);
    assert_eq!(backup["DurationMs"], 12500);
    assert_eq!(backup["Summary"], "Backup cancelled. Deployment skipped.");
    r.backup = None;
    assert_eq!(
        observe(&r)["Summary"],
        "Cancelled before backup. Deployment skipped."
    );
    r.step = Step::Deploy;
    r.snapshots = vec!["snapshot".into()];
    assert_eq!(
        observe(&r)["Summary"],
        "Backup completed. Deployment cancelled before it started."
    );
    r.block("Stack Apply was not admitted.");
    assert_eq!(
        observe(&r)["Summary"],
        "Backup completed. Stack Apply was not admitted."
    );
    r.outcome = Outcome::Unconfirmed;
    r.reason = Some("Deployment outcome unknown.".into());
    assert_eq!(
        observe(&r)["Summary"],
        "Backup completed. Deployment outcome unknown."
    );
    r.step = Step::Health;
    r.outcome = Outcome::Cancelled;
    r.health_after = Some(r.started_at);
    r.failed_step = None;
    r.reason = None;
    assert_eq!(
        observe(&r)["Summary"],
        "Backup and deployment completed. Health verification cancelled."
    );
    r.block("Release superseded.");
    assert_eq!(
        observe(&r)["Summary"],
        "Backup and deployment completed. Release superseded."
    );
}
