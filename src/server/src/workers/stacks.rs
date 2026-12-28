use citadel_runtime::notifications::{NotificationError, NotificationSource, RuntimeNotification};
use std::sync::Arc;
use std::time::Duration;

use citadel_stacks::StackService;
use tokio_util::sync::CancellationToken;

// Apply is bounded to fifteen minutes. A shorter age lets the recovery worker
// race an operation that is still legitimately running and complete its claim
// from a partially observed runtime. Only recover claims that outlived that
// bound (plus a small scheduling margin).
const OBSERVABLE_AFTER: Duration = Duration::from_secs(16 * 60);
const MAXIMUM_BATCH: i64 = 25;
const DRIFT_MONITOR_INTERVAL: Duration = Duration::from_secs(5 * 60);
const OPEN_HOST_INTERVAL: Duration = Duration::from_secs(10);
const DRIFT_MONITOR_BATCH: i64 = 100;
const DRIFT_EVENT_COALESCE_WINDOW: Duration = Duration::from_millis(50);
const DRIFT_EVENT_MAX_PENDING: usize = 256;

pub(crate) async fn stack_webhooks(
    admission: citadel_runtime::admission::AdmissionGate,
    cancellation: CancellationToken,
    stacks: Arc<StackService>,
    mut signals: tokio::sync::watch::Receiver<()>,
) -> Result<(), std::convert::Infallible> {
    loop {
        if cancellation.is_cancelled() {
            return Ok(());
        }
        let processed = {
            let Some(_admission) = admission.enter("Stack webhooks", &cancellation).await else {
                return Ok(());
            };

            let _iteration = citadel_runtime::runtime_metrics::RuntimeWork::StackWebhooks.start();
            citadel_runtime::jobs::observe_work(stacks.process_webhooks(), |count| {
                Some((*count as u64, "webhooks"))
            })
            .await
        };
        match processed {
            Ok(count) if count > 0 => {
                tokio::task::yield_now().await;
            }
            result => {
                if let Err(error) = result {
                    tracing::warn!(%error,"Stack webhook dispatch failed");
                }
                // Durable retries have availableat deadlines. A lost wakeup or
                // a retry becoming ready is recovered within thirty seconds.
                super::notifications::wait(&mut signals, &cancellation, Duration::from_secs(30))
                    .await;
            }
        }
    }
}

pub(crate) async fn stack_operation_reconciliation(
    cancellation: CancellationToken,
    stacks: Arc<StackService>,
    signals: tokio::sync::watch::Receiver<()>,
) -> Result<(), std::convert::Infallible> {
    let mut wake = super::recovery::RecoveryWake::new("stack-recovery", signals, OBSERVABLE_AFTER);
    while wake.next(&cancellation).await {
        let _iteration = citadel_runtime::runtime_metrics::RuntimeWork::StackRecovery.start();
        match citadel_runtime::jobs::observe_work(
            stacks.reconcile_stale_operations(OBSERVABLE_AFTER, MAXIMUM_BATCH),
            |count| Some((*count as u64, "operations")),
        )
        .await
        {
            Ok(count) if count > 0 => tracing::info!(count, "reconciled Stack operations"),
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "Stack operation reconciliation failed"),
        }
    }
    Ok(())
}

pub(crate) async fn stack_drift_monitor(
    admission: citadel_runtime::admission::AdmissionGate,
    cancellation: CancellationToken,
    stacks: Arc<StackService>,
    realtime: Option<crate::realtime::RealtimeHub>,
) -> Result<(), std::convert::Infallible> {
    let mut host_cursor = None;
    let mut open_cursor = 0;
    let mut revisions = std::collections::BTreeMap::new();
    let mut open_tick = tokio::time::interval(OPEN_HOST_INTERVAL);
    open_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut ticker = super::schedule::phased_interval("stack-drift", DRIFT_MONITOR_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            () = cancellation.cancelled() => return Ok(()),
            _ = ticker.tick() => {},
            _ = open_tick.tick() => {
                let Some(hub) = &realtime else { continue; };
                let mut ids = hub.watched_host_stacks();
                revisions.retain(|id, _| ids.binary_search(id).is_ok());
                if ids.is_empty() { continue; }
                // Share the existing worker and concurrency limits. Rotate busy
                // pages so one slow executor cannot starve the other viewers.
                open_cursor %= ids.len();
                ids.rotate_left(open_cursor);
                ids.truncate(12);
                open_cursor += ids.len();
                let Some(_admission) = admission.enter("Open Host Stacks", &cancellation).await else {
                    return Ok(());
                };
                if stacks.check_host_sources(&ids, &mut revisions).await.is_err() {
                    return Ok(());
                }
                continue;
            }
        }
        let Some(_admission) = admission.enter("Stack drift repair", &cancellation).await else {
            return Ok(());
        };
        host_cursor = match stacks.monitor_host_sources(host_cursor, 12).await {
            Ok(next) => next,
            Err(_) => {
                tracing::warn!("Host Stack source checks interrupted");
                None
            }
        };
        let _iteration = citadel_runtime::runtime_metrics::RuntimeWork::StackDrift.start();
        let mut cursor = None;
        let mut pass = Default::default();
        loop {
            let observation = citadel_runtime::jobs::JobHandle::iteration();
            match stacks
                .monitor_drift_page(cursor, DRIFT_MONITOR_BATCH, &mut pass)
                .await
            {
                Ok(result) => {
                    if let Some(i) = observation {
                        i.finish(
                            if !result.failures.is_empty() {
                                citadel_runtime::jobs::JobOutcome::Failed
                            } else if result.checked == 0 {
                                citadel_runtime::jobs::JobOutcome::NoWork
                            } else {
                                citadel_runtime::jobs::JobOutcome::Productive
                            },
                            Some((result.checked as u64, "stack checks")),
                        );
                    }
                    cursor = result.next_cursor;
                    if result.reconciled > 0 {
                        tracing::info!(
                            checked = result.checked,
                            reconciled = result.reconciled,
                            "reconciled Stack drift"
                        );
                    }
                    let last_page = cursor.is_none();
                    for failure in result.failures {
                        report_drift_problem(failure.stack_id);
                        tracing::warn!(
                            stack_id = %failure.stack_id,
                            error = %failure.message,
                            "Stack drift monitoring failed"
                        );
                    }
                    if last_page || cancellation.is_cancelled() {
                        break;
                    }
                }
                Err(error) => {
                    if let Some(i) = observation {
                        i.finish(citadel_runtime::jobs::JobOutcome::Failed, None);
                    }
                    tracing::warn!(%error, "Stack drift monitor query failed");
                    break;
                }
            }
        }
    }
}

/// The drift monitor consumes stop/pause events. Notifications are
/// transactional and originate from the shared Local/Direct/Edge event store.
pub(crate) async fn event_drift(
    admission: citadel_runtime::admission::AdmissionGate,
    cancellation: CancellationToken,
    stacks: Arc<StackService>,
    mut listener: Box<dyn NotificationSource>,
) -> Result<(), std::convert::Infallible> {
    loop {
        let result = async {
            loop {
                if let Some(job) = citadel_runtime::jobs::JobHandle::current() {
                    job.policy("Stack lifecycle events", None);
                    job.waiting("Listening for Stack lifecycle events", None);
                }
                let Some(pending) = receive_drift_batch(listener.as_mut(), &cancellation).await?
                else {
                    return Ok::<(), NotificationError>(());
                };
                let Some(_admission) = admission.enter("Stack event repair", &cancellation).await
                else {
                    return Ok(());
                };
                for id in pending {
                    if let Err(error) =
                        citadel_runtime::jobs::observe(stacks.monitor_container_event(id)).await
                    {
                        report_drift_problem(id);
                        tracing::warn!(%error, %id, "Event-triggered Stack drift repair failed");
                    }
                }
            }
        }
        .await;
        if cancellation.is_cancelled() {
            return Ok(());
        }
        if let Err(error) = result {
            tracing::warn!(%error, "Stack drift event listener failed");
        }
        tokio::select! { ()=cancellation.cancelled()=>return Ok(()), _=tokio::time::sleep(Duration::from_secs(2))=>{} }
    }
}

fn report_drift_problem(id: uuid::Uuid) {
    if let Some(job) = citadel_runtime::jobs::JobHandle::current() {
        job.report_problem(
            "Stack drift checking or repair reported a problem. Open the stack for its current status.",
            citadel_runtime::jobs::JobTarget {
                resource_type: "Stack".into(),
                resource_id: id,
                operation_id: None,
                container_id: None,
            },
        );
    }
}

async fn receive_drift_batch(
    listener: &mut dyn NotificationSource,
    cancellation: &CancellationToken,
) -> Result<Option<std::collections::BTreeSet<uuid::Uuid>>, NotificationError> {
    let first = tokio::select! {
        () = cancellation.cancelled() => return Ok(None),
        notification = listener.recv() => notification?,
    };
    let mut pending = std::collections::BTreeSet::new();
    if let RuntimeNotification::StackDrift(id) = first {
        pending.insert(id);
    }
    let deadline = tokio::time::Instant::now() + DRIFT_EVENT_COALESCE_WINDOW;
    while pending.len() < DRIFT_EVENT_MAX_PENDING {
        tokio::select! {
            () = cancellation.cancelled() => return Ok(None),
            _ = tokio::time::sleep_until(deadline) => break,
            notification = listener.recv() => {
                let notification = notification?;
                if let RuntimeNotification::StackDrift(id) = notification { pending.insert(id); }
            }
        }
    }
    Ok(Some(pending))
}

#[cfg(test)]
mod drift_event_tests {
    use super::*;
    struct Events(std::collections::VecDeque<RuntimeNotification>);
    impl NotificationSource for Events {
        fn recv(
            &mut self,
        ) -> futures_util::future::BoxFuture<'_, Result<RuntimeNotification, NotificationError>>
        {
            Box::pin(async move {
                match self.0.pop_front() {
                    Some(event) => Ok(event),
                    None => std::future::pending().await,
                }
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn drift_notifications_are_deduplicated_and_pending_work_is_bounded() {
        let first = uuid::Uuid::now_v7();
        let mut events = Events(std::collections::VecDeque::from([
            RuntimeNotification::StackDrift(first),
            RuntimeNotification::StackDrift(first),
            RuntimeNotification::Resync,
        ]));
        for _ in 0..DRIFT_EVENT_MAX_PENDING {
            events
                .0
                .push_back(RuntimeNotification::StackDrift(uuid::Uuid::now_v7()));
        }
        let cancel = CancellationToken::new();
        let batch = receive_drift_batch(&mut events, &cancel)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(batch.len(), DRIFT_EVENT_MAX_PENDING);
        assert!(batch.contains(&first));
        assert_eq!(
            events.0.len(),
            1,
            "overflow remains available for the next batch"
        );
        let start = tokio::time::Instant::now();
        assert_eq!(
            receive_drift_batch(&mut events, &cancel)
                .await
                .unwrap()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            tokio::time::Instant::now() - start,
            DRIFT_EVENT_COALESCE_WINDOW
        );
        cancel.cancel();
        assert!(
            receive_drift_batch(&mut events, &cancel)
                .await
                .unwrap()
                .is_none()
        );
    }
}
