use super::store::{PostgresInventoryProjectionStore, storage};
use chrono::{DateTime, Utc};
use citadel_platforms::jobs::observations::*;
use citadel_platforms::jobs::{
    ContainerDeltaResult, ContainerStateDelta, ProjectionChange, ProjectionKind, ProjectionWrite,
    ResourceChange, ResourceDelta, ResourceSnapshot, RuntimeEventKind, SnapshotGeneration,
};
use citadel_platforms::{RuntimeCapabilityError, RuntimeContainerSummary};
use futures_util::future::BoxFuture;
use uuid::Uuid;

use futures_util::FutureExt;
impl RuntimeProjectionStore for PostgresInventoryProjectionStore {
    fn invalidate_container_health<'a>(
        &'a self,
        platform: Uuid,
        node: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<String>, RuntimeCapabilityError>> {
        async move {
            let write = citadel_platforms::jobs::ProjectionWrite::begin(
                platform, node, citadel_platforms::jobs::ProjectionKind::Containers).await;
            if node.is_none() {
                // Commit the gap before taking a link lock. A settlement
                // already holding that lock must still see the interruption.
                sqlx::query("UPDATE hoststackwatches w SET lost=true FROM platforms p
                    WHERE p.id=$1 AND w.daemonid=COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')")
                    .bind(platform).execute(&self.pool).await.map_err(storage)?;
            }
            let mut tx = self.pool.begin().await.map_err(storage)?;
            // Local and Direct stream recovery and Edge reconnection share
            // this gap boundary, including when there are no health rows.
            if node.is_none() {
                sqlx::query("SELECT interrupt_host_observations($1)")
                    .bind(platform).execute(&mut *tx).await.map_err(storage)?;
            }
            let ids: Vec<String> = sqlx::query_scalar("UPDATE containers SET health=NULL, rowversion=rowversion+1, updated=floor(extract(epoch from now()))::bigint, projectionobservedat=GREATEST(COALESCE(projectionobservedat,0),floor(extract(epoch from now()))::bigint) WHERE platformid=$1 AND dockernodeid IS NOT DISTINCT FROM $2 AND health IS NOT NULL RETURNING dockercontainerid")
                .bind(platform).bind(node).fetch_all(&mut *tx).await.map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            write.committed();
            citadel_runtime::runtime_metrics::RuntimeWork::ContainerHealthGap.units(ids.len() as u64);
            Ok(ids)
        }.boxed()
    }

    fn mark_swarm_stale<'a>(
        &'a self,
        platform: Uuid,
        started_at: DateTime<Utc>,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        async move { self.mark_swarm_stale(platform, started_at).await }.boxed()
    }
    fn persist_resource_committed<'a>(
        &'a self,
        snapshot: &'a ResourceSnapshot,
        generation: Option<&'a SnapshotGeneration>,
    ) -> BoxFuture<'a, Result<ProjectionChange, RuntimeCapabilityError>> {
        async move { self.persist_resource_committed(snapshot, generation).await }.boxed()
    }
    fn accept_local_volume_batch<'a>(
        &'a self,
        platform: Uuid,
        deltas: &'a [ResourceDelta],
        generation: &'a SnapshotGeneration,
    ) -> BoxFuture<'a, Result<ProjectionChange, RuntimeCapabilityError>> {
        Box::pin(async move {
            let write = ProjectionWrite::begin(platform, None, ProjectionKind::Volumes).await;
            if !generation.matches(&write)
                || deltas
                    .iter()
                    .any(|d| !d.valid_for(RuntimeEventKind::Volume(ResourceChange::Observe)))
            {
                return Ok(ProjectionChange::Unavailable);
            }
            if deltas.is_empty() {
                return Ok(ProjectionChange::Unchanged);
            }
            super::store::validate_runtime_ids(deltas.iter().map(ResourceDelta::id))?;
            // Standalone volumes are read live. One platform lock fences the
            // entire observation before the worker publishes its create events.
            let mut tx = self.pool.begin().await.map_err(storage)?;
            super::delta::lock_platform(&mut tx, platform).await?;
            tx.commit().await.map_err(storage)?;
            write.committed();
            Ok(ProjectionChange::Changed)
        })
    }
    fn persist_delta<'a>(
        &'a self,
        platform: Uuid,
        delta: &'a ResourceDelta,
        generation: &'a SnapshotGeneration,
    ) -> BoxFuture<'a, Result<ProjectionChange, RuntimeCapabilityError>> {
        async move { self.persist_delta(platform, delta, generation).await }.boxed()
    }
    fn container_state_deltas<'a>(
        &'a self,
        platform: Uuid,
        node: Option<&'a str>,
        deltas: &'a [ContainerStateDelta],
    ) -> BoxFuture<'a, Result<Vec<ContainerDeltaResult>, RuntimeCapabilityError>> {
        async move {
            super::super::status::container_state_deltas_committed(
                &self.pool, platform, node, deltas,
            )
            .await
            .map_err(storage)
        }
        .boxed()
    }
    fn container_observation<'a>(
        &'a self,
        platform: Uuid,
        node: Option<&'a str>,
        container: &'a RuntimeContainerSummary,
        observed: i64,
        configuration_changed: bool,
    ) -> BoxFuture<'a, Result<ProjectionChange, RuntimeCapabilityError>> {
        async move {
            super::super::status::persist_container_event_observation(
                &self.pool,
                platform,
                node,
                container,
                observed,
                configuration_changed,
            )
            .await
            .map_err(storage)
        }
        .boxed()
    }
    fn container_event<'a>(
        &'a self,
        event: ContainerEvent<'a>,
        observed_millis: i64,
    ) -> BoxFuture<'a, Result<ProjectionChange, RuntimeCapabilityError>> {
        async move {
            super::super::status::container_event_committed_at(&self.pool, event, observed_millis)
                .await
                .map_err(storage)
        }
        .boxed()
    }
}
impl PlatformLifecycleStore for PostgresInventoryProjectionStore {
    fn set_online<'a>(
        &'a self,
        platform: Uuid,
        online: bool,
        edge_binding: Option<Uuid>,
    ) -> BoxFuture<'a, Result<bool, RuntimeCapabilityError>> {
        async move {
            super::super::status::set_health(&self.pool, platform, online, edge_binding)
                .await
                .map_err(storage)
        }
        .boxed()
    }
    fn reconcile_deployments<'a>(
        &'a self,
        platform: Uuid,
    ) -> BoxFuture<'a, Result<usize, RuntimeCapabilityError>> {
        async move {
            super::super::status::reconcile_deployments(&self.pool, platform, None, false)
                .await
                .map_err(storage)
        }
        .boxed()
    }
}
