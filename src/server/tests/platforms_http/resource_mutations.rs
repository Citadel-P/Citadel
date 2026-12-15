use super::*;
use citadel_platforms::{
    CreateRuntimeNetwork, CreateRuntimeVolume, CreatedRuntimeNetwork, NetworkInventoryPort,
    NetworkMutationPort, NetworkObservationPort, RuntimeCapabilityError, RuntimeErrorKind,
    VolumeInventoryPort, VolumeMutationPort, VolumeNameFilter, VolumeObservation,
    VolumeObservationPort,
    resource_mutations::{self, NetworkDeletionError},
};
use futures_util::future::BoxFuture;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Runtime {
    inspected: std::sync::Mutex<Vec<String>>,
    metadata_reads: std::sync::Mutex<Vec<String>>,
    inventory_reads: std::sync::atomic::AtomicUsize,
    deleted: std::sync::Mutex<Vec<String>>,
    protected: Option<RuntimeNetworkSummary>,
    inventory: Vec<RuntimeNetworkSummary>,
    volumes: Vec<RuntimeVolumeSummary>,
    unused_volumes: Vec<String>,
    unused_reads: std::sync::atomic::AtomicUsize,
}
impl NetworkInventoryPort for Runtime {
    fn list_networks<'a>(
        &'a self,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeNetworkSummary>, RuntimeCapabilityError>> {
        Box::pin(async move {
            self.inventory_reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(self.inventory.clone())
        })
    }
}
impl NetworkObservationPort for Runtime {
    fn inspect_network<'a>(
        &'a self,
        id: &'a str,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeNetworkSummary, RuntimeCapabilityError>> {
        Box::pin(async move {
            self.inspected.lock().unwrap().push(id.into());
            Ok(if id == "protected" {
                self.protected.clone().unwrap()
            } else {
                RuntimeNetworkSummary {
                    id: id.into(),
                    name: id.into(),
                    scope: "local".into(),
                    ..Default::default()
                }
            })
        })
    }
}
impl Runtime {
    fn remove(&self, id: &str) -> Result<(), RuntimeCapabilityError> {
        self.deleted.lock().unwrap().push(id.into());
        match id {
            "missing" => Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::NotFound,
                "gone",
                false,
            )),
            "fail" => Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::Remote,
                "rejected",
                false,
            )),
            _ => Ok(()),
        }
    }
}
impl NetworkMutationPort for Runtime {
    fn create_network<'a>(
        &'a self,
        _: &'a CreateRuntimeNetwork,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<CreatedRuntimeNetwork, RuntimeCapabilityError>> {
        unreachable!()
    }
    fn delete_network<'a>(
        &'a self,
        id: &'a str,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move { self.remove(id) })
    }
}
impl VolumeInventoryPort for Runtime {
    fn list_volume_names<'a>(
        &'a self,
        filter: VolumeNameFilter,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<String>, RuntimeCapabilityError>> {
        Box::pin(async move {
            assert_eq!(filter, VolumeNameFilter::Unused);
            self.unused_reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(self.unused_volumes.clone())
        })
    }

    fn list_volumes<'a>(
        &'a self,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<RuntimeVolumeSummary>, RuntimeCapabilityError>> {
        Box::pin(async move {
            self.inventory_reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(self.volumes.clone())
        })
    }
}
impl VolumeObservationPort for Runtime {
    fn observe_volume<'a>(
        &'a self,
        name: &'a str,
        observation: VolumeObservation,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeVolumeSummary, RuntimeCapabilityError>> {
        Box::pin(async move {
            if observation == VolumeObservation::Metadata {
                self.metadata_reads.lock().unwrap().push(name.into());
            } else {
                assert_eq!(observation, VolumeObservation::Details);
                self.inspected.lock().unwrap().push(name.into());
            }
            if name == "gone" {
                return Err(RuntimeCapabilityError::new(
                    RuntimeErrorKind::NotFound,
                    "gone",
                    false,
                ));
            }
            Ok(self
                .volumes
                .iter()
                .find(|volume| volume.name == name)
                .cloned()
                .unwrap_or_else(|| volume(name)))
        })
    }
}
fn volume(name: &str) -> RuntimeVolumeSummary {
    RuntimeVolumeSummary {
        name: name.into(),
        content_access_allowed: Some(true),
        usage_data: Some(json!({"RefCount": 0})),
        ..Default::default()
    }
}
impl VolumeMutationPort for Runtime {
    fn create_volume<'a>(
        &'a self,
        _: &'a CreateRuntimeVolume,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeVolumeSummary, RuntimeCapabilityError>> {
        unreachable!()
    }
    fn delete_volume<'a>(
        &'a self,
        name: &'a str,
        force: bool,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move {
            assert!(force);
            self.remove(name)
        })
    }
}

#[tokio::test]
async fn volume_deletion_checks_the_whole_selection_before_any_removal() {
    for protected in [
        RuntimeVolumeSummary {
            is_system: true,
            content_access_allowed: Some(false),
            ..volume("protected")
        },
        RuntimeVolumeSummary {
            usage_data: Some(json!({"RefCount": 1})),
            ..volume("protected")
        },
        RuntimeVolumeSummary {
            in_use: true,
            ..volume("protected")
        },
        RuntimeVolumeSummary {
            containers: vec![json!({"state": "Exited"})],
            ..volume("protected")
        },
        RuntimeVolumeSummary {
            content_access_allowed: None,
            ..volume("protected")
        },
    ] {
        for names in [
            vec!["protected".into()],
            vec!["first".into(), "protected".into()],
        ] {
            let runtime = Runtime {
                volumes: vec![volume("first"), protected.clone()],
                ..Default::default()
            };
            let error = resource_mutations::delete_volumes(
                &runtime,
                &names,
                true,
                &CancellationToken::new(),
                |_| panic!("unexpected removal"),
            )
            .await
            .unwrap_err();
            assert_eq!(error.kind, RuntimeErrorKind::Conflict);
            assert!(runtime.deleted.lock().unwrap().is_empty());
            assert_eq!(
                runtime
                    .inventory_reads
                    .load(std::sync::atomic::Ordering::Relaxed),
                usize::from(names.len() > 1)
            );
            assert_eq!(
                runtime.inspected.lock().unwrap().len(),
                usize::from(names.len() == 1)
            );
        }
    }
}

#[tokio::test]
async fn volume_batch_requires_positive_unused_confirmation_before_removing_anything() {
    for usage_data in [
        None,
        Some(json!({"Size": 0})),
        Some(json!({"RefCount": -1})),
    ] {
        let uncertain = RuntimeVolumeSummary {
            usage_data,
            ..volume("uncertain")
        };
        let runtime = Runtime {
            volumes: vec![volume("free"), uncertain],
            unused_volumes: vec!["free".into(), "uncertain-other".into()],
            ..Default::default()
        };
        let error = resource_mutations::delete_volumes(
            &runtime,
            &["free".into(), "uncertain".into()],
            true,
            &CancellationToken::new(),
            |_| panic!("unexpected removal"),
        )
        .await
        .unwrap_err();
        assert_eq!(error.kind, RuntimeErrorKind::Conflict);
        assert!(error.message.contains("in use"));
        assert_eq!(
            runtime
                .unused_reads
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert!(runtime.inspected.lock().unwrap().is_empty());
        assert!(runtime.deleted.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn volume_deletion_distinguishes_custom_storage_and_confirms_absent_names() {
    let runtime = Runtime {
        volumes: vec![RuntimeVolumeSummary {
            content_access_allowed: Some(false),
            driver: "plugin".into(),
            ..volume("custom")
        }],
        ..Default::default()
    };
    let removed = std::sync::Mutex::new(Vec::new());
    resource_mutations::delete_volumes(
        &runtime,
        &["custom".into(), "gone".into(), "missing".into()],
        true,
        &CancellationToken::new(),
        |id| removed.lock().unwrap().push(id.to_owned()),
    )
    .await
    .unwrap();
    assert_eq!(*runtime.metadata_reads.lock().unwrap(), ["gone", "missing"]);
    assert_eq!(*runtime.inspected.lock().unwrap(), ["missing"]);
    assert_eq!(*runtime.deleted.lock().unwrap(), ["custom", "missing"]);
    assert_eq!(*removed.lock().unwrap(), ["custom", "gone", "missing"]);
}

#[tokio::test]
async fn volume_partial_failure_counts_only_successful_deletes() {
    for absent in ["gone", "missing"] {
        let runtime = Runtime::default();
        let removed = std::sync::Mutex::new(Vec::new());
        let error = resource_mutations::delete_volumes(
            &runtime,
            &[absent.into(), "fail".into()],
            true,
            &CancellationToken::new(),
            |name| removed.lock().unwrap().push(name.to_owned()),
        )
        .await
        .unwrap_err();
        assert_eq!(error.kind, RuntimeErrorKind::Remote);
        assert_eq!(error.message, "rejected");
        assert_eq!(*removed.lock().unwrap(), [absent]);
    }

    let runtime = Runtime::default();
    let removed = std::sync::Mutex::new(Vec::new());
    let error = resource_mutations::delete_volumes(
        &runtime,
        &["first", "gone", "missing", "fail"].map(String::from),
        true,
        &CancellationToken::new(),
        |name| removed.lock().unwrap().push(name.to_owned()),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind, RuntimeErrorKind::Conflict);
    assert!(error.message.starts_with("Deleted 1 of 4 Volumes "));
    assert_eq!(*removed.lock().unwrap(), ["first", "gone", "missing"]);
    assert_eq!(
        *runtime.deleted.lock().unwrap(),
        ["first", "missing", "fail"]
    );
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn resource_deletion_preflights_networks_and_reports_only_confirmed_removals() {
    let f = fixture().await;
    let reads = &f.lookup_state.platforms.platforms;
    let cancel = CancellationToken::new();
    for (labels, count, swarm, scope) in [
        (
            BTreeMap::from([("com.citadel.system".into(), "true".into())]),
            0,
            false,
            "local",
        ),
        (
            BTreeMap::from([("com.citadel.system-role".into(), "core".into())]),
            0,
            false,
            "local",
        ),
        (BTreeMap::new(), 1, false, "local"),
        (
            BTreeMap::from([("com.docker.stack.namespace".into(), "app".into())]),
            0,
            false,
            "local",
        ),
        (
            BTreeMap::from([("com.citadel.stack-id".into(), "app".into())]),
            0,
            false,
            "local",
        ),
        (BTreeMap::new(), 0, true, "local"),
        // No current Swarm projection: validation must fail before any deletion.
        (BTreeMap::new(), 0, true, "swarm"),
    ] {
        let runtime = Runtime {
            protected: Some(RuntimeNetworkSummary {
                id: "protected".into(),
                name: "protected".into(),
                labels,
                container_count: count,
                scope: scope.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let ids = if swarm {
            vec!["protected".into()]
        } else {
            vec!["first".into(), "protected".into()]
        };
        let result = resource_mutations::delete_networks(
            reads,
            &runtime,
            f.platform_id,
            swarm,
            &ids,
            &cancel,
            |_| panic!("must not publish a failed preflight"),
        )
        .await;
        assert!(result.is_err());
        assert!(
            runtime.deleted.lock().unwrap().is_empty(),
            "full preflight must precede deletion"
        );
    }
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    // Docker Inspect omits stopped containers. Check the same network ID
    // against inventory before removing anything in the batch.
    let compose = RuntimeNetworkSummary {
        id: "original".into(),
        name: "counter_default".into(),
        scope: "local".into(),
        labels: BTreeMap::from([
            ("com.docker.compose.project".into(), "counter".into()),
            ("com.docker.compose.network".into(), "default".into()),
        ]),
        ..Default::default()
    };
    for (id, count, allowed) in [
        ("original", 1, false),
        ("replacement", 0, false),
        ("original", 0, true),
    ] {
        let runtime = Runtime {
            protected: Some(compose.clone()),
            inventory: vec![RuntimeNetworkSummary {
                id: id.into(),
                container_count: count,
                ..compose.clone()
            }],
            ..Default::default()
        };
        let result = resource_mutations::delete_networks(
            reads,
            &runtime,
            f.platform_id,
            false,
            &["first".into(), "protected".into()],
            &cancel,
            |_| {},
        )
        .await;
        assert_eq!(result.is_ok(), allowed);
        if allowed {
            assert_eq!(*runtime.deleted.lock().unwrap(), ["first", "original"]);
        } else {
            assert!(runtime.deleted.lock().unwrap().is_empty());
        }
    }
    let ids = vec![
        "first".into(),
        "missing".into(),
        "fail".into(),
        "unattempted".into(),
    ];
    for networks in [true, false] {
        let runtime = Runtime::default();
        let removed = std::sync::Mutex::new(Vec::new());
        let notify = |id: &str| removed.lock().unwrap().push(id.to_owned());
        let error = if networks {
            match resource_mutations::delete_networks(
                reads,
                &runtime,
                f.platform_id,
                false,
                &ids,
                &cancel,
                notify,
            )
            .await
            .unwrap_err()
            {
                NetworkDeletionError::Runtime(error) => error,
                error => panic!("unexpected error: {error}"),
            }
        } else {
            resource_mutations::delete_volumes(&runtime, &ids, true, &cancel, notify)
                .await
                .unwrap_err()
        };
        assert_eq!(error.kind, RuntimeErrorKind::Conflict);
        assert!(error.message.starts_with("Deleted 1 of 4 "));
        assert_eq!(*removed.lock().unwrap(), ["first", "missing"]);
        assert_eq!(
            *runtime.deleted.lock().unwrap(),
            ["first", "missing", "fail"]
        );
        if networks {
            assert_eq!(*runtime.inspected.lock().unwrap(), ids);
        }
    }
    f.docker_server.abort();
    f.pool.close().await;
    std::fs::remove_file(f.docker_socket).unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn filtered_list_inspect_and_delete_resolve_an_exact_name_outside_the_selection() {
    let f = fixture_for_cluster("network-name-collision".into()).await;
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,'database',$2,$3,'Stopped',$4)")
        .bind(Uuid::now_v7()).bind(f.platform_id).bind(json!({"Networks":["db"]})).bind(f.actor_id).execute(&f.pool).await.unwrap();
    let inspect = async |suffix: &str| {
        json_body(
            send(
                &f,
                &format!("/api/v1/networks/{}{suffix}", f.platform_id),
                Some(f.administrator.clone()),
            )
            .await,
        )
        .await
    };
    let list = inspect("?Name=counter_default").await;
    let detail = inspect("/counter_default").await;
    assert_eq!(list["networks"].as_array().unwrap().len(), 1);
    for item in [&list["networks"][0], &detail] {
        assert_eq!(item["canRemoveOrphan"], true, "{item}");
        assert_eq!(item["usage"]["entries"], json!([]), "{item}");
    }
    let named = inspect("?Name=db").await;
    assert_eq!(
        named["networks"][0]["usage"]["entries"][0]["reference"], "db",
        "{named}"
    );
    for (name, in_use) in [("standalone", false), ("busy_default", true)] {
        let list = inspect(&format!("?Name={name}")).await;
        let detail = inspect(&format!("/{name}")).await;
        assert_eq!(detail["inUse"], in_use, "{detail}");
        assert_eq!(detail["usage"]["entries"], json!([]), "{detail}");
        assert_eq!(detail["usage"], list["networks"][0]["usage"]);
    }

    // The same Deployment can also have a genuine short-ID reference.
    sqlx::query("UPDATE deployments SET spec=$2 WHERE platformid=$1 AND name='database'")
        .bind(f.platform_id)
        .bind(json!({"Networks":["db","dbcc"]}))
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(
        inspect("/standalone").await["usage"]["entries"][0]["reference"],
        "dbcc"
    );

    let candidate = RuntimeNetworkSummary {
        id: format!("db{}", "a".repeat(62)),
        name: "counter_default".into(),
        scope: "local".into(),
        labels: BTreeMap::from([
            ("com.docker.compose.project".into(), "counter".into()),
            ("com.docker.compose.network".into(), "default".into()),
        ]),
        ..Default::default()
    };
    for scope in ["local", "swarm"] {
        let runtime = Runtime {
            protected: Some(candidate.clone()),
            inventory: vec![
                candidate.clone(),
                RuntimeNetworkSummary {
                    id: "named".into(),
                    name: "db".into(),
                    scope: scope.into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let result = resource_mutations::delete_networks(
            &f.lookup_state.platforms.platforms,
            &runtime,
            f.platform_id,
            false,
            &["protected".into()],
            &CancellationToken::new(),
            |_| {},
        )
        .await;
        if scope == "local" {
            result.unwrap();
            assert_eq!(
                runtime.deleted.lock().unwrap().as_slice(),
                std::slice::from_ref(&candidate.id)
            );
        } else {
            assert!(
                matches!(result, Err(NetworkDeletionError::Runtime(ref e)) if e.kind == RuntimeErrorKind::Conflict)
            );
            assert!(runtime.deleted.lock().unwrap().is_empty());
        }
    }
    f.docker_server.abort();
    f.pool.close().await;
    std::fs::remove_file(f.docker_socket).unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn only_visible_short_id_matches_need_an_inventory_read_on_inspection() {
    use citadel_platforms::network_usage::NetworkUsageQuery;
    let f = fixture().await;
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,'database',$2,$3,'Stopped',$4)")
        .bind(Uuid::now_v7()).bind(f.platform_id).bind(json!({"Networks":["db","dbcc"]})).bind(f.actor_id).execute(&f.pool).await.unwrap();
    let cancel = CancellationToken::new();
    for (admin, name, prefix, expected, reads) in [
        (false, "other", "dbcc", None, 0),
        (true, "other", "aaaa", None, 0),
        (true, "db", "dbcc", Some("db"), 0),
        (true, "other", "dbcc", Some("db"), 1),
    ] {
        let runtime = Runtime::default();
        let query = NetworkUsageQuery {
            id: format!("{prefix}{}", "a".repeat(60)),
            name: name.into(),
            scope: "local".into(),
            docker_node_id: None,
            container_ids: vec![],
            stack_project: None,
        };
        let report = f
            .lookup_state
            .platforms
            .platforms
            .network_usage(
                ActorId::new(f.actor_id),
                admin,
                f.platform_id,
                &[query],
                Default::default(),
                Some((&runtime, &cancel)),
            )
            .await
            .unwrap();
        assert_eq!(
            report.usage[0]
                .entries
                .first()
                .and_then(|entry| entry.reference.as_deref()),
            expected
        );
        assert_eq!(
            runtime
                .inventory_reads
                .load(std::sync::atomic::Ordering::Relaxed),
            reads
        );
    }
    f.docker_server.abort();
    f.pool.close().await;
    std::fs::remove_file(f.docker_socket).unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn orphan_cleanup_rechecks_owner_adoption_and_saved_use_before_deleting() {
    let f = fixture_for_cluster("orphan-cleanup".into()).await;
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(f.platform_id)
        .execute(&f.pool)
        .await
        .unwrap();
    let former = Uuid::parse_str("01a00000-0000-7000-8000-000000000001").unwrap();
    let replacement = Uuid::now_v7();
    let network = RuntimeNetworkSummary {
        id: "original".into(),
        name: "counter_default".into(),
        scope: "local".into(),
        labels: BTreeMap::from([
            ("com.docker.compose.project".into(), "counter".into()),
            ("com.docker.compose.network".into(), "default".into()),
            ("com.citadel.stack-id".into(), former.to_string()),
        ]),
        ..Default::default()
    };
    let check = async |item: RuntimeNetworkSummary, stopped: usize, allowed: bool| {
        let runtime = Runtime {
            protected: Some(item.clone()),
            inventory: vec![RuntimeNetworkSummary {
                container_count: stopped,
                ..item
            }],
            ..Default::default()
        };
        let result = resource_mutations::delete_networks(
            &f.lookup_state.platforms.platforms,
            &runtime,
            f.platform_id,
            false,
            &["first".into(), "protected".into()],
            &CancellationToken::new(),
            |_| {},
        )
        .await;
        assert_eq!(result.is_ok(), allowed, "{result:?}");
        if allowed {
            assert_eq!(*runtime.deleted.lock().unwrap(), ["first", "original"]);
        } else {
            assert!(
                matches!(result, Err(NetworkDeletionError::Runtime(ref e)) if e.kind == RuntimeErrorKind::Conflict)
            );
            assert!(runtime.deleted.lock().unwrap().is_empty());
        }
    };
    let mut plain = network.clone();
    plain.labels.remove("com.citadel.stack-id");
    check(plain.clone(), 0, true).await;
    check(network.clone(), 0, true).await;
    check(network.clone(), 1, false).await;
    let mut invalid = network.clone();
    invalid
        .labels
        .insert("com.citadel.stack-id".into(), "invalid".into());
    check(invalid, 0, false).await;

    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'counter',$2,'WebEditor','{}','{}')")
        .bind(replacement).bind(f.actor_id).execute(&f.pool).await.unwrap();
    let release = Uuid::now_v7();
    let spec = json!({"composeFile": "services:\n  web:\n    image: nginx\n"});
    sqlx::query("INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version) VALUES($1,$2,$3,$4,$5,'Degraded','1')")
        .bind(release).bind(f.actor_id).bind(f.platform_id).bind(spec).bind(replacement).execute(&f.pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$1 WHERE id=$2")
        .bind(release)
        .bind(replacement)
        .execute(&f.pool)
        .await
        .unwrap();
    // Same project name, different owner. A new Stack can retry after manual cleanup.
    check(network.clone(), 0, true).await;
    let inspect = async |suffix: &str| {
        json_body(
            send(
                &f,
                &format!("/api/v1/networks/{}{suffix}", f.platform_id),
                Some(f.administrator.clone()),
            )
            .await,
        )
        .await
    };
    let list = inspect("").await;
    let detail = inspect("/original").await;
    assert_eq!(list["networks"].as_array().unwrap().len(), 2);
    for item in list["networks"].as_array().unwrap() {
        assert_eq!(item["canRemoveOrphan"], true, "{list}");
    }
    assert_eq!(detail["canRemoveOrphan"], true, "{detail}");
    assert_eq!(
        detail["usage"]["entries"][0]["workloadId"],
        replacement.to_string()
    );
    assert!(detail["usage"]["entries"][0]["reference"].is_null());
    sqlx::query("UPDATE stacks SET controlstate='Processing' WHERE id=$1")
        .bind(replacement)
        .execute(&f.pool)
        .await
        .unwrap();
    check(network.clone(), 0, false).await;
    sqlx::query("UPDATE stacks SET controlstate='Idle' WHERE id=$1")
        .bind(replacement)
        .execute(&f.pool)
        .await
        .unwrap();
    let mut owned = network.clone();
    owned
        .labels
        .insert("com.citadel.stack-id".into(), replacement.to_string());
    check(owned, 0, false).await;
    sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,importedownerid) VALUES($1,$2,'counter',$3)")
        .bind(replacement).bind(f.platform_id).bind(former).execute(&f.pool).await.unwrap();
    check(network.clone(), 0, false).await;
    assert_eq!(inspect("/original").await["canRemoveOrphan"], false);
    sqlx::query("UPDATE stackswarmnamespacereservations SET importedownerid=NULL,verifiednetworks=ARRAY['original'] WHERE stackid=$1")
        .bind(replacement).execute(&f.pool).await.unwrap();
    check(network.clone(), 0, false).await;
    check(plain.clone(), 0, false).await;
    sqlx::query("DELETE FROM stackswarmnamespacereservations WHERE stackid=$1")
        .bind(replacement)
        .execute(&f.pool)
        .await
        .unwrap();
    check(network.clone(), 0, true).await;
    // Docker accepts a unique short ID in network_mode. A delete batch
    // may contain just one of the daemon's networks.
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(release)
        .bind(json!({"composeFile": "services: {app: {image: nginx, network_mode: fb438e671f7f}}"}))
        .execute(&f.pool)
        .await
        .unwrap();
    for mut item in [network.clone(), plain.clone()] {
        item.id = format!("fb438e671f7f{}", "a".repeat(52));
        check(item, 0, false).await;
    }
    for (compose, aux_removable) in [
        ("services: [", false),
        (
            "include: [base.yml]\nservices: {app: {image: nginx}}",
            false,
        ),
        (
            "services: {app: {image: nginx, extends: {file: base.yml, service: shared}}}",
            false,
        ),
        (
            "services: {app: {image: nginx, network_mode: counter_default}}",
            true,
        ),
        (
            r#"services: {app: {image: nginx, network_mode: "${NET:-counter_default}"}}"#,
            false,
        ),
        (
            "services: {app: {image: nginx, networks: [counter_default]}}\nnetworks: {counter_default: {external: yes}}",
            true,
        ),
        (
            "services: {app: {image: nginx, networks: [counter_default]}}\nnetworks: {counter_default: {external: 'on'}}",
            true,
        ),
        (
            "x-shared: &settings\n  networks:\n    shared: {external: true, name: counter_default}\n<<: *settings\nservices:\n  app: {image: nginx, networks: [shared]}",
            true,
        ),
        (
            "x-networks: &shared\n  shared: {external: true, name: counter_default}\nnetworks:\n  <<: [*shared]\nservices:\n  app: {image: nginx, networks: [shared]}",
            true,
        ),
        (
            "services:\n  web:\n    image: nginx\nnetworks:\n  default:\n    external: true\n    name: ${NETWORK:-counter_default}\n",
            false,
        ),
        (
            "services:\n  web:\n    image: nginx\nnetworks:\n  default:\n    external: true\n    name: counter_default\n",
            true,
        ),
    ] {
        sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
            .bind(release)
            .bind(json!({"composeFile": compose}))
            .execute(&f.pool)
            .await
            .unwrap();
        assert_eq!(inspect("/original").await["canRemoveOrphan"], false);
        let list = inspect("").await;
        let aux = list["networks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "plain")
            .unwrap();
        // An unresolved name could refer to either network. A known literal
        // protects only the network it actually references.
        assert_eq!(aux["canRemoveOrphan"], aux_removable, "{compose}");
        check(network.clone(), 0, false).await;
        check(plain.clone(), 0, false).await;
    }
    // A platform reader cannot see the Stack reference, but it still protects the network.
    let reader = ActorPrincipal {
        subject_id: f.actor_id,
        actor_id: ActorId::new(f.actor_id),
        name: "reader".into(),
        principal_type: AuthenticatedPrincipalType::User,
        credential_id: None,
        roles: vec![],
    };
    let restricted = json_body(
        send(
            &f,
            &format!("/api/v1/networks/{}/original", f.platform_id),
            Some(reader),
        )
        .await,
    )
    .await;
    assert_eq!(restricted["usage"]["entries"], json!([]));
    assert_eq!(restricted["canRemoveOrphan"], false);
    f.docker_server.abort();
}
