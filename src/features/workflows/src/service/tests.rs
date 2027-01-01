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
        plan: None,
        cursor: 0,
        children: Default::default(),
        resume_at: None,
        id: Uuid::now_v7(),
        actor: ActorId::new(Uuid::now_v7()),
        targets: Targets {
            stack: Some(Uuid::now_v7()),
            policy: Some(Uuid::now_v7()),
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
        backup_policy_id: r.targets.policy.unwrap(),
        policy_name_snapshot: "policy".into(),
        backup_repository_id: Uuid::now_v7(),
        repository_type_snapshot: "FileSystem".into(),
        source_snapshot: BackupSourceSpec::Stack {
            stack_id: r.targets.stack.unwrap(),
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
            id: r.targets.stack.unwrap(),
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
        id: r.targets.stack.unwrap(),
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
    let observation = r
        .observation(
            "counter".into(),
            r.outcome.alert_type().unwrap(),
            Utc::now(),
        )
        .unwrap();
    assert_eq!(observation.alert_type, "WorkflowFailed");
    assert!(
        observation.info["HumanMessage"]
            .as_str()
            .unwrap()
            .contains("counter")
    );
    assert_eq!(observation.info["WorkflowRunId"], r.id.to_string());
    assert_eq!(Some(observation.resource_id), r.targets.stack);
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
        .unwrap()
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

fn definition(nodes: Vec<crate::Node>) -> crate::Definition {
    crate::Definition {
        graph: Default::default(),
        parallelism: Default::default(),
        description: Default::default(),
        enabled: Default::default(),
        schedule: Default::default(),
        event: Default::default(),
        id: Uuid::now_v7(),
        name: "Before maintenance".into(),
        targets: run().targets,
        tag_ids: vec![],
        positions: vec![],
        version: 1,
        nodes,
    }
}

#[test]
fn workflow_names_follow_resource_rules_without_invalidating_saved_plans() {
    let mut current = definition(vec![crate::Node::Backup {}]);
    assert!(current.validate().is_ok());
    for name in [
        "two words",
        "a\tb",
        "a/b",
        "-demo",
        "_demo",
        ".demo",
        &"a".repeat(65),
    ] {
        let patch = crate::UpdateWorkflowMetadata {
            version: current.version,
            name: Some(name.into()),
            description: citadel_primitives::PatchField::Missing,
            tag_ids: None,
        };
        assert!(patch.apply_to(&current).is_err(), "{name}");
    }
    for name in ["a", "1.abc-DEF_2", &"x".repeat(64)] {
        current.name = name.into();
        current.validate_name().unwrap();
    }
}

#[test]
fn metadata_patch_preserves_execution_settings_and_fences_old_edits() {
    use citadel_primitives::PatchField;
    let mut current = definition(vec![crate::Node::Backup {}]);
    current.version = 4;
    current.description = Some("before".into());
    let tag = Uuid::now_v7();
    let patch = |version| crate::UpdateWorkflowMetadata {
        version,
        name: Some("  Weekly  ".into()),
        description: PatchField::Missing,
        tag_ids: Some(vec![tag, tag]),
    };
    assert!(patch(3).apply_to(&current).is_err());
    let mut saved = patch(4).apply_to(&current).unwrap().unwrap();
    assert_eq!(
        saved,
        crate::Definition {
            name: "Weekly".into(),
            tag_ids: vec![tag],
            ..current
        }
    );
    saved.version += 1;
    assert!(patch(4).apply_to(&saved).unwrap().is_none());
    assert!(patch(3).apply_to(&saved).is_err());
    let clear = crate::UpdateWorkflowMetadata {
        description: PatchField::Null,
        ..patch(5)
    };
    assert!(
        clear
            .apply_to(&saved)
            .unwrap()
            .unwrap()
            .description
            .is_none()
    );
    let invalid = crate::UpdateWorkflowMetadata {
        name: Some("  ".into()),
        ..patch(5)
    };
    assert!(invalid.apply_to(&saved).is_err());
}

#[test]
fn workflow_validates_order_and_typed_node_settings() {
    use crate::Node::*;
    let script = Script {
        script_id: Uuid::now_v7(),
    };
    let deployment = Deployment {
        deployment_id: Uuid::now_v7(),
    };
    let backup = Backup {};
    let deploy = Deploy {};
    let health = Health {};
    let valid = definition(vec![
        script,
        backup,
        Delay { seconds: 1 },
        deploy,
        health,
        deployment,
    ]);
    assert!(valid.validate().is_ok());
    let json = serde_json::to_value(&valid).unwrap();
    assert!(json["nodes"][0]["scriptId"].is_string());
    assert_eq!(valid, serde_json::from_value(json).unwrap());
    assert!(serde_json::from_str::<crate::Node>(r#"{"kind":"Backup","command":"extra"}"#).is_err());
    assert!(
        definition(vec![backup, deployment, deployment])
            .validate()
            .is_ok()
    );
    assert!(definition(vec![backup, script, script]).validate().is_ok());
    assert!(
        definition(vec![script, backup, deploy, health, script])
            .validate()
            .is_ok()
    );
    for invalid in [
        vec![],
        vec![deploy, backup, health],
        vec![backup, deploy],
        vec![backup, health],
        vec![backup, backup],
        vec![backup, Delay { seconds: 0 }],
        vec![backup, Delay { seconds: 86401 }],
        vec![
            backup,
            deploy,
            Delay { seconds: 125 },
            Delay { seconds: 175 },
            health,
        ],
        vec![
            backup,
            Script {
                script_id: Uuid::nil(),
            },
        ],
        vec![backup; 33],
    ] {
        assert!(definition(invalid).validate().is_err());
    }
}

#[test]
fn workflow_advances_by_position_and_never_skips_failure_or_cancellation() {
    use crate::Node;
    let mut r = run();
    r.plan = Some(crate::Plan {
        steps: vec![],
        trigger: None,
        definition: definition(vec![
            Node::Backup {},
            Node::Delay { seconds: 10 },
            Node::Delay { seconds: 20 },
        ]),
        revisions: Default::default(),
    });
    r.step = Step::Deploy;
    r.advance_node(Step::Backup);
    assert_eq!(
        (r.cursor, r.step, r.outcome),
        (1, Step::Delay, Outcome::Running)
    );
    r.resume_at = Some(Utc::now());
    r.advance_node(Step::Delay);
    assert_eq!(r.cursor, 1);
    for result in [Outcome::Cancelled, Outcome::Failed, Outcome::Unconfirmed] {
        r.outcome = result;
        r.advance_node(Step::Delay);
        assert_eq!((r.cursor, r.outcome), (1, result));
    }
    r.outcome = Outcome::Succeeded;
    r.advance_node(Step::Delay);
    assert_eq!(
        (r.cursor, r.step, r.outcome),
        (2, Step::Delay, Outcome::Running)
    );
    assert!(r.resume_at.is_none());
    r.outcome = Outcome::Succeeded;
    r.advance_node(Step::Delay);
    assert_eq!((r.cursor, r.outcome), (2, Outcome::Succeeded));
    let event = r
        .observation(
            "counter".into(),
            r.outcome.alert_type().unwrap(),
            Utc::now(),
        )
        .unwrap();
    assert_eq!(event.info["WorkflowName"], "Before maintenance");
}

#[test]
fn workflow_checks_the_actual_remaining_health_window_and_reconciles_accepted_children() {
    use crate::Node;
    let now = Utc::now();
    let mut r = run();
    r.plan = Some(crate::Plan {
        steps: vec![],
        trigger: None,
        definition: definition(vec![
            Node::Backup {},
            Node::Deploy {},
            Node::Delay { seconds: 60 },
            Node::Script {
                script_id: Uuid::now_v7(),
            },
            Node::Health {},
        ]),
        revisions: Default::default(),
    });
    r.cursor = 2;
    r.step = Step::Delay;
    r.health_after = Some(now - chrono::Duration::seconds(250));
    let mut late = r.clone();
    assert!(!late.check_health_window(now));
    assert_eq!(late.outcome, Outcome::Failed);
    r.resume_at = Some(now + chrono::Duration::seconds(5));
    assert!(r.check_health_window(now));
    r.outcome = Outcome::Succeeded;
    r.advance_node(Step::Delay);
    assert_eq!(r.cursor, 3);
    let expired = now + chrono::Duration::seconds(60);
    assert!(!r.clone().check_health_window(expired));
    r.children.insert(3, Uuid::now_v7().to_string());
    assert!(r.check_health_window(expired));
    r.children.clear();
    r.healthy_at = Some(now);
    assert!(r.check_health_window(expired));
}

#[test]
fn independent_actions_require_real_targets_and_layout_cannot_change_execution() {
    use crate::Node::*;
    let id = Uuid::now_v7();
    let mut d = definition(vec![Delay { seconds: 1 }, Script { script_id: id }]);
    assert!(d.validate().is_err());
    d.targets.stack = None;
    assert!(d.validate().is_err());
    d.targets.policy = None;
    assert!(d.validate().is_ok());
    d.positions = vec![[300, 0], [200, 0]];
    assert!(d.validate().is_err());
    d.positions.push([0, 0]);
    assert!(d.validate().is_ok());
    let mut r = run();
    r.targets = d.targets;
    r.plan = Some(crate::Plan {
        steps: vec![],
        trigger: None,
        definition: d.clone(),
        revisions: Default::default(),
    });
    assert_eq!(r.current_node(), Some(Delay { seconds: 1 }));
    assert_eq!(r.alert_target(), Some(("Script", id)));
    d.positions.clear();
    d.nodes = vec![Deployment { deployment_id: id }];
    assert!(d.validate().is_ok());
    for invalid in [
        vec![Backup {}],
        vec![Deploy {}, Health {}],
        vec![Delay { seconds: 2 }],
    ] {
        d.nodes = invalid;
        assert!(d.validate().is_err());
    }
}

#[test]
fn script_revision_progress_is_scoped_to_later_uses_of_that_script() {
    use crate::Node::*;
    let id = Uuid::now_v7();
    let script = Script { script_id: id };
    let mut plan = crate::Plan {
        steps: vec![],
        trigger: None,
        definition: definition(vec![
            script,
            Deployment { deployment_id: id },
            Script {
                script_id: Uuid::now_v7(),
            },
            script,
            script,
        ]),
        revisions: (0..5).map(|i| (i, 42)).collect(),
    };
    assert!(!plan.advance_script_revision(1, id, 43));
    assert!(!plan.advance_script_revision(0, id, 44));
    assert!(plan.advance_script_revision(0, id, 43));
    assert!(!plan.advance_script_revision(0, id, 43));
    assert!(plan.advance_script_revision(3, id, 44));
    assert_eq!(
        plan.revisions,
        [(0, 42), (1, 42), (2, 42), (3, 43), (4, 44)].into()
    );
}

mod graphs {
    use super::*;
    use crate::{Condition::*, Node::*, Plan, StepStatus::*, WorkflowLink};

    fn link(id: &str, needs: &[&str], condition: crate::Condition) -> WorkflowLink {
        WorkflowLink {
            inputs: Default::default(),
            id: id.into(),
            needs: needs.iter().map(|s| s.to_string()).collect(),
            condition,
        }
    }

    fn script() -> crate::Node {
        Script {
            script_id: Uuid::now_v7(),
        }
    }

    fn branches(limit: u8) -> Run {
        let mut r = run();
        r.backup = None;
        r.targets.stack = None;
        r.targets.policy = None;
        r.step = Step::Script;
        let mut d = definition(vec![script(), script(), script(), script(), script()]);
        d.targets = r.targets;
        d.parallelism = Some(limit);
        d.graph = vec![
            link("one", &[], Success),
            link("two", &[], Success),
            link("join", &["one", "two"], Success),
            link("recover", &["one", "two"], Failure),
            link("cleanup", &["join", "recover"], Always),
        ];
        d.validate().unwrap();
        r.plan = Some(Plan {
            steps: d.initial_steps(Utc::now()).unwrap(),
            definition: d,
            trigger: None,
            revisions: Default::default(),
        });
        r
    }

    fn advance_graph(r: &mut Run, previous: Step, revoked: bool, now: chrono::DateTime<Utc>) {
        r.record_graph(previous, revoked, now);
        r.schedule_graph(now);
    }

    fn tick(r: &mut Run, outcome: Outcome) {
        r.outcome = outcome;
        let step = r.step;
        advance_graph(r, step, false, Utc::now());
    }

    #[test]
    fn joins_wait_for_all_parents_and_preserve_failure_through_cleanup() {
        let mut r = branches(2);
        r.children.insert(0, "child-a".into());
        tick(&mut r, Outcome::Running);
        assert_eq!(r.cursor, 1);
        r.children.insert(1, "child-b".into());
        r.block("Second failed.");
        tick(&mut r, Outcome::Failed);
        assert_eq!(r.cursor, 0);
        let persisted = serde_json::to_string(&r.plan).unwrap();
        r.plan = serde_json::from_str(&persisted).unwrap();
        assert_eq!(r.plan.as_ref().unwrap().steps[3].status, Waiting);
        tick(&mut r, Outcome::Succeeded);
        assert_eq!(r.cursor, 3);
        tick(&mut r, Outcome::Succeeded);
        assert_eq!(r.cursor, 4);
        tick(&mut r, Outcome::Succeeded);
        assert_eq!(r.outcome, Outcome::Failed);
        assert_eq!(r.reason.as_deref(), Some("Second failed."));
        let steps = &r.plan.unwrap().steps;
        assert_eq!(
            steps.iter().map(|s| s.status).collect::<Vec<_>>(),
            [Succeeded, Failed, Skipped, Succeeded, Succeeded]
        );
        assert!(steps.iter().all(|s| s.finished_at.is_some()));
    }

    #[test]
    fn single_slot_skips_failure_handler_on_success() {
        let mut r = branches(1);
        tick(&mut r, Outcome::Running);
        assert_eq!(r.cursor, 0);
        for expected in [1, 2, 4] {
            tick(&mut r, Outcome::Succeeded);
            assert_eq!(r.cursor, expected);
        }
        tick(&mut r, Outcome::Succeeded);
        assert_eq!(r.outcome, Outcome::Succeeded);
        let alert = r
            .observation("script".into(), r.outcome.alert_type().unwrap(), Utc::now())
            .unwrap();
        assert_eq!(
            alert.info["Summary"],
            "Workflow completed. 4 succeeded, 1 skipped."
        );
        assert_eq!(r.plan.unwrap().steps[3].status, Skipped);
    }

    #[test]
    fn halted_runs_reconcile_siblings_and_never_admit_handlers() {
        for expected in [Outcome::Cancelled, Outcome::Unconfirmed, Outcome::Failed] {
            let mut r = branches(2);
            r.children.insert(0, "a".into());
            tick(&mut r, Outcome::Running);
            r.children.insert(1, "b".into());
            r.cancel_requested = expected == Outcome::Cancelled;
            if expected == Outcome::Unconfirmed {
                r.outcome = expected;
            }
            advance_graph(
                &mut r,
                Step::Script,
                expected == Outcome::Failed,
                Utc::now(),
            );
            assert_eq!(r.outcome, Outcome::Running);
            assert_eq!(r.cursor, 0);
            tick(&mut r, Outcome::Succeeded);
            if r.outcome == Outcome::Running {
                assert_eq!(r.cursor, 1);
                tick(&mut r, Outcome::Succeeded);
            }
            assert_eq!(r.outcome, expected);
            assert!(
                r.plan.unwrap().steps[2..]
                    .iter()
                    .all(|s| s.started_at.is_none())
            );
        }
    }

    #[test]
    fn independent_deadlines_do_not_delay_a_ready_sibling() {
        let mut r = branches(2);
        r.plan.as_mut().unwrap().definition.nodes[0] = Delay { seconds: 60 };
        r.step = Step::Delay;
        let deadline = Utc::now() + chrono::Duration::seconds(60);
        r.resume_at = Some(deadline);
        tick(&mut r, Outcome::Running);
        assert_eq!((r.cursor, r.resume_at), (1, None));
        assert!(
            !r.select_observation(0),
            "a future delay needs no sibling observation"
        );
        tick(&mut r, Outcome::Succeeded);
        assert_eq!((r.cursor, r.resume_at), (0, Some(deadline)));
        r.cancel_requested = true;
        tick(&mut r, Outcome::Cancelled);
        assert_eq!(r.outcome, Outcome::Cancelled);
    }

    #[test]
    fn rejects_dangling_cycles_concurrent_script_reuse_and_unsafe_stack_paths() {
        let mut d = branches(4).plan.unwrap().definition;
        for bad in [
            link("one", &[], Success),
            link("start", &[], Success),
            link("a", &[], Failure),
            link("a", &["cleanup"], Success),
            link("a", &["one", "one"], Success),
        ] {
            d.graph[1] = bad;
            assert!(d.validate().is_err());
        }
        d.graph[1] = link("two", &[], Success);
        d.nodes[1] = d.nodes[0];
        assert!(d.validate().is_err());
        d.graph[1] = link("two", &["one"], Success);
        d.validate().unwrap();
        for limit in [0, 9] {
            d.parallelism = Some(limit);
            assert!(d.validate().is_err());
        }
        let mut d = definition(vec![
            Backup {},
            Deploy {},
            Delay { seconds: 210 },
            Delay { seconds: 210 },
            Health {},
        ]);
        d.graph = vec![
            link("b", &[], Success),
            link("d", &["b"], Success),
            link("a", &["d"], Success),
            link("c", &["d"], Success),
            link("h", &["a", "c"], Success),
        ];
        d.validate().unwrap();
        assert!(d.initial_steps(Utc::now()).unwrap()[2].within_health_window);
        d.parallelism = Some(1);
        assert!(d.validate().is_err());
        d.parallelism = Some(2);
        d.validate().unwrap();
        d.graph[3] = link("c", &["a"], Success);
        assert!(d.validate().is_err());
        d.graph[3] = link("c", &[], Success);
        d.graph[2].condition = Always;
        assert!(d.validate().is_err());
        d.graph[2].condition = Success;
        d.graph[1].needs.clear();
        assert!(d.validate().is_err());
    }

    #[test]
    fn revoked_grant_blocks_handlers_without_inventing_failures() {
        let mut r = branches(2);
        advance_graph(&mut r, Step::Script, true, Utc::now());
        assert_eq!(r.outcome, Outcome::Failed);
        let steps = r.plan.unwrap().steps;
        assert_eq!(steps[0].status, Failed);
        assert!(
            steps[1..]
                .iter()
                .all(|s| s.status == Skipped && s.started_at.is_none())
        );
    }

    #[test]
    fn health_join_waits_for_independent_work_before_deploying() {
        let mut d = definition(vec![
            Backup {},
            Deploy {},
            Delay { seconds: 600 },
            Delay { seconds: 1 },
            Health {},
        ]);
        d.parallelism = Some(1);
        d.graph = vec![
            link("b", &[], Success),
            link("d", &["b"], Success),
            link("parallel", &[], Success),
            link("wait", &["d", "parallel"], Success),
            link("h", &["wait"], Success),
        ];
        d.validate().unwrap();
        let mut r = run();
        r.plan = Some(Plan {
            steps: d.initial_steps(Utc::now()).unwrap(),
            definition: d,
            trigger: None,
            revisions: Default::default(),
        });
        for expected in [2, 1, 3, 4] {
            tick(&mut r, Outcome::Succeeded);
            assert_eq!(r.cursor, expected);
        }
    }

    #[test]
    fn failed_verification_prerequisite_skips_deploy_but_allows_cleanup() {
        for condition in [Success, Always] {
            let mut d = definition(vec![
                Backup {},
                Deploy {},
                script(),
                Delay { seconds: 1 },
                Health {},
                script(),
            ]);
            d.parallelism = Some(1);
            d.graph = vec![
                link("backup", &[], Success),
                link("deploy", &["backup"], Success),
                link("preflight", &[], Success),
                link("join", &["preflight", "deploy"], condition),
                link("verify", &["deploy", "join"], Success),
                link("cleanup", &["verify"], Always),
            ];
            d.validate().unwrap();
            let mut r = run();
            r.plan = Some(Plan {
                steps: d.initial_steps(Utc::now()).unwrap(),
                definition: d,
                trigger: None,
                revisions: Default::default(),
            });
            tick(&mut r, Outcome::Succeeded);
            assert_eq!(r.cursor, 2);
            tick(&mut r, Outcome::Failed);
            if condition == Always {
                assert_eq!(r.cursor, 1);
            } else {
                assert_eq!(r.cursor, 5);
                let steps = &r.plan.as_ref().unwrap().steps;
                assert_eq!(steps[1].status, Skipped);
                assert!(steps[1].started_at.is_none());
                assert_eq!(steps[4].status, Skipped);
                tick(&mut r, Outcome::Succeeded);
                assert_eq!(r.outcome, Outcome::Failed);
            }
        }
    }

    #[test]
    fn skipped_parallel_branch_cannot_strand_a_ready_deployment() {
        let mut d = definition(vec![
            Backup {},
            Deploy {},
            script(),
            Delay { seconds: 1 },
            Delay { seconds: 1 },
            Health {},
        ]);
        d.graph = vec![
            link("backup", &[], Success),
            link("deploy", &["backup"], Success),
            link("handler", &["backup"], Failure),
            link("join", &["handler", "deploy"], Always),
            link("wait", &["join"], Success),
            link("verify", &["deploy", "wait"], Success),
        ];
        d.validate().unwrap();
        let mut r = run();
        r.plan = Some(Plan {
            steps: d.initial_steps(Utc::now()).unwrap(),
            definition: d,
            trigger: None,
            revisions: Default::default(),
        });
        tick(&mut r, Outcome::Succeeded);
        assert_eq!(r.cursor, 1);
        assert_eq!(r.outcome, Outcome::Running);
    }

    #[test]
    fn check_health_precedes_an_unrelated_long_delay() {
        let mut d = definition(vec![
            Backup {},
            Deploy {},
            Delay { seconds: 600 },
            Delay { seconds: 1 },
            Health {},
        ]);
        d.parallelism = Some(1);
        d.graph = vec![
            link("b", &[], Success),
            link("d", &["b"], Success),
            link("unrelated", &[], Success),
            link("wait", &["d"], Success),
            link("h", &["wait"], Success),
        ];
        d.validate().unwrap();
        let mut r = run();
        r.plan = Some(Plan {
            steps: d.initial_steps(Utc::now()).unwrap(),
            definition: d,
            trigger: None,
            revisions: Default::default(),
        });
        for expected in [1, 3, 4, 2] {
            tick(&mut r, Outcome::Succeeded);
            assert_eq!(r.cursor, expected);
        }
    }

    #[test]
    fn a_failure_only_dependency_must_not_silently_skip_verification() {
        let mut d = definition(vec![Backup {}, Deploy {}, script(), script(), Health {}]);
        d.graph = vec![
            link("b", &[], Success),
            link("d", &["b"], Success),
            link("recover", &["d"], Failure),
            link("follow", &["recover"], Success),
            link("verify", &["d", "follow"], Success),
        ];
        assert!(d.validate().is_err());
        d.graph[3].condition = Always;
        d.validate().unwrap();
    }

    #[test]
    fn deferred_stack_admission_must_regain_the_persisted_cursor() {
        let mut r = branches(2);
        r.plan.as_mut().unwrap().definition.nodes[0] = StackAction {
            stack_id: Uuid::now_v7(),
            action: citadel_stacks::StackAction::Restart,
        };
        r.step = Step::StackAction;
        let now = Utc::now();
        // Full executor. The independent Script is admitted on the next pass.
        advance_graph(&mut r, Step::StackAction, false, now);
        assert_eq!(r.cursor, 1);
        r.children.insert(1, "script".into());
        let before = r.visible_steps();
        advance_graph(
            &mut r,
            Step::Script,
            false,
            now + chrono::Duration::seconds(1),
        );
        assert_eq!(r.visible_steps(), before);
        assert_eq!(r.cursor, 0);
        assert!(r.needs_admission());
        assert!(!r.select_observation(0));
        r.children.insert(0, "stack".into());
        assert!(!r.needs_admission());
    }

    #[test]
    fn protected_steps_distinguish_rejected_claims_from_failed_children_and_missing_evidence() {
        use crate::StepErrorCode::{AdmissionRejected, EvidenceMissing, NativeFailed};
        for (step, admitted, evidence, expected) in [
            (Step::Backup, false, false, AdmissionRejected),
            (Step::Backup, true, false, NativeFailed),
            (Step::Backup, true, true, EvidenceMissing),
            (Step::Deploy, false, true, EvidenceMissing),
            (Step::Deploy, false, false, AdmissionRejected),
            (Step::Deploy, true, false, NativeFailed),
        ] {
            let mut r = branches(1);
            r.step = step;
            if admitted {
                if step == Step::Backup {
                    r.backup = Some(Uuid::now_v7());
                } else {
                    r.operation = Some("apply".into());
                }
            }
            if evidence {
                r.block_evidence("Evidence missing.");
            } else {
                r.block("Operation failed.");
            }
            r.record_graph(step, false, Utc::now());
            assert_eq!(r.current_state().unwrap().error_code, Some(expected));
        }
    }

    #[test]
    fn idle_parallel_observations_do_not_require_a_plan_write() {
        let mut r = branches(2);
        r.children.insert(0, "one".into());
        tick(&mut r, Outcome::Running);
        // No second native claim is allowed before admission persisted its child link.
        assert!(!r.select_observation(1));
        r.children.insert(1, "two".into());
        let before = r.visible_steps();
        let now = Utc::now();
        for index in [1, 0] {
            assert!(r.select_observation(index));
            r.record_graph(Step::Script, false, now);
        }
        r.schedule_graph(now);
        assert_eq!(r.visible_steps(), before);
        assert_eq!(r.outcome, Outcome::Running);
        assert!(!r.select_observation(2));
        for index in [0, 1] {
            assert!(r.select_observation(index));
            r.outcome = Outcome::Succeeded;
            r.record_graph(Step::Script, false, now);
        }
        r.schedule_graph(now);
        assert_eq!(r.cursor, 2);
        assert_ne!(r.visible_steps(), before);
        assert_eq!(r.plan.as_ref().unwrap().steps[3].status, Skipped);
    }

    #[test]
    fn ambiguous_sibling_blocks_handlers_before_scheduling_the_next_step() {
        let mut r = branches(2);
        r.children.insert(0, "one".into());
        tick(&mut r, Outcome::Running);
        r.children.insert(1, "two".into());
        let now = Utc::now();
        r.block("First operation failed.");
        r.record_graph(Step::Script, false, now);
        assert!(r.select_observation(0));
        r.outcome = Outcome::Unconfirmed;
        r.record_graph(Step::Script, false, now);
        r.schedule_graph(now);
        assert_eq!(r.outcome, Outcome::Unconfirmed);
        assert!(
            r.plan.unwrap().steps[2..]
                .iter()
                .all(|s| s.status == Skipped && s.started_at.is_none())
        );
    }
}

#[test]
fn committed_plan_checks_each_action_resource_once_independently_of_the_event_source() {
    use crate::Node::*;
    let id = Uuid::now_v7();
    let script = Script { script_id: id };
    let deployment = Deployment { deployment_id: id };
    let stop = StackAction {
        stack_id: id,
        action: citadel_stacks::StackAction::Stop,
    };
    let start = StackAction {
        stack_id: id,
        action: citadel_stacks::StackAction::Start,
    };
    let mut d = definition(vec![
        stop,
        script,
        Delay { seconds: 2 },
        start,
        deployment,
        script,
        deployment,
    ]);
    d.event = Some(crate::ScriptEvent {
        script_id: id,
        outcome: crate::EventOutcome::Failed,
    });
    assert_eq!(
        d.action_targets().collect::<Vec<_>>(),
        [stop, script, deployment]
    );
    d.nodes = vec![stop, start];
    assert_eq!(d.action_targets().collect::<Vec<_>>(), [stop]);
}

#[test]
fn independent_stack_actions_require_order_and_do_not_displace_protected_targets() {
    use crate::{Condition, Node::StackAction, WorkflowLink};
    use citadel_stacks::StackAction::{Start, Stop};
    let id = Uuid::now_v7();
    let mut d = definition(vec![
        StackAction {
            stack_id: id,
            action: Stop,
        },
        StackAction {
            stack_id: id,
            action: Start,
        },
    ]);
    d.targets.stack = None;
    d.targets.policy = None;
    d.validate().unwrap();
    d.graph = ["first", "second"]
        .map(|id| WorkflowLink {
            inputs: Default::default(),
            id: id.into(),
            needs: vec![],
            condition: Condition::Success,
        })
        .into();
    assert!(d.validate().is_err());
    let mut repeated = d.clone();
    repeated.nodes = vec![crate::Node::Deployment { deployment_id: id }; 2];
    assert!(repeated.validate().is_err());
    repeated.nodes[1] = crate::Node::DeploymentAction {
        deployment_id: id,
        action: Stop,
    };
    assert!(repeated.validate().is_err());
    assert_eq!(repeated.action_targets().count(), 2);
    let mut containers = d.clone();
    containers.nodes = vec![
        crate::Node::ContainerAction {
            container_id: id,
            platform_id: Uuid::now_v7(),
            action: Stop
        };
        2
    ];
    assert!(containers.validate().is_err());
    containers.graph[1].needs.push("first".into());
    containers.validate().unwrap();
    containers.nodes[1] = crate::Node::ContainerAction {
        container_id: id,
        platform_id: Uuid::now_v7(),
        action: Start,
    };
    assert!(containers.validate().is_err());
    repeated.graph[1].needs.push("first".into());
    repeated.validate().unwrap();
    let mut plan = crate::Plan {
        definition: repeated,
        revisions: [(0, 3), (1, 3)].into(),
        steps: vec![],
        trigger: None,
    };
    assert!(!plan.advance_target_revision(0, 6, 2));
    assert!(plan.advance_target_revision(0, 5, 2));
    assert_eq!(plan.revisions[&1], 5);
    d.nodes[1] = StackAction {
        stack_id: Uuid::now_v7(),
        action: Start,
    };
    d.validate().unwrap();
    let mut protected = definition(vec![crate::Node::Backup {}, d.nodes[0]]);
    protected.targets.stack = Some(id);
    assert!(protected.validate().is_err());
    let mut r = run();
    r.targets = d.targets;
    r.plan = Some(crate::Plan {
        steps: d.initial_steps(Utc::now()).unwrap(),
        trigger: None,
        revisions: Default::default(),
        definition: d.clone(),
    });
    assert_eq!(r.alert_target(), Some(("Workflow", d.id)));
    r.step = Step::StackAction;
    r.children.insert(0, "op".into());
    r.set_output(crate::StepOutput::StackAction {
        stack_id: id,
        action: Stop,
    });
    r.outcome = Outcome::Succeeded;
    r.record_graph(Step::StackAction, false, Utc::now());
    let stored = serde_json::to_value(&r.plan).unwrap();
    assert_eq!(
        stored["steps"][0]["output"],
        serde_json::json!({"kind":"StackAction","stackId":id,"action":"Stop"})
    );
    assert!(stored["steps"][1].get("output").is_none());
    let plan: crate::Plan = serde_json::from_value(stored).unwrap();
    assert_eq!(plan.steps, r.plan.unwrap().steps);
}

#[test]
fn public_results_are_bounded_and_unconfirmed_work_has_no_usable_output() {
    let mut r = run();
    r.snapshots = (0..100).map(|i| format!("snapshot-{i}")).collect();
    r.plan = Some(crate::Plan {
        definition: definition(vec![crate::Node::Backup {}]),
        steps: definition(vec![crate::Node::Backup {}])
            .initial_steps(Utc::now())
            .unwrap(),
        trigger: None,
        revisions: Default::default(),
    });
    r.outcome = Outcome::Succeeded;
    r.record_graph(Step::Backup, false, Utc::now());
    let Some(crate::StepOutput::Backup {
        snapshot_ids,
        snapshot_count,
        ..
    }) = &r.current_state().unwrap().output
    else {
        panic!("missing backup output")
    };
    assert_eq!(
        (*snapshot_count, snapshot_ids.len(), r.snapshots.len()),
        (100, 64, 100)
    );
    assert_eq!(snapshot_ids, &r.public_snapshot_ids());
    r.snapshots = vec!["a".repeat(129), "valid".into()];
    assert_eq!(r.public_snapshot_ids(), ["valid"]);
    assert_eq!(r.snapshots.len(), 2);
    let mut second = run();
    second.plan = Some(crate::Plan {
        definition: definition(vec![crate::Node::Backup {}]),
        steps: definition(vec![crate::Node::Backup {}])
            .initial_steps(Utc::now())
            .unwrap(),
        trigger: None,
        revisions: Default::default(),
    });
    second.outcome = Outcome::Unconfirmed;
    second.record_graph(Step::Backup, false, Utc::now());
    let state = second.current_state().unwrap();
    assert_eq!(state.error_code, Some(crate::StepErrorCode::Unconfirmed));
    assert!(state.output.is_none());
}

#[test]
fn bindings_validate_dependency_types_and_resolve_only_complete_frozen_results() {
    use crate::bindings::StepContract;
    use crate::{Node, StepOutput, StepStatus};
    use citadel_primitives::parameters::ParameterType::{Boolean, Number, Strings};
    use serde_json::json;
    let one = Uuid::now_v7();
    let two = Uuid::now_v7();
    let mut d = definition(vec![
        Node::Backup {},
        Node::Script { script_id: one },
        Node::Script { script_id: two },
    ]);
    d.graph = d.links();
    d.graph[1].inputs.insert(
        "snapshots".into(),
        json!("${{ steps.step-1.outputs.snapshotIds }}"),
    );
    d.graph[2].inputs = [
        ("ok".into(), json!("${{steps.step-2.outputs.passed}}")),
        (
            "total".into(),
            json!("${{ steps.step-1.outputs.snapshotCount }}"),
        ),
    ]
    .into();
    let contracts = [
        None,
        Some(StepContract {
            inputs: &[("snapshots".into(), Strings)].into(),
            outputs: &[("passed".into(), Boolean)].into(),
            defaults: &Default::default(),
        }),
        Some(StepContract {
            inputs: &[
                ("ok".into(), Boolean),
                ("total".into(), Number),
                ("dryRun".into(), Boolean),
            ]
            .into(),
            outputs: &Default::default(),
            defaults: &["dryRun".into()].into(),
        }),
    ];
    d.validate().unwrap();
    d.validate_bindings(&contracts).unwrap();
    assert!(d.validate_bindings(&contracts[..2]).is_err());
    let mut unsupported = d.clone();
    unsupported.graph[0]
        .inputs
        .insert("dryRun".into(), json!(true));
    assert!(unsupported.validate().is_err());
    let mut explicit = d.clone();
    explicit.graph[2]
        .inputs
        .insert("dryRun".into(), json!(false));
    explicit.validate_bindings(&contracts).unwrap();
    explicit.graph[2]
        .inputs
        .insert("dryRun".into(), json!("false"));
    assert!(explicit.validate_bindings(&contracts).is_err());
    let mut sibling = d.clone();
    sibling.graph[2].needs = vec!["step-1".into()];
    assert!(sibling.validate().is_err());
    let mut invalid = d.clone();
    invalid.graph[1].inputs.clear();
    assert!(invalid.validate_bindings(&contracts).is_err());
    for bad in [
        json!("prefix ${{ steps.step-1.outputs.snapshotIds }}"),
        json!("${{ steps.step-1.outputs.logs }}"),
        json!("${{ steps.step-1.outputs.snapshotCount }}"),
        json!(false),
    ] {
        invalid.graph[1].inputs.insert("snapshots".into(), bad);
        assert!(invalid.validate().is_err() || invalid.validate_bindings(&contracts).is_err());
    }
    let mut p = crate::Plan {
        steps: d.initial_steps(Utc::now()).unwrap(),
        definition: d,
        trigger: None,
        revisions: Default::default(),
    };
    assert!(p.step_inputs(1).is_none());
    p.steps[0].status = StepStatus::Succeeded;
    p.steps[0].output = Some(StepOutput::Backup {
        backup_run_id: Uuid::now_v7(),
        snapshot_ids: vec!["abc".into()],
        snapshot_count: 2,
    });
    assert!(p.step_inputs(1).is_none());
    if let Some(StepOutput::Backup { snapshot_ids, .. }) = &mut p.steps[0].output {
        snapshot_ids.push("xyz".into());
    }
    assert_eq!(
        p.step_inputs(1).unwrap()["snapshots"],
        json!(["abc", "xyz"])
    );
    let mut mismatched = p.clone();
    mismatched.definition.nodes[0] = Node::Delay { seconds: 1 };
    assert!(mismatched.step_inputs(1).is_none());
    mismatched.definition.nodes[0] = Node::Health {};
    mismatched.steps[0].output = Some(StepOutput::Deploy {
        release_id: Uuid::now_v7(),
    });
    mismatched.definition.graph[1].inputs.insert(
        "snapshots".into(),
        json!("${{ steps.step-1.outputs.releaseId }}"),
    );
    assert!(mismatched.step_inputs(1).is_none());
    p.steps[1].status = StepStatus::Succeeded;
    p.steps[1].output = Some(StepOutput::Script {
        script_run_id: Uuid::now_v7(),
        exit_code: Some(0),
        outputs: [("passed".into(), json!(false))].into(),
    });
    let restored: crate::Plan = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(
        serde_json::json!(restored.step_inputs(2).unwrap()),
        json!({"ok":false,"total":2})
    );
    for status in [
        StepStatus::Skipped,
        StepStatus::Unconfirmed,
        StepStatus::Failed,
    ] {
        p.steps[1].status = status;
        assert!(p.step_inputs(2).is_none());
    }
}

#[test]
fn failed_steps_expose_only_script_diagnostics() {
    use crate::{Step, StepOutput, StepStatus};
    use serde_json::json;
    let id = Uuid::now_v7();
    let output = StepOutput::Script {
        script_run_id: id,
        exit_code: Some(1),
        outputs: [("partial".into(), json!(true))].into(),
    };
    for (field, expected) in [("exitCode", json!(1)), ("scriptRunId", json!(id))] {
        assert_eq!(
            output.field(Step::Script, StepStatus::Failed, field),
            Some(expected)
        );
        assert_eq!(
            output.field(Step::Script, StepStatus::Unconfirmed, field),
            None
        );
        assert_eq!(
            output.field(Step::Deployment, StepStatus::Failed, field),
            None
        );
    }
    assert_eq!(
        output.field(Step::Script, StepStatus::Failed, "partial"),
        None
    );
    assert_eq!(
        StepOutput::Delay { seconds: 1 }.field(Step::Delay, StepStatus::Failed, "seconds"),
        None
    );
}

#[test]
fn build_metadata_binds_only_complete_public_artifacts_after_success() {
    use crate::{StepOutput, StepStatus};
    use serde_json::json;
    let id = Uuid::now_v7();
    let output = StepOutput::build(
        id,
        vec!["registry/app:42".into()],
        Some("sha256:0123".into()),
        Some("abc".into()),
    );
    for (field, expected) in [
        ("buildRunId", json!(id)),
        ("image", json!("registry/app:42")),
        ("imageReferences", json!(["registry/app:42"])),
        ("imageDigest", json!("sha256:0123")),
        ("commitSha", json!("abc")),
    ] {
        assert_eq!(
            output.field(Step::Build, StepStatus::Succeeded, field),
            Some(expected)
        );
        assert_eq!(output.field(Step::Build, StepStatus::Failed, field), None);
    }
    let large = StepOutput::build(id, vec!["app:tag".into(); 65], None, None);
    assert_eq!(
        large.field(Step::Build, StepStatus::Succeeded, "imageReferences"),
        None
    );
    let hidden = StepOutput::build(id, vec!["token=value".into()], None, None);
    assert_eq!(
        hidden.field(Step::Build, StepStatus::Succeeded, "image"),
        None
    );
}

#[test]
fn git_outputs_are_typed_and_only_bind_after_success() {
    use crate::{StepOutput, StepStatus};
    use serde_json::json;
    let output = StepOutput::GitSync {
        branch: "main".into(),
        commit_sha: "abc".into(),
        changed: false,
    };
    for (field, expected) in [
        ("branch", json!("main")),
        ("commitSha", json!("abc")),
        ("changed", json!(false)),
    ] {
        assert_eq!(
            output.field(Step::GitSync, StepStatus::Succeeded, field),
            Some(expected)
        );
        assert_eq!(output.field(Step::GitSync, StepStatus::Failed, field), None);
    }
}
