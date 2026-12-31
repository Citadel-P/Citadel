use super::platform_stats::live_platform_stats;
use super::*;
use crate::api::resources::platforms::views::ContainerView;
use std::sync::Arc;

#[test]
fn health_history_ignores_statistics_and_unrelated_state_patches() {
    let id = Uuid::now_v7();
    let platform = Uuid::now_v7();
    let group = Group::parse(&format!("container-health:{id}")).unwrap();
    let mut event = PublishedRuntimeEvent {
        platform_id: Some(platform),
        resource_type: "Platform",
        resource_id: platform,
        event_kind: "runtimeChanged",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({"dockerResourceType":"containerStats"}),
    };
    assert!(!group.affected_by(&event));
    event.payload = json!({"dockerResourceType":"container", "containerPatches":[{"id":Uuid::now_v7(),"state":"Exited"}]});
    assert!(!group.affected_by(&event));
    event.payload = json!({"dockerResourceType":"container", "containerPatches":[{"id":id,"controlState":"Processing"}]});
    assert!(!group.affected_by(&event));
    event.payload =
        json!({"dockerResourceType":"container", "containerPatches":[{"id":id,"state":"Exited"}]});
    assert!(group.affected_by(&event));
    event.payload = json!({"dockerResourceType":"container", "action":"health_status"});
    assert!(group.affected_by(&event));
    event.payload = json!({"dockerResourceType":"image"});
    assert!(!group.affected_by(&event));
}

#[test]
fn operation_logs_wake_only_the_selected_attempt_without_broadcasting_output() {
    let hub = crate::realtime::RealtimeHub::new(8, Arc::new(crate::metrics::Metrics::default()));
    let mut receiver = hub.subscribe();
    let target = Uuid::now_v7();
    let id = format!("stack-{target}-2");
    hub.publish_operation_logs(&id);
    let update = receiver.try_recv().unwrap();
    assert_eq!(update.payload, json!({"operationId":id}));
    assert!(
        Group::parse(&format!("operation-logs:{id}"))
            .unwrap()
            .affected_by(&update)
    );
    for name in [
        format!("operation-logs:stack-{target}-1"),
        format!("operation:{id}"),
        format!("stack:{target}"),
    ] {
        assert!(!Group::parse(&name).unwrap().affected_by(&update));
    }
}

#[test]
fn build_log_events_only_target_the_matching_run_group() {
    let run = Uuid::now_v7();
    let event = PublishedRuntimeEvent {
        platform_id: None,
        resource_type: "Build",
        resource_id: run,
        event_kind: "buildLogs",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({"entries":[]}),
    };
    assert!(
        Group::parse(&format!("build-run:{run}"))
            .unwrap()
            .affected_by(&event)
    );
    for group in [
        format!("build-run:{}", Uuid::now_v7()),
        format!("build-runs:{run}"),
        "build-projects".into(),
        format!("activity:Build:{run}"),
    ] {
        assert!(
            !Group::parse(&group).unwrap().affected_by(&event),
            "{group}"
        );
    }
}

fn container(node: Option<&str>) -> ContainerView {
    ContainerView {
        health: None,
        owner_names: Vec::new(),
        image_view: None,
        deployment_view: None,
        id: Uuid::now_v7(),
        platform_id: Uuid::now_v7(),
        container_id: "same-docker-id".into(),
        name: "fixture".into(),
        docker_image_id: "image".into(),
        created: 1,
        state: "Running".into(),
        control_state: citadel_primitives::ResourceControlState::Idle,
        updated: 1,
        stack: None,
        is_system: false,
        system_role: None,
        has_citadel_ownership_labels: false,
        is_swarm_task: true,
        docker_node_id: node.map(str::to_owned),
        node_hostname: None,
        projection_observed_at: None,
        projection_stale_since: None,
        projection_stale_reason: None,
        last_stats: None,
        ports: json!({}),
        deployment_id: None,
        stack_id: None,
        capabilities: None,
        backup_coverage: None,
    }
}

#[test]
fn statistics_match_both_node_and_docker_identity() {
    let manager = container(None);
    let worker = container(Some("worker"));
    let other = container(Some("other-worker"));
    let event = PublishedRuntimeEvent {
        platform_id: Some(worker.platform_id),
        resource_type: "Platform",
        resource_id: worker.platform_id,
        event_kind: "stats",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({"dockerNodeId":"worker","stats":[{"dockerContainerId":"same-docker-id","cpuUsage":42,"memoryActive":0,"memoryCache":0,"memoryLimit":0,"rxBytes":0,"txBytes":0,"created":1}]}),
    };
    let values = map_stats(
        &event,
        &[identity(&manager), identity(&worker), identity(&other)],
    );
    assert_eq!(values.len(), 1);
    assert_eq!(values[0]["containerId"], json!(worker.id));
    assert_eq!(
        container_data(worker, Some(&event))
            .unwrap()
            .container_stat
            .unwrap()
            .cpu_usage,
        42.0
    );
    assert!(
        container_data(manager, Some(&event))
            .unwrap()
            .container_stat
            .is_none()
    );
    assert!(
        container_data(other, Some(&event))
            .unwrap()
            .container_stat
            .is_none()
    );
}

#[test]
fn ordinary_manager_statistics_do_not_update_worker_rows() {
    let manager = container(None);
    let worker = container(Some("worker"));
    let event = PublishedRuntimeEvent {
        platform_id: Some(manager.platform_id),
        resource_type: "Platform",
        resource_id: manager.platform_id,
        event_kind: "stats",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({"stats":[{"dockerContainerId":"same-docker-id","cpuUsage":12}]}),
    };
    let values = map_stats(&event, &[identity(&worker), identity(&manager)]);
    assert_eq!(values.len(), 1);
    assert_eq!(values[0]["containerId"], json!(manager.id));
    assert!(
        container_data(worker, Some(&event))
            .unwrap()
            .container_stat
            .is_none()
    );
}

#[test]
fn committed_container_state_patches_skip_full_reads_for_container_groups() {
    let platform = Uuid::now_v7();
    let patch = citadel_platforms::containers::ContainerStatePatch {
        id: Uuid::now_v7(),
        platform_id: platform,
        container_id: "docker-123".into(),
        state: Some("Exited".into()),
        control_state: Some("Idle".into()),
        updated: Some(42),
        docker_node_id: None,
    };
    let hub = crate::realtime::RealtimeHub::new(8, Arc::new(crate::metrics::Metrics::default()));
    let mut receiver = hub.subscribe();
    hub.publish_container_state_patches(platform, std::slice::from_ref(&patch));
    let event = receiver.try_recv().unwrap();

    for name in [
        format!("containers:{platform}"),
        format!("docker-daemon:{platform}"),
    ] {
        let group = crate::realtime_groups::Group::parse(&name).unwrap();
        assert!(group.affected_by(&event));
        let snapshot =
            ApplicationGroupReader::container_patch_snapshot(&group, Some(&event), Some(platform))
                .unwrap();
        assert!(snapshot.rows.is_empty());
        assert_eq!(snapshot.events.len(), 1);
        assert!(
            snapshot.events[0].arguments[0]
                .to_string()
                .contains("docker-123")
        );
    }

    let group =
        crate::realtime_groups::Group::parse(&format!("deployment:{}", Uuid::now_v7())).unwrap();
    assert!(
        ApplicationGroupReader::container_patch_snapshot(&group, Some(&event), Some(platform))
            .is_none()
    );
}

fn identity(c: &ContainerView) -> citadel_platforms::ContainerIdentity {
    citadel_platforms::ContainerIdentity {
        id: c.id,
        platform_id: c.platform_id,
        deployment_id: c.deployment_id,
        stack_id: c.stack_id,
        container_id: c.container_id.clone(),
        docker_node_id: c.docker_node_id.clone(),
    }
}

#[test]
fn state_patches_do_not_reload_platform_summaries_or_unrelated_details() {
    let platform = Uuid::now_v7();
    let id = Uuid::now_v7();
    let event = PublishedRuntimeEvent {
        platform_id: Some(platform),
        resource_type: "Platform",
        resource_id: platform,
        event_kind: "runtimeChanged",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({"dockerResourceType":"container","containerPatches":[{"id":id}]}),
    };
    assert!(
        Group::parse(&format!("container-info:{id}"))
            .unwrap()
            .affected_by(&event)
    );
    for group in [
        "platforms".into(),
        "stacks".into(),
        "deployments".into(),
        format!("container-info:{}", Uuid::now_v7()),
        format!("activity:Stack:{}", Uuid::now_v7()),
    ] {
        assert!(
            !Group::parse(&group).unwrap().affected_by(&event),
            "{group}"
        );
    }
}

#[test]
fn platform_stats_use_current_samples_and_preserve_normalization() {
    let context = citadel_platforms::PlatformTelemetryContext {
        cpu_count: 4,
        mem_total: 1024,
        network_count: 1,
        volume_count: 2,
        image_count: 3,
        descriptor: json!({"containerCount":6}),
    };
    let sample = json!({"created":42,"memoryActive":512.0,"cpuUsage":200.0,"rxBytes":100,"txBytes":200,
        "containerIo":[{"containerId":"physical-container","rxBytes":100,"txBytes":200,"blockReadBytes":null,"blockWriteBytes":42}],
        "metadata":{"memTotal":2048,"containersRunning":3,"containerCount":6}});
    let value = live_platform_stats(Uuid::nil(), &context, &sample, None).unwrap();
    assert_eq!(value["stat"]["created"], 42);
    assert_eq!(value["stat"]["cpuUsage"], 50.0);
    assert_eq!(value["stat"]["memoryUsage"], 25.0);
    assert_eq!(value["stat"]["containerIo"], sample["containerIo"]);
    assert_eq!(value["containersRunning"], 3);
    assert!(live_platform_stats(Uuid::nil(), &context, &Value::Null, None).is_none());
}

#[test]
fn copy_progress_only_invalidates_its_operation_and_resynchronizes_on_reconnect() {
    let id = Uuid::now_v7();
    let group = Group::parse(&format!("resource-copy:{id}")).unwrap();
    let mut event = PublishedRuntimeEvent {
        platform_id: None,
        resource_type: "ResourceCopy",
        resource_id: id,
        event_kind: "progressChanged",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({}),
    };
    assert!(group.affected_by(&event));
    assert!(
        !Group::parse(&format!("resource-copy:{}", Uuid::now_v7()))
            .unwrap()
            .affected_by(&event)
    );
    assert!(!Group::parse("stacks").unwrap().affected_by(&event));
    event.resource_id = Uuid::nil();
    assert!(group.affected_by(&event));
    event.resource_type = "BackupPolicy";
    assert!(!group.affected_by(&event));
}

#[test]
fn script_updates_target_only_the_action_and_its_run_history() {
    let action = Uuid::now_v7();
    let mut event = PublishedRuntimeEvent {
        platform_id: None,
        resource_type: "Script",
        resource_id: action,
        event_kind: "resourceChanged",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({}),
    };
    for prefix in ["script", "scripts-runs"] {
        assert!(
            Group::parse(&format!("{prefix}:{action}"))
                .unwrap()
                .affected_by(&event)
        );
        assert!(
            !Group::parse(&format!("{prefix}:{}", Uuid::now_v7()))
                .unwrap()
                .affected_by(&event)
        );
    }
    assert!(Group::parse("scripts").unwrap().affected_by(&event));
    event.resource_id = Uuid::nil();
    assert!(
        Group::parse(&format!("scripts-runs:{action}"))
            .unwrap()
            .affected_by(&event)
    );
    event.resource_type = "Build";
    assert!(
        !Group::parse(&format!("scripts-runs:{action}"))
            .unwrap()
            .affected_by(&event)
    );
}

#[test]
fn platform_stats_node_io_preserves_scope_and_excludes_connected_host() {
    let context = citadel_platforms::PlatformTelemetryContext {
        cpu_count: 4,
        mem_total: 1024,
        network_count: 1,
        volume_count: 2,
        image_count: 3,
        descriptor: json!({"nodeID":"manager"}),
    };
    let sample = json!({"created":42,"cpuUsage":999,"memoryActive":999,
        "containerIo":[{"containerId":"same-id","rxBytes":100,"txBytes":200}]});
    let value = live_platform_stats(Uuid::nil(), &context, &sample, Some("worker")).unwrap();
    assert_eq!(value["ioOnly"], true);
    assert_eq!(value["ioNodeId"], "worker");
    assert_eq!(value["stat"]["containerIo"][0]["nodeId"], "worker");
    assert_eq!(value["stat"]["containerIo"][0]["created"], 42);
    assert!(value["stat"]["cpuUsage"].is_null());
    assert!(value.get("memTotal").is_none());
    assert!(live_platform_stats(Uuid::nil(), &context, &sample, Some("manager")).is_none());
    let empty = json!({"created":43,"containerIo":[]});
    assert!(live_platform_stats(Uuid::nil(), &context, &empty, Some("worker")).is_some());
}

#[test]
fn detail_statistics_select_only_the_requested_identity_and_stack() {
    let target = identity(&container(Some("worker")));
    let stack = Uuid::now_v7();
    let mut member = target.clone();
    member.stack_id = Some(stack);
    let event = PublishedRuntimeEvent {
        platform_id: Some(target.platform_id),
        resource_type: "Platform",
        resource_id: target.platform_id,
        event_kind: "runtimeChanged",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({"dockerNodeId":"worker","stats":(0..10000).map(|i|json!({"dockerContainerId":if i==9999 {target.container_id.clone()} else {format!("other-{i}")},"cpuUsage":i})).collect::<Vec<_>>()}),
    };
    let stat = map_stat(&event, &target).unwrap();
    assert_eq!(stat["cpuUsage"], 9999);
    let mut wrong_node = target.clone();
    wrong_node.docker_node_id = None;
    assert!(map_stat(&event, &wrong_node).is_none());
    let identities = [member, target];
    let stats = map_stats_for(
        &event,
        identities.iter().filter(|c| c.stack_id == Some(stack)),
    );
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0], stat);
}

#[test]
fn typed_workload_selection_preserves_full_refreshes_and_truncated_membership() {
    use citadel_primitives::health::WorkloadHealth;
    let platform = Uuid::now_v7();
    let other = Uuid::now_v7();
    let mut change = PublishedRuntimeEvent {
        platform_id: Some(platform),
        resource_type: "Platform",
        resource_id: platform,
        event_kind: "runtimeChanged",
        resource_revision: 1,
        reads: Default::default(),
        containers: Default::default(),
        payload: json!({"dockerResourceType":"container", "action":"health_status: unhealthy", "runtimeResourceId":"changed"}),
    };
    let mut health = WorkloadHealth::default();
    let selection = WorkloadSelection::new(Some(&change), "stackIds");
    assert_eq!(selection.platform, Some(platform));
    assert!(!selection.includes(other, Some(platform), &health));
    health.members_truncated = true;
    assert!(selection.includes(other, Some(platform), &health));
    assert!(!selection.includes(other, Some(other), &health));
    assert!(matches!(selection.style(), RowStyle::UpdatePatch));
    health.members_truncated = false;
    health.members.push(
        serde_json::from_value(json!({
            "containerId":null,"dockerContainerId":"changed","taskId":null,
            "platformId":platform,"nodeId":null,"name":"member","service":"web",
            "state":"Running","available":true,"observation":null
        }))
        .unwrap(),
    );
    assert!(selection.includes(other, Some(platform), &health));
    change.payload["action"] = json!("destroy");
    assert!(WorkloadSelection::new(Some(&change), "stackIds").includes(
        other,
        Some(platform),
        &WorkloadHealth::default()
    ));
    for event in [
        None,
        Some(&PublishedRuntimeEvent {
            resource_type: "Stack",
            ..change.clone()
        }),
        Some(&PublishedRuntimeEvent {
            platform_id: None,
            ..change.clone()
        }),
    ] {
        let selection = WorkloadSelection::new(event, "stackIds");
        assert!(selection.includes(other, Some(other), &WorkloadHealth::default()));
        assert!(matches!(selection.style(), RowStyle::Update));
        assert!(selection.platform.is_none());
    }
    assert!(matches!(
        selection.detail_style(Some(&change)),
        RowStyle::UpdatePatch
    ));
    change.resource_type = "Binding";
    let mut subscription = GroupSubscription::new(Group::parse(&format!("stack:{other}")).unwrap());
    let row = json!({"id":other,"rowVersion":1,"bindingStatus":"Missing"});
    for event in [None, Some(&change), Some(&change)] {
        let selection = WorkloadSelection::new(event, "stackIds");
        let snapshot = rows(
            "StackInfoUpdated",
            vec![&row],
            selection.detail_style(event),
        )
        .unwrap();
        let updates = subscription.apply(snapshot, 1).unwrap();
        assert_eq!(
            updates[0].arguments,
            [row.clone(), json!("update"), json!("bindings")]
        );
    }
    change.resource_type = "BackupCoverage";
    change.payload = json!({"stackIds":[other],"deploymentIds":[]});
    let scoped = WorkloadSelection::new(Some(&change), "stackIds");
    assert_eq!(scoped.owners.as_deref(), Some([other].as_slice()));
    assert!(scoped.includes(other, Some(platform), &health));
    assert!(!scoped.includes(platform, Some(platform), &health));
    assert!(matches!(scoped.style(), RowStyle::UpdatePatch));
    change.payload["resync"] = json!(true);
    assert!(matches!(
        WorkloadSelection::new(Some(&change), "stackIds").style(),
        RowStyle::Update
    ));
}

#[test]
fn workload_catalogs_reconcile_one_owner_and_keep_batch_resyncs() {
    let owner = Uuid::now_v7();
    for (resource_type, key) in [
        ("Deployment", "deploymentIds"),
        ("Stack", "stackIds"),
        ("SwarmService", "serviceIds"),
    ] {
        let mut event = PublishedRuntimeEvent {
            platform_id: None,
            resource_type,
            resource_id: owner,
            event_kind: "deleted",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        let (selection, style) = WorkloadSelection::catalog(Some(&event), resource_type, key);
        assert_eq!(selection.owners, Some(vec![owner]));
        assert!(matches!(style, RowStyle::OwnerPatch(id) if id==owner));
        event.resource_id = Uuid::nil();
        event.payload = json!({"resourceIds":[owner,Uuid::now_v7()]});
        let (selection, style) = WorkloadSelection::catalog(Some(&event), resource_type, key);
        assert!(selection.owners.is_none());
        assert!(matches!(style, RowStyle::Update));
    }
}
