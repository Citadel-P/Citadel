use super::PLATFORM_RESOURCE_TYPE;
use crate::metrics::Metrics;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::broadcast;
use uuid::Uuid;

pub fn change_callback(
    hub: Option<RealtimeHub>,
    resource_type: &'static str,
) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(move || {
        if let Some(hub) = &hub {
            hub.publish_resource_change(resource_type, Uuid::nil(), "resourceChanged");
        }
    })
}

pub fn owner_change_callback(
    hub: Option<RealtimeHub>,
    resource_type: &'static str,
) -> Arc<dyn Fn(Option<Uuid>) + Send + Sync> {
    Arc::new(move |owner| {
        if let Some(hub) = &hub {
            hub.publish_resource_change(resource_type, owner.unwrap_or_default(), "ownerChanged");
        }
    })
}

pub fn backup_change_callback(
    hub: Option<RealtimeHub>,
) -> Arc<dyn Fn(citadel_backups::BackupChange) + Send + Sync> {
    Arc::new(move |change| {
        if let Some(hub) = &hub {
            hub.publish_backup_change(change);
        }
    })
}

pub fn backup_repository_callback(hub: Option<RealtimeHub>) -> Arc<dyn Fn(Uuid) + Send + Sync> {
    Arc::new(move |id| {
        if let Some(hub) = &hub {
            hub.publish_resource_change("BackupRepository", id, "resourceChanged");
        }
    })
}

pub fn build_change_callback(
    hub: Option<RealtimeHub>,
) -> Arc<dyn Fn(citadel_builds::BuildChange) + Send + Sync> {
    Arc::new(move |change| {
        if let Some(hub) = &hub {
            let project = match change {
                citadel_builds::BuildChange::ProjectRuns(id) => id,
                citadel_builds::BuildChange::Resync => Uuid::nil(),
            };
            hub.publish_resource_change("Build", project, "resourceChanged");
        }
    })
}

pub fn build_log_callback(hub: Option<RealtimeHub>) -> citadel_builds::BuildLogNotifier {
    Arc::new(move |run_id, entry| {
        if let Some(hub) = &hub {
            hub.publish_build_log(run_id, entry);
        }
    })
}

#[derive(Debug, Clone)]
pub struct PublishedRuntimeEvent {
    pub(crate) platform_id: Option<Uuid>,
    pub(crate) resource_type: &'static str,
    pub(crate) resource_id: Uuid,
    pub(crate) event_kind: &'static str,
    pub(crate) resource_revision: u64,
    pub(crate) payload: Value,
    // Shared only for this committed invalidation; readers still enforce ACLs.
    pub(crate) reads: Arc<super::shared_reads::CommittedReads>,
    pub(crate) containers: Arc<super::retention::Cache<Vec<citadel_platforms::ContainerDetails>>>,
}

impl PublishedRuntimeEvent {
    pub(crate) fn container_ids(&self) -> Option<Vec<String>> {
        if self.event_kind != "runtimeChanged" || self.payload["dockerResourceType"] != "container"
        {
            return None;
        }
        if let Some(ids) = self.payload["runtimeResourceIds"].as_array() {
            return Some(
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            );
        }
        self.payload["runtimeResourceId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(|id| vec![id.to_owned()])
    }

    pub(crate) fn container_state_patches(
        &self,
    ) -> Option<Vec<citadel_platforms::containers::ContainerStatePatch>> {
        if self.payload["dockerResourceType"] != "container" {
            return None;
        }
        serde_json::from_value(self.payload["containerPatches"].clone()).ok()
    }

    pub(crate) fn changed_owner(&self, resource: &str) -> Option<Uuid> {
        (self.resource_type == resource
            && matches!(
                (resource, self.event_kind),
                (_, "ownerChanged" | "resourceTagsChanged" | "deleted")
                    | ("BuildAgentPool", "connectionChanged")
                    | ("GitRepository", "webhookReceived")
                    | ("Registry", "registryChanged")
                    | ("Credential", "credentialChanged")
                    | (
                        "Script" | "BackupRepository" | "BuildAgentPool",
                        "resourceChanged"
                    )
            )
            && !self.resource_id.is_nil())
        .then_some(self.resource_id)
    }

    pub(crate) fn changed_build_project(&self) -> Option<Uuid> {
        (self.resource_type == "Build"
            && matches!(
                self.event_kind,
                "resourceChanged"
                    | "ownerChanged"
                    | "deleted"
                    | "webhookReceived"
                    | "resourceTagsChanged"
            )
            && !self.resource_id.is_nil())
        .then_some(self.resource_id)
    }

    pub(crate) fn affects_resource(&self, id: Option<Uuid>) -> bool {
        if let Some(ids) = self.payload["resourceIds"].as_array() {
            return id.is_none_or(|id| ids.contains(&json!(id)));
        }
        self.resource_id.is_nil() || id.is_none_or(|id| id == self.resource_id)
    }

    #[must_use]
    pub fn resource_type(&self) -> &'static str {
        self.resource_type
    }
}

#[derive(Clone)]
pub struct RealtimeHub {
    inner: Arc<RealtimeHubInner>,
}

struct RealtimeHubInner {
    output: std::sync::Mutex<super::output::RunOutput>,
    budget: super::retention::Budget,
    revision: AtomicU64,
    sender: broadcast::Sender<Arc<PublishedRuntimeEvent>>,
    metrics: Arc<Metrics>,
    pending_observations: std::sync::Mutex<Option<Observations>>,
    host_stacks: std::sync::Mutex<BTreeMap<Uuid, usize>>,
}

// One check per open Stack, regardless of tab or viewer count. Group removal
// and connection teardown both drop the subscription's guard.
pub(crate) struct HostStackWatch(RealtimeHub, Uuid);

impl Drop for HostStackWatch {
    fn drop(&mut self) {
        let mut active = self.0.inner.host_stacks.lock().unwrap();
        if let Some(count) = active.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                active.remove(&self.1);
            }
        }
    }
}

type Observations = BTreeMap<(Uuid, String, String), PendingObservations>;

#[derive(Default)]
struct PendingObservations {
    ids: BTreeSet<String>,
    stacks: BTreeSet<Uuid>,
}

impl RealtimeHub {
    #[must_use]
    pub fn new(capacity: usize, metrics: Arc<Metrics>) -> Self {
        let (sender, receiver) = broadcast::channel(capacity);
        drop(receiver);
        Self {
            inner: Arc::new(RealtimeHubInner {
                output: Default::default(),
                budget: Default::default(),
                revision: AtomicU64::new(0),
                sender,
                metrics,
                pending_observations: Default::default(),
                host_stacks: Default::default(),
            }),
        }
    }

    pub(super) fn watch_host_stack(&self, id: Uuid) -> HostStackWatch {
        *self
            .inner
            .host_stacks
            .lock()
            .unwrap()
            .entry(id)
            .or_default() += 1;
        HostStackWatch(self.clone(), id)
    }

    pub fn watched_host_stacks(&self) -> Vec<Uuid> {
        self.inner
            .host_stacks
            .lock()
            .unwrap()
            .keys()
            .copied()
            .collect()
    }

    #[must_use]
    pub fn current_revision(&self) -> u64 {
        self.inner.revision.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<PublishedRuntimeEvent>> {
        self.inner.sender.subscribe()
    }

    pub fn publish_resource_observation(
        &self,
        platform_id: Uuid,
        node: Option<&str>,
        action: &str,
        delta: &citadel_platforms::jobs::ResourceDelta,
    ) -> u64 {
        if self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        self.publish(Some(platform_id), PLATFORM_RESOURCE_TYPE, platform_id, "runtimeChanged",
            json!({"dockerResourceType":delta.resource_type(), "action":action, "runtimeResourceId":delta.id(), "resourceDelta":delta, "dockerNodeId":node}))
    }
    pub fn publish_resource_snapshot(
        &self,
        snapshot: &citadel_platforms::jobs::ResourceSnapshot,
        node: Option<&str>,
    ) {
        use citadel_platforms::jobs::ResourceInventory as R;
        if self.inner.sender.receiver_count() == 0 {
            return;
        }
        let (kind, payload) = match &snapshot.inventory {
            R::Networks(values) => ("network", json!({"networks":values})),
            R::Volumes(values) => ("volume", json!({"volumes":values})),
            R::Images(_) => ("image", Value::Null),
            _ => {
                return self.publish_inventory_observation(
                    snapshot.platform_id,
                    match &snapshot.inventory {
                        R::Platform(_) | R::HostUpdates(_) => "platform",
                        R::Containers(_) => "container",
                        _ => "swarm",
                    },
                );
            }
        };
        self.publish(Some(snapshot.platform_id), PLATFORM_RESOURCE_TYPE, snapshot.platform_id, "runtimeChanged",
            json!({"dockerResourceType":kind,"action":"update","resourceSnapshot":payload,"dockerNodeId":node}));
    }

    pub fn publish_runtime_change(
        &self,
        platform_id: Uuid,
        docker_resource_type: impl Into<String>,
        action: impl Into<String>,
        runtime_resource_id: impl Into<String>,
    ) -> u64 {
        if self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        self.publish(
            Some(platform_id),
            PLATFORM_RESOURCE_TYPE,
            platform_id,
            "runtimeChanged",
            json!({
                "dockerResourceType": docker_resource_type.into(),
                "action": action.into(),
                "runtimeResourceId": runtime_resource_id.into(),
            }),
        )
    }

    /// A claim or completion is already a batch; publish it immediately.
    pub fn publish_container_changes(
        &self,
        platform_id: Uuid,
        action: &str,
        ids: &[String],
    ) -> u64 {
        self.publish_container_membership(platform_id, action, ids, &BTreeSet::new())
    }

    fn publish_container_membership(
        &self,
        platform_id: Uuid,
        action: &str,
        ids: &[String],
        stacks: &BTreeSet<Uuid>,
    ) -> u64 {
        if ids.is_empty() || self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        self.publish_with_stacks(
            Some(platform_id),
            PLATFORM_RESOURCE_TYPE,
            platform_id,
            "runtimeChanged",
            json!({"dockerResourceType":"container", "action":action,"runtimeResourceIds":ids}),
            stacks.iter().copied().collect(),
        )
    }

    pub fn publish_container_state_patches(
        &self,
        platform_id: Uuid,
        patches: &[citadel_platforms::containers::ContainerStatePatch],
    ) -> u64 {
        if patches.is_empty() || self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        let ids: Vec<_> = patches
            .iter()
            .map(|patch| patch.container_id.as_str())
            .collect();
        self.publish(
            Some(platform_id),
            PLATFORM_RESOURCE_TYPE,
            platform_id,
            "runtimeChanged",
            json!({
                "dockerResourceType": "container",
                "action": "update",
                "runtimeResourceIds": ids,
                "containerPatches": patches,
            }),
        )
    }

    /// Coalesce committed Docker observations within a fixed window. This does
    /// not delay mutation claims, audit events, logs, or terminal streams.
    pub fn publish_container_observation(
        &self,
        platform_id: Uuid,
        action: &str,
        id: String,
        stack: Option<Uuid>,
    ) {
        if !id.is_empty() {
            self.publish_observation(platform_id, "container", action, id, stack);
        }
    }

    /// A scoped reconciliation changed an entire committed inventory. An empty
    /// runtime ID marks a full container read, never a fictitious Docker ID.
    pub fn publish_inventory_observation(&self, platform_id: Uuid, resource: &str) {
        if matches!(resource, "container" | "image" | "network" | "volume") {
            self.publish_observation(platform_id, resource, "update", String::new(), None);
        } else {
            self.publish_runtime_change(platform_id, resource, "update", platform_id.to_string());
        }
    }

    fn publish_observation(
        &self,
        platform_id: Uuid,
        resource: &str,
        action: &str,
        id: String,
        stack: Option<Uuid>,
    ) {
        if !matches!(resource, "container" | "image" | "network" | "volume") {
            self.publish_runtime_change(platform_id, resource, action, id);
            return;
        }
        if self.inner.sender.receiver_count() == 0 {
            return;
        }
        citadel_runtime::runtime_metrics::RuntimeWork::RealtimeObservationInput.units(1);
        let mut pending = self.inner.pending_observations.lock().unwrap();
        let schedule = pending.is_none();
        let changes = pending.get_or_insert_with(Default::default);
        let batch = changes
            .entry((platform_id, resource.to_owned(), action.to_owned()))
            .or_default();
        batch.ids.insert(id);
        batch.stacks.extend(stack);
        // Bound retained IDs even during a sustained event burst.
        let flush = (changes
            .values()
            .map(|b| b.ids.len() + b.stacks.len())
            .sum::<usize>()
            >= 1024)
            .then(|| std::mem::take(changes));
        drop(pending);
        if let Some(changes) = flush {
            self.flush_observations(changes);
        }
        if schedule {
            let hub = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                let changes = hub
                    .inner
                    .pending_observations
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap_or_default();
                hub.flush_observations(changes);
            });
        }
    }

    fn flush_observations(&self, changes: Observations) {
        for ((platform, resource, action), batch) in changes {
            if resource == "container" && !batch.ids.contains("") {
                self.publish_container_membership(
                    platform,
                    &action,
                    &batch.ids.into_iter().collect::<Vec<_>>(),
                    &batch.stacks,
                );
            } else {
                // These groups reread the committed inventory for this resource.
                self.publish_runtime_change(platform, resource, action, "");
            }
        }
    }

    pub fn publish_scoped_resource_changes(
        &self,
        platform: Uuid,
        resource_type: &'static str,
        ids: &[Uuid],
    ) -> u64 {
        if ids.is_empty() || self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        self.publish(
            Some(platform),
            resource_type,
            Uuid::nil(),
            "updated",
            json!({"resourceIds":ids}),
        )
    }

    pub fn publish_tag_usage_changed(&self) {
        self.publish_resource_change("TagUsage", Uuid::nil(), "tagUsageChanged");
    }

    pub fn publish_tag_change(&self, kinds: &[citadel_tags::TaggableResourceType]) -> u64 {
        if self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        self.publish(
            None,
            "Tag",
            Uuid::nil(),
            "tagChanged",
            json!({"resourceTypes":kinds}),
        )
    }

    pub fn publish_resource_changes(&self, resource_type: &'static str, ids: &[Uuid]) -> u64 {
        if ids.is_empty() || self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        self.publish(
            None,
            resource_type,
            Uuid::nil(),
            "updated",
            json!({"resourceIds":ids}),
        )
    }

    pub fn publish_container_stats(
        &self,
        platform_id: Uuid,
        stats: &[citadel_platforms::RuntimeContainerStat],
    ) -> u64 {
        self.publish_scoped_container_stats(platform_id, None, stats)
    }

    pub fn publish_scoped_container_stats(
        &self,
        platform_id: Uuid,
        node_id: Option<&str>,
        stats: &[citadel_platforms::RuntimeContainerStat],
    ) -> u64 {
        self.publish_scoped_container_stats_with_total(platform_id, node_id, stats, None)
    }

    pub fn publish_scoped_container_stats_with_total(
        &self,
        platform_id: Uuid,
        node_id: Option<&str>,
        stats: &[citadel_platforms::RuntimeContainerStat],
        total: Option<&citadel_platforms::stats_ingestion::PlatformStatsSample>,
    ) -> u64 {
        if self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        let total = total.map(|sample| {
            json!({
                "created":sample.created, "memoryActive":sample.memory_active,
                "cpuUsage":sample.cpu_usage, "rxBytes":sample.rx_bytes,
                "txBytes":sample.tx_bytes, "metadata":sample.metadata, "containerIo":sample.container_io,
            })
        });
        self.publish(
            Some(platform_id),
            PLATFORM_RESOURCE_TYPE,
            platform_id,
            "runtimeChanged",
            json!({
                "platformSample": total,
                "dockerResourceType": "containerStats",
                "dockerNodeId": node_id,
                "action": "sample",
                "runtimeResourceId": platform_id,
                "stats": stats,
            }),
        )
    }

    pub fn publish_workflow_definition(&self, actor: citadel_primitives::ActorId, id: Uuid) {
        self.publish(
            None,
            "WorkflowDefinition",
            actor.value(),
            "ownerChanged",
            json!({"definitionId":id}),
        );
    }

    pub fn publish_workflow_run(
        &self,
        actor: citadel_primitives::ActorId,
        run: Uuid,
        activity_resource: Option<Uuid>,
    ) {
        if self.inner.sender.receiver_count() > 0 {
            self.publish(
                None,
                "WorkflowRun",
                actor.value(),
                "ownerChanged",
                json!({"runId":run,"definitionId":activity_resource}),
            );
        }
    }

    pub(crate) fn publish_backup_change(&self, change: citadel_backups::BackupChange) {
        use citadel_backups::BackupChange;
        if self.inner.sender.receiver_count() == 0 {
            return;
        }
        let (policy, payload) = match change {
            BackupChange::Policy(policy) => (policy, json!({})),
            BackupChange::Run {
                policy,
                run,
                retention,
            } => (policy, json!({"backupRun":run,"retention":retention})),
            BackupChange::Restore { policy, restore } => (policy, json!({"restoreRun":restore})),
            BackupChange::Resync => (Uuid::nil(), json!({})),
        };
        self.publish(None, "BackupPolicy", policy, "ownerChanged", payload);
    }

    pub fn publish_backup_coverage(
        &self,
        change: Option<&citadel_backups::coverage::CoverageInvalidation>,
    ) -> u64 {
        self.publish(change.map(|c|c.platform_id),"BackupCoverage",Uuid::nil(),"coverageChanged",change.map_or_else(||json!({"resync":true}),|c|json!({"deploymentIds":c.deployment_ids,"stackIds":c.stack_ids,"serviceIds":c.service_ids,"containerIds":c.container_ids})))
    }

    pub fn publish_resource_change(
        &self,
        resource_type: &'static str,
        resource_id: Uuid,
        event_kind: &'static str,
    ) -> u64 {
        if self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        self.publish(None, resource_type, resource_id, event_kind, json!({}))
    }

    pub fn append_run_output(&self, kind: &'static str, id: Uuid, chunk: &str) {
        self.inner.output.lock().unwrap().append((kind, id), chunk);
    }
    pub fn run_output_lagged(&self, kind: &'static str) {
        self.inner.output.lock().unwrap().lagged(kind);
    }

    pub fn flush_run_output(&self) {
        let changed = self.inner.output.lock().unwrap().flush();
        if self.inner.sender.receiver_count() > 0 {
            for ((kind, id), stream, after) in changed {
                self.publish(
                    None,
                    "RunOutput",
                    id,
                    kind,
                    json!({"stream":stream,"after":after}),
                );
            }
        }
    }
    pub(crate) fn run_output(
        &self,
        kind: &'static str,
        id: Uuid,
        event: Option<&PublishedRuntimeEvent>,
    ) -> Value {
        let cursor = event.and_then(|event| {
            Some((
                event.payload["stream"].as_str()?.parse().ok()?,
                event.payload["after"].as_u64()?,
            ))
        });
        self.inner.output.lock().unwrap().frame((kind, id), cursor)
    }

    pub fn publish_operation_logs(&self, id: &str) {
        if self.inner.sender.receiver_count() > 0 {
            self.publish(
                None,
                "OperationLog",
                Uuid::nil(),
                "appended",
                json!({"operationId":id}),
            );
        }
    }

    pub fn publish_build_log(&self, run_id: Uuid, entry: citadel_builds::BuildLogEntry) -> u64 {
        if self.inner.sender.receiver_count() == 0 {
            return self.current_revision();
        }
        self.publish(
            None,
            "Build",
            run_id,
            "buildLogs",
            json!({"entries":[crate::api::resources::builds::views::BuildLogEntry::from(entry)]}),
        )
    }

    fn publish(
        &self,
        platform_id: Option<Uuid>,
        resource_type: &'static str,
        resource_id: Uuid,
        event_kind: &'static str,
        payload: Value,
    ) -> u64 {
        self.publish_with_stacks(
            platform_id,
            resource_type,
            resource_id,
            event_kind,
            payload,
            Vec::new(),
        )
    }

    fn publish_with_stacks(
        &self,
        platform_id: Option<Uuid>,
        resource_type: &'static str,
        resource_id: Uuid,
        event_kind: &'static str,
        payload: Value,
        stacks: Vec<Uuid>,
    ) -> u64 {
        if event_kind == "runtimeChanged" {
            citadel_runtime::runtime_metrics::RuntimeWork::RealtimeRuntimeInvalidation.units(1);
        }
        let revision = self.inner.revision.fetch_add(1, Ordering::AcqRel) + 1;
        let reservation = self
            .inner
            .budget
            .value(&payload, stacks.capacity() * size_of::<Uuid>());
        let (event_kind, payload, reads) = match reservation {
            Ok(permit) => (
                event_kind,
                payload,
                Arc::new(super::shared_reads::CommittedReads::new(
                    self.inner.budget.clone(),
                    permit,
                    stacks,
                )),
            ),
            Err(_) if payload["dockerResourceType"] == "containerStats" => {
                // Samples are replaceable; a subsequent capture refreshes gauges
                // and counter baselines. Persistence has its independent budget.
                self.inner.metrics.realtime_overflowed();
                return revision;
            }
            Err(_) => {
                self.inner.metrics.realtime_overflowed();
                // Never silently lose a committed invalidation. A tiny sentinel
                // uses the existing connection resynchronization lifecycle.
                ("resyncRequired", Value::Null, Default::default())
            }
        };
        let event = Arc::new(PublishedRuntimeEvent {
            platform_id,
            resource_type,
            resource_id,
            event_kind,
            resource_revision: revision,
            payload,
            reads,
            containers: Arc::new(super::retention::Cache::new(self.inner.budget.clone())),
        });
        let _ = self.inner.sender.send(event);
        self.inner.metrics.realtime_event_published();
        revision
    }
}

#[cfg(test)]
mod stats_notification_tests {
    use super::*;

    #[test]
    fn host_checks_are_shared_until_the_last_viewer_leaves() {
        let hub = RealtimeHub::new(16, Arc::new(Metrics::default()));
        let id = Uuid::now_v7();
        let first = hub.watch_host_stack(id);
        let second = hub.watch_host_stack(id);
        assert_eq!(hub.watched_host_stacks(), [id]);
        drop(first);
        assert_eq!(hub.watched_host_stacks(), [id]);
        drop(second);
        assert!(hub.watched_host_stacks().is_empty());
    }

    #[tokio::test]
    async fn observations_batch_and_deduplicate_without_delaying_claims_or_logs() {
        let hub = RealtimeHub::new(16, Arc::new(Metrics::default()));
        let platform = Uuid::now_v7();
        let other = Uuid::now_v7();
        let ids: Vec<_> = (0..5).map(|i| format!("docker-{i}")).collect();
        let mut a = hub.subscribe();
        let mut b = hub.subscribe();
        let owners = [Uuid::from_u128(1), Uuid::from_u128(2)];
        for id in &ids {
            for owner in owners {
                hub.publish_container_observation(platform, "die", id.clone(), Some(owner));
            }
        }
        hub.publish_container_observation(other, "die", "other".into(), None);
        hub.publish_container_changes(platform, "update", &ids);
        assert_eq!(a.try_recv().unwrap().container_ids().unwrap(), ids);
        assert_eq!(b.try_recv().unwrap().container_ids().unwrap(), ids);
        hub.publish_resource_change("Build", Uuid::now_v7(), "buildLogs");
        assert_eq!(a.try_recv().unwrap().event_kind, "buildLogs");
        b.try_recv().unwrap();
        let mut seen = BTreeMap::new();
        for _ in 0..2 {
            let event = tokio::time::timeout(std::time::Duration::from_secs(2), a.recv())
                .await
                .unwrap()
                .unwrap();
            let same = b.recv().await.unwrap();
            assert!(
                Arc::ptr_eq(&event, &same),
                "all connections share one invalidation"
            );
            if event.platform_id == Some(platform) {
                assert_eq!(event.reads.affected_stacks, owners);
                for owner in owners {
                    assert!(!event.payload.to_string().contains(&owner.to_string()));
                }
            } else {
                assert!(event.reads.affected_stacks.is_empty());
            }
            seen.insert(event.platform_id.unwrap(), event.container_ids().unwrap());
        }
        assert_eq!(seen[&platform], ids);
        assert_eq!(seen[&other], vec!["other"]);
        assert!(a.try_recv().is_err());
        // The next fixed window must start after the previous batch was drained.
        hub.publish_container_observation(platform, "start", "new".into(), None);
        let event = tokio::time::timeout(std::time::Duration::from_secs(2), a.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event.container_ids().unwrap(), vec!["new"]);
    }

    #[tokio::test]
    async fn sustained_observations_flush_at_the_capacity_bound_without_losing_ids() {
        let hub = RealtimeHub::new(8, Arc::new(Metrics::default()));
        let platform = Uuid::now_v7();
        let mut receiver = hub.subscribe();
        for i in 0..1025 {
            hub.publish_container_observation(platform, "die", i.to_string(), None);
        }
        assert_eq!(
            receiver.try_recv().unwrap().container_ids().unwrap().len(),
            1024
        );
        let final_event = tokio::time::timeout(std::time::Duration::from_secs(2), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(final_event.container_ids().unwrap(), vec!["1024"]);
    }

    #[tokio::test]
    async fn observations_keep_platform_resource_and_action_boundaries() {
        let hub = RealtimeHub::new(32, Arc::new(Metrics::default()));
        let mut receiver = hub.subscribe();
        let platform = Uuid::now_v7();
        let other = Uuid::now_v7();
        for _ in 0..100 {
            for resource in ["image", "network", "volume"] {
                hub.publish_observation(platform, resource, "update", "one".into(), None);
            }
        }
        hub.publish_observation(platform, "image", "delete", "one".into(), None);
        hub.publish_observation(other, "image", "update", "one".into(), None);
        hub.publish_resource_change("License", Uuid::nil(), "updated");
        assert_eq!(receiver.try_recv().unwrap().resource_type, "License");
        hub.publish_runtime_change(platform, "image", "processing", "one");
        assert_eq!(receiver.try_recv().unwrap().payload["action"], "processing");
        assert!(receiver.try_recv().is_err());
        let mut keys = BTreeSet::new();
        for _ in 0..5 {
            let event = tokio::time::timeout(std::time::Duration::from_secs(2), receiver.recv())
                .await
                .unwrap()
                .unwrap();
            keys.insert((
                event.platform_id.unwrap(),
                event.payload["dockerResourceType"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                event.payload["action"].as_str().unwrap().to_owned(),
            ));
        }
        assert_eq!(keys.len(), 5);
        assert!(receiver.try_recv().is_err());
    }

    #[tokio::test]
    async fn full_inventory_observation_supersedes_targeted_container_ids() {
        let hub = RealtimeHub::new(8, Arc::new(Metrics::default()));
        let mut receiver = hub.subscribe();
        let platform = Uuid::now_v7();
        hub.publish_container_observation(platform, "update", "one".into(), None);
        hub.publish_inventory_observation(platform, "container");
        let event = tokio::time::timeout(std::time::Duration::from_secs(2), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event.payload["dockerResourceType"], "container");
        assert!(
            event.container_ids().is_none(),
            "full refresh must not be mistaken for a Docker ID"
        );
        assert!(receiver.try_recv().is_err());
    }

    // ContainerStatsWriterJobTests: no subscribers means no notification payload.
    #[test]
    fn statistics_notifications_only_advance_with_subscribers() {
        let hub = RealtimeHub::new(8, Arc::new(Metrics::default()));
        let platform = Uuid::now_v7();
        assert_eq!(hub.publish_container_stats(platform, &[]), 0);
        assert_eq!(
            hub.publish_scoped_container_stats(platform, Some("node-a"), &[]),
            0
        );
        let mut subscriber = hub.subscribe();
        assert_eq!(
            hub.publish_scoped_container_stats(platform, Some("node-a"), &[]),
            1
        );
        let event = subscriber.try_recv().unwrap();
        assert_eq!(event.platform_id, Some(platform));
        assert_eq!(event.payload["dockerNodeId"], "node-a");
        assert_eq!(event.payload["stats"], json!([]));
        drop(subscriber);
        assert_eq!(hub.publish_container_stats(platform, &[]), 1);
    }
}

#[cfg(test)]
mod retention_tests {
    use super::*;
    #[test]
    fn full_budget_drops_samples_but_committed_changes_require_resync() {
        let hub = RealtimeHub::new(64, Arc::new(Metrics::default()));
        let mut receiver = hub.subscribe();
        let platform = Uuid::now_v7();
        let held = hub.inner.budget.reserve(32 * 1024 * 1024).unwrap();
        hub.publish_container_stats(platform, &[]);
        assert!(
            receiver.try_recv().is_err(),
            "replaceable samples must not disconnect healthy clients"
        );
        hub.publish_resource_change("Stack", Uuid::now_v7(), "updated");
        assert_eq!(receiver.try_recv().unwrap().event_kind, "resyncRequired");
        drop(held);
        hub.publish_resource_change("Stack", Uuid::now_v7(), "updated");
        assert_eq!(receiver.try_recv().unwrap().event_kind, "updated");
    }
    #[test]
    fn consuming_and_dropping_events_returns_the_shared_payload_budget() {
        let hub = RealtimeHub::new(64, Arc::new(Metrics::default()));
        let mut first = hub.subscribe();
        let mut second = hub.subscribe();
        let platform = Uuid::now_v7();
        hub.publish_runtime_change(platform, "container", "update", "one");
        let event = first.try_recv().unwrap();
        let other = second.try_recv().unwrap();
        assert!(Arc::ptr_eq(&event, &other));
        assert!(hub.inner.budget.reserve(32 * 1024 * 1024).is_err());
        drop(event);
        drop(other);
        assert!(hub.inner.budget.reserve(32 * 1024 * 1024).is_ok());
    }
}
