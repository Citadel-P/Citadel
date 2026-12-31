use citadel_workflows::WorkflowService;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

pub(crate) async fn run(
    service: Arc<WorkflowService>,
    admission: citadel_runtime::admission::AdmissionGate,
    stop: CancellationToken,
    mut wake: tokio::sync::watch::Receiver<()>,
) -> Result<(), std::convert::Infallible> {
    while !stop.is_cancelled() {
        let result = {
            let Some(_permit) = admission.enter("Workflow step", &stop).await else {
                break;
            };
            citadel_runtime::jobs::observe_work(service.advance(&stop), |worked| {
                Some((u64::from(*worked), "workflow steps"))
            })
            .await
        };
        let delay = match result {
            Ok(true) => {
                tokio::task::yield_now().await;
                continue;
            }
            Ok(false) => match service.store.next_check().await {
                Ok(Some(deadline)) => deadline
                    .signed_duration_since(chrono::Utc::now())
                    .to_std()
                    .unwrap_or_default()
                    .clamp(Duration::from_millis(250), Duration::from_secs(60)),
                Ok(None) => Duration::from_secs(60),
                Err(error) => {
                    tracing::warn!(%error,"Could not read the next workflow deadline");
                    Duration::from_secs(5)
                }
            },
            Err(error) => {
                tracing::warn!(%error,"Workflow step could not be reconciled");
                Duration::from_secs(5)
            }
        };
        super::notifications::wait(&mut wake, &stop, delay).await;
    }
    Ok(())
}
