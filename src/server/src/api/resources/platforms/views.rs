use super::{
    inventory_views::NetworkIpamView,
    inventory_views::{NetworkAttachmentView, NetworkPeerView, VolumeContainerView},
};
use crate::api::resources::capabilities::ResourceCapabilitiesView;
use crate::api::resources::platforms::requests::PruneResource;
use crate::api::resources::platforms::runtime_mapping;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlatformCapabilitiesView {
    pub can_read: bool,
    pub can_write: bool,
    pub can_execute: bool,
    pub can_view_logs: bool,
    pub can_inspect: bool,
    pub can_open_terminal: bool,
    pub can_pull: bool,
    pub can_manage_node_agents: bool,
    pub can_manage_host_stack_files: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageCapabilitiesView {
    pub can_read: bool,
    pub can_write: bool,
    pub can_execute: bool,
    pub can_inspect: bool,
    pub can_pull: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NetworkCapabilitiesView {
    pub can_read: bool,
    pub can_write: bool,
    pub can_execute: bool,
    pub can_inspect: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCapabilitiesView {
    pub can_read: bool,
    pub can_write: bool,
    pub can_execute: bool,
    pub can_inspect: bool,
    pub can_browse: bool,
    pub can_download: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlatformStatView {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<crate::api::resources::schema_models::platforms::ContainerIoSnapshotSchema>>)]
    pub container_io: Option<Vec<citadel_platforms::ContainerIoSnapshot>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rx_bytes_delta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tx_bytes_delta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_read_bytes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_write_bytes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_read_bytes_delta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_write_bytes_delta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rx_bytes_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tx_bytes_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_read_bytes_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_write_bytes_per_second: Option<f64>,

    pub created: i64,
    #[schema(required = true)]
    pub tx_bytes: Option<f64>,
    #[schema(required = true)]
    pub rx_bytes: Option<f64>,
    #[schema(required = true)]
    pub cpu_usage: Option<f64>,
    #[schema(required = true)]
    pub memory_usage: Option<f64>,
    #[schema(required = true)]
    pub disk_used_bytes: Option<i64>,
    #[schema(required = true)]
    pub disk_total_bytes: Option<i64>,
    #[schema(required = true)]
    pub disk_usage: Option<f64>,
}

impl From<citadel_platforms::PlatformStatSnapshot> for PlatformStatView {
    fn from(value: citadel_platforms::PlatformStatSnapshot) -> Self {
        Self {
            container_io: value.container_io,
            rx_bytes_delta: value.rx_bytes_delta,
            tx_bytes_delta: value.tx_bytes_delta,
            block_read_bytes: value.block_read_bytes,
            block_write_bytes: value.block_write_bytes,
            block_read_bytes_delta: value.block_read_bytes_delta,
            block_write_bytes_delta: value.block_write_bytes_delta,
            rx_bytes_per_second: value.rx_bytes_per_second,
            tx_bytes_per_second: value.tx_bytes_per_second,
            block_read_bytes_per_second: value.block_read_bytes_per_second,
            block_write_bytes_per_second: value.block_write_bytes_per_second,
            created: value.created,
            tx_bytes: value.tx_bytes,
            rx_bytes: value.rx_bytes,
            cpu_usage: value.cpu_usage,
            memory_usage: value.memory_usage,
            disk_used_bytes: value.disk_used_bytes,
            disk_total_bytes: value.disk_total_bytes,
            disk_usage: value.disk_usage,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlatformView {
    #[schema(value_type = PlatformAvailability)]
    pub availability: citadel_platforms::availability::Availability,
    pub next_transition: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<i64>,
    pub id: Uuid,
    pub tags: Vec<crate::api::resources::tags::views::TagSummary>,
    pub name: String,
    #[schema(required = true)]
    pub description: Option<String>,
    pub address: String,
    pub network_count: i32,
    pub volume_count: i32,
    pub image_count: i64,
    pub cpu_count: i64,
    pub mem_total: i64,
    #[schema(required = true)]
    pub agent_version: Option<String>,
    #[schema(required = true)]
    pub server_version: Option<String>,
    #[serde(rename = "type")]
    #[schema(value_type = crate::api::resources::platforms::requests::PlatformType)]
    pub platform_type: String,
    #[schema(value_type = crate::api::resources::schema_models::primitives::PlatformStatusSchema)]
    pub status: citadel_primitives::PlatformStatus,
    pub connector_type: super::descriptor_views::PlatformConnectorType,
    pub deployment_count: i64,
    pub stack_count: i64,
    pub deployment_status_counts: WorkloadStatusCounts,
    pub stack_status_counts: WorkloadStatusCounts,
    pub swarm_service_status_counts: WorkloadStatusCounts,
    #[schema(required = true)]
    pub stats: Option<Vec<PlatformStatView>>,
    #[schema(required = true)]
    pub platform_descriptor: Option<super::descriptor_views::PlatformDescriptor>,
    #[schema(required = true)]
    pub cluster_id: Option<String>,
    pub prune_historical_swarm_task_containers: bool,
    #[schema(required = true)]
    pub capabilities: Option<PlatformCapabilitiesView>,
}

impl TryFrom<citadel_platforms::PlatformDetails> for PlatformView {
    type Error = serde_json::Error;
    fn try_from(value: citadel_platforms::PlatformDetails) -> Result<Self, Self::Error> {
        Ok(Self {
            policy_revision: (value.policy_revision > 0).then_some(value.policy_revision),
            id: value.id,
            tags: value.tags.into_iter().map(Into::into).collect(),
            name: value.name,
            description: value.description,
            address: value.address,
            network_count: value.network_count,
            volume_count: value.volume_count,
            image_count: value.image_count,
            cpu_count: value.cpu_count,
            mem_total: value.mem_total,
            agent_version: value.agent_version,
            server_version: value.server_version,
            platform_type: value.platform_type.to_string(),
            status: value.status,
            connector_type: match value.connector_type {
                citadel_platforms::ConnectorKind::Local => {
                    super::descriptor_views::PlatformConnectorType::Local
                }
                citadel_platforms::ConnectorKind::Agent => {
                    super::descriptor_views::PlatformConnectorType::Agent
                }
                citadel_platforms::ConnectorKind::EdgeAgent => {
                    super::descriptor_views::PlatformConnectorType::EdgeAgent
                }
            },
            deployment_count: value.deployment_count,
            stack_count: value.stack_count,
            deployment_status_counts: value.deployment_status_counts.into(),
            stack_status_counts: value.stack_status_counts.into(),
            swarm_service_status_counts: value.swarm_service_status_counts.into(),
            stats: value
                .stats
                .map(|items| items.into_iter().map(Into::into).collect()),
            platform_descriptor: serde_json::from_value(value.platform_descriptor.metadata)?,
            cluster_id: value.cluster_id,
            availability: value.availability,
            next_transition: value.next_transition,
            prune_historical_swarm_task_containers: value.prune_historical_swarm_task_containers,
            capabilities: None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerStatView {
    pub container_id: Uuid,
    pub memory_active: f64,
    pub memory_cache: f64,
    /// Active filesystem cache within the working set; absent when not measured.
    pub memory_active_cache: Option<f64>,
    pub cpu_usage: f64,
    pub memory_limit: f64,
    pub rx_bytes: f64,
    pub tx_bytes: f64,
    /// Bytes transferred between recorded samples in this history bucket.
    /// Absent on raw runtime observations and when no baseline exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rx_bytes_delta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tx_bytes_delta: Option<f64>,
    pub created: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_read_bytes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_write_bytes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_read_bytes_delta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_write_bytes_delta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rx_bytes_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tx_bytes_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_read_bytes_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_write_bytes_per_second: Option<f64>,
}

impl From<citadel_platforms::ContainerStatSnapshot> for ContainerStatView {
    fn from(value: citadel_platforms::ContainerStatSnapshot) -> Self {
        Self {
            container_id: value.container_id,
            memory_active: value.memory_active,
            memory_cache: value.memory_cache,
            memory_active_cache: value.memory_active_cache,
            cpu_usage: value.cpu_usage,
            memory_limit: value.memory_limit,
            rx_bytes: value.rx_bytes,
            tx_bytes: value.tx_bytes,
            rx_bytes_delta: value.rx_bytes_delta,
            tx_bytes_delta: value.tx_bytes_delta,
            block_read_bytes: value.block_read_bytes,
            block_write_bytes: value.block_write_bytes,
            block_read_bytes_delta: value.block_read_bytes_delta,
            block_write_bytes_delta: value.block_write_bytes_delta,
            rx_bytes_per_second: value.rx_bytes_per_second,
            tx_bytes_per_second: value.tx_bytes_per_second,
            block_read_bytes_per_second: value.block_read_bytes_per_second,
            block_write_bytes_per_second: value.block_write_bytes_per_second,
            created: value.created,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<super::health_views::ContainerHealthView>,
    /// Names of owning workloads this actor may read. Never derived from Docker labels.
    #[serde(default)]
    #[schema(required = false)]
    pub owner_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_coverage:
        Option<crate::api::resources::backups::coverage::ResourceBackupSummaryView>,
    pub id: Uuid,
    pub platform_id: Uuid,
    pub container_id: String,
    pub name: String,
    pub docker_image_id: String,
    pub created: i64,
    #[schema(value_type = super::inventory_views::ContainerStateStatus)]
    pub state: String,
    #[schema(value_type = crate::api::resources::schema_models::primitives::ResourceControlStateSchema)]
    pub control_state: citadel_primitives::ResourceControlState,
    pub updated: i64,
    #[schema(required = true)]
    pub stack: Option<String>,
    pub is_system: bool,
    #[schema(value_type = Option<super::container_views::ContainerSystemRole>, required = true)]
    pub system_role: Option<String>,
    pub has_citadel_ownership_labels: bool,
    pub is_swarm_task: bool,
    #[schema(required = true)]
    pub docker_node_id: Option<String>,
    #[schema(required = true)]
    pub node_hostname: Option<String>,
    #[schema(required = true)]
    pub projection_observed_at: Option<i64>,
    #[schema(required = true)]
    pub projection_stale_since: Option<i64>,
    #[schema(required = true)]
    pub projection_stale_reason: Option<String>,
    #[schema(required = true)]
    pub last_stats: Option<ContainerStatView>,
    #[schema(value_type = BTreeMap<String, Vec<super::inventory_views::HostPortBinding>>)]
    pub ports: Value,
    #[schema(required = true)]
    pub deployment_id: Option<Uuid>,
    #[schema(required = true)]
    pub stack_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_view: Option<ImageView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployment_view: Option<ContainerDeploymentView>,
    #[schema(required = true)]
    pub capabilities: Option<PlatformCapabilitiesView>,
}

impl From<citadel_platforms::ContainerDetails> for ContainerView {
    fn from(value: citadel_platforms::ContainerDetails) -> Self {
        Self {
            health: Some(super::health_views::ContainerHealthView::from_observation(
                value.health.as_ref(),
                &value.state,
                value.projection_stale_since.is_none() && value.state != "Offline",
            )),
            owner_names: Vec::new(),
            backup_coverage: None,
            id: value.id,
            platform_id: value.platform_id,
            container_id: value.container_id,
            name: value.name,
            docker_image_id: value.docker_image_id,
            created: value.created,
            state: value.state,
            control_state: value.control_state,
            updated: value.updated,
            stack: value.stack,
            is_system: value.is_system,
            system_role: value.system_role,
            has_citadel_ownership_labels: value.has_citadel_ownership_labels,
            is_swarm_task: value.is_swarm_task,
            docker_node_id: value.docker_node_id,
            node_hostname: value.node_hostname,
            projection_observed_at: value.projection_observed_at,
            projection_stale_since: value.projection_stale_since,
            projection_stale_reason: value.projection_stale_reason,
            last_stats: value.last_stats.map(Into::into),
            ports: value.ports,
            deployment_id: value.deployment_id,
            stack_id: value.stack_id,
            image_view: value.image_view.map(Into::into),
            deployment_view: value.deployment_view.map(Into::into),
            capabilities: None,
        }
    }
}

/// The container contract embeds a summary, never Deployment configuration or
/// resource bindings. These are read-model fields, not a cross-feature entity.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerDeploymentView {
    pub id: Uuid,
    pub name: String,
    pub platform_id: Uuid,
    #[schema(value_type = crate::api::resources::schema_models::deployments::DeploymentStatusSchema)]
    pub status: citadel_deployments::DeploymentStatus,
    pub created_at: DateTime<Utc>,
    pub created_by_actor_id: Uuid,
    #[schema(value_type = crate::api::resources::schema_models::primitives::ResourceControlStateSchema)]
    pub control_state: citadel_primitives::ResourceControlState,
    #[schema(value_type = crate::api::resources::schema_models::primitives::PlatformStatusSchema)]
    pub platform_status: citadel_primitives::PlatformStatus,
    pub auto_update_state: ContainerDeploymentUpdateState,
}

impl From<citadel_platforms::ContainerDeploymentSummary> for ContainerDeploymentView {
    fn from(value: citadel_platforms::ContainerDeploymentSummary) -> Self {
        Self {
            id: value.id,
            name: value.name,
            platform_id: value.platform_id,
            status: value.status,
            created_at: value.created_at,
            created_by_actor_id: value.created_by_actor_id,
            control_state: value.control_state,
            platform_status: value.platform_status,
            auto_update_state: value.auto_update_state.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageRegistryView {
    pub id: Uuid,
    pub name: String,
    pub registry_host: String,
    #[serde(rename = "type")]
    pub registry_type: crate::api::resources::registries::spec::RegistryKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageView {
    #[schema(value_type=Option<crate::api::resources::schema_models::image_management::ImageUsageSummarySchema>)]
    pub used_by: Option<citadel_platforms::image_usage::ImageUsageSummary>,
    #[schema(value_type=Option<Vec<crate::api::resources::schema_models::image_management::ImageTagUpdateSchema>>)]
    pub updates: Option<Vec<citadel_platforms::image_updates::ImageTagUpdate>>,
    pub registry: Option<ImageRegistryView>,
    pub id: Uuid,
    pub tags: Vec<String>,
    pub name: String,
    pub docker_image_id: String,
    pub size: f64,
    pub is_in_use: bool,
    pub platform_id: Uuid,
    pub created_at: DateTime<Utc>,
    #[schema(value_type = crate::api::resources::schema_models::primitives::ResourceControlStateSchema)]
    pub control_state: citadel_primitives::ResourceControlState,
    #[schema(required = true)]
    pub updated_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub registry_id: Option<Uuid>,
    #[schema(required = true)]
    pub repo_digests: Option<Vec<String>>,
    #[schema(required = true)]
    pub content_identity: Option<String>,
    #[schema(required = true)]
    pub docker_node_id: Option<String>,
    #[schema(required = true)]
    pub node_hostname: Option<String>,
    pub is_stale: bool,
    #[schema(required = true)]
    pub stale_reason: Option<String>,
    #[schema(required = true)]
    pub capabilities: Option<ImageCapabilitiesView>,
}

impl From<citadel_platforms::ImageDetails> for ImageView {
    fn from(value: citadel_platforms::ImageDetails) -> Self {
        Self {
            used_by: None,
            updates: None,
            registry: None,
            id: value.id,
            tags: value.tags,
            name: value.name,
            docker_image_id: value.docker_image_id,
            size: value.size,
            is_in_use: value.is_in_use,
            platform_id: value.platform_id,
            created_at: value.created_at,
            control_state: value.control_state,
            updated_at: value.updated_at,
            registry_id: value.registry_id,
            repo_digests: value.repo_digests,
            content_identity: value.content_identity,
            docker_node_id: value.docker_node_id,
            node_hostname: value.node_hostname,
            is_stale: value.is_stale,
            stale_reason: value.stale_reason,
            capabilities: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NetworkView {
    /// True only after checking an empty local Compose network for ownership and saved use.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_remove_orphan: Option<bool>,
    #[schema(value_type=Option<crate::api::resources::schema_models::network_usage::NetworkUsageSchema>)]
    pub usage: Option<citadel_platforms::network_usage::NetworkUsage>,
    pub name: String,
    pub id: String,
    pub created: String,
    pub driver: String,
    pub scope: String,
    #[serde(rename = "enableIPv4")]
    pub enable_ipv4: bool,
    #[serde(rename = "enableIPv6")]
    pub enable_ipv6: bool,
    pub internal: bool,
    pub attachable: bool,
    pub ingress: bool,
    pub config_only: bool,
    pub in_use: bool,
    #[schema(required = true)]
    pub config_from: Option<String>,
    #[schema(required = true)]
    pub ipam: Option<NetworkIpamView>,
    pub options: BTreeMap<String, String>,
    pub labels: BTreeMap<String, String>,
    pub containers: BTreeMap<String, NetworkAttachmentView>,
    pub peers: Vec<NetworkPeerView>,
    pub is_system: bool,
    #[schema(required = true)]
    pub docker_node_id: Option<String>,
    #[schema(required = true)]
    pub node_hostname: Option<String>,
    pub is_stale: bool,
    #[schema(required = true)]
    pub stale_reason: Option<String>,
    #[schema(required = true)]
    pub capabilities: Option<NetworkCapabilitiesView>,
}

impl TryFrom<citadel_platforms::NetworkDetails> for NetworkView {
    type Error = serde_json::Error;
    fn try_from(value: citadel_platforms::NetworkDetails) -> Result<Self, Self::Error> {
        let is_system = runtime_mapping::system_network(&value.name, value.ingress);
        Ok(Self {
            usage: None,
            can_remove_orphan: None,
            name: value.name,
            id: value.id,
            created: value.created,
            driver: value.driver,
            scope: value.scope,
            enable_ipv4: value.enable_ipv4,
            enable_ipv6: value.enable_ipv6,
            internal: value.internal,
            attachable: value.attachable,
            ingress: value.ingress,
            config_only: value.config_only,
            in_use: value.in_use,
            config_from: value.config_from,
            ipam: value.ipam.map(runtime_mapping::ipam).transpose()?.flatten(),
            options: value.options,
            labels: value.labels,
            containers: value
                .containers
                .into_iter()
                .map(|(id, c)| runtime_mapping::network_container(c).map(|c| (id, c)))
                .collect::<Result<_, _>>()?,
            peers: value
                .peers
                .into_iter()
                .map(runtime_mapping::peer)
                .collect::<Result<_, _>>()?,
            is_system,
            docker_node_id: value.docker_node_id,
            node_hostname: value.node_hostname,
            is_stale: value.is_stale,
            stale_reason: value.stale_reason,
            capabilities: None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VolumeView {
    pub is_system: bool,
    #[schema(required = true)]
    pub content_access_allowed: Option<bool>,
    pub backup_coverage: Option<BackupCoverageView>,
    pub id: String,
    pub name: String,
    pub in_use: bool,
    pub scope: String,
    pub driver: String,
    pub mountpoint: String,
    pub created_at: String,
    #[schema(required = true)]
    pub cluster_volume: Option<Value>,
    #[schema(required = true)]
    pub usage_data: Option<VolumeUsageDataView>,
    pub containers: Vec<VolumeContainerView>,
    pub status: BTreeMap<String, String>,
    pub labels: BTreeMap<String, String>,
    pub options: BTreeMap<String, String>,
    #[schema(required = true)]
    pub docker_node_id: Option<String>,
    #[schema(required = true)]
    pub node_hostname: Option<String>,
    pub is_stale: bool,
    #[schema(required = true)]
    pub stale_reason: Option<String>,
    #[schema(required = true)]
    pub capabilities: Option<VolumeCapabilitiesView>,
}

impl TryFrom<citadel_platforms::VolumeDetails> for VolumeView {
    type Error = serde_json::Error;
    fn try_from(value: citadel_platforms::VolumeDetails) -> Result<Self, Self::Error> {
        Ok(Self {
            is_system: value
                .labels
                .get("com.citadel.system")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
                || value
                    .labels
                    .get("com.citadel.system-role")
                    .is_some_and(|v| !v.is_empty()),
            content_access_allowed: None,
            backup_coverage: None,
            id: value.id,
            name: value.name,
            in_use: value.in_use,
            scope: value.scope,
            driver: value.driver,
            mountpoint: value.mountpoint,
            created_at: value.created_at,
            cluster_volume: value.cluster_volume.map(runtime_mapping::cluster_volume),
            usage_data: value.usage_data.map(Into::into),
            containers: value
                .containers
                .into_iter()
                .map(serde_json::from_value)
                .collect::<Result<_, _>>()?,
            status: value.status,
            labels: value.labels,
            options: value.options,
            docker_node_id: value.docker_node_id,
            node_hostname: value.node_hostname,
            is_stale: value.is_stale,
            stale_reason: value.stale_reason,
            capabilities: None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VolumeUsageDataView {
    #[serde(alias = "Size")]
    pub size: i64,
    #[serde(alias = "RefCount")]
    pub ref_count: i64,
}

impl From<citadel_platforms::VolumeUsageDataSummary> for VolumeUsageDataView {
    fn from(value: citadel_platforms::VolumeUsageDataSummary) -> Self {
        Self {
            size: value.size,
            ref_count: value.ref_count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmNodeView {
    pub id: String,
    pub version_index: i64,
    pub hostname: String,
    pub role: String,
    pub is_leader: bool,
    pub reachability: String,
    pub status: String,
    #[schema(required = true)]
    pub status_message: Option<String>,
    pub availability: String,
    pub engine_version: String,
    pub operating_system: String,
    pub architecture: String,
    pub address: String,
    pub labels: BTreeMap<String, String>,
    pub running_task_count: i32,
    pub desired_task_count: i32,
    #[schema(required = true)]
    pub created_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub updated_at: Option<DateTime<Utc>>,
    pub observed_at: DateTime<Utc>,
    pub is_stale: bool,
    #[schema(required = true)]
    pub capabilities: Option<PlatformCapabilitiesView>,
}

impl From<citadel_platforms::SwarmNodeSummary> for SwarmNodeView {
    fn from(value: citadel_platforms::SwarmNodeSummary) -> Self {
        Self {
            id: value.id,
            version_index: value.version_index,
            hostname: value.hostname,
            role: value.role,
            is_leader: value.is_leader,
            reachability: value.reachability,
            status: value.status,
            status_message: value.status_message,
            availability: value.availability,
            engine_version: value.engine_version,
            operating_system: value.operating_system,
            architecture: value.architecture,
            address: value.address,
            labels: value.labels,
            running_task_count: value.running_task_count,
            desired_task_count: value.desired_task_count,
            created_at: value.created_at,
            updated_at: value.updated_at,
            observed_at: value.observed_at,
            is_stale: value.is_stale,
            capabilities: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmServiceView {
    pub id: String,
    pub version_index: i64,
    pub name: String,
    pub mode: String,
    pub image: String,
    pub running_task_count: i32,
    pub desired_task_count: i32,
    pub update_state: String,
    #[schema(required = true)]
    pub update_message: Option<String>,
    pub ports: Vec<String>,
    pub network_ids: Vec<String>,
    pub secret_ids: Vec<String>,
    pub config_ids: Vec<String>,
    pub labels: BTreeMap<String, String>,
    #[schema(value_type = crate::api::resources::schema_models::swarm_services::SwarmServiceOwnershipSchema)]
    pub ownership: String,
    #[schema(required = true)]
    pub docker_stack_namespace: Option<String>,
    #[schema(required = true)]
    pub ownership_diagnostic: Option<String>,
    #[schema(required = true)]
    pub stack_id: Option<Uuid>,
    #[schema(required = true)]
    pub swarm_service_id: Option<Uuid>,
    #[schema(required = true)]
    pub created_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub updated_at: Option<DateTime<Utc>>,
    pub observed_at: DateTime<Utc>,
    pub is_stale: bool,
    #[schema(required = true)]
    pub capabilities: Option<PlatformCapabilitiesView>,
}

impl From<citadel_platforms::SwarmServiceSummary> for SwarmServiceView {
    fn from(value: citadel_platforms::SwarmServiceSummary) -> Self {
        Self {
            id: value.id,
            version_index: value.version_index,
            name: value.name,
            mode: value.mode,
            image: value.image,
            running_task_count: value.running_task_count,
            desired_task_count: value.desired_task_count,
            update_state: value.update_state,
            update_message: value.update_message,
            ports: value.ports,
            network_ids: value.network_ids,
            secret_ids: value.secret_ids,
            config_ids: value.config_ids,
            labels: value.labels,
            ownership: value.ownership,
            docker_stack_namespace: value.docker_stack_namespace,
            ownership_diagnostic: value.ownership_diagnostic,
            stack_id: value.stack_id,
            swarm_service_id: value.swarm_service_id,
            created_at: value.created_at,
            updated_at: value.updated_at,
            observed_at: value.observed_at,
            is_stale: value.is_stale,
            capabilities: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmTaskView {
    pub id: String,
    pub version_index: i64,
    pub name: String,
    pub service_id: String,
    pub service_name: String,
    #[schema(required = true)]
    pub slot: Option<i32>,
    pub node_id: String,
    pub node_hostname: String,
    pub desired_state: String,
    pub state: String,
    #[schema(required = true)]
    pub status_message: Option<String>,
    #[schema(required = true)]
    pub error: Option<String>,
    pub image: String,
    pub ports: Vec<String>,
    #[schema(required = true)]
    pub status_timestamp: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub created_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub updated_at: Option<DateTime<Utc>>,
    pub observed_at: DateTime<Utc>,
    pub is_stale: bool,
    #[schema(required = true)]
    pub capabilities: Option<PlatformCapabilitiesView>,
}

impl From<citadel_platforms::SwarmTaskSummary> for SwarmTaskView {
    fn from(value: citadel_platforms::SwarmTaskSummary) -> Self {
        Self {
            id: value.id,
            version_index: value.version_index,
            name: value.name,
            service_id: value.service_id,
            service_name: value.service_name,
            slot: value.slot,
            node_id: value.node_id,
            node_hostname: value.node_hostname,
            desired_state: value.desired_state,
            state: value.state,
            status_message: value.status_message,
            error: value.error,
            image: value.image,
            ports: value.ports,
            status_timestamp: value.status_timestamp,
            created_at: value.created_at,
            updated_at: value.updated_at,
            observed_at: value.observed_at,
            is_stale: value.is_stale,
            capabilities: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmNetworkView {
    pub id: String,
    pub name: String,
    pub scope: String,
    pub driver: String,
    pub is_attachable: bool,
    pub is_internal: bool,
    pub is_ingress: bool,
    pub is_encrypted: bool,
    #[serde(rename = "enableIPv6")]
    pub enable_ipv6: bool,
    pub subnets: Vec<String>,
    pub service_names: Vec<String>,
    pub labels: BTreeMap<String, String>,
    #[schema(required = true)]
    pub created_at: Option<DateTime<Utc>>,
    pub observed_at: DateTime<Utc>,
    pub is_stale: bool,
    #[schema(required = true)]
    pub capabilities: Option<PlatformCapabilitiesView>,
}

impl From<citadel_platforms::SwarmNetworkSummary> for SwarmNetworkView {
    fn from(value: citadel_platforms::SwarmNetworkSummary) -> Self {
        Self {
            id: value.id,
            name: value.name,
            scope: value.scope,
            driver: value.driver,
            is_attachable: value.is_attachable,
            is_internal: value.is_internal,
            is_ingress: value.is_ingress,
            is_encrypted: value.is_encrypted,
            enable_ipv6: value.enable_ipv6,
            subnets: value.subnets,
            service_names: value.service_names,
            labels: value.labels,
            created_at: value.created_at,
            observed_at: value.observed_at,
            is_stale: value.is_stale,
            capabilities: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmConfigView {
    pub id: String,
    pub version_index: i64,
    pub name: String,
    #[schema(required = true)]
    pub templating_driver: Option<String>,
    pub service_names: Vec<String>,
    pub labels: BTreeMap<String, String>,
    #[schema(required = true)]
    pub created_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub updated_at: Option<DateTime<Utc>>,
    pub observed_at: DateTime<Utc>,
    pub is_stale: bool,
    pub in_use: bool,
    #[schema(required = true)]
    pub capabilities: Option<PlatformCapabilitiesView>,
}

impl From<citadel_platforms::SwarmConfigSummary> for SwarmConfigView {
    fn from(value: citadel_platforms::SwarmConfigSummary) -> Self {
        Self {
            id: value.id,
            version_index: value.version_index,
            name: value.name,
            templating_driver: value.templating_driver,
            service_names: value.service_names,
            labels: value.labels,
            created_at: value.created_at,
            updated_at: value.updated_at,
            observed_at: value.observed_at,
            is_stale: value.is_stale,
            in_use: value.in_use,
            capabilities: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmSecretView {
    pub id: String,
    pub version_index: i64,
    pub name: String,
    #[schema(required = true)]
    pub driver: Option<String>,
    pub service_names: Vec<String>,
    pub labels: BTreeMap<String, String>,
    #[schema(required = true)]
    pub created_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub updated_at: Option<DateTime<Utc>>,
    pub observed_at: DateTime<Utc>,
    pub is_stale: bool,
    pub in_use: bool,
    #[schema(required = true)]
    pub capabilities: Option<PlatformCapabilitiesView>,
}

impl From<citadel_platforms::SwarmSecretSummary> for SwarmSecretView {
    fn from(value: citadel_platforms::SwarmSecretSummary) -> Self {
        Self {
            id: value.id,
            version_index: value.version_index,
            name: value.name,
            driver: value.driver,
            service_names: value.service_names,
            labels: value.labels,
            created_at: value.created_at,
            updated_at: value.updated_at,
            observed_at: value.observed_at,
            is_stale: value.is_stale,
            in_use: value.in_use,
            capabilities: None,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageInspectionView {
    #[schema(value_type=Vec<crate::api::resources::schema_models::image_management::ImageTagUpdateSchema>)]
    pub updates: Vec<citadel_platforms::image_updates::ImageTagUpdate>,
    #[serde(flatten)]
    #[schema(value_type = crate::api::resources::schema_models::platforms::ImageInspectionSchema)]
    pub image: citadel_platforms::images::ImageInspection,
    pub capabilities: Option<ImageCapabilitiesView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadStatusCounts {
    pub total: i64,
    pub healthy: i64,
    pub degraded: i64,
    pub failed: i64,
    pub stopped: i64,
    pub paused: i64,
    pub in_progress: i64,
    pub unknown: i64,
}

impl From<citadel_platforms::WorkloadStatusCounts> for WorkloadStatusCounts {
    fn from(value: citadel_platforms::WorkloadStatusCounts) -> Self {
        Self {
            total: value.total,
            healthy: value.healthy,
            degraded: value.degraded,
            failed: value.failed,
            stopped: value.stopped,
            paused: value.paused,
            in_progress: value.in_progress,
            unknown: value.unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerDeploymentUpdateState {
    pub last_checked_at: DateTime<Utc>,
    #[schema(value_type = crate::api::resources::schema_models::primitives::AutoUpdateStatusSchema)]
    pub status: citadel_primitives::AutoUpdateStatus,
}

impl From<citadel_platforms::ContainerDeploymentUpdateState> for ContainerDeploymentUpdateState {
    fn from(value: citadel_platforms::ContainerDeploymentUpdateState) -> Self {
        Self {
            last_checked_at: value.last_checked_at,
            status: value.status,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlatformsResponse {
    pub(crate) platforms: Vec<PlatformView>,
    pub(crate) capabilities: ResourceCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContainersResponse {
    pub(crate) stack_backup_coverage: std::collections::BTreeMap<
        Uuid,
        crate::api::resources::backups::coverage::ResourceBackupSummaryView,
    >,
    pub(crate) containers: Vec<ContainerView>,
    pub(crate) capabilities: PlatformCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImagesResponse {
    pub(crate) images: Vec<ImageView>,
    pub(crate) capabilities: ImageCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NetworksResponse {
    pub(crate) networks: Vec<NetworkView>,
    pub(crate) capabilities: ResourceCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VolumesResponse {
    pub(crate) volumes: Vec<VolumeView>,
    pub(crate) capabilities: ResourceCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SwarmItemsResponse<T> {
    pub(crate) items: Vec<T>,
    pub(crate) capabilities: PlatformCapabilitiesView,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskTerminalView {
    pub(crate) docker_container_id: String,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(crate) struct History<T> {
    pub(crate) stats: Vec<T>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskHistory {
    pub(crate) container_projection_id: Uuid,
    pub(crate) docker_container_id: String,
    pub(crate) stats: Vec<crate::api::resources::platforms::views::ContainerStatView>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StackServiceHistory {
    pub(crate) service_name: String,
    pub(crate) container_ids: Vec<String>,
    pub(crate) stats: Vec<crate::api::resources::platforms::views::ContainerStatView>,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(crate) struct StackHistory {
    pub(crate) services: Vec<StackServiceHistory>,
}

/// Public installation instructions. The signing private key never enters this model.
#[derive(Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentSetupView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct: Option<DirectAgentStatusView>,
    pub agent_id: Uuid,
    pub hub_public_key: String,
    pub environment: BTreeMap<String, String>,
    pub agent_image: String,
    pub docker_run_command: String,
    pub requires_tls: bool,
}

#[derive(Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DirectAgentStatusView {
    pub policy: String,
    pub revision: i64,
    pub managed_by_file: bool,
    pub fingerprint: Option<String>,
    pub active: bool,
    pub negotiated_group: Option<String>,
    pub authenticated_at: Option<i64>,
    pub proofs: u64,
    pub failures: u64,
}
#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectAgentPolicyInput {
    pub agent_id: Uuid,
    pub build_pool: bool,
    pub revision: i64,
    pub policy: String,
    pub public_key: Option<String>,
}

impl From<AgentSetupView> for citadel_platforms::agent_setup::AgentSetupInstructions {
    fn from(value: AgentSetupView) -> Self {
        Self {
            agent_id: value.agent_id,
            hub_public_key: value.hub_public_key,
            environment: value.environment,
            agent_image: value.agent_image,
            docker_run_command: value.docker_run_command,
            requires_tls: value.requires_tls,
        }
    }
}

impl From<citadel_platforms::agent_setup::AgentSetupInstructions> for AgentSetupView {
    fn from(value: citadel_platforms::agent_setup::AgentSetupInstructions) -> Self {
        Self {
            direct: None,
            agent_id: value.agent_id,
            hub_public_key: value.hub_public_key,
            environment: value.environment,
            agent_image: value.agent_image,
            docker_run_command: value.docker_run_command,
            requires_tls: value.requires_tls,
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PrunePlatformView {
    pub resource: PruneResource,
    pub space_reclaimed: i64,
    pub volumes_deleted: Vec<String>,
    pub networks_deleted: Vec<String>,
    pub images_deleted: Vec<String>,
    pub build_cache_deleted: Vec<String>,
}

impl From<PrunePlatformView> for citadel_platforms::prune::PrunePlatformOutcome {
    fn from(value: PrunePlatformView) -> Self {
        Self {
            resource: value.resource.into(),
            space_reclaimed: value.space_reclaimed,
            volumes_deleted: value.volumes_deleted,
            networks_deleted: value.networks_deleted,
            images_deleted: value.images_deleted,
            build_cache_deleted: value.build_cache_deleted,
        }
    }
}

impl From<citadel_platforms::prune::PrunePlatformOutcome> for PrunePlatformView {
    fn from(value: citadel_platforms::prune::PrunePlatformOutcome) -> Self {
        Self {
            resource: value.resource.into(),
            space_reclaimed: value.space_reclaimed,
            volumes_deleted: value.volumes_deleted,
            networks_deleted: value.networks_deleted,
            images_deleted: value.images_deleted,
            build_cache_deleted: value.build_cache_deleted,
        }
    }
}

#[derive(Serialize, utoipa::ToSchema)]
#[schema(as = platforms::image_pull::ImagePullProgress)]
#[serde(rename_all = "camelCase")]
pub struct ImagePullProgress {
    #[schema(required = true)]
    pub units: Option<String>,
    #[schema(required = true)]
    pub current: Option<i64>,
    #[schema(required = true)]
    pub total: Option<i64>,
    #[schema(required = true)]
    pub start: Option<i64>,
}

impl From<ImagePullProgress> for citadel_platforms::image_pull::ImagePullProgress {
    fn from(value: ImagePullProgress) -> Self {
        Self {
            units: value.units,
            current: value.current,
            total: value.total,
            start: value.start,
        }
    }
}

impl From<citadel_platforms::image_pull::ImagePullProgress> for ImagePullProgress {
    fn from(value: citadel_platforms::image_pull::ImagePullProgress) -> Self {
        Self {
            units: value.units,
            current: value.current,
            total: value.total,
            start: value.start,
        }
    }
}

impl AgentSetupView {
    pub fn new(hub_public_key: String, agent_image: String, requires_tls: bool) -> Self {
        citadel_platforms::agent_setup::AgentSetupInstructions::new(
            hub_public_key,
            agent_image,
            requires_tls,
        )
        .into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupCoverageView {
    #[schema(value_type = crate::api::resources::schema_models::backups::BackupCoverageStatusSchema)]
    pub status: citadel_backups::BackupCoverageStatus,
    pub policy_count: i32,
    pub policies: Vec<super::super::backups::coverage::BackupPolicyReference>,
    pub can_configure: bool,
    pub reasons: Vec<super::super::backups::coverage::BackupCoverageReason>,
    pub last_run_id: Option<Uuid>,
    #[schema(value_type = Option<crate::api::resources::schema_models::backups::BackupRunStatusSchema>)]
    pub last_run_status: Option<citadel_backups::BackupRunStatus>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_successful_run_at: Option<DateTime<Utc>>,
    pub next_run_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformAvailability {
    pub enabled: bool,
    pub resume_at: Option<DateTime<Utc>>,
    pub reason: Option<String>,
    pub windows: Vec<crate::api::resources::alerts::spec::AlertQuietHour>,
}
