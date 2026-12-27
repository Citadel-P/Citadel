use super::*;
use tokio::sync::{OwnedSemaphorePermit, oneshot};

impl StackService {
    pub(crate) fn reserve_operation_capacity(&self) -> Result<OwnedSemaphorePermit, StackError> {
        self.operations.clone().try_acquire_owned().map_err(|_| {
            StackError::Conflict("Too many Stack operations are already running.".to_owned())
        })
    }

    /// A permit belongs to the tracked operation through settlement, even
    /// when a progress stream or a single-response request is dropped.
    pub(super) fn spawn_operation(
        &self,
        name: &'static str,
        permit: OwnedSemaphorePermit,
        work: impl Future<Output = Result<(), StackError>> + Send + 'static,
    ) -> bool {
        self.tasks.spawn(
            name,
            Box::pin(async move {
                let _permit = permit;
                work.await
            }),
        )
    }

    /// The claim is acquired inside the task. Rejected admission cannot
    /// leave a claim behind, and disconnecting cannot interrupt settlement.
    pub(super) async fn run_operation<T: Send + 'static>(
        &self,
        name: &'static str,
        permit: OwnedSemaphorePermit,
        work: impl Future<Output = Result<T, StackError>> + Send + 'static,
    ) -> Result<T, StackError> {
        let (send, receive) = oneshot::channel();
        if !self.spawn_operation(name, permit, async move {
            let _ = send.send(work.await);
            Ok(())
        }) {
            return Err(StackError::Cancelled);
        }
        receive.await.map_err(|_| StackError::Cancelled)?
    }
}
