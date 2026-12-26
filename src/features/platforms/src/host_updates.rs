//! Latest complete package observation from one opted-in host.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const HOST_MONITOR_UNAVAILABLE: &str = "Citadel has no active PackageKit connection. Check that PackageKit is installed on the Docker host and that Core or the Agent can reach its D-Bus socket.";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostUpdates {
    pub checking: bool,
    pub unavailable: bool,
    pub queried_at: Option<DateTime<Utc>>,
    pub refreshed_at: Option<DateTime<Utc>>,
    pub total: u32,
    /// Count across the complete query, before limiting the displayed package list.
    pub security_count: Option<u32>,
    pub packages: Vec<HostPackage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPackage {
    pub name: String,
    pub version: String,
    pub architecture: String,
    pub classification: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostUpdatesSummary {
    pub checking: bool,
    pub unavailable: bool,
    pub queried_at: Option<DateTime<Utc>>,
    pub refreshed_at: Option<DateTime<Utc>>,
    pub security_count: Option<u32>,
    pub total: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum HostUpdateCheckError {
    #[error(transparent)]
    Coverage(#[from] crate::AuthorizedReadError),
    #[error(transparent)]
    Runtime(#[from] crate::RuntimeCapabilityError),
}

pub async fn check_host_updates(
    platform: &crate::PlatformDetails,
    coverage: &dyn crate::node_agents::NodeAgentCoverageReader,
    runtime: &dyn crate::runtime_provider::PlatformRuntimeProvider,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(), HostUpdateCheckError> {
    use futures_util::{StreamExt, stream};

    if platform.platform_type != crate::PlatformKind::DockerSwarm {
        return Ok(runtime
            .request_host_update_check(platform.id, None, cancel)
            .await?);
    }
    let coverage = coverage.read(platform).await?;
    let targets = coverage
        .nodes
        .into_iter()
        .filter(|node| {
            node.docker_reachable
                && node.compatible
                && !node.projection_stale
                && node.host_updates.is_some()
        })
        .map(|node| (node.data_source != "ManagerConnector").then_some(node.docker_node_id));
    let mut results = stream::iter(targets)
        .map(|node| async move {
            runtime
                .request_host_update_check(platform.id, node.as_deref(), cancel)
                .await
        })
        .buffer_unordered(4);
    let mut accepted = false;
    while let Some(result) = results.next().await {
        accepted |= result.is_ok();
    }
    if accepted {
        Ok(())
    } else {
        Err(crate::RuntimeCapabilityError::new(
            crate::RuntimeErrorKind::Conflict,
            "No Swarm node accepted the update check. Verify node connectivity and PackageKit setup on the nodes you want to monitor.",
            false,
        )
        .into())
    }
}
