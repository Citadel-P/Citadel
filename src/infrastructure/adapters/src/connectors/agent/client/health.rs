//! One authenticated, demand-driven stream per Direct target. Only a completed
//! probe returns the stream to the cache, so cancellation cannot leave stale replies.
use super::*;
use citadel_contracts::citadel::platforms::v1::CheckHealthResponse;

pub(super) type Cache = tokio::sync::Mutex<Option<Session>>;

pub(super) struct Session {
    requests: tokio::sync::mpsc::Sender<()>,
    replies: tonic::Streaming<CheckHealthResponse>,
    remaining: usize,
    pub(super) generation: Option<session::Generation>,
    signer: std::sync::Weak<SigningKey>,
    enrollment: Option<CancellationToken>,
}

impl AgentClient {
    async fn health_probe(&self) -> Result<(), RuntimeCapabilityError> {
        let mut slot = self.health.lock().await;
        if self.channel.retired() {
            return Err(disconnected());
        }
        let signer = self.signer.generation();
        let enrollment = self.signer.pin().map(|p| p.key.borrow().1.clone());
        let mut session = if let Some(session) = slot.take()
            && session.signer.ptr_eq(&signer)
            && !session
                .enrollment
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled)
            && !session
                .generation
                .as_ref()
                .is_some_and(session::Generation::stale)
            && !session.requests.is_closed()
        {
            session
                .requests
                .send(())
                .await
                .map_err(|_| disconnected())?;
            session
        } else {
            let (requests, mut receiver) = tokio::sync::mpsc::channel(1);
            let request = self
                .signer
                .sign(
                    (),
                    "/citadel.platforms.v1.PlatformService/StreamHealth",
                    None,
                )?
                .map(|()| {
                    async_stream::stream! {
                        yield ();
                        while receiver.recv().await.is_some() {
                            yield ();
                        }
                    }
                });
            let replies = self
                .platform_client()
                .stream_health(request)
                .await
                .map_err(normalize_status)?;
            Session {
                requests,
                generation: replies.extensions().get::<session::Generation>().cloned(),
                replies: replies.into_inner(),
                remaining: citadel_contracts::DIRECT_HEALTH_PROBES_PER_STREAM,
                signer,
                enrollment,
            }
        };
        let response = session
            .replies
            .message()
            .await
            .map_err(normalize_status)?
            .ok_or_else(disconnected)?;
        if self.channel.retired()
            || session
                .generation
                .as_ref()
                .is_some_and(session::Generation::stale)
            || !session.signer.ptr_eq(&self.signer.generation())
            || session
                .enrollment
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled)
        {
            return Err(disconnected());
        }
        if !response.healthy {
            return Err(RuntimeCapabilityError::new(
                RuntimeErrorKind::Unavailable,
                "Agent health check failed",
                true,
            ));
        }
        session.remaining -= 1;
        if session.remaining > 0 {
            let generation = session.generation.clone();
            *slot = Some(session);
            drop(slot);
            if let Some(generation) = generation {
                generation.health_cached(&self.health);
            }
        }
        Ok(())
    }
}

fn disconnected() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Unavailable,
        "Agent health stream disconnected",
        true,
    )
}

impl citadel_platforms::PlatformHealthPort for AgentClient {
    fn probe<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => Err(cancelled_error()),
                result = tokio::time::timeout(self.operation_timeout, self.health_probe()) =>
                    result.map_err(|_|timeout_error("checking Agent health"))?,
            }
        })
    }
}
