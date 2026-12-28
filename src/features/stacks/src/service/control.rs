use super::*;

// Admit the worker before it claims anything. Losing the response channel
// must never drop an in-flight Docker mutation or its settlement.
impl StackService {
    pub(super) async fn run_control<T: Send + 'static>(
        &self,
        name: &'static str,
        operation: impl Future<Output = Result<T, StackError>> + Send + 'static,
    ) -> Result<T, StackError> {
        let permit = tokio::select! {
            () = self.shutdown.cancelled() => return Err(StackError::Cancelled),
            permit = self.operations.clone().acquire_owned() => permit.map_err(|_| StackError::Cancelled)?,
        };
        let (send, receive) = tokio::sync::oneshot::channel();
        if !self.tasks.spawn(
            name,
            Box::pin(async move {
                let _permit = permit;
                if let Err(Err(error)) = send.send(operation.await) {
                    return Err(error);
                }
                Ok(())
            }),
        ) {
            return Err(StackError::Cancelled);
        }
        receive.await.map_err(|_| StackError::Cancelled)?
    }
}
