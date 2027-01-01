use sha2::{Digest, Sha256};

#[test]
fn protocol_sources_preserve_the_accepted_wire_contract() {
    // Central Agent updates add commands 6–8 and new RPC/messages. Existing
    // field numbers, command discriminants and authenticated envelopes are unchanged.
    // Container block I/O counters add optional fields 7–8 without changing existing statistics.
    // Active filesystem cache adds optional field 9, preserving working-set fields and absence.
    // Agent update settlement adds source identity fields and runtime image evidence.
    // Post-commit cleanup adds request field 5 and an explicit response acknowledgement;
    // empty/default responses never prove deletion and ordinary settlement remains unchanged.
    // Volume system classification adds field 14; existing field numbers are unchanged.
    // Image requests add opt-in identity-only reads. Volume inspect adds a read mode with Details as the default.
    // The override model retires Container and Deployment grant deadlines and Stack host requests.
    // Their wire numbers are reserved. Stack service and Swarm notices retain their numbers.
    // Deployment Apply adds private cgroup selection (6) and Stack Apply adds optional rule details (7).
    // Configured network IDs use repeated field 23. Missing IDs provide no ownership evidence.
    // WorkloadObservation retires the unused host-deviation labels and reserves field 10.
    // Managed files add Deployment admission fields 2–3, target-to-volume map 10,
    // and Stack Apply fields 27–28. Swarm update fields 9–10 select Scale or
    // Force Update without sending a pending task spec.
    // Stack Apply event 6 distinguishes preflight rejection from a failed rollout.
    // Deployment Apply retains the created container ID with startup diagnostics (3) and Created state (3).
    // Deployment Apply field 7 preserves an explicit stop without issuing Docker Start.
    // Stack Apply field 29 carries the optional Registry namespace for rendered image checks.
    // Host project operations use StackService.HostFiles and Edge 135.
    // Captured Host selections travel with ordinary Apply in optional field 30.
    // ScriptEvent adds outputs JSON to successful terminal frames (8) without changing log fields.
    let sources = [
        (
            "script_service.proto",
            include_str!("../proto/script_service.proto"),
            "fe7c5a134f1523850f344bee580de570496402aa677b62c0c3b47a97bfd4c653",
        ),
        (
            "edge_agent_service.proto",
            include_str!("../proto/edge_agent_service.proto"),
            "67017021112995bf0114bdc6b21d1016c44b946a2916069061e22f863c66d5d6",
        ),
        (
            "shared_models.proto",
            include_str!("../proto/shared_models.proto"),
            "53f30f2c2cb7b45821c64fd0c434e534122c4f74f2915bdb781f52728b43f097",
        ),
        (
            "platform_service.proto",
            include_str!("../proto/platform_service.proto"),
            "5684e43f6f758fe27854abc29727bdaf25185ca55f84669bb6bfd3fe6eb7dac3",
        ),
        (
            "container_service.proto",
            include_str!("../proto/container_service.proto"),
            "292b95ee86c59dd77d0d357797d1dac3a368686dbd664921880203cf1e4bc6fe",
        ),
        (
            "deployment_service.proto",
            include_str!("../proto/deployment_service.proto"),
            "08c262d966a191b5abb5f285f97dc0632a7cc6d442481394e9d722ffda0188f4",
        ),
        (
            "stack_service.proto",
            include_str!("../proto/stack_service.proto"),
            "5023ba3f47c2b5e6a146533964ae527a7eecee891305605ccd48f18b52aeba30",
        ),
        (
            "image_service.proto",
            include_str!("../proto/image_service.proto"),
            "888a4968b179f6176f4ad39c5c0baccb42665b64ee983f96d1af1167332849fc",
        ),
        (
            "network_service.proto",
            include_str!("../proto/network_service.proto"),
            "a8ace023dd582a007f74b211f69acfd28bb8ecb86813b44b8026b3df340e21bd",
        ),
        (
            "volume_service.proto",
            include_str!("../proto/volume_service.proto"),
            "960a0954d6be206730727e4799d7e62902c3acd37aa7ee1a46c5e02be8d7eabd",
        ),
        (
            "swarm_service.proto",
            include_str!("../proto/swarm_service.proto"),
            "dd9c64ed464b50cda2cb56a9130a27f92339e3a181b0f7aaa4822c4e771082a8",
        ),
    ];
    for (name, source, expected) in sources {
        let normalized = source.replace("\r\n", "\n");
        let actual: String = Sha256::digest(normalized.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            actual, expected,
            "protocol source changed: {name}; review wire compatibility before updating the baseline"
        );
    }
    // Protocol 3 changes the contents of public_key and signature while retaining their wire tags.
    assert_eq!(citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION, 3);
}

#[test]
fn stack_apply_registry_namespace_has_a_distinct_optional_wire_field() {
    use citadel_contracts::citadel::stacks::v1::StackApplyRequest;
    use prost::Message;
    let mut apply = StackApplyRequest::default();
    assert!(apply.encode_to_vec().is_empty());
    assert_eq!(apply.registry_namespace, None);
    apply.registry_namespace = Some("org".into());
    let bytes = apply.encode_to_vec();
    assert_eq!(bytes, [0xea, 0x01, 3, b'o', b'r', b'g']);
    assert_eq!(StackApplyRequest::decode(bytes.as_slice()).unwrap(), apply);
}

#[test]
fn host_files_have_separate_command_and_optional_apply_selection() {
    use citadel_contracts::citadel::{edge::v1::EdgeCommandKind, stacks::v1::StackApplyRequest};
    use prost::Message;
    assert_eq!(EdgeCommandKind::StackHostFiles as i32, 135);
    let mut apply = StackApplyRequest::decode(&[][..]).unwrap();
    assert_eq!(apply.host_selection_json, None);
    apply.host_selection_json = Some(b"{}".to_vec());
    let bytes = apply.encode_to_vec();
    assert_eq!(bytes, [0xf2, 0x01, 2, b'{', b'}']);
    assert_eq!(StackApplyRequest::decode(bytes.as_slice()).unwrap(), apply);
}

#[test]
fn missing_platform_security_observations_do_not_imply_successful_checks() {
    use citadel_contracts::citadel::edge::v1::EdgeCommandKind;
    use citadel_contracts::citadel::shared_models::v1::{
        InspectContainerResponse, PlatformInfoResponse,
    };
    use prost::Message;

    let info = PlatformInfoResponse::decode(&[][..]).unwrap();
    assert!(info.security.is_none());
    assert!(info.host_updates.is_none());
    let container = InspectContainerResponse::decode(&[][..]).unwrap();
    assert!(!container.admission_evaluated);
    assert!(
        !citadel_contracts::citadel::shared_models::v1::WorkloadObservation::decode(&[][..])
            .unwrap()
            .complete
    );
    assert_eq!(EdgeCommandKind::ContainerObservePolicy as i32, 133);
    assert_eq!(EdgeCommandKind::SwarmObservePolicy as i32, 134);
    assert!(container.admission_findings.is_empty());
    assert_eq!(EdgeCommandKind::PlatformRefreshHostUpdates as i32, 123);
    assert!(EdgeCommandKind::try_from(80).is_err());
    for retired in [126, 127] {
        assert!(EdgeCommandKind::try_from(retired).is_err());
    }
    assert_eq!(EdgeCommandKind::ContainerStart as i32, 14);
    assert_eq!(EdgeCommandKind::ContainerUnpause as i32, 17);
    assert_eq!(EdgeCommandKind::ContainerRestart as i32, 18);
    assert_eq!(EdgeCommandKind::DeploymentApplyWithAdmission as i32, 129);
    assert_eq!(EdgeCommandKind::DeploymentVerifyAdmission as i32, 130);
}

// The accepted additions use new field numbers and preserve old-peer defaults.
#[test]
fn health_collection_is_opt_in_and_old_inventory_preserves_unknown_evidence() {
    use citadel_contracts::citadel::containers::v1::ListContainersRequest;
    use citadel_contracts::citadel::shared_models::v1::{
        ContainerHealthObservation, ContainerMessage,
    };
    use prost::Message;

    #[derive(Clone, PartialEq, Message)]
    struct OldContainer {
        #[prost(string, tag = "1")]
        id: String,
    }

    assert!(
        !ListContainersRequest::decode(&[][..])
            .unwrap()
            .observe_health
    );
    let request = ListContainersRequest {
        observe_health: true,
        ..Default::default()
    };
    assert_eq!(request.encode_to_vec(), [0x30, 1]); // field 6, bool

    let old = OldContainer {
        id: "exact-container-id".into(),
    };
    let decoded = ContainerMessage::decode(old.encode_to_vec().as_slice()).unwrap();
    assert_eq!(decoded.id, old.id);
    assert!(decoded.network_ids.is_empty());
    assert!(decoded.health_observation.is_none());
    let mut current = ContainerMessage {
        health_observation: Some(Default::default()),
        ..Default::default()
    };
    assert_eq!(current.encode_to_vec(), [0xb2, 0x01, 0]); // field 22, message
    current.id = old.id.clone();
    current.network_ids = vec!["configured-network".into()];
    current.health_observation = Some(ContainerHealthObservation {
        configuration: "Enabled".into(),
        result: Some("Healthy".into()),
        observed_at: 42,
        exit_code: Some(0),
        oom_killed: Some(false),
        ..Default::default()
    });
    let encoded = current.encode_to_vec();
    assert_eq!(OldContainer::decode(encoded.as_slice()).unwrap().id, old.id);
    assert_eq!(
        ContainerMessage::decode(encoded.as_slice()).unwrap(),
        current
    );
    let missing = ContainerHealthObservation::decode(&[][..]).unwrap();
    assert!(missing.result.is_none());
    assert!(missing.exit_code.is_none());
    assert!(missing.oom_killed.is_none());
}

#[test]
fn health_inspection_additions_preserve_old_status_and_unknown_configuration() {
    use citadel_contracts::citadel::shared_models::v1::{
        ContainerConfig, ContainerHealthcheck, Health, HealthLog, InspectContainerResponse,
    };
    use prost::Message;

    assert!(
        !InspectContainerResponse::decode(&[][..])
            .unwrap()
            .health_metadata_observed
    );
    assert!(
        ContainerConfig::decode(&[][..])
            .unwrap()
            .healthcheck
            .is_none()
    );
    let inspected = InspectContainerResponse {
        health_metadata_observed: true,
        ..Default::default()
    };
    assert_eq!(inspected.encode_to_vec(), [0xd0, 0x01, 1]); // field 26, bool
    let mut config = ContainerConfig {
        healthcheck: Some(Default::default()),
        ..Default::default()
    };
    assert_eq!(config.encode_to_vec(), [0xc2, 0x01, 0]); // field 24, message
    config.healthcheck = Some(ContainerHealthcheck {
        test: vec!["CMD".into(), "check".into()],
        interval: Some(30),
        timeout: Some(5),
        retries: Some(3),
        start_period: Some(10),
        start_interval: Some(2),
    });
    assert_eq!(
        ContainerConfig::decode(config.encode_to_vec().as_slice()).unwrap(),
        config
    );

    #[derive(Clone, PartialEq, Message)]
    struct OldHealth {
        #[prost(message, optional, tag = "1")]
        status: Option<String>,
        #[prost(message, optional, tag = "2")]
        failing_streak: Option<i32>,
    }
    let old = OldHealth {
        status: Some("healthy".into()),
        failing_streak: Some(0),
    };
    assert!(
        Health::decode(old.encode_to_vec().as_slice())
            .unwrap()
            .log
            .is_empty()
    );
    let mut current = Health {
        log: vec![Default::default()],
        ..Default::default()
    };
    assert_eq!(current.encode_to_vec(), [0x1a, 0]); // field 3, message
    current.status = old.status.clone();
    current.failing_streak = old.failing_streak;
    current.log = vec![HealthLog {
        start: Some("start".into()),
        end: Some("end".into()),
        exit_code: Some(0),
        output: Some("ok".into()),
    }];
    let encoded = current.encode_to_vec();
    assert_eq!(OldHealth::decode(encoded.as_slice()).unwrap(), old);
    assert_eq!(Health::decode(encoded.as_slice()).unwrap(), current);
}

#[test]
fn container_mount_inventory_uses_additive_fields_and_preserves_unknown_state() {
    use citadel_contracts::citadel::shared_models::v1::ContainerMessage;
    use prost::Message;

    let absent = ContainerMessage::decode(&[][..]).unwrap();
    assert!(absent.mounts.is_empty());
    assert!(!absent.mounts_observed);

    let mut observed = ContainerMessage {
        mounts_observed: true,
        ..Default::default()
    };
    assert_eq!(observed.encode_to_vec(), [0xa8, 0x01, 1]); // field 21, bool
    observed.mounts.push(Default::default());
    assert_eq!(observed.encode_to_vec(), [0xa2, 0x01, 0, 0xa8, 0x01, 1]); // field 20, message
    let round_trip = ContainerMessage::decode(observed.encode_to_vec().as_slice()).unwrap();
    assert!(round_trip.mounts_observed);
    assert_eq!(round_trip.mounts.len(), 1);
}

#[test]
fn agent_update_settlement_uses_additive_identity_fields() {
    use citadel_contracts::citadel::platforms::v1::{
        AgentUpdateDrainRequest, AgentUpdateDrainResponse, AgentUpdateInfo,
    };
    use prost::Message;

    let drain = AgentUpdateDrainRequest::decode(&[][..]).unwrap();
    assert!(drain.source_container_id.is_empty());
    assert!(drain.source_image.is_empty());
    assert!(!drain.cleanup);
    assert!(
        !AgentUpdateDrainResponse::decode(&[][..])
            .unwrap()
            .cleanup_completed
    );
    let response = AgentUpdateDrainResponse {
        cleanup_completed: true,
    };
    assert_eq!(response.encode_to_vec(), [0x08, 1]);
    <()>::decode(response.encode_to_vec().as_slice()).unwrap();

    assert!(
        AgentUpdateInfo::decode(&[][..])
            .unwrap()
            .runtime_image
            .is_empty()
    );
    let drain = AgentUpdateDrainRequest {
        source_container_id: "s".into(),
        source_image: "i".into(),
        cleanup: true,
        ..Default::default()
    };
    assert_eq!(
        drain.encode_to_vec(),
        [0x1a, 1, b's', 0x22, 1, b'i', 0x28, 1]
    ); // fields 3–5
    let info = AgentUpdateInfo {
        runtime_image: "r".into(),
        ..Default::default()
    };
    assert_eq!(info.encode_to_vec(), [0x3a, 1, b'r']); // field 7
}

#[test]
fn container_block_io_counters_are_optional_additive_wire_fields() {
    use citadel_contracts::citadel::shared_models::v1::ContainerStatMessage;
    use prost::Message;

    let absent = ContainerStatMessage::decode(&[][..]).unwrap();
    assert!(absent.block_read_bytes.is_none());
    assert!(absent.block_write_bytes.is_none());

    let counters = ContainerStatMessage {
        block_read_bytes: Some(0.0),
        block_write_bytes: Some(0.0),
        ..Default::default()
    };
    // Fields 7 and 8 are DoubleValue messages, preserving observed zero vs absence.
    assert_eq!(counters.encode_to_vec(), [0x3a, 0, 0x42, 0]);
    let sample = ContainerStatMessage {
        rx_bytes: 123.0,
        tx_bytes: 456.0,
        block_read_bytes: Some(789.0),
        block_write_bytes: Some(1011.0),
        ..Default::default()
    };
    assert_eq!(
        ContainerStatMessage::decode(sample.encode_to_vec().as_slice()).unwrap(),
        sample
    );
}

#[test]
fn container_active_cache_is_an_optional_additive_wire_field() {
    use citadel_contracts::citadel::shared_models::v1::ContainerStatMessage;
    use prost::Message;

    #[derive(Clone, PartialEq, Message)]
    struct OldMemoryStat {
        #[prost(double, tag = "1")]
        memory_active: f64,
        #[prost(double, tag = "2")]
        memory_cache: f64,
    }

    let old = OldMemoryStat {
        memory_active: 100.0,
        memory_cache: 20.0,
    };
    let mut current = ContainerStatMessage::decode(old.encode_to_vec().as_slice()).unwrap();
    assert!(current.memory_active_cache.is_none());

    for active_cache in [0.0_f64, 30.0] {
        let field_only = ContainerStatMessage {
            memory_active_cache: Some(active_cache),
            ..Default::default()
        };
        // Field 9 is a DoubleValue message: observed zero has an empty payload,
        // while a nonzero value contains field 1's fixed64 representation.
        let mut expected = vec![0x4a, 0];
        if active_cache != 0.0 {
            expected = vec![0x4a, 9, 0x09];
            expected.extend(active_cache.to_le_bytes());
        }
        assert_eq!(field_only.encode_to_vec(), expected);
        current.memory_active_cache = Some(active_cache);
        let encoded = current.encode_to_vec();
        assert_eq!(OldMemoryStat::decode(encoded.as_slice()).unwrap(), old);
        assert_eq!(
            ContainerStatMessage::decode(encoded.as_slice()).unwrap(),
            current
        );
    }
}

#[test]
fn container_metadata_and_capture_time_are_additive_wire_fields() {
    use citadel_contracts::citadel::containers::v1::{
        ContainersStatsResponse, ListContainersRequest,
    };
    use prost::Message;

    let old_request = ListContainersRequest::decode(&[][..]).unwrap();
    assert!(!old_request.metadata_only);
    let request = ListContainersRequest {
        metadata_only: true,
        ..Default::default()
    };
    assert_eq!(request.encode_to_vec(), [0x28, 1]); // field 5, bool

    let old_stats = ContainersStatsResponse::decode(&[][..]).unwrap();
    assert_eq!(old_stats.captured_at, None);
    let stats = ContainersStatsResponse {
        captured_at: Some(42),
        ..Default::default()
    };
    assert_eq!(stats.encode_to_vec(), [0x10, 42]); // field 2, int64
}

#[test]
fn image_comparison_fields_are_additive_and_old_peers_preserve_unknown_metadata() {
    use citadel_contracts::citadel::images::v1::{
        DistributionInspectRequest, DistributionInspectResponse, ImageMetadata,
        ImageMetadataRecord, InspectImageResponse, OciDescriptorResponse, OciPlatformResponse,
    };
    use prost::Message;

    assert!(
        DistributionInspectRequest::decode(&[][..])
            .unwrap()
            .target_platform
            .is_none()
    );
    let old_response = DistributionInspectResponse::decode(&[][..]).unwrap();
    assert!(old_response.config_digest.is_empty());
    assert!(old_response.manifest_digest.is_empty());
    assert!(old_response.metadata.is_none());
    assert!(
        InspectImageResponse::decode(&[][..])
            .unwrap()
            .variant
            .is_none()
    );
    assert!(
        OciPlatformResponse::decode(&[][..])
            .unwrap()
            .variant
            .is_empty()
    );

    let target = DistributionInspectRequest {
        target_platform: Some(Default::default()),
        ..Default::default()
    };
    assert_eq!(target.encode_to_vec(), [0x1a, 0]); // field 3, message
    let metadata = DistributionInspectResponse {
        config_digest: "c".into(),
        manifest_digest: "m".into(),
        ..Default::default()
    };
    assert_eq!(metadata.encode_to_vec(), [0x1a, 1, b'c', 0x22, 1, b'm']); // fields 3 and 4
    let version = DistributionInspectResponse {
        metadata: Some(ImageMetadata {
            labels: Some(ImageMetadataRecord {
                version: "2".into(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(version.encode_to_vec(), [0x2a, 5, 0x0a, 3, 0x0a, 1, b'2']); // field 5
    let platform = OciPlatformResponse {
        variant: "v".into(),
        ..Default::default()
    };
    assert_eq!(platform.encode_to_vec(), [0x22, 1, b'v']); // field 4
    let inspection = InspectImageResponse {
        variant: Some("v".into()),
        ..Default::default()
    };
    assert_eq!(inspection.encode_to_vec(), [0x92, 0x01, 3, 0x0a, 1, b'v']); // field 18, StringValue

    #[derive(Clone, PartialEq, Message)]
    struct OldDistributionResponse {
        #[prost(message, optional, tag = "1")]
        descriptor: Option<OciDescriptorResponse>,
        #[prost(message, repeated, tag = "2")]
        platforms: Vec<OciPlatformResponse>,
    }
    let response = DistributionInspectResponse {
        metadata: version.metadata,
        descriptor: Some(OciDescriptorResponse {
            digest: "top-level-digest".into(),
            ..Default::default()
        }),
        platforms: vec![OciPlatformResponse {
            architecture: "amd64".into(),
            os: "linux".into(),
            ..Default::default()
        }],
        ..metadata
    };
    let old = OldDistributionResponse::decode(response.encode_to_vec().as_slice()).unwrap();
    assert_eq!(old.descriptor.unwrap().digest, "top-level-digest");
    assert_eq!(old.platforms[0].architecture, "amd64");
}

#[test]
fn image_inspection_identity_fields_are_additive_and_absence_stays_unknown() {
    use citadel_contracts::citadel::images::v1::InspectImageResponse;
    use prost::Message;
    #[derive(Clone, PartialEq, Message)]
    struct OldInspection {
        #[prost(string, tag = "11")]
        id: String,
    }
    let old = OldInspection {
        id: "display-id".into(),
    };
    let decoded = InspectImageResponse::decode(old.encode_to_vec().as_slice()).unwrap();
    assert!(decoded.config_digest.is_none() && decoded.content_digest.is_none());
    for (config_digest, content_digest, field) in [
        (Some("c".into()), None, 0x9a),
        (None, Some("c".into()), 0xa2),
    ] {
        let response = InspectImageResponse {
            config_digest,
            content_digest,
            ..Default::default()
        };
        assert_eq!(response.encode_to_vec(), [field, 0x01, 3, 0x0a, 1, b'c']);
        let response = InspectImageResponse {
            id: old.id.clone(),
            ..response
        };
        assert_eq!(
            OldInspection::decode(response.encode_to_vec().as_slice())
                .unwrap()
                .id,
            old.id
        );
    }
}

#[test]
fn network_attachments_are_additive_and_old_peers_preserve_network_identity() {
    use citadel_contracts::citadel::shared_models::v1::{Network, NetworkAttachment};
    use prost::Message;

    #[derive(Clone, PartialEq, Message)]
    struct OldNetwork {
        #[prost(string, tag = "1")]
        name: String,
        #[prost(string, tag = "2")]
        id: String,
    }
    let old = OldNetwork {
        name: "application_backend".into(),
        id: "network-id".into(),
    };
    let mut current = Network::decode(old.encode_to_vec().as_slice()).unwrap();
    assert!(current.containers.is_empty());
    let attachment = NetworkAttachment {
        name: "web".into(),
        endpoint_id: "endpoint-id".into(),
        mac_address: "02:42:ac:14:00:02".into(),
        ipv4_address: "172.20.0.2/24".into(),
        ipv6_address: "fd00::2/64".into(),
    };
    let map_only = Network {
        containers: [(
            "c".into(),
            NetworkAttachment {
                name: "n".into(),
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    };
    // Field 17, map entry: string key (field 1), message value (field 2).
    assert_eq!(
        map_only.encode_to_vec(),
        [0x8a, 0x01, 8, 0x0a, 1, b'c', 0x12, 3, 0x0a, 1, b'n']
    );
    current.containers.insert("container-id".into(), attachment);
    let encoded = current.encode_to_vec();
    assert_eq!(OldNetwork::decode(encoded.as_slice()).unwrap(), old);
    assert_eq!(Network::decode(encoded.as_slice()).unwrap(), current);
}

#[test]
fn network_attachment_fields_keep_their_wire_numbers() {
    use citadel_contracts::citadel::shared_models::v1::NetworkAttachment;
    use prost::Message;

    let attachment = NetworkAttachment {
        name: "n".into(),
        endpoint_id: "e".into(),
        mac_address: "m".into(),
        ipv4_address: "4".into(),
        ipv6_address: "6".into(),
    };
    // Pin each field independently of generated types. A self-round-trip alone
    // would still pass if a field were accidentally renumbered.
    let bytes = [
        0x0a, 1, b'n', 0x12, 1, b'e', 0x1a, 1, b'm', 0x22, 1, b'4', 0x2a, 1, b'6',
    ];
    assert_eq!(attachment.encode_to_vec(), bytes);
    assert_eq!(
        NetworkAttachment::decode(bytes.as_slice()).unwrap(),
        attachment
    );
}

#[test]
fn central_update_commands_are_additive_and_keep_platform_discriminants() {
    use citadel_contracts::citadel::edge::v1::EdgeCommandKind::*;
    assert_eq!(PlatformCheckHealth as i32, 1);
    assert_eq!(PlatformPrune as i32, 5);
    assert_eq!(PlatformAgentUpdateInfo as i32, 6);
    assert_eq!(PlatformUpdateAgent as i32, 7);
    assert_eq!(PlatformAgentUpdateDrain as i32, 8);
}
