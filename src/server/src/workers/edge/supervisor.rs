use super::{EdgeObservationStores, InventorySettings, RealtimeHub, monitor};
use citadel_adapters::connectors::{
    edge::EdgeRegistry, routing::platforms::registry::PlatformRuntimeRegistry,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// The parent Platform also controls observation of its Edge Swarm nodes.
// Leave authenticated sessions intact so resume needs no reconnect.
async fn enabled_platforms(targets: &PlatformRuntimeRegistry) -> HashSet<Uuid> {
    targets
        .snapshot()
        .await
        .iter()
        .map(|target| target.id)
        .collect()
}

/// One supervised task per authenticated Edge Platform or Node. Reconnects
/// replace the task; event bursts are coalesced and full scans are bounded.
pub async fn run(
    cancellation: CancellationToken,
    registry: EdgeRegistry,
    stores: EdgeObservationStores,
    realtime: Option<RealtimeHub>,
    settings: InventorySettings,
    targets: Arc<PlatformRuntimeRegistry>,
    stats: crate::workers::statistics::StatsIngress,
) -> Result<(), std::convert::Infallible> {
    let job = citadel_runtime::jobs::JobHandle::current();
    if let Some(job) = &job {
        job.policy(
            "Edge session observations; scoped inventory recovery and statistics",
            None,
        );
    }
    let mut active = HashMap::<Uuid, (Uuid, CancellationToken, tokio::task::Id)>::new();
    let mut changes = targets.changes();
    let mut enabled = enabled_platforms(&targets).await;
    let mut tasks = JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if let Some(job) = &job {
            job.waiting("Awaiting Edge session observations", None);
        }
        tokio::select! {
            biased;
            () = cancellation.cancelled() => break,
            result = changes.changed() => {
                if result.is_err() { break; }
                enabled = enabled_platforms(&targets).await;
                for (platform, stop, _) in active.values() {
                    if !enabled.contains(platform) {
                        stop.cancel();
                    }
                }
            }
            result = tasks.join_next(), if !tasks.is_empty() => {
                match result {
                    Some(Ok(id)) => { active.remove(&id); }
                    Some(Err(error)) => {
                        active.retain(|_, (_, _, id)| *id != error.id());
                        tracing::warn!(%error, "Edge inventory task failed");
                    }
                    None => {}
                }
                continue;
            }
            _ = tick.tick() => {}
        }
        for session in registry.current_sessions() {
            let platform = session.target.platform_id;
            if session.target.resource_type != 0
                || !enabled.contains(&platform)
                || active.contains_key(&session.id)
            {
                continue;
            }
            let stop = cancellation.child_token();
            let session_id = session.id;
            let token = stop.clone();
            let stores = stores.clone();
            let realtime = realtime.clone();
            let settings = settings.clone();
            let scans = targets.inventory_budget.clone();
            let stats = stats.clone();
            let task = tasks.spawn(citadel_runtime::jobs::scope_owned(async move {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => {},
                    () = session.closed() => {},
                    result = monitor(session.clone(), stores, realtime, settings, scans, stats, &stop) => {
                        if let Err(error) = result {
                            tracing::warn!(%error, platform_id=%platform, "Edge inventory synchronization interrupted");
                        }
                    }
                }
                session_id
            }));
            active.insert(session_id, (platform, token, task.id()));
        }
    }
    tasks.shutdown().await;
    Ok(())
}
