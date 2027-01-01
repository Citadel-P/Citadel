use citadel_runtime::{admission::AdmissionGate, jobs};
use citadel_workflows::{WorkflowError, WorkflowService};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    sync::watch,
    task::{Id, JoinError, JoinSet},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// Keep the number of controllers independent of graph parallelism. Native
// executors continue to enforce their own resource and capacity limits.
const MAX_ACTIVE_RUNS: usize = 4;
const RETRY: Duration = Duration::from_secs(5);

pub(crate) async fn run(
    service: Arc<WorkflowService>,
    admission: AdmissionGate,
    stop: CancellationToken,
    wake: watch::Receiver<()>,
) -> Result<(), std::convert::Infallible> {
    // A slow trigger preflight must not prevent child reconciliation.
    tokio::join!(
        triggers(&service, &admission, &stop, wake.clone()),
        dispatch(&service, &admission, &stop, wake)
    );
    Ok(())
}

fn wait_time(next: Result<Option<chrono::DateTime<chrono::Utc>>, WorkflowError>) -> Duration {
    match next {
        Ok(Some(deadline)) => deadline
            .signed_duration_since(chrono::Utc::now())
            .to_std()
            .unwrap_or_default()
            .clamp(Duration::from_millis(250), Duration::from_secs(60)),
        Ok(None) => Duration::from_secs(60),
        Err(error) => {
            tracing::warn!(%error, "Could not read the next workflow deadline");
            RETRY
        }
    }
}

async fn triggers(
    service: &WorkflowService,
    admission: &AdmissionGate,
    stop: &CancellationToken,
    mut wake: watch::Receiver<()>,
) {
    while !stop.is_cancelled() {
        let result = {
            let Some(_permit) = admission.enter("Workflow trigger", stop).await else {
                break;
            };
            jobs::observe_work(service.admit_pending(), |worked| {
                Some((u64::from(*worked), "workflow triggers"))
            })
            .await
        };
        let delay = match result {
            Ok(true) => continue,
            Ok(false) => wait_time(service.store.next_trigger().await),
            Err(error) => {
                tracing::warn!(%error, "Workflow trigger admission deferred");
                wait_time(service.store.next_trigger().await)
            }
        };
        super::notifications::wait(&mut wake, stop, delay).await;
    }
}

fn completed(
    busy: &mut HashMap<Id, Uuid>,
    result: Result<(Id, Result<(), WorkflowError>), JoinError>,
) {
    match result {
        Ok((task, result)) => {
            busy.remove(&task);
            if let Err(error) = result {
                tracing::warn!(%error, "Workflow step could not be reconciled");
            }
        }
        Err(error) => {
            busy.remove(&error.id());
            tracing::error!(%error, "Workflow controller failed");
        }
    }
}

async fn dispatch(
    service: &Arc<WorkflowService>,
    admission: &AdmissionGate,
    stop: &CancellationToken,
    mut wake: watch::Receiver<()>,
) {
    let mut tasks = JoinSet::new();
    let mut busy = HashMap::new();
    while !stop.is_cancelled() {
        while let Some(result) = tasks.try_join_next_with_id() {
            completed(&mut busy, result);
        }
        if let Some(job) = jobs::JobHandle::current() {
            job.active_operations(tasks.len());
        }
        if tasks.len() == MAX_ACTIVE_RUNS {
            if let Some(result) = tasks.join_next_with_id().await {
                completed(&mut busy, result);
            }
            continue;
        }
        let Some(permit) = admission.enter("Workflow step", stop).await else {
            break;
        };
        let excluded = busy.values().copied().collect::<Vec<_>>();
        let delay = match service.store.due(&excluded).await {
            Ok(Some(run)) => {
                let id = run.id;
                let service = service.clone();
                let stop = stop.clone();
                let task = tasks.spawn(jobs::scope_owned(async move {
                    let _permit = permit;
                    jobs::observe_work(service.advance(run, &stop), |_| Some((1, "workflow steps")))
                        .await
                }));
                busy.insert(task.id(), id);
                continue;
            }
            Ok(None) => wait_time(service.store.next_check(&excluded).await),
            Err(error) => {
                tracing::warn!(%error,"Could not claim a workflow step");
                RETRY
            }
        };
        drop(permit);
        tokio::select! {
            Some(result)=tasks.join_next_with_id(),if !tasks.is_empty()=>completed(&mut busy,result),
            ()=super::notifications::wait(&mut wake,stop,delay)=>{}
        }
    }
    // Never abort a native admission on shutdown. Its controller owns the
    // admission permit until the service returns.
    while let Some(result) = tasks.join_next_with_id().await {
        completed(&mut busy, result);
    }
}

/// Live previews are loss tolerant. Terminal logs are loaded from each
/// resource's own storage, even if a slow receiver missed progress.
pub(crate) async fn output(
    service: Arc<WorkflowService>,
    hub: crate::realtime::RealtimeHub,
    stop: CancellationToken,
) -> Result<(), std::convert::Infallible> {
    use tokio::sync::broadcast::error::RecvError;
    let mut scripts = service.scripts.subscribe_progress();
    let mut backups = service.backups.subscribe_progress();
    let mut flush = tokio::time::interval(Duration::from_millis(250));
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _=stop.cancelled()=>return Ok(()),
            _=flush.tick()=>hub.flush_run_output(),
            item=scripts.recv()=>match item{
                Ok(item)=>if let (Some(id),Some(stream))=(item.run_id,item.stream){hub.append_run_output("Script",id,&stream);},
                Err(RecvError::Lagged(_))=>hub.run_output_lagged("Script"),
                Err(RecvError::Closed)=>return Ok(()),
            },
            item=backups.recv()=>match item{
                Ok(item)=>if let Some(message)=&item.message{hub.append_run_output("Backup",item.run_id,&format!("{message}\n"));},
                Err(RecvError::Lagged(_))=>hub.run_output_lagged("Backup"),
                Err(RecvError::Closed)=>return Ok(()),
            }
        }
    }
}
