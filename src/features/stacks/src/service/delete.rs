use super::*;
impl StackService {
    pub async fn delete(
        &self,
        actor: ActorId,
        administrator: bool,
        ids: &[Uuid],
    ) -> Result<(), StackError> {
        if ids.is_empty() || ids.len() > 100 {
            return Err(validation("Between 1 and 100 Stack IDs are required."));
        }
        let mut unique = ids.to_vec();
        unique.sort_unstable();
        unique.dedup();
        let claims = self
            .store
            .claim_delete(actor, administrator, &unique)
            .await?;
        let cancellation = self.shutdown.child_token();
        for (index, claim) in claims.iter().enumerate() {
            if !claim.platform_offline {
                let outcome = tokio::time::timeout(
                    self.timeout.min(Duration::from_secs(120)),
                    self.runtime.delete(claim, &cancellation),
                )
                .await;
                match outcome {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        let pending = claims[index..]
                            .iter()
                            .map(|claim| claim.stack_id)
                            .collect::<Vec<_>>();
                        self.store.release_delete(&pending).await?;
                        return Err(super::apply::caller_error(
                            error,
                            self.store.as_ref(),
                            actor,
                            administrator,
                            claim.platform_id,
                        )
                        .await);
                    }
                    Err(_) => {
                        let unstarted = claims[index + 1..]
                            .iter()
                            .map(|claim| claim.stack_id)
                            .collect::<Vec<_>>();
                        if !unstarted.is_empty() {
                            self.store.release_delete(&unstarted).await?;
                        }
                        return Err(StackError::Runtime(
                        "Timed out while removing Stack runtime resources. Citadel will reconcile the claimed deletion.".to_owned(),
                    ));
                    }
                }
            }
            self.store
                .complete_delete(actor, std::slice::from_ref(claim))
                .await?;
            self.notifier.changed(claim.stack_id, "deleted");
        }
        Ok(())
    }
}
