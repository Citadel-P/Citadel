use crate::realtime::topic::Topic;

use crate::realtime::{PublishedRuntimeEvent, RealtimeReadError};
use citadel_identity::ActorPrincipal;
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

// Only committed changes to a consumer's name, configuration or applied bindings
// can change the resources shown by the Bindings and Credentials catalogs.
pub(super) fn consumer_changed(event: &PublishedRuntimeEvent) -> bool {
    match event.resource_type {
        "Deployment" | "Stack" | "SwarmService" => matches!(
            event.event_kind,
            "created"
                | "updated"
                | "update"
                | "applied"
                | "reconciled"
                | "stateReconciled"
                | "renamed"
                | "deleted"
                | "deleteRecovered"
                | "imported"
                | "resourceChanged"
                | "ownerChanged"
        ),
        "Build" | "BackupRepository" => {
            matches!(
                event.event_kind,
                "ownerChanged" | "resourceChanged" | "deleted"
            )
        }
        _ => false,
    }
}

pub const MAX_GROUPS: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub(crate) dashboard: Option<super::dashboard::Projection>,
    // Preserve the client's spelling for idempotent joins/leaves, including
    // accepted alternate UUID spellings. Never canonicalize a subscription key.
    pub name: String,
    pub(super) tags: Vec<String>,
    pub(super) include_disabled: bool,
    pub(super) platform_filter: Option<Uuid>,
    pub(crate) subscription_id: Option<Uuid>,
    topic: crate::realtime::topic::Topic,
}
impl Group {
    pub fn parse(name: &str) -> Option<Self> {
        Some(Self {
            dashboard: None,
            name: name.into(),
            tags: Vec::new(),
            include_disabled: false,
            platform_filter: None,
            subscription_id: None,
            topic: crate::realtime::topic::Topic::parse(name)?,
        })
    }
    pub fn topic(&self) -> &crate::realtime::topic::Topic {
        &self.topic
    }
    pub fn id(&self) -> Option<Uuid> {
        self.topic.id()
    }
    pub fn reference(&self) -> Option<&str> {
        self.topic.reference()
    }
    pub(crate) fn affected_with_lease(
        &self,
        event: &PublishedRuntimeEvent,
        lease: &crate::realtime::AuthorizationLease,
    ) -> bool {
        if let Topic::Activity { kind, id } = self.topic()
            && kind == "Workflow"
        {
            return matches!(event.resource_type, "WorkflowDefinition" | "WorkflowRun")
                && lease.belongs_to(event.resource_id)
                && event.payload["definitionId"]
                    .as_str()
                    .and_then(|s| s.parse::<Uuid>().ok())
                    == Some(*id);
        }
        if matches!(self.topic(), Topic::WorkflowRuns) {
            return self.affected_by(event) && lease.belongs_to(event.resource_id);
        }
        if matches!(self.topic(), Topic::Operation(_)) {
            return self.affected_by(event) && event.affects_resource(lease.scope(&self.name));
        }
        if let (Topic::BuildRun(_), Some(project)) = (self.topic(), event.changed_build_project()) {
            return lease.matches_scope(&self.name, project);
        }
        if matches!(
            self.topic(),
            Topic::BackupRun(_) | Topic::BackupRestoreRun(_)
        ) && let Some(policy) = event.changed_owner("BackupPolicy")
        {
            if !lease.matches_scope(&self.name, policy) {
                return false;
            }
            if let Some(run) = event.payload["backupRun"]
                .as_str()
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                return matches!(self.topic(), Topic::BackupRun(id) if *id == run || event.payload["retention"] == true);
            }
            if let Some(restore) = event.payload["restoreRun"]
                .as_str()
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                return matches!(self.topic(), Topic::BackupRestoreRun(id) if *id == restore);
            }
            return true;
        }
        self.affected_by(event)
    }

    pub fn affected_by(&self, event: &PublishedRuntimeEvent) -> bool {
        if matches!(self.topic(), Topic::WorkflowRuns) {
            return matches!(event.resource_type, "WorkflowRun" | "WorkflowDefinition");
        }
        match self.topic() {
            Topic::BackupOutput(id) => {
                return event.resource_type == "RunOutput"
                    && event.event_kind == "Backup"
                    && event.resource_id == *id;
            }
            Topic::ScriptOutput(_, id) => {
                return event.resource_type == "RunOutput"
                    && event.event_kind == "Script"
                    && event.resource_id == *id;
            }
            _ => {}
        }
        if matches!(self.topic(), Topic::OperationHistory) {
            return match event.resource_type {
                "Platform" => {
                    event.payload["dockerResourceType"] == "platform"
                        || event.event_kind == "deleted"
                }
                "Stack" | "Deployment" | "SwarmService" | "Script" | "BackupPolicy" | "Build"
                | "ResourceCopy" => true,
                _ => false,
            };
        }
        if let Topic::OperationLogs(key) = self.topic() {
            return event.resource_type == "OperationLog"
                && event.payload["operationId"] == key.as_str();
        }
        // The target change only wakes a fresh, actor-authorized receipt read.
        if let Topic::Operation(key) = self.topic() {
            return match key.split_once('-') {
                Some(("pull", _)) => {
                    event.resource_type == "Platform"
                        && (event.payload["dockerResourceType"] == "platform"
                            || event.event_kind == "deleted")
                }
                Some(("stack", _)) => event.resource_type == "Stack",
                Some(("deployment", _)) => event.resource_type == "Deployment",
                _ => false,
            };
        }
        if let Some(dashboard) = &self.dashboard {
            return dashboard.affected_by(event);
        }
        // Viewer event history depends on current owners, including archived
        // resources and workload deletions that also carry a Platform ID.
        if matches!(self.topic(), Topic::AlertEvents) {
            return event.resource_type == "Alert"
                || (event.event_kind == "deleted"
                    && matches!(
                        event.resource_type,
                        "Platform"
                            | "Deployment"
                            | "Stack"
                            | "SwarmService"
                            | "GitRepository"
                            | "Build"
                            | "BuildAgentPool"
                            | "BackupPolicy"
                            | "Script"
                    ));
        }
        if event.resource_type == "PlatformFindings" {
            return matches!(self.topic(), Topic::Platforms);
        }
        if let Topic::DeploymentStats(_) | Topic::ServiceStats(_) = self.topic() {
            let service = matches!(self.topic(), Topic::ServiceStats(_));
            let owner = if service {
                "SwarmService"
            } else {
                "Deployment"
            };
            if event.resource_type == owner {
                return event.affects_resource(self.id());
            }
            return event.resource_type == "Platform"
                && match event.payload["dockerResourceType"].as_str() {
                    Some("containerStats" | "container" | "platformInventory" | "platform") => true,
                    Some("swarm" | "service" | "task") => service,
                    None => matches!(event.event_kind, "connectionChanged" | "resourceChanged"),
                    _ => false,
                };
        }
        if matches!(self.topic(), Topic::Bindings | Topic::Credentials) && consumer_changed(event) {
            return true;
        }
        if matches!(self.topic(), Topic::Bindings) {
            return event.resource_type == "Binding"
                && (event.event_kind == "resourceBindingChanged"
                    || (event.event_kind == "secretDefinitionChanged"
                        && event.resource_id.is_nil()));
        }
        if event.resource_type == "Binding" {
            return matches!(
                event.event_kind,
                "resourceBindingChanged" | "secretDefinitionChanged"
            ) && match self.topic() {
                Topic::Deployment(_) | Topic::Stack(_) | Topic::SwarmService(_) => {
                    event.affects_resource(self.id())
                }
                _ => false,
            };
        }
        if event.resource_type == "Tag" {
            let kind = match self.topic() {
                Topic::Platforms => "Platform",
                Topic::Deployments | Topic::Deployment(_) => "Deployment",
                Topic::Stacks | Topic::Stack(_) => "Stack",
                Topic::SwarmServices(_) | Topic::ManagedSwarmServices | Topic::SwarmService(_) => {
                    "SwarmService"
                }
                Topic::Credentials => "Credential",
                Topic::Registries => "Registry",
                Topic::GitRepositories | Topic::GitRepo(_) => "GitRepository",
                Topic::Scripts | Topic::Script(_) => "Script",
                Topic::BuildProjects | Topic::BuildProject(_) => "Build",
                Topic::BuildAgentPools | Topic::BuildAgentPool(_) => "BuildAgentPool",
                Topic::BackupPolicies | Topic::BackupPolicy(_) => "BackupPolicy",
                _ => return false,
            };
            return event.payload["resourceTypes"]
                .as_array()
                .is_some_and(|types| types.iter().any(|row| row == kind));
        }
        if self
            .platform_filter
            .zip(event.platform_id)
            .is_some_and(|(scope, changed)| scope != changed)
        {
            return false;
        }
        if matches!(self.topic(), Topic::InstanceJobs | Topic::InstanceSchedules) {
            return false;
        }
        if let Topic::ContainerProcesses(id) = self.topic() {
            if let Some(patches) = event.payload["containerPatches"].as_array() {
                return patches.iter().any(|patch| {
                    patch["id"].as_str().and_then(|v| Uuid::parse_str(v).ok()) == Some(*id)
                        && patch.get("state").is_some()
                });
            }
            return matches!(
                event.payload["dockerResourceType"].as_str(),
                Some("containerStats" | "container")
            ) || (event.resource_type == "Platform"
                && event.event_kind == "connectionChanged");
        }
        if let Topic::ContainerHealth(id) = self.topic() {
            // Persisted history only: telemetry and unrelated resource changes
            // must not reload it. The reader checks the owning platform/runtime ID.
            if let Some(patches) = event.payload["containerPatches"].as_array() {
                return patches.iter().any(|patch| {
                    patch["id"]
                        .as_str()
                        .and_then(|value| Uuid::parse_str(value).ok())
                        == Some(*id)
                        && (patch.get("state").is_some() || patch.get("health").is_some())
                });
            }
            return event.payload["dockerResourceType"] == "container"
                || (event.resource_type == "Platform" && event.event_kind == "connectionChanged");
        }
        if matches!(self.topic(), Topic::ResourceCopy(..)) {
            return event.resource_type == "ResourceCopy" && event.affects_resource(self.id());
        }
        if matches!(event.resource_type, "BackupCoverage" | "License") {
            let contains = |key: &str, id: Option<Uuid>| {
                (event.resource_type == "License" || event.payload["resync"] == true)
                    || id.is_some_and(|id| {
                        event.payload[key].as_array().is_some_and(|ids| {
                            ids.iter().any(|v| {
                                v.as_str().and_then(|s| Uuid::parse_str(s).ok()) == Some(id)
                            })
                        })
                    })
            };
            return match self.topic() {
                Topic::Deployment(..) => contains("deploymentIds", self.id()),
                Topic::Stack(..) => contains("stackIds", self.id()),
                Topic::SwarmService(..) => contains("serviceIds", self.id()),
                Topic::ContainerInfo(reference) => {
                    contains("containerIds", Uuid::parse_str(reference).ok())
                }
                Topic::Containers(..)
                | Topic::SwarmServices(..)
                | Topic::Volumes(..)
                | Topic::DockerDaemon(..) => {
                    (event.resource_type == "License" || event.payload["resync"] == true)
                        || self.id() == event.platform_id
                }
                Topic::Deployments => {
                    (event.resource_type == "License" || event.payload["resync"] == true)
                        || event.payload["deploymentIds"]
                            .as_array()
                            .is_some_and(|v| !v.is_empty())
                }
                Topic::ManagedSwarmServices => {
                    event.resource_type == "License"
                        || event.payload["resync"] == true
                        || event.payload["serviceIds"]
                            .as_array()
                            .is_some_and(|ids| !ids.is_empty())
                }
                Topic::Stacks => {
                    (event.resource_type == "License" || event.payload["resync"] == true)
                        || event.payload["stackIds"]
                            .as_array()
                            .is_some_and(|v| !v.is_empty())
                }
                _ => false,
            };
        }

        if let Topic::Volumes(id) = self.topic() {
            return event.resource_type == "Platform"
                && ((event.event_kind == "connectionChanged"
                    && (event.platform_id == Some(*id) || event.affects_resource(Some(*id))))
                    || (event.platform_id == Some(*id)
                        && matches!(
                            event.payload["dockerResourceType"].as_str(),
                            Some("volume" | "platformInventory" | "swarm" | "nodeAgentCoverage")
                        )));
        }
        if let Some(patches) = event
            .payload
            .get("containerPatches")
            .and_then(Value::as_array)
        {
            return match self.topic() {
                Topic::Containers(..) | Topic::DockerDaemon(..) => self.id() == event.platform_id,
                Topic::ContainerInfo(reference) => patches.iter().any(|p| {
                    p["id"]
                        .as_str()
                        .and_then(|id| Uuid::parse_str(id).ok())
                        .is_some_and(|id| Uuid::parse_str(reference).ok() == Some(id))
                }),
                _ => false,
            };
        }

        if matches!(self.topic(), Topic::ContainerLog(..) | Topic::StackLog(..))
            || matches!(
                self.topic(),
                Topic::ContainerExec { .. } | Topic::SwarmTaskExec { .. }
            )
        {
            return false;
        }
        if event.event_kind == "buildLogs" {
            return matches!(self.topic(), Topic::BuildRun(..))
                && self.id() == Some(event.resource_id);
        }
        if matches!(self.topic(), Topic::Activity { .. })
            && event.event_kind == "runtimeChanged"
            && event.payload["dockerResourceType"] != "containerStats"
            && matches!(
                self.reference(),
                Some("Deployment" | "Stack" | "SwarmService")
            )
        {
            return true;
        }
        if matches!(self.topic(), Topic::Activity { .. }) {
            // Some committed changes own activities under a different resource.
            // Reload through the authorized activity reader; never broadcast
            // audit payloads directly to subscribers.
            let resource_matches = self.reference() == Some(event.resource_type)
                || matches!(
                    (self.reference(), event.resource_type),
                    (Some("AlertRule"), "Alert")
                        | (Some("Updates"), "ApplicationInfo" | "InstallationSettings")
                        | (Some("Instance" | "User"), "InstallationSettings")
                        | (Some("Instance"), "InstanceTools")
                );
            return event.payload["dockerResourceType"] != "containerStats"
                && resource_matches
                && event.affects_resource(self.id());
        }
        // Saved references and Registry visibility are part of the actor-specific
        // image snapshot, even when no Docker image changed.
        if matches!(self.topic(), Topic::Images(..))
            && matches!(
                event.resource_type,
                "Deployment" | "Stack" | "SwarmService" | "Registry"
            )
        {
            return event.platform_id.is_none() || self.id() == event.platform_id;
        }
        if matches!(self.topic(), Topic::DockerDaemon(..))
            && matches!(event.resource_type, "Deployment" | "Stack" | "SwarmService")
            && event.event_kind != "runtimeChanged"
        {
            return event.platform_id.is_none() || self.id() == event.platform_id;
        }
        // Searchable owner names change independently of Docker inventory.
        if matches!(self.topic(), Topic::Containers(..))
            && matches!(event.resource_type, "Deployment" | "Stack" | "SwarmService")
        {
            return event.platform_id.is_none() || self.id() == event.platform_id;
        }
        if let Some(platform) = event.platform_id {
            if event.event_kind == "updated"
                && matches!(event.resource_type, "Deployment" | "Stack")
            {
                return match self.topic() {
                    Topic::Platforms => true,
                    Topic::Deployments | Topic::Deployment(..) => {
                        event.resource_type == "Deployment" && event.affects_resource(self.id())
                    }
                    Topic::Stacks | Topic::Stack(..) | Topic::StackInfo(..) => {
                        event.resource_type == "Stack" && event.affects_resource(self.id())
                    }
                    _ => false,
                };
            }
            if matches!(self.topic(), Topic::Images(..))
                && event.payload["dockerResourceType"] == "container"
                && matches!(
                    event.payload["action"].as_str(),
                    Some("update" | "start" | "stop" | "die" | "kill" | "pause" | "unpause")
                )
            {
                return false;
            }
            if event.payload["dockerResourceType"] == "containerStats" {
                return (matches!(self.topic(), Topic::Platforms)
                    && event.payload["platformSample"].is_object())
                    || matches!(
                        self.topic(),
                        Topic::ContainerInfo(..) | Topic::StackInfo(..)
                    )
                    || (matches!(self.topic(), Topic::Containers(..))
                        && self.id() == Some(platform));
            }
            return match self.topic() {
                Topic::ManagedSwarmServices => {
                    matches!(event.resource_type, "SwarmService")
                        || matches!(
                            event.payload["dockerResourceType"].as_str(),
                            Some("swarm" | "platformInventory" | "service" | "task" | "container")
                        )
                        || event.event_kind == "connectionChanged"
                }
                Topic::Platforms
                | Topic::ContainerInfo(..)
                | Topic::StackInfo(..)
                | Topic::Deployment(..)
                | Topic::Deployments
                | Topic::Stack(..)
                | Topic::Stacks
                | Topic::SwarmService(..) => true,
                Topic::Containers(..)
                | Topic::DockerDaemon(..)
                | Topic::Images(..)
                | Topic::SwarmServices(..) => self.id() == Some(platform),
                _ => false,
            };
        }
        match self.topic() {
            Topic::DockerDaemon(..) => {
                event.resource_type == "Platform"
                    && event.event_kind == "connectionChanged"
                    && event.affects_resource(self.id())
            }
            Topic::Platforms => matches!(
                event.resource_type,
                "Platform" | "Deployment" | "Stack" | "SwarmService" | "ResourceTags"
            ),
            Topic::Deployment(..) | Topic::Deployments => {
                event.resource_type == "ResourceTags"
                    || (event.resource_type == "Deployment" && event.affects_resource(self.id()))
            }
            Topic::StackInfo(..)
                if event.resource_type == "Stack" && event.event_kind == "hostFiles" =>
            {
                false
            }
            Topic::Stack(..) | Topic::Stacks | Topic::StackInfo(..) => {
                event.resource_type == "ResourceTags"
                    || (event.resource_type == "Stack" && event.affects_resource(self.id()))
            }
            Topic::SwarmService(id) => {
                event.resource_type == "SwarmService" && event.affects_resource(Some(*id))
            }
            Topic::ManagedSwarmServices | Topic::SwarmServices(..) => {
                event.resource_type == "SwarmService"
            }
            Topic::GitRepo(id) if let Some(owner) = event.changed_owner("GitRepository") => {
                *id == owner
            }
            Topic::BackupPolicy(id) | Topic::BackupRuns(id) | Topic::BackupRestoreRuns(id)
                if let Some(policy) = event.changed_owner("BackupPolicy") =>
            {
                *id == policy
                    && match self.topic() {
                        Topic::BackupRuns(_) => event.payload.get("restoreRun").is_none(),
                        Topic::BackupRestoreRuns(_) => event.payload.get("backupRun").is_none(),
                        _ => true,
                    }
            }
            // Association mutations publish a Credential event after commit.
            // Routine Git syncs must not reload every open credential picker.
            Topic::Bindings => false,
            Topic::Credentials => event.resource_type == "Credential",
            Topic::Registries => event.resource_type == "Registry",
            Topic::GitRepo(..) | Topic::GitRepositories => event.resource_type == "GitRepository",
            Topic::Script(..) | Topic::Scripts | Topic::ScriptRuns(..) => {
                event.resource_type == "Script" && event.affects_resource(self.id())
            }
            Topic::BackupPolicy(..)
            | Topic::BackupPolicies
            | Topic::BackupRuns(..)
            | Topic::BackupRun(..)
            | Topic::BackupRestoreRuns(..)
            | Topic::BackupRestoreRun(..) => event.resource_type == "BackupPolicy",
            Topic::BackupRepository(..) | Topic::BackupRepositories => {
                event.resource_type == "BackupRepository" && event.affects_resource(self.id())
            }
            Topic::BuildProject(id) | Topic::BuildRuns(id)
                if event.changed_build_project().is_some() =>
            {
                event.resource_id == *id
            }
            Topic::BuildProject(..)
            | Topic::BuildProjects
            | Topic::BuildRuns(..)
            | Topic::BuildRun(..) => event.resource_type == "Build",
            Topic::BuildAgentPool(..) | Topic::BuildAgentPools => {
                event.resource_type == "BuildAgentPool" && event.affects_resource(self.id())
            }
            _ => false,
        }
    }
}

pub struct TerminalInvocation {
    pub group: Group,
    pub action: TerminalAction,
}
pub enum TerminalAction {
    Start(citadel_platforms::terminal::TerminalShell),
    Input(citadel_platforms::terminal::TerminalInput),
}
pub struct GroupTerminal {
    pub input: citadel_platforms::terminal::TerminalInputSender,
    pub output: GroupStream,
}

#[derive(Debug, Serialize)]
pub struct ClientEvent {
    #[serde(rename = "protocolVersion")]
    version: u16,
    kind: &'static str,
    pub target: &'static str,
    pub arguments: Vec<Value>,
    #[serde(rename = "subscriptionId", skip_serializing_if = "Option::is_none")]
    subscription_id: Option<Uuid>,
}
impl ClientEvent {
    pub fn new(target: &'static str, arguments: Vec<Value>) -> Self {
        Self {
            version: 1,
            kind: "event",
            target,
            arguments,
            subscription_id: None,
        }
    }
}

pub struct GroupRows {
    pub target: &'static str,
    pub rows: Vec<Value>,
    pub style: RowStyle,
}
#[derive(Clone)]
pub enum RowStyle {
    Update,
    // Detail updates can also invalidate an authorized secondary read.
    WorkloadHint(&'static str),
    // Upserts only; omitted owners are not deletions.
    UpdatePatch,
    OwnerPatch(Uuid),
    Daemon,
    DockerResource,
    // Complete state for one Docker ID, not the entire Platform inventory.
    DockerResourcePatch(String),
    DaemonPatch(String),
    Activity,
    Notification { announce: bool },
    Platforms,
    PlatformPatch(Uuid),
}
#[derive(PartialEq, Eq)]
pub enum SnapshotScope {
    HostStack(Uuid),
    CredentialUsage(BTreeMap<String, Option<Vec<u8>>>),
    BindingUsage {
        owner: Option<Uuid>,
        resources: BTreeMap<Uuid, Vec<citadel_bindings::BindingUse>>,
    },
    Workload(citadel_platforms::MetricMembership),
    PinnedPlatforms(BTreeSet<Uuid>),
    DashboardExpiry(tokio::time::Instant),
}
#[derive(Default)]
pub struct GroupSnapshot {
    pub scope: Option<SnapshotScope>,
    pub rows: Vec<GroupRows>,
    pub events: Vec<ClientEvent>,
}
pub trait GroupReadPort: Send + Sync {
    fn recheck<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
        group: &'a Group,
        lease: &'a crate::realtime::AuthorizationLease,
    ) -> BoxFuture<'a, Result<(), RealtimeReadError>> {
        Box::pin(async move {
            self.read_with_lease(principal, group, None, lease)
                .await
                .map(|_| ())
        })
    }

    fn read_with_lease<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
        group: &'a Group,
        event: Option<&'a PublishedRuntimeEvent>,
        _lease: &'a crate::realtime::AuthorizationLease,
    ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>> {
        self.read(principal, group, event)
    }

    fn terminal_invocation<'a>(
        &'a self,
        _p: &'a ActorPrincipal,
        _method: &'a str,
        _args: &'a [Value],
    ) -> BoxFuture<'a, Result<Option<TerminalInvocation>, RealtimeReadError>> {
        Box::pin(async { Ok(None) })
    }
    fn terminal<'a>(
        &'a self,
        _p: &'a ActorPrincipal,
        _group: &'a Group,
        _shell: citadel_platforms::terminal::TerminalShell,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> BoxFuture<'a, Result<GroupTerminal, RealtimeReadError>> {
        Box::pin(async { Err(RealtimeReadError::Authorization) })
    }
    fn read<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
        group: &'a Group,
        event: Option<&'a PublishedRuntimeEvent>,
    ) -> BoxFuture<'a, Result<GroupSnapshot, RealtimeReadError>>;
    fn stream<'a>(
        &'a self,
        _principal: &'a ActorPrincipal,
        _group: &'a Group,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> BoxFuture<'a, Result<Option<GroupStream>, RealtimeReadError>> {
        Box::pin(async { Ok(None) })
    }
    fn invocation_group<'a>(
        &'a self,
        _principal: &'a ActorPrincipal,
        _target: &'a str,
        _arguments: &'a [Value],
    ) -> BoxFuture<'a, Result<Option<Group>, RealtimeReadError>> {
        Box::pin(async { Ok(None) })
    }
}
pub type GroupStream =
    futures_util::stream::BoxStream<'static, Result<ClientEvent, RealtimeReadError>>;

pub struct GroupSubscription {
    pub group: Group,
    pub(crate) host_watch: Option<crate::realtime::HostStackWatch>,
    known: BTreeMap<&'static str, BTreeSet<String>>,
    pub(crate) scope: Option<SnapshotScope>,
    dashboard_digest: Option<[u8; 32]>,
    // Only routing fields needed to identify deleted Containers/Images, never
    // their configuration, environment, or secret-bearing resource payloads.
    tombstones: BTreeMap<&'static str, BTreeMap<String, Value>>,
}
impl GroupSubscription {
    pub fn new(group: Group) -> Self {
        Self {
            group,
            host_watch: None,
            known: BTreeMap::new(),
            tombstones: BTreeMap::new(),
            scope: None,
            dashboard_digest: None,
        }
    }
    pub(crate) fn expects_event(
        &self,
        event: &PublishedRuntimeEvent,
        lease: &crate::realtime::AuthorizationLease,
    ) -> bool {
        if matches!(&self.scope, Some(SnapshotScope::CredentialUsage(revisions)) if revisions.is_empty())
            && consumer_changed(event)
        {
            return false;
        }
        if event.resource_type == "Platform" {
            let affects_platform = |owner| {
                event.platform_id.map_or_else(
                    || event.affects_resource(Some(owner)),
                    |changed| changed == owner,
                )
            };
            if let Some(SnapshotScope::Workload(membership)) = &self.scope {
                return membership.platform.is_some_and(affects_platform)
                    && self.group.affected_by(event);
            }
            if let Some(SnapshotScope::PinnedPlatforms(owners)) = &self.scope
                && !owners.iter().copied().any(affects_platform)
            {
                return false;
            }
        }
        if self.group.subscription_id.is_some()
            && matches!(self.group.topic(), Topic::Platforms)
            && event.payload["dockerResourceType"] == "containerStats"
        {
            return event.platform_id.is_some_and(|id| {
                self.known
                    .get("PlatformUpdated")
                    .is_some_and(|known| known.contains(&id.to_string()))
            });
        }
        self.group.affected_with_lease(event, lease)
    }
    pub fn apply(
        &mut self,
        mut snapshot: GroupSnapshot,
        limit: usize,
    ) -> Result<Vec<ClientEvent>, RealtimeReadError> {
        let mut events = snapshot.events;
        if let Some(SnapshotScope::Workload(membership)) = &snapshot.scope
            && self.scope != snapshot.scope
        {
            events.push(ClientEvent::new(
                "WorkloadStatsMembership",
                vec![json!({
                    "group": self.group.name,
                    "expected": membership.expected,
                    "members": membership.members.values().collect::<Vec<_>>()
                })],
            ));
        }
        // A private consumer change must produce no client event unless it
        // changes the usage visible to this subscription.
        if let Some(SnapshotScope::CredentialUsage(mut revisions)) = snapshot.scope {
            if let Some(SnapshotScope::CredentialUsage(mut previous)) = self.scope.take()
                && let [batch] = snapshot.rows.as_mut_slice()
            {
                match batch.style {
                    RowStyle::OwnerPatch(id) => {
                        previous.remove(&id.to_string());
                        revisions.append(&mut previous);
                    }
                    RowStyle::UpdatePatch => {
                        // A consumer event can rename a workload or change its secrets
                        // without changing the count. Never announce invisible changes.
                        batch.rows.retain(|row| {
                            row["id"].as_str().is_some_and(|id| {
                                revisions.contains_key(id) && previous.get(id) != revisions.get(id)
                            })
                        });
                    }
                    _ => {}
                }
            }
            if revisions.len() > limit {
                return Err(RealtimeReadError::SnapshotCapacity);
            }
            self.scope = Some(SnapshotScope::CredentialUsage(revisions));
        } else if let Some(SnapshotScope::BindingUsage {
            owner,
            mut resources,
        }) = snapshot.scope
        {
            let changed = match (&mut self.scope, owner) {
                (
                    Some(SnapshotScope::BindingUsage {
                        resources: current, ..
                    }),
                    Some(id),
                ) => {
                    if current.get(&id) == resources.get(&id) {
                        false
                    } else {
                        if let Some(rows) = resources.remove(&id) {
                            current.insert(id, rows);
                        } else {
                            current.remove(&id);
                        }
                        true
                    }
                }
                (previous, _) => {
                    let next = Some(SnapshotScope::BindingUsage {
                        owner: None,
                        resources,
                    });
                    let changed = *previous != next;
                    *previous = next;
                    changed
                }
            };
            if matches!(&self.scope, Some(SnapshotScope::BindingUsage {resources, ..}) if resources.len()>limit)
            {
                return Err(RealtimeReadError::SnapshotCapacity);
            }
            if changed && events.is_empty() {
                events.push(ClientEvent::new("GlobalBindingsChanged", vec![Value::Null]));
            }
        } else {
            self.scope = snapshot.scope;
        }
        if self.group.dashboard.is_some()
            && let [update] = events.as_slice()
        {
            use sha2::{Digest, Sha256};
            let bytes = serde_json::to_vec(&update.arguments)
                .map_err(|e| RealtimeReadError::Storage(e.to_string()))?;
            let digest = Sha256::digest(bytes).into();
            if self.dashboard_digest.replace(digest) == Some(digest) {
                events.clear();
            }
        }

        if self.group.subscription_id.is_some() && matches!(self.group.topic(), Topic::Platforms) {
            events.retain(|event| {
                event.target != "PlatformStatsUpdated"
                    || event
                        .arguments
                        .first()
                        .and_then(|row| row["platformId"].as_str())
                        .is_some_and(|id| {
                            self.known
                                .get("PlatformUpdated")
                                .is_some_and(|known| known.contains(id))
                        })
            });
        }
        for batch in snapshot.rows {
            if batch.rows.len() > limit {
                return Err(RealtimeReadError::SnapshotCapacity);
            }
            if let RowStyle::PlatformPatch(id) = batch.style {
                let known = self.known.entry(batch.target).or_default();
                if batch.rows.is_empty() {
                    if known.remove(&id.to_string()) {
                        events.push(ClientEvent::new("PlatformsDeleted", vec![json!(id)]));
                    }
                } else {
                    known.insert(id.to_string());
                    if known.len() > limit {
                        return Err(RealtimeReadError::SnapshotCapacity);
                    }
                    for row in batch.rows {
                        events.push(ClientEvent::new(batch.target, vec![row]));
                    }
                }
                continue;
            }
            if let RowStyle::DaemonPatch(reference) = &batch.style {
                let known = self.known.entry(batch.target).or_default();
                if batch.rows.is_empty() {
                    if known.remove(reference) {
                        events.push(ClientEvent::new(
                            batch.target,
                            vec![Value::Null, json!("destroy"), json!(reference)],
                        ));
                    }
                } else {
                    for row in batch.rows {
                        known.insert(reference.clone());
                        if known.len() > limit {
                            return Err(RealtimeReadError::SnapshotCapacity);
                        }
                        events.push(ClientEvent::new(
                            batch.target,
                            vec![row, json!("create"), json!(reference)],
                        ));
                    }
                }
                continue;
            }
            if let RowStyle::DockerResourcePatch(reference) = &batch.style {
                let known = self.known.entry(batch.target).or_default();
                let saved = self.tombstones.entry(batch.target).or_default();
                let ids: BTreeSet<_> = batch
                    .rows
                    .iter()
                    .filter_map(|row| row["id"].as_str())
                    .collect();
                let removed: Vec<_> = saved
                    .iter()
                    .filter(|(id, row)| {
                        row["containerId"].as_str() == Some(reference.as_str())
                            && !ids.contains(id.as_str())
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in removed {
                    known.remove(&id);
                    if let Some(row) = saved.remove(&id) {
                        events.push(ClientEvent::new(batch.target, vec![row, json!("destroy")]));
                    }
                }
                for row in batch.rows {
                    let Some(id) = row["id"].as_str() else {
                        continue;
                    };
                    let action = if known.insert(id.to_owned()) {
                        "create"
                    } else {
                        "update"
                    };
                    if known.len() > limit {
                        return Err(RealtimeReadError::SnapshotCapacity);
                    }
                    saved.insert(id.to_owned(), docker_tombstone(&row));
                    events.push(ClientEvent::new(batch.target, vec![row, json!(action)]));
                }
                continue;
            }
            if matches!(batch.style, RowStyle::UpdatePatch | RowStyle::OwnerPatch(_)) {
                if let RowStyle::OwnerPatch(id) = batch.style
                    && batch.rows.is_empty()
                    && self
                        .known
                        .entry(batch.target)
                        .or_default()
                        .remove(&id.to_string())
                {
                    events.push(ClientEvent::new(
                        batch.target,
                        vec![json!({"id":id}), json!("delete")],
                    ));
                }
                let known = self.known.entry(batch.target).or_default();
                for row in batch.rows {
                    if let Some(id) = row["id"].as_str() {
                        if !known.contains(id) && known.len() >= limit {
                            return Err(RealtimeReadError::SnapshotCapacity);
                        }
                        let added = known.insert(id.to_owned());
                        let action = if added && matches!(batch.style, RowStyle::OwnerPatch(_)) {
                            "create"
                        } else {
                            "update"
                        };
                        events.push(ClientEvent::new(batch.target, vec![row, json!(action)]));
                    }
                }
                continue;
            }
            let ids: BTreeSet<_> = batch
                .rows
                .iter()
                .filter_map(|row| {
                    row["id"]
                        .as_str()
                        .or_else(|| row["name"].as_str())
                        .map(str::to_owned)
                })
                .collect();
            let initial = !self.known.contains_key(batch.target);
            // On a fresh join, there is no previous membership to diff against.
            // Retention may have deleted cached runs while the client was away.
            if initial
                && matches!(
                    self.group.topic(),
                    Topic::BuildRuns(_) | Topic::BackupRuns(_) | Topic::BackupRestoreRuns(_)
                )
            {
                events.push(ClientEvent::new(
                    "RunHistoryWindow",
                    vec![json!({"group": self.group.name, "ids": ids})],
                ));
            }
            if initial
                && self.group.subscription_id.is_some()
                && matches!(batch.style, RowStyle::Platforms | RowStyle::Update)
            {
                // An empty snapshot is authoritative too. Send rows separately to retain the frame size bound.
                events.push(ClientEvent::new("CollectionSnapshotStarted", vec![]));
            }
            let previous = self.known.entry(batch.target).or_default();
            for removed in previous.difference(&ids) {
                match batch.style {
                    RowStyle::Platforms => {
                        events.push(ClientEvent::new("PlatformsDeleted", vec![json!(removed)]))
                    }
                    RowStyle::Activity | RowStyle::Notification { .. } => {}
                    RowStyle::DockerResource => {
                        if let Some(row) = self
                            .tombstones
                            .get_mut(batch.target)
                            .and_then(|rows| rows.remove(removed))
                        {
                            let action = if batch.target == "ImageEventReceived" {
                                "delete"
                            } else {
                                "destroy"
                            };
                            events.push(ClientEvent::new(batch.target, vec![row, json!(action)]));
                        }
                    }
                    RowStyle::Daemon => events.push(ClientEvent::new(
                        batch.target,
                        vec![Value::Null, json!("destroy"), json!(removed)],
                    )),
                    // The run list is a bounded window. Only the detail group
                    // confirms that an open run itself has disappeared.
                    RowStyle::Update if matches!(self.group.topic(), Topic::BuildRun(_)) => {
                        events.push(ClientEvent::new(
                            batch.target,
                            vec![
                                json!({"id": removed}),
                                json!("delete"),
                                json!(&self.group.name),
                            ],
                        ));
                    }
                    RowStyle::Update | RowStyle::WorkloadHint(_) | RowStyle::UpdatePatch => events
                        .push(ClientEvent::new(
                            batch.target,
                            vec![json!({"id":removed}), json!("delete")],
                        )),
                    RowStyle::DockerResourcePatch(_)
                    | RowStyle::DaemonPatch(_)
                    | RowStyle::PlatformPatch(_)
                    | RowStyle::OwnerPatch(_) => unreachable!(),
                }
            }
            for row in batch.rows {
                let id = row["id"]
                    .as_str()
                    .or_else(|| row["name"].as_str())
                    .unwrap_or_default();
                let args = match batch.style {
                    RowStyle::Update
                        if self.group.subscription_id.is_some()
                            && !initial
                            && !previous.contains(id) =>
                    {
                        vec![row, json!("create")]
                    }
                    RowStyle::Platforms => vec![row],
                    RowStyle::Activity => {
                        if previous.contains(id) {
                            continue;
                        }
                        vec![row]
                    }
                    RowStyle::Notification { announce } => {
                        if !announce || initial || previous.contains(id) {
                            continue;
                        }
                        vec![row]
                    }
                    RowStyle::Daemon => vec![row.clone(), json!("create"), json!(id)],
                    RowStyle::DockerResource => {
                        self.tombstones
                            .entry(batch.target)
                            .or_default()
                            .insert(id.into(), docker_tombstone(&row));
                        vec![row, json!("update")]
                    }
                    RowStyle::DockerResourcePatch(_)
                    | RowStyle::DaemonPatch(_)
                    | RowStyle::PlatformPatch(_)
                    | RowStyle::OwnerPatch(_) => unreachable!(),
                    RowStyle::WorkloadHint(hint) => vec![row, json!("update"), json!(hint)],
                    // "update" upserts in the existing hooks and avoids duplicate
                    // creates when the initial REST read and group join overlap.
                    RowStyle::Update | RowStyle::UpdatePatch => vec![row, json!("update")],
                };
                events.push(ClientEvent::new(batch.target, args));
            }
            *previous = ids;
        }
        if let Some(subscription) = self.group.subscription_id {
            for event in &mut events {
                event.subscription_id = Some(subscription);
            }
        }
        Ok(events)
    }
}

fn docker_tombstone(row: &Value) -> Value {
    Value::Object(
        [
            "id",
            "containerId",
            "dockerImageId",
            "stackId",
            "deploymentId",
            "dockerNodeId",
        ]
        .into_iter()
        .filter_map(|key| row.get(key).map(|value| (key.to_owned(), value.clone())))
        .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binding_changes_refresh_workload_details_in_scope() {
        let id = Uuid::now_v7();
        let mut event = PublishedRuntimeEvent {
            platform_id: None,
            resource_type: "Binding",
            resource_id: id,
            event_kind: "resourceBindingChanged",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        for kind in ["deployment", "stack", "swarm-service"] {
            let group = Group::parse(&format!("{kind}:{id}")).unwrap();
            for change in ["resourceBindingChanged", "secretDefinitionChanged"] {
                event.event_kind = change;
                event.resource_id = id;
                assert!(group.affected_by(&event));
                event.resource_id = Uuid::now_v7();
                assert!(!group.affected_by(&event));
                event.resource_id = Uuid::nil();
                assert!(group.affected_by(&event));
            }
        }
    }

    #[test]
    fn container_search_follows_owner_changes_on_the_affected_platform() {
        let platform = Uuid::now_v7();
        let group = Group::parse(&format!("containers:{platform}")).unwrap();
        let mut event = PublishedRuntimeEvent {
            platform_id: Some(platform),
            resource_type: "Deployment",
            resource_id: Uuid::now_v7(),
            event_kind: "updated",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        for kind in ["Deployment", "Stack", "SwarmService"] {
            event.resource_type = kind;
            event.platform_id = Some(platform);
            assert!(group.affected_by(&event));
            event.platform_id = Some(Uuid::now_v7());
            assert!(!group.affected_by(&event));
            event.platform_id = None;
            assert!(group.affected_by(&event));
        }
    }
    #[test]
    fn network_usage_follows_saved_references_on_the_affected_platform() {
        let platform = Uuid::now_v7();
        let group = Group::parse(&format!("docker-daemon:{platform}")).unwrap();
        let mut event = PublishedRuntimeEvent {
            platform_id: Some(platform),
            resource_type: "Deployment",
            resource_id: Uuid::now_v7(),
            event_kind: "updated",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        for kind in ["Deployment", "Stack", "SwarmService"] {
            event.resource_type = kind;
            event.platform_id = Some(platform);
            assert!(group.affected_by(&event));
            event.platform_id = Some(Uuid::now_v7());
            assert!(!group.affected_by(&event));
            event.platform_id = None;
            assert!(group.affected_by(&event));
        }
    }

    #[test]
    fn binding_usage_changes_only_invalidate_visible_consumers() {
        let group = Group::parse("bindings").unwrap();
        let id = Uuid::now_v7();
        let mut event = PublishedRuntimeEvent {
            platform_id: None,
            resource_type: "Binding",
            resource_id: id,
            event_kind: "resourceBindingChanged",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        assert!(group.affected_by(&event));
        for (resource, kind) in [
            ("Deployment", "updated"),
            ("Stack", "applied"),
            ("SwarmService", "deleted"),
            ("BackupRepository", "resourceChanged"),
            ("Build", "ownerChanged"),
        ] {
            event.resource_type = resource;
            event.event_kind = kind;
            assert!(group.affected_by(&event));
        }
        event.event_kind = "buildLogs";
        assert!(!group.affected_by(&event));

        let mut sub = GroupSubscription::new(group);
        let secret = Uuid::now_v7();
        let snapshot = |owner, visible| GroupSnapshot {
            scope: Some(SnapshotScope::BindingUsage {
                owner,
                resources: if visible {
                    BTreeMap::from([(
                        id,
                        vec![citadel_bindings::BindingUse {
                            binding_id: None,
                            secret_id: Some(secret),
                            resource_type: "Stack".into(),
                            resource_id: id,
                            name: "example".into(),
                        }],
                    )])
                } else {
                    BTreeMap::new()
                },
            }),
            ..Default::default()
        };
        assert_eq!(sub.apply(snapshot(None, false), 10).unwrap().len(), 1);
        assert!(sub.apply(snapshot(Some(id), false), 10).unwrap().is_empty());
        let changes = sub.apply(snapshot(Some(id), true), 10).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].target, "GlobalBindingsChanged");
        assert_eq!(changes[0].arguments, vec![Value::Null]);
        assert!(
            sub.apply(snapshot(Some(Uuid::now_v7()), false), 10)
                .unwrap()
                .is_empty()
        );
        assert!(sub.apply(snapshot(Some(id), true), 10).unwrap().is_empty());
        assert_eq!(sub.apply(snapshot(Some(id), false), 10).unwrap().len(), 1);
        assert!(sub.apply(snapshot(None, false), 10).unwrap().is_empty());
    }

    #[test]
    fn global_bindings_ignore_private_workload_changes() {
        let group = Group::parse("bindings").unwrap();
        let mut event = PublishedRuntimeEvent {
            platform_id: None,
            resource_type: "Binding",
            resource_id: Uuid::nil(),
            event_kind: "resourceBindingChanged",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        assert!(group.affected_by(&event));
        event.event_kind = "secretDefinitionChanged";
        assert!(group.affected_by(&event));
        event.resource_id = Uuid::now_v7();
        assert!(!group.affected_by(&event));
    }

    #[test]
    fn credential_snapshots_follow_association_events_without_reloading_on_every_sync() {
        let group = Group::parse("credentials").unwrap();
        let mut event = PublishedRuntimeEvent {
            platform_id: None,
            resource_type: "Credential",
            resource_id: Uuid::nil(),
            event_kind: "credentialChanged",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        assert!(group.affected_by(&event));
        for kind in ["GitRepository", "Registry"] {
            event.resource_type = kind;
            event.event_kind = "ownerChanged";
            assert!(!group.affected_by(&event));
        }
    }

    #[test]
    fn credential_usage_updates_only_visible_changes_even_at_the_same_count() {
        let group = Group::parse("credentials").unwrap();
        let mut sub = GroupSubscription::new(group);
        let id = Uuid::now_v7();
        let other = Uuid::now_v7();
        let snapshot = |style, revision| GroupSnapshot {
            scope: Some(SnapshotScope::CredentialUsage(BTreeMap::from([
                (id.to_string(), Some(vec![revision])),
                (other.to_string(), None),
            ]))),
            rows: vec![GroupRows {
                target: "CredentialInfoUpdated",
                style,
                rows: vec![
                    json!({"id": id, "visibleUses": 1}),
                    json!({"id": other, "visibleUses": 0}),
                ],
            }],
            ..Default::default()
        };
        assert_eq!(
            sub.apply(snapshot(RowStyle::Update, 1), 10).unwrap().len(),
            2
        );
        assert!(
            sub.apply(snapshot(RowStyle::UpdatePatch, 1), 10)
                .unwrap()
                .is_empty()
        );
        let changes = sub.apply(snapshot(RowStyle::UpdatePatch, 2), 10).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].arguments[0]["id"], json!(id));
        assert!(
            sub.apply(snapshot(RowStyle::UpdatePatch, 2), 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn image_snapshots_follow_saved_references_and_registry_changes() {
        let platform = Uuid::now_v7();
        let group = Group::parse(&format!("images:{platform}")).unwrap();
        let mut event = PublishedRuntimeEvent {
            platform_id: Some(platform),
            resource_type: "Deployment",
            resource_id: Uuid::now_v7(),
            event_kind: "updated",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        for kind in ["Deployment", "Stack", "SwarmService", "Registry"] {
            event.resource_type = kind;
            event.platform_id = Some(platform);
            assert!(group.affected_by(&event));
            event.platform_id = Some(Uuid::now_v7());
            assert!(!group.affected_by(&event));
            event.platform_id = None;
            assert!(group.affected_by(&event));
        }
        event.platform_id = Some(platform);
        event.resource_type = "Platform";
        event.event_kind = "runtimeChanged";
        for kind in ["image", "container"] {
            event.payload = json!({"dockerResourceType":kind,"action":"create"});
            assert!(group.affected_by(&event));
            event.payload["action"] = json!("delete");
            assert!(group.affected_by(&event));
        }
        event.payload = json!({"dockerResourceType":"containerStats"});
        assert!(!group.affected_by(&event));
        event.payload = json!({"dockerResourceType":"container","action":"start"});
        assert!(!group.affected_by(&event));
    }
    #[test]
    fn backup_changes_refresh_only_affected_platforms_and_resources() {
        let hub = crate::realtime::RealtimeHub::new(
            8,
            std::sync::Arc::new(crate::metrics::Metrics::default()),
        );
        let mut receiver = hub.subscribe();
        let platform = Uuid::now_v7();
        let deployment = Uuid::now_v7();
        let container = Uuid::now_v7();
        hub.publish_backup_coverage(Some(&citadel_backups::coverage::CoverageInvalidation {
            platform_id: platform,
            deployment_ids: vec![deployment],
            container_ids: vec![container],
            ..Default::default()
        }));
        let event = receiver.try_recv().unwrap();
        for topic in [
            format!("containers:{platform}"),
            format!("docker-daemon:{platform}"),
            format!("deployment:{deployment}"),
            format!("container-info:{container}"),
            "deployments".into(),
        ] {
            assert!(Group::parse(&topic).unwrap().affected_by(&event));
        }
        for topic in [
            format!("containers:{}", Uuid::now_v7()),
            format!("docker-daemon:{}", Uuid::now_v7()),
            format!("deployment:{}", Uuid::now_v7()),
            format!("container-info:{}", Uuid::now_v7()),
            "stacks".into(),
            "platforms".into(),
        ] {
            assert!(!Group::parse(&topic).unwrap().affected_by(&event));
        }
        hub.publish_resource_change("BackupPolicy", Uuid::nil(), "updated");
        assert!(
            !Group::parse("deployments")
                .unwrap()
                .affected_by(&receiver.try_recv().unwrap())
        );
        hub.publish_backup_coverage(None);
        assert!(
            Group::parse("deployments")
                .unwrap()
                .affected_by(&receiver.try_recv().unwrap())
        );
    }
    #[test]
    fn workload_changes_only_refresh_matching_details_and_the_list() {
        let hub = crate::realtime::RealtimeHub::new(
            8,
            std::sync::Arc::new(crate::metrics::Metrics::default()),
        );
        let mut receiver = hub.subscribe();
        let selected = Uuid::now_v7();
        let other = Uuid::now_v7();
        for (resource, detail, list) in [
            ("Deployment", "deployment", "deployments"),
            ("Stack", "stack", "stacks"),
            ("SwarmService", "swarm-service", "managed-swarm-services"),
        ] {
            hub.publish_resource_changes(resource, &[selected]);
            let event = receiver.try_recv().unwrap();
            assert!(Group::parse(list).unwrap().affected_by(&event));
            assert!(
                Group::parse(&format!("{detail}:{selected}"))
                    .unwrap()
                    .affected_by(&event)
            );
            assert!(
                !Group::parse(&format!("{detail}:{other}"))
                    .unwrap()
                    .affected_by(&event)
            );
            assert!(
                !Group::parse(&format!("activity:{resource}:{other}"))
                    .unwrap()
                    .affected_by(&event)
            );
            hub.publish_resource_change(resource, selected, "updated");
            let event = receiver.try_recv().unwrap();
            assert!(
                !Group::parse(&format!("{detail}:{other}"))
                    .unwrap()
                    .affected_by(&event)
            );
            hub.publish_resource_change(resource, Uuid::nil(), "resourceChanged");
            assert!(
                Group::parse(&format!("{detail}:{other}"))
                    .unwrap()
                    .affected_by(&receiver.try_recv().unwrap())
            );
        }
    }

    #[test]
    fn run_history_joins_reconcile_cached_membership_before_the_first_row() {
        for prefix in ["build-runs", "backup-runs", "backup-restore-runs"] {
            let group = format!("{prefix}:{}", Uuid::now_v7());
            let snapshot = |rows| GroupSnapshot {
                scope: None,
                rows: vec![GroupRows {
                    target: "RunInfoUpdated",
                    rows,
                    style: RowStyle::Update,
                }],
                events: vec![],
            };
            for ids in [vec![], vec!["run"]] {
                let mut subscription = GroupSubscription::new(Group::parse(&group).unwrap());
                let rows = ids.iter().map(|id| json!({"id": id})).collect();
                let events = subscription.apply(snapshot(rows), 10).unwrap();
                assert_eq!(events[0].target, "RunHistoryWindow");
                assert_eq!(events[0].arguments[0], json!({"group": group, "ids": ids}));
                assert_eq!(events.len(), ids.len() + 1);
                let next = subscription.apply(snapshot(vec![]), 10).unwrap();
                assert_eq!(next.len(), ids.len());
            }
        }
    }

    #[test]
    fn owner_patches_preserve_siblings_and_enforce_the_subscription_bound() {
        let mut subscription = GroupSubscription::new(Group::parse("deployments").unwrap());
        let snapshot = |rows, style| GroupSnapshot {
            scope: None,
            rows: vec![GroupRows {
                target: "DeploymentInfoUpdated",
                rows,
                style,
            }],
            events: vec![],
        };
        subscription
            .apply(
                snapshot(vec![json!({"id":"a"}), json!({"id":"b"})], RowStyle::Update),
                2,
            )
            .unwrap();
        let patch = subscription
            .apply(
                snapshot(
                    vec![json!({"id":"a","probeHealth":{"status":"Unhealthy"}})],
                    RowStyle::UpdatePatch,
                ),
                2,
            )
            .unwrap();
        assert_eq!(patch.len(), 1);
        assert_eq!(patch[0].arguments[1], "update");
        assert!(
            subscription
                .apply(snapshot(vec![json!({"id":"c"})], RowStyle::UpdatePatch), 2)
                .is_err()
        );
        let deleted = subscription
            .apply(snapshot(vec![], RowStyle::Update), 2)
            .unwrap();
        assert_eq!(
            deleted.len(),
            2,
            "a patch must retain its sibling in the full-snapshot deletion set"
        );
    }

    #[test]
    fn platform_patch_preserves_other_platforms_and_removes_only_its_revoked_row() {
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        let mut subscription = GroupSubscription::new(Group::parse("platforms").unwrap());
        let snapshot = |rows, style| GroupSnapshot {
            scope: None,
            rows: vec![GroupRows {
                target: "PlatformUpdated",
                rows,
                style,
            }],
            events: vec![],
        };
        subscription
            .apply(
                snapshot(vec![json!({"id":a}), json!({"id":b})], RowStyle::Platforms),
                10,
            )
            .unwrap();
        let changed = subscription
            .apply(
                snapshot(
                    vec![json!({"id":a,"containersStopped":5})],
                    RowStyle::PlatformPatch(a),
                ),
                10,
            )
            .unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].target, "PlatformUpdated");
        let revoked = subscription
            .apply(snapshot(vec![], RowStyle::PlatformPatch(a)), 10)
            .unwrap();
        assert_eq!(revoked.len(), 1);
        assert_eq!(revoked[0].arguments, vec![json!(a)]);
        let remaining = subscription
            .apply(snapshot(vec![], RowStyle::Platforms), 10)
            .unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].arguments, vec![json!(b)]);
    }
    #[test]
    fn daemon_resource_patches_keep_siblings_and_replayed_deletes_are_idempotent() {
        let mut subscription = GroupSubscription::new(
            Group::parse(&format!("docker-daemon:{}", Uuid::now_v7())).unwrap(),
        );
        let snapshot = |rows, style| GroupSnapshot {
            scope: None,
            rows: vec![GroupRows {
                target: "VolumeEventReceived",
                rows,
                style,
            }],
            events: vec![],
        };
        subscription
            .apply(
                snapshot(vec![json!({"id":"a"}), json!({"id":"b"})], RowStyle::Daemon),
                10,
            )
            .unwrap();
        let events = subscription
            .apply(snapshot(vec![], RowStyle::DaemonPatch("a".into())), 10)
            .unwrap();
        assert_eq!(
            events[0].arguments,
            vec![Value::Null, json!("destroy"), json!("a")]
        );
        assert!(subscription.known["VolumeEventReceived"].contains("b"));
        assert!(
            subscription
                .apply(snapshot(vec![], RowStyle::DaemonPatch("a".into())), 10)
                .unwrap()
                .is_empty()
        );
        let events = subscription
            .apply(
                snapshot(
                    vec![json!({"id":"a","inUse":true})],
                    RowStyle::DaemonPatch("a".into()),
                ),
                10,
            )
            .unwrap();
        assert_eq!(events[0].arguments[1], "create");
        assert_eq!(events[0].arguments[2], "a");
        assert_eq!(subscription.known["VolumeEventReceived"].len(), 2);
    }

    #[test]
    fn container_patches_preserve_other_rows_and_track_created_deleted_and_recovered_containers() {
        let mut subscription = GroupSubscription::new(
            Group::parse(&format!("docker-daemon:{}", Uuid::now_v7())).unwrap(),
        );
        let snapshot = |rows, style| GroupSnapshot {
            scope: None,
            rows: vec![GroupRows {
                target: "ContainerEventReceived",
                rows,
                style,
            }],
            events: vec![],
        };
        let a = json!({"id":"a","containerId":"docker-a","state":"Running"});
        let b = json!({"id":"b","containerId":"docker-b","state":"Running"});
        subscription
            .apply(
                snapshot(vec![a.clone(), b.clone()], RowStyle::DockerResource),
                100,
            )
            .unwrap();
        let stopped = json!({"id":"a","containerId":"docker-a","state":"Exited"});
        let events = subscription
            .apply(
                snapshot(
                    vec![stopped.clone()],
                    RowStyle::DockerResourcePatch("docker-a".into()),
                ),
                100,
            )
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].arguments, vec![stopped, json!("update")]);
        assert!(subscription.known["ContainerEventReceived"].contains("b"));
        let c = json!({"id":"c","containerId":"docker-c","environment":["secret"]});
        let created = subscription
            .apply(
                snapshot(vec![c], RowStyle::DockerResourcePatch("docker-c".into())),
                100,
            )
            .unwrap();
        assert_eq!(created[0].arguments[1], "create");
        let deleted = subscription
            .apply(
                snapshot(vec![], RowStyle::DockerResourcePatch("docker-c".into())),
                100,
            )
            .unwrap();
        assert_eq!(deleted.len(), 1);
        assert_eq!(
            deleted[0].arguments,
            vec![json!({"id":"c","containerId":"docker-c"}), json!("destroy")]
        );
        assert!(
            subscription
                .apply(
                    snapshot(vec![], RowStyle::DockerResourcePatch("docker-c".into())),
                    100
                )
                .unwrap()
                .is_empty()
        );
        let recovered = subscription
            .apply(snapshot(vec![b], RowStyle::DockerResource), 100)
            .unwrap();
        assert_eq!(
            recovered[0].arguments,
            vec![json!({"id":"a","containerId":"docker-a"}), json!("destroy")]
        );
    }
    #[test]
    fn deployment_groups_refresh_on_container_inventory_but_not_stats() {
        let mut event = PublishedRuntimeEvent {
            platform_id: Some(Uuid::now_v7()),
            resource_type: "DockerRuntime",
            resource_id: Uuid::now_v7(),
            event_kind: "runtimeChanged",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({"dockerResourceType":"container"}),
        };
        for name in [
            "deployments".to_owned(),
            format!("deployment:{}", Uuid::now_v7()),
        ] {
            let group = Group::parse(&name).unwrap();
            assert!(group.affected_by(&event));
            event.payload = json!({"dockerResourceType":"containerStats"});
            assert!(!group.affected_by(&event));
            event.payload = json!({"dockerResourceType":"container"});
        }
    }
    #[test]
    fn alert_notifications_do_not_replay_history_or_repeat_existing_events() {
        let mut subscription = GroupSubscription::new(Group::parse("alert-events").unwrap());
        let snapshot = |ids: &[&str]| GroupSnapshot {
            scope: None,
            rows: vec![GroupRows {
                target: "AlertEventReceived",
                rows: ids.iter().map(|id| json!({"id":id})).collect(),
                style: RowStyle::Notification { announce: true },
            }],
            events: vec![],
        };
        assert!(
            subscription
                .apply(snapshot(&["old"]), 100)
                .unwrap()
                .is_empty()
        );
        let events = subscription.apply(snapshot(&["old", "new"]), 100).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].arguments, vec![json!({"id":"new"})]);
        assert!(
            subscription
                .apply(snapshot(&["old", "new"]), 100)
                .unwrap()
                .is_empty()
        );
        let mut backfill = snapshot(&["old", "older"]);
        backfill.rows[0].style = RowStyle::Notification { announce: false };
        assert!(subscription.apply(backfill, 100).unwrap().is_empty());
        assert!(
            subscription
                .apply(snapshot(&["old", "older"]), 100)
                .unwrap()
                .is_empty()
        );
        assert!(subscription.apply(snapshot(&[]), 100).unwrap().is_empty());
    }

    #[test]
    fn operation_history_skips_log_batches_and_docker_telemetry() {
        let group = Group::parse("operation-history").unwrap();
        let mut event = PublishedRuntimeEvent {
            platform_id: Some(Uuid::now_v7()),
            resource_type: "Stack",
            resource_id: Uuid::now_v7(),
            event_kind: "applied",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        assert!(group.affected_by(&event));
        event.resource_type = "OperationLog";
        assert!(!group.affected_by(&event));
        event.resource_type = "Platform";
        event.payload = json!({"dockerResourceType":"containerStats"});
        assert!(!group.affected_by(&event));
        event.payload = json!({"dockerResourceType":"platform"});
        assert!(group.affected_by(&event));
    }
    #[test]
    fn alert_feed_rechecks_owner_deletions_only() {
        let group = Group::parse("alert-events").unwrap();
        let mut event = PublishedRuntimeEvent {
            platform_id: Some(Uuid::now_v7()),
            resource_type: "Deployment",
            resource_id: Uuid::now_v7(),
            event_kind: "deleted",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        assert!(group.affected_by(&event));
        event.platform_id = None;
        event.resource_type = "Build";
        assert_eq!(event.changed_build_project(), Some(event.resource_id));
        assert!(group.affected_by(&event));
        event.resource_type = "Script";
        assert_eq!(event.changed_owner("Script"), Some(event.resource_id));
        assert!(group.affected_by(&event));
        event.resource_type = "Credential";
        assert!(!group.affected_by(&event));
        event.resource_type = "Platform";
        assert!(group.affected_by(&event));
        event.event_kind = "runtimeChanged";
        assert!(!group.affected_by(&event));
    }
    #[test]
    fn alert_rule_activity_follows_committed_alert_invalidations_only() {
        let id = Uuid::now_v7();
        let group = Group::parse(&format!("activity:AlertRule:{id}")).unwrap();
        let mut event = PublishedRuntimeEvent {
            platform_id: None,
            resource_type: "Alert",
            resource_id: Uuid::nil(),
            event_kind: "resourceChanged",
            resource_revision: 1,
            reads: Default::default(),
            containers: Default::default(),
            payload: json!({}),
        };
        assert!(group.affected_by(&event));
        assert!(
            !Group::parse(&format!("activity:User:{id}"))
                .unwrap()
                .affected_by(&event)
        );
        event.resource_id = Uuid::now_v7();
        assert!(!group.affected_by(&event));
        event.resource_id = id;
        event.resource_type = "AlertRule";
        assert!(group.affected_by(&event));
        event.payload = json!({"dockerResourceType":"containerStats"});
        assert!(!group.affected_by(&event));
    }
    #[test]
    fn instance_changes_refresh_only_their_authorized_activity_topics() {
        let hub = crate::realtime::RealtimeHub::new(
            8,
            std::sync::Arc::new(crate::metrics::Metrics::default()),
        );
        let mut receiver = hub.subscribe();
        let id = Uuid::now_v7();
        let updates = Group::parse(&format!("activity:Updates:{id}")).unwrap();
        let instance = Group::parse(&format!("activity:Instance:{id}")).unwrap();
        let user = Group::parse(&format!("activity:User:{id}")).unwrap();
        let stack = Group::parse(&format!("activity:Stack:{id}")).unwrap();
        for resource in ["ApplicationInfo", "InstallationSettings"] {
            hub.publish_resource_change(resource, Uuid::nil(), "resourceChanged");
            let event = receiver.try_recv().unwrap();
            assert!(updates.affected_by(&event));
            assert_eq!(user.affected_by(&event), resource == "InstallationSettings");
            assert_eq!(
                instance.affected_by(&event),
                resource == "InstallationSettings"
            );
            assert!(!stack.affected_by(&event));
        }
        hub.publish_resource_change("Stack", Uuid::nil(), "resourceChanged");
        assert!(!updates.affected_by(&receiver.try_recv().unwrap()));
    }

    #[test]
    fn rejects_private_untyped_malformed_and_unimplemented_stream_groups() {
        for name in [
            "",
            " platforms",
            "platforms\n",
            "alert-events:private",
            "activity:bad",
            "containers:bad",
            "container-log:abc",
            "container-exec:abc:session",
        ] {
            assert!(Group::parse(name).is_none(), "{name:?}");
        }
        assert!(Group::parse("platforms").is_some());
        assert!(Group::parse(&format!("containers:{}", Uuid::now_v7())).is_some());
    }
    #[test]
    fn snapshots_upsert_and_remove_without_retaining_resource_payloads() {
        let mut subscription = GroupSubscription::new(Group::parse("deployments").unwrap());
        let snapshot = |rows| GroupSnapshot {
            scope: None,
            rows: vec![GroupRows {
                target: "DeploymentInfoUpdated",
                rows,
                style: RowStyle::Update,
            }],
            events: vec![],
        };
        let first = subscription
            .apply(snapshot(vec![json!({"id":"one","name":"web"})]), 10)
            .unwrap();
        assert_eq!(first[0].arguments[1], "update");
        let removed = subscription.apply(snapshot(vec![]), 10).unwrap();
        assert_eq!(
            removed[0].arguments,
            json!([{"id":"one"},"delete"]).as_array().unwrap().clone()
        );
        assert!(subscription.apply(snapshot(vec![]), 10).unwrap().is_empty());
    }
    #[test]
    fn oversized_snapshots_fail_closed() {
        let mut subscription = GroupSubscription::new(Group::parse("platforms").unwrap());
        assert!(
            subscription
                .apply(
                    GroupSnapshot {
                        scope: None,
                        rows: vec![GroupRows {
                            target: "PlatformUpdated",
                            rows: vec![json!({"id":"a"}), json!({"id":"b"})],
                            style: RowStyle::Platforms
                        }],
                        events: vec![]
                    },
                    1
                )
                .is_err()
        );
    }

    #[test]
    fn dotnet_deployment_and_service_discriminators_survive_named_event_serialization() {
        let registry = Uuid::now_v7();
        let deployment: citadel_deployments::DeploymentSpec = serde_json::from_value(json!({
            "image":{"$type":"External","registryId":registry,"imageTag":"nginx:latest","resolvedDigest":"sha256:applied"},
            "updateBehavior":"Notify"
        })).unwrap();
        let image = citadel_swarm_services::SwarmServiceImageInfo::External {
            registry_id: registry,
            image_tag: "redis".into(),
            resolved_digest: Some("sha256:applied".into()),
        };
        for (target, spec) in [
            (
                "DeploymentInfoUpdated",
                serde_json::to_value(deployment).unwrap(),
            ),
            ("SwarmServiceInfoUpdated", json!({"image":image})),
        ] {
            let encoded = serde_json::to_value(ClientEvent::new(
                target,
                vec![json!({"spec":spec}), json!("update")],
            ))
            .unwrap();
            assert_eq!(
                encoded["arguments"][0]["spec"]["image"]["$type"],
                "External"
            );
            assert_eq!(
                encoded["arguments"][0]["spec"]["image"]["resolvedDigest"],
                "sha256:applied"
            );
            assert_eq!(encoded["arguments"][1], "update");
        }
    }

    #[test]
    fn deleted_container_keeps_routing_identity_without_retaining_configuration() {
        let mut subscription = GroupSubscription::new(
            Group::parse(&format!("docker-daemon:{}", Uuid::now_v7())).unwrap(),
        );
        let snapshot = |rows| GroupSnapshot {
            scope: None,
            rows: vec![GroupRows {
                target: "ContainerEventReceived",
                style: RowStyle::DockerResource,
                rows,
            }],
            events: vec![],
        };
        subscription.apply(snapshot(vec![json!({"id":"projection","containerId":"docker-id","stackId":"stack","environment":["SECRET=value"]})]),10).unwrap();
        let deleted = subscription.apply(snapshot(vec![]), 10).unwrap();
        assert_eq!(
            deleted[0].arguments,
            vec![
                json!({"id":"projection","containerId":"docker-id","stackId":"stack"}),
                json!("destroy")
            ]
        );
        assert!(subscription.tombstones.values().all(BTreeMap::is_empty));
    }
}
