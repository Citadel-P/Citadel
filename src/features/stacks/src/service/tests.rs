use super::adoption::import_model;
use super::apply::build_image_override;
use super::*;

use chrono::Utc;

use crate::RecreateStackOnNewImageState;
use crate::StackDriftPolicy;
use crate::StackSource;
use crate::StackUpdateState;

#[test]
fn redaction_preserves_typed_remedies_and_independent_service_identity() {
    let secrets = ["api".into(), "worker".into(), "true".into()];
    let mut messages = Vec::new();
    for service in ["api", "worker"] {
        let rule = crate::StackPolicyRule::ReadOnly;
        let mut item = StackProgressItem::system(rule.message(service).unwrap());
        item.service = Some(service.into());
        item.policy_rule = Some(rule);
        item.event_type = crate::StackApplyEventType::PolicyFinding;
        item.redact_message(&secrets);
        item.redact_message(&[]); // Core receives the already redacted Agent event.
        assert_eq!(
            item.message.as_deref(),
            Some(
                "Service ********: read_only: the root filesystem is writable. Set read_only to true and mount writable storage where the service writes data."
            )
        );
        assert_eq!(item.service.as_deref(), Some(service));
        messages.push(item);
    }
    let result = StackRuntimeResult {
        status: StackReleaseStatus::Healthy,
        messages,
    };
    assert_eq!(result.policy_findings().len(), 2);
}

#[test]
fn runtime_output_is_redacted_before_progress_and_failure_persistence() {
    for status in [StackReleaseStatus::Healthy, StackReleaseStatus::Failed] {
        let mut result = StackRuntimeResult {
            status,
            messages: vec![
                StackProgressItem::system("pre-deploy: secret-value"),
                StackProgressItem {
                    stage: None,
                    service: None,
                    policy_rule: None,
                    event_type: crate::StackApplyEventType::StdErr,
                    message: Some("error: secret-value".into()),
                    exit_code: Some(1),
                    stack_status: None,
                    severity: Some("secret-value".into()),
                },
            ],
        };
        redact_runtime_messages(&mut result, &["secret-value".into()]);
        assert_eq!(result.status, status);
        assert_eq!(result.messages[1].exit_code, Some(1));
        assert!(result.messages.iter().all(|item| {
            !item
                .message
                .as_deref()
                .unwrap_or_default()
                .contains("secret-value")
                && !item
                    .severity
                    .as_deref()
                    .unwrap_or_default()
                    .contains("secret-value")
        }));
        assert!(
            result.messages[0]
                .message
                .as_ref()
                .unwrap()
                .contains("********")
        );
    }
}

fn stack(status: StackReleaseStatus, policy: StackDriftPolicy) -> crate::Stack {
    let id = Uuid::now_v7();
    crate::Stack {
        last_applied_git_commit: None,
        git_drift_spec: None,
        files_pending: false,
        import_reference: None,
        has_applied: true,
        has_pending_desired_changes: false,
        needs_sops_credential: false,
        binding_status: None,
        catalog_git: None,
        published_ports: Default::default(),
        probe_health: Default::default(),
        id,
        name: "demo".to_owned(),
        description: None,
        stack_source: StackSource::WebEditor,
        stack_update_state: StackUpdateState::WebEditor {
            recreate_stack_on_new_image_state: RecreateStackOnNewImageState::default(),
        },
        drift_policy: policy,

        control_state: citadel_primitives::ResourceControlState::Idle,
        current_stack_release_id: Uuid::now_v7(),
        row_version: 0,

        audit: citadel_primitives::AuditMetadata {
            created_at: Utc::now(),
            created_by_actor_id: citadel_primitives::ActorId::new(Uuid::now_v7()),
        },

        status,
        platform_type: citadel_platforms::PlatformKind::Docker,
        platform_id: Some(Uuid::now_v7()),
        has_copied_storage: false,
        version: Some("1".to_owned()),
        spec: Some(StackSpec::WebEditor {
            compose_file: "services:\n  api:\n    image: nginx\n".to_owned(),
            update_behavior: crate::StackUpdateBehavior::Disabled,
            common: Default::default(),
        }),
        source: None,
        resource_bindings: None,
        platform_status: citadel_primitives::PlatformStatus::Online,
        platform_name: Some("local".to_owned()),
        tags: Vec::new(),
        latest_activity: None,
    }
}

#[test]
fn an_unbound_stack_keeps_drift_detection_but_pauses_repair() {
    let mut stack = stack(
        StackReleaseStatus::Healthy,
        StackDriftPolicy {
            mode: crate::StackDriftMode::AutoFix,
            auto_start_stopped_containers: true,
            ..Default::default()
        },
    );
    stack.needs_sops_credential = true;
    assert!(stack.can_observe_drift());
    let context = crate::StackDriftContext::from(stack);
    assert_eq!(context.drift_policy.mode, crate::StackDriftMode::DetectOnly);
    assert!(!context.drift_policy.auto_start_stopped_containers);
}

#[test]
fn observation_uses_imported_membership_without_enabling_repairs() {
    let mut stack = stack(
        StackReleaseStatus::Healthy,
        StackDriftPolicy {
            mode: crate::StackDriftMode::AutoFix,
            auto_start_stopped_containers: true,
            remove_extra_containers: true,
            ..Default::default()
        },
    );
    stack.has_applied = false;
    assert!(!stack.can_observe_drift());
    stack.import_reference = Some(crate::StackImportReference {
        project: "observed".into(),
        services: vec!["active".into()],
        swarm: false,
        git: None,
    });
    assert!(stack.can_observe_drift());
    let mut runtime = StackRuntimeSnapshot {
        containers: vec![crate::StackRuntimeContainer {
            docker_container_id: "member".into(),
            service_name: "active".into(),
            state: "running".into(),
            health: None,
        }],
        services: Vec::new(),
    };
    assert!(!calculate_drift(&stack, &runtime).unwrap().has_drift);
    runtime.containers[0].state = "exited".into();
    let report = calculate_drift(&stack, &runtime).unwrap();
    assert!(report.has_drift);
    assert!(!report.has_auto_fixable_drift);
    let context = crate::StackDriftContext::from(stack);
    assert_eq!(context.project(), "observed");
    assert_eq!(context.drift_policy.mode, crate::StackDriftMode::DetectOnly);
}

#[test]
fn drift_reports_missing_extra_stopped_and_paused_containers() {
    let policy = StackDriftPolicy {
        auto_start_stopped_containers: true,
        auto_resume_paused_containers: true,
        remove_extra_containers: true,
        ..Default::default()
    };
    let stack = stack(StackReleaseStatus::Healthy, policy);
    let report = calculate_drift(
        &stack,
        &StackRuntimeSnapshot {
            containers: vec![crate::StackRuntimeContainer {
                docker_container_id: "old".to_owned(),
                service_name: "old".to_owned(),
                state: "running".to_owned(),
                health: None,
            }],
            services: Vec::new(),
        },
    )
    .unwrap();
    assert!(report.has_structural_drift);
    assert!(report.has_auto_fixable_drift);
    assert_eq!(report.drifts.len(), 2);
}

#[test]
fn one_stopped_service_is_not_reported_as_two_missing_services() {
    let stack = stack(StackReleaseStatus::Healthy, StackDriftPolicy::default());
    let runtime = StackRuntimeSnapshot {
        containers: [("demo-app", "running"), ("demo-app-agent", "exited")]
            .into_iter()
            .map(|(name, state)| crate::StackRuntimeContainer {
                docker_container_id: format!("{name}-id"),
                service_name: name.into(),
                state: state.into(),
                health: None,
            })
            .collect(),
        services: Vec::new(),
    };
    let report = compare_compose(
        stack.id,
        stack.platform_id.unwrap(),
        &stack.drift_policy,
        &runtime,
        &[
            "services:\n  demo-app:\n    image: demo-app\n  demo-app-agent:\n    image: demo-app-agent\n"
                .into(),
        ],
    )
    .unwrap();
    assert!(!report.has_structural_drift);
    assert!(
        matches!(report.drifts.as_slice(), [StackDrift::ContainerStopped { service_name, .. }] if service_name == "demo-app-agent")
    );
}

#[test]
fn drift_recognizes_projected_container_states_and_serializes_frontend_fields() {
    for (state, kind) in [
        ("Exited", "ContainerStopped"),
        ("Created", "ContainerStopped"),
        ("Paused", "ContainerPaused"),
    ] {
        let report = calculate_drift(
            &stack(StackReleaseStatus::Healthy, StackDriftPolicy::default()),
            &StackRuntimeSnapshot {
                containers: vec![crate::StackRuntimeContainer {
                    docker_container_id: "docker-api".into(),
                    service_name: "api".into(),
                    state: state.into(),
                    health: None,
                }],
                services: vec![],
            },
        )
        .unwrap();
        assert!(report.has_drift, "{state} must not be healthy");
        let drift = serde_json::to_value(&report.drifts[0]).unwrap();
        assert_eq!(drift["$type"], kind);
        assert_eq!(drift["serviceName"], "api");
        assert_eq!(drift["containerId"], "docker-api");
        assert!(!report.has_structural_drift);
    }
    let drift = serde_json::to_value(StackDrift::MissingContainer {
        service_name: "api".into(),
    })
    .unwrap();
    assert_eq!(drift["serviceName"], "api");
}

// Port: StackDriftMonitorJobTests die on AutoFix vs intentional stop.
#[test]
fn daemon_drift_detection_targets_idle_active_stacks_with_an_enabled_policy() {
    let mut policy = StackDriftPolicy {
        mode: crate::StackDriftMode::AutoFix,
        ..Default::default()
    };
    for status in [StackReleaseStatus::Healthy, StackReleaseStatus::Degraded] {
        let mut value = stack(status, policy.clone());
        assert!(event_drift_eligible(&value));
        value.has_applied = false;
        assert!(!event_drift_eligible(&value));
        value.has_applied = true;
        value.control_state = citadel_primitives::ResourceControlState::Processing;
        assert!(!event_drift_eligible(&value));
    }
    for status in [
        StackReleaseStatus::Stopped,
        StackReleaseStatus::Paused,
        StackReleaseStatus::Applying,
        StackReleaseStatus::Created,
    ] {
        assert!(!event_drift_eligible(&stack(status, policy.clone())));
    }
    policy.mode = crate::StackDriftMode::DetectOnly;
    assert!(event_drift_eligible(&stack(
        StackReleaseStatus::Healthy,
        policy.clone()
    )));
    policy.mode = crate::StackDriftMode::Disabled;
    assert!(!event_drift_eligible(&stack(
        StackReleaseStatus::Healthy,
        policy
    )));
}

#[test]
fn drift_status_respects_policy_deduplication_and_recovery_origin() {
    let mut stack = stack(StackReleaseStatus::Healthy, StackDriftPolicy::default());
    let mut report = calculate_drift(
        &stack,
        &StackRuntimeSnapshot {
            containers: vec![],
            services: vec![],
        },
    )
    .unwrap();
    let (status, info) = drift_status_update(&stack.clone().into(), &report).unwrap();
    assert_eq!(status, StackReleaseStatus::Degraded);
    stack.status = status;
    stack.latest_activity = Some(citadel_activities::ActivitySummary {
        id: uuid::Uuid::now_v7(),
        resource_type: citadel_activities::ActivityResourceType::Stack,
        event_type: citadel_activities::ActivityEventType::StackDriftDetected,
        status: citadel_activities::ActivityStatus::Warning,
        created_at: chrono::Utc::now(),
        info: serde_json::to_value(info).unwrap(),
    });
    assert!(drift_status_update(&stack.clone().into(), &report).is_none());
    report.has_drift = false;
    report.drifts.clear();
    assert!(matches!(
        drift_status_update(&stack.clone().into(), &report),
        Some((
            StackReleaseStatus::Healthy,
            ActivityEventInfo::StackDriftResolved { .. }
        ))
    ));
    stack.latest_activity = None;
    assert!(
        drift_status_update(&stack.clone().into(), &report).is_none(),
        "unrelated degradation must not be healed"
    );
    report.has_drift = true;
    stack.status = StackReleaseStatus::Healthy;
    stack.drift_policy.mark_degraded = false;
    assert_eq!(
        drift_status_update(&stack.clone().into(), &report)
            .unwrap()
            .0,
        StackReleaseStatus::Healthy
    );
    for status in [
        StackReleaseStatus::Stopped,
        StackReleaseStatus::Paused,
        StackReleaseStatus::Applying,
    ] {
        stack.status = status;
        assert!(drift_status_update(&stack.clone().into(), &report).is_none());
    }
    stack.status = StackReleaseStatus::Healthy;
    stack.control_state = citadel_primitives::ResourceControlState::Processing;
    assert!(drift_status_update(&stack.clone().into(), &report).is_none());
}

#[test]
fn intentionally_stopped_stack_has_no_drift() {
    let stack = stack(StackReleaseStatus::Stopped, StackDriftPolicy::default());
    let report = calculate_drift(
        &stack,
        &StackRuntimeSnapshot {
            containers: Vec::new(),
            services: Vec::new(),
        },
    )
    .unwrap();
    assert!(!report.has_drift);
}

#[test]
fn stale_state_recovery_only_accepts_stable_container_aggregates() {
    let snapshot = |states: &[(&str, Option<&str>)]| StackRuntimeSnapshot {
        containers: states
            .iter()
            .enumerate()
            .map(|(index, (state, health))| crate::StackRuntimeContainer {
                docker_container_id: format!("container-{index}"),
                service_name: format!("service-{index}"),
                state: (*state).to_owned(),
                health: health.map(str::to_owned),
            })
            .collect(),
        services: Vec::new(),
    };

    assert_eq!(
        stable_runtime_status(&snapshot(&[("running", Some("healthy"))])),
        Some(StackReleaseStatus::Healthy)
    );
    assert_eq!(
        stable_runtime_status(&snapshot(&[("paused", None), ("paused", None)])),
        Some(StackReleaseStatus::Paused)
    );
    assert_eq!(
        stable_runtime_status(&snapshot(&[("exited", None), ("offline", None)])),
        Some(StackReleaseStatus::Stopped)
    );
    assert_eq!(
        stable_runtime_status(&snapshot(&[("running", None), ("exited", None)])),
        Some(StackReleaseStatus::Degraded)
    );
    assert_eq!(
        stable_runtime_status(&snapshot(&[("running", None), ("Created", None)])),
        Some(StackReleaseStatus::Degraded)
    );
    assert_eq!(
        stable_runtime_status(&snapshot(&[("running", None), ("restarting", None)])),
        None
    );
    assert_eq!(
        stable_runtime_status(&snapshot(&[("running", Some("unhealthy"))])),
        Some(StackReleaseStatus::Degraded)
    );
    assert_eq!(
        stable_runtime_status(&StackRuntimeSnapshot {
            containers: Vec::new(),
            services: Vec::new(),
        }),
        None
    );
}

#[test]
fn import_membership_uses_the_services_from_the_verified_host_snapshot() {
    let files = vec!["services: {api: {image: test}, worker: {image: test}}".to_owned()];
    let mut spec: StackSpec = serde_json::from_value(serde_json::json!({
        "$type": "Host", "projectName": "demo", "revision": "draft",
        "host": {"directory": "/demo", "composePaths": ["compose.yaml"]}
    }))
    .unwrap();
    let mut disk = crate::host::HostSnapshot {
        project: "demo".into(),
        target: "fixture:1:2".into(),
        services: vec!["api".into(), "worker".into()],
        ..Default::default()
    };
    spec.pin_host(disk.clone()).unwrap();
    assert_eq!(import_model(&files, &spec).unwrap().services.len(), 2);
    disk.services = vec!["api".into()];
    spec.pin_host(disk).unwrap();
    let active = import_model(&files, &spec).unwrap();
    assert_eq!(active.services.len(), 1);
    assert_eq!(active.services[0].name, "api");
}

#[test]
fn import_fingerprint_changes_with_authoritative_runtime_state() {
    let platform_id = Uuid::now_v7();
    let base = StackImportClaim {
        git_source: None,
        service_ids: Vec::new(),
        orphaned_owner_id: None,
        platform_id,
        platform_name: "swarm".to_owned(),
        project_name: "demo".to_owned(),
        import_kind: crate::StackImportKind::SwarmStack,
        runtime_fingerprint: "sha256:first".to_owned(),
        service_names: vec!["api".to_owned()],
        container_ids: Vec::new(),
        container_names: Vec::new(),
        services: vec![crate::ComposeProjectRuntimeService {
            name: "api".to_owned(),
            image: Some("nginx:1".to_owned()),
            container_count: 1,
            states: vec!["completed".to_owned(), "running:1".to_owned()],
        }],
    };
    let mut changed = base.clone();
    changed.runtime_fingerprint = "sha256:second".to_owned();
    assert_ne!(
        import_runtime_fingerprint(&base),
        import_runtime_fingerprint(&changed)
    );
}

#[test]
fn build_image_override_quotes_service_names_and_uses_resolved_images() {
    let output = build_image_override(&[ResolvedStackBuildImageBinding {
        service_name: "api-worker".to_owned(),
        build_project_id: Uuid::now_v7(),
        image_reference: "registry.test:5000/team/api@sha256:abc".to_owned(),
        digest: Some("sha256:abc".to_owned()),
        build_run_id: Some(Uuid::now_v7()),
    }]);
    assert_eq!(
        output,
        "services:\n  \"api-worker\":\n    image: \"registry.test:5000/team/api@sha256:abc\"\n"
    );
}

#[tokio::test]
async fn git_drift_requires_a_deployed_commit_even_with_an_unapplied_pin() {
    let mut stack = stack(StackReleaseStatus::Healthy, StackDriftPolicy::default());
    stack.stack_source = StackSource::Git;
    stack.spec = Some(serde_json::from_value(serde_json::json!({"$type":"Git", "gitRepoId":Uuid::now_v7(), "branch":"main", "commitSha":"unapplied", "composePaths":["compose.yml","override.yml"]})).unwrap());
    assert!(matches!(
        drift_inputs::git_compose(None, &stack.into(), &CancellationToken::new()).await,
        Err(StackError::Conflict(_))
    ));
}

#[test]
fn git_drift_uses_the_last_full_apply_after_an_edit_or_failed_release() {
    let mut stack = stack(StackReleaseStatus::Healthy, StackDriftPolicy::default());
    stack.stack_source = StackSource::Git;
    let git_spec = |project: &str| -> StackSpec {
        serde_json::from_value(serde_json::json!({
            "$type": "Git", "gitRepoId": Uuid::now_v7(), "branch": "main",
            "composePaths": [format!("{project}.yml")], "projectName": project
        }))
        .unwrap()
    };
    let applied = git_spec("deployed");
    stack.spec = Some(git_spec("draft"));
    stack.git_drift_spec = Some(Box::new(applied.clone()));
    stack.source = Some(
        serde_json::from_value(serde_json::json!({
            "sourceType": "Git", "resolvedCommitSha": "failed"
        }))
        .unwrap(),
    );
    stack.last_applied_git_commit = Some("successful".into());
    let context = crate::StackDriftContext::from(stack);
    assert_eq!(context.project(), "deployed");
    assert_eq!(context.deployed_commit.as_deref(), Some("successful"));
    assert_eq!(context.spec, Some(applied));
}

#[test]
fn git_drift_compares_all_compose_files_and_still_detects_real_drift() {
    let stack = stack(StackReleaseStatus::Healthy, StackDriftPolicy::default());
    let files = vec![
        "services:\n  api:\n    image: nginx\n".into(),
        "services:\n  worker:\n    image: alpine\n".into(),
    ];
    let mut runtime = StackRuntimeSnapshot {
        containers: vec![],
        services: vec![],
    };
    for name in ["api", "worker"] {
        runtime.containers.push(crate::StackRuntimeContainer {
            docker_container_id: name.into(),
            service_name: name.into(),
            state: "Running".into(),
            health: None,
        });
    }
    assert!(
        !compare_compose(
            stack.id,
            stack.platform_id.unwrap(),
            &stack.drift_policy,
            &runtime,
            &files
        )
        .unwrap()
        .has_drift
    );
    runtime.containers.pop();
    let report = compare_compose(
        stack.id,
        stack.platform_id.unwrap(),
        &stack.drift_policy,
        &runtime,
        &files,
    )
    .unwrap();
    assert!(report.has_structural_drift);
    assert!(
        matches!(&report.drifts[0], StackDrift::MissingContainer { service_name } if service_name == "worker")
    );
}

#[test]
fn failed_apply_summary_leaves_advisories_to_the_findings_list() {
    let mut warning = StackProgressItem::system("No-new-privileges is off.");
    warning.event_type = StackApplyEventType::PolicyFinding;
    let mut result = StackRuntimeResult {
        status: StackReleaseStatus::Failed,
        messages: vec![warning],
    };
    assert_eq!(
        super::apply::apply_failure_message(&result),
        "Stack deployment failed."
    );
    assert_eq!(result.policy_findings(), ["No-new-privileges is off."]);
    result
        .messages
        .insert(0, StackProgressItem::system("port already allocated"));
    result.messages[1].message = Some("Failed to verify policy.".into());
    assert_eq!(
        super::apply::apply_failure_message(&result),
        "Stack deployment failed.\nport already allocated"
    );
}

#[test]
fn failed_apply_summary_keeps_redacted_error_before_empty_completion() {
    let mut error = StackProgressItem::system(
        "Error response from daemon: port 8080 is already allocated; secret=private-value",
    );
    error.event_type = StackApplyEventType::StdErr;
    let mut completed =
        StackProgressItem::completed(StackReleaseStatus::Failed, "Stack deployment failed.");
    completed.message = None;
    let mut result = StackRuntimeResult {
        status: StackReleaseStatus::Failed,
        messages: vec![error, completed],
    };
    redact_runtime_messages(&mut result, &["private-value".into()]);
    let message = super::apply::apply_failure_message(&result);
    assert!(message.contains("exit code 1"));
    assert!(message.contains("port 8080 is already allocated"));
    assert!(message.contains("********"));
    assert!(!message.contains("private-value"));
    result.messages[0].event_type = StackApplyEventType::StdOut;
    assert!(super::apply::apply_failure_message(&result).contains("port 8080"));
    result.messages.remove(0);
    assert_eq!(
        super::apply::apply_failure_message(&result),
        "Stack deployment failed (exit code 1)."
    );
}

#[test]
fn compose_failure_summary_does_not_replay_progress_or_duplicate_errors() {
    let error = "Error response from daemon: Conflict. The container name is already in use.";
    let mut messages: Vec<_> = [
        "demo-app Pulled",
        "demo-app-agent Pulled",
        "Network demo-app-copy_default Created",
        "Container demo-app Creating",
        &format!("Container demo-app-agent {error}"),
        error,
    ]
    .into_iter()
    .map(|text| {
        let mut item = StackProgressItem::system(text);
        item.event_type = StackApplyEventType::StdErr;
        item
    })
    .collect();
    for item in &messages[..4] {
        assert!(item.error_detail().is_none());
    }
    assert_eq!(messages[4].error_detail(), Some(error));
    assert_eq!(messages[5].error_detail(), Some(error));
    messages.push(StackProgressItem::completed(
        StackReleaseStatus::Failed,
        "Stack deployment failed.",
    ));
    let result = StackRuntimeResult {
        status: StackReleaseStatus::Failed,
        messages,
    };
    assert_eq!(
        super::apply::apply_failure_message(&result),
        format!("Stack deployment failed (exit code 1).\n{error}")
    );
}

#[tokio::test]
async fn drift_pass_reuses_only_successful_identical_desired_inputs() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Reader(AtomicUsize);
    impl crate::StackSourceMaterializerPort for Reader {
        fn materialize<'a>(
            &'a self,
            _: Uuid,
            revision: GitRevision<'a>,
            paths: Option<&'a [String]>,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<GitStackSnapshot, StackError>> {
            let call = self.0.fetch_add(1, Ordering::SeqCst);
            assert!(matches!(revision, GitRevision::Cached("deployed")));
            let paths = paths.expect("drift reads only the selected Compose inputs");
            assert_eq!(paths[0], if call < 2 { "compose.yml" } else { "extra.yml" });
            assert_eq!(paths.len(), 2);
            Box::pin(async move {
                if call == 0 {
                    return Err(StackError::NotFound);
                }
                Ok(GitStackSnapshot {
                    resolved_commit_sha: "deployed".into(),
                    files: paths
                        .iter()
                        .map(|path| StackSourceFile {
                            relative_path: path.clone(),
                            content: b"services:\n  git:\n    image: nginx\n".to_vec(),
                        })
                        .collect(),
                })
            })
        }
    }
    let reader = Reader(AtomicUsize::new(0));
    let token = CancellationToken::new();
    let mut pass = DriftPass::default();
    let mut stack: crate::StackDriftContext =
        stack(StackReleaseStatus::Healthy, StackDriftPolicy::default()).into();
    let first = pass.load(None, &token, &stack).await.unwrap();
    stack.row_version += 1;
    let same = pass.load(None, &token, &stack).await.unwrap();
    assert!(Arc::ptr_eq(&first, &same));
    if let Some(StackSpec::WebEditor { compose_file, .. }) = &mut stack.spec {
        *compose_file = "services:\n  changed:\n    image: nginx\n".into();
    }
    assert!(
        pass.load(None, &token, &stack)
            .await
            .unwrap()
            .contains("changed")
    );
    stack.spec=Some(serde_json::from_value(serde_json::json!({"$type":"Git","gitRepoId":Uuid::now_v7(),"branch":"main","commitSha":"unapplied","composePaths":["compose.yml","extra.yml"]})).unwrap());
    stack.deployed_commit = Some("deployed".into());
    assert!(pass.load(Some(&reader), &token, &stack).await.is_err());
    let names = pass.load(Some(&reader), &token, &stack).await.unwrap();
    stack.id = Uuid::now_v7();
    assert!(Arc::ptr_eq(
        &names,
        &pass.load(Some(&reader), &token, &stack).await.unwrap()
    ));
    if let Some(StackSpec::Git { compose_paths, .. }) = &mut stack.spec {
        compose_paths.reverse();
    }
    pass.load(Some(&reader), &token, &stack).await.unwrap();
    assert_eq!(reader.0.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn git_sops_discovery_reads_only_declared_files_at_one_commit() {
    use super::source::{Selection, materialize};
    use crate::sops::Plan;

    struct Reader {
        second_commit: &'static str,
    }

    impl StackSourceMaterializerPort for Reader {
        fn materialize<'a>(
            &'a self,
            _: Uuid,
            revision: GitRevision<'a>,
            paths: Option<&'a [String]>,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<GitStackSnapshot, StackError>> {
            let commit = match (revision, paths) {
                (GitRevision::Cached("main"), Some(request)) => {
                    assert_eq!(request, ["app/compose.yml", "override.yml", "app/.env"]);
                    "first"
                }
                (GitRevision::Cached("first"), Some(request)) => {
                    assert_eq!(request, ["app/service.env", "optional.env"]);
                    self.second_commit
                }
                (GitRevision::Cached("main"), None) => "first",
                _ => panic!("unexpected Git source request"),
            };
            Box::pin(async move {
                let files = [
                    ("other/large.bin", "unrelated"),
                    (
                        "app/compose.yml",
                        "services: {web: {env_file: [./service.env, .env]}}",
                    ),
                    (
                        "override.yml",
                        "x: &base {env_file: [service.env, {path: ../optional.env, required: false}]}\n\
                         services: {worker: {<<: *base}}",
                    ),
                    ("app/.env", "MODE=demo"),
                    ("app/service.env", "KEY=ENC[test]\nsops_mac=ENC[test]"),
                ];
                Ok(GitStackSnapshot {
                    resolved_commit_sha: commit.into(),
                    files: files
                        .into_iter()
                        .filter(|(path, _)| {
                            paths.is_none_or(|paths| paths.iter().any(|p| p == path))
                        })
                        .map(|(path, text)| StackSourceFile {
                            relative_path: path.into(),
                            content: text.as_bytes().to_vec(),
                        })
                        .collect(),
                })
            })
        }
    }

    let mut spec: StackSpec = serde_json::from_value(serde_json::json!({
        "$type": "Git", "gitRepoId": Uuid::now_v7(), "branch": "main",
        "composePaths": ["app/compose.yml", "override.yml"], "composeEnvFilesFromRepo": ["app/.env"],
    }))
    .unwrap();
    let cancel = CancellationToken::new();
    let reader = Reader {
        second_commit: "first",
    };
    let discover = materialize(Some(&reader), &spec, Selection::Discovery, &cancel)
        .await
        .unwrap();
    let full = materialize(Some(&reader), &spec, Selection::Review, &cancel)
        .await
        .unwrap();
    assert_eq!(discover.files.len(), 4);
    assert_eq!(full.files.len(), 5);
    let review = Plan::read(&discover, &spec, false).unwrap().review;
    assert_eq!(
        review.revision,
        Plan::read(&full, &spec, false).unwrap().review.revision
    );
    assert!(
        review
            .files
            .iter()
            .any(|f| f.path == "app/service.env" && f.encrypted && f.services == ["web", "worker"])
    );
    assert!(
        review
            .files
            .iter()
            .any(|f| f.path == "optional.env" && f.missing && !f.required)
    );

    let changed = Reader {
        second_commit: "second",
    };
    assert!(matches!(
        materialize(Some(&changed), &spec, Selection::Discovery, &cancel).await,
        Err(StackError::Conflict(_))
    ));

    // A generated path must still be checked against unrelated repository files.
    spec.common_mut().env_file_path = Some("other".into());
    if let StackSpec::Git {
        working_directory, ..
    } = &mut spec
    {
        *working_directory = Some(".".into());
    }
    let source = materialize(Some(&reader), &spec, Selection::Discovery, &cancel)
        .await
        .unwrap();
    assert!(
        matches!(Plan::read(&source, &spec, false), Err(StackError::Validation(message)) if message.contains("generated Bindings file"))
    );
}

#[tokio::test]
async fn git_review_reads_the_cache_and_import_checks_mapped_files_after_synchronization() {
    use super::source::{Selection, materialize};
    struct Reader;
    impl StackSourceMaterializerPort for Reader {
        fn materialize<'a>(
            &'a self,
            _: Uuid,
            revision: GitRevision<'a>,
            paths: Option<&'a [String]>,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<GitStackSnapshot, StackError>> {
            assert!(paths.is_none());
            let sha = match revision {
                GitRevision::Cached("main") => "cached",
                GitRevision::Cached("pinned") => "pinned",
                GitRevision::Synchronize {
                    actor,
                    branch: "main",
                } if actor.value() == Uuid::from_u128(42) => "synced",
                _ => panic!("unexpected source request"),
            };
            Box::pin(async move {
                Ok(GitStackSnapshot {
                    resolved_commit_sha: sha.into(),
                    files: ["app/compose.yml", "app/secret.enc.env"]
                        .map(|path| StackSourceFile {
                            relative_path: path.into(),
                            content: vec![],
                        })
                        .to_vec(),
                })
            })
        }
    }
    let actor = ActorId::new(Uuid::from_u128(42));
    let token = CancellationToken::new();
    let mut spec: StackSpec = serde_json::from_value(serde_json::json!({
        "$type": "Git", "gitRepoId": Uuid::now_v7(), "branch": "main",
        "composePaths": ["app/compose.yml"], "composeEnvFilesFromRepo": ["app/.env"],
    }))
    .unwrap();
    let review = materialize(Some(&Reader), &spec, Selection::Review, &token)
        .await
        .unwrap();
    assert_eq!(review.working_directory, "app");
    assert_eq!(review.resolved_commit_sha.as_deref(), Some("cached"));
    let import = || Selection::Import(actor, StackImportKind::ComposeProject);
    assert!(
        matches!(materialize(Some(&Reader), &spec, import(), &token).await, Err(StackError::Validation(message)) if message.contains("app/.env"))
    );
    spec.common_mut().sops = Some(
        serde_json::from_value(serde_json::json!({
            "files": [{"path":"app/secret.enc.env","useAs":"app/.env"}]
        }))
        .unwrap(),
    );
    // Aliases need a full snapshot to check the destination for conflicts.
    materialize(Some(&Reader), &spec, Selection::Discovery, &token)
        .await
        .unwrap();
    let source = materialize(Some(&Reader), &spec, import(), &token)
        .await
        .unwrap();
    assert_eq!(source.resolved_commit_sha.as_deref(), Some("synced"));
    assert_eq!(source.env_file_paths, ["app/.env"]);
    let applied = materialize(
        Some(&Reader),
        &spec,
        Selection::Apply(actor, Some("pinned")),
        &token,
    )
    .await
    .unwrap();
    assert_eq!(applied.resolved_commit_sha.as_deref(), Some("pinned"));
}
