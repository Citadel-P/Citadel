use super::*;
impl StackService {
    pub async fn detach(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        version: i64,
        confirmation: String,
    ) -> Result<(), StackError> {
        let service = self.clone();
        self.run_control("stack.detach", async move {
            service
                .store
                .detach(actor, administrator, id, version, confirmation)
                .await?;
            service.notifier.changed(id, "deleted");
            Ok(())
        })
        .await
    }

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
        let service = self.clone();
        self.run_control("stack.delete", async move {
            service.delete_batch(actor, administrator, &unique).await
        })
        .await
    }

    async fn delete_batch(
        &self,
        actor: ActorId,
        administrator: bool,
        ids: &[Uuid],
    ) -> Result<(), StackError> {
        let claims = self.store.claim_delete(actor, administrator, ids).await?;
        for claim in &claims {
            self.notifier.changed(claim.stack_id, "processing");
        }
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
                        self.release_delete(&pending).await?;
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
                            self.release_delete(&unstarted).await?;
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

    async fn release_delete(&self, ids: &[Uuid]) -> Result<(), StackError> {
        self.store.release_delete(ids).await?;
        for &id in ids {
            self.notifier.changed(id, "deleteRecovered");
        }
        Ok(())
    }

    pub async fn change_state(
        &self,
        actor: ActorId,
        administrator: bool,
        ids: &[Uuid],
        action: StackAction,
    ) -> Result<citadel_platforms::containers::ContainerActionOutcome, StackError> {
        let ids = ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if ids.is_empty() || ids.len() > 100 {
            return Err(validation("Between 1 and 100 Stack IDs are required."));
        }
        let service = self.clone();
        self.run_control("stack.state", async move {
            service
                .change_batch_state(actor, administrator, &ids, action)
                .await
        })
        .await
    }

    async fn change_batch_state(
        &self,
        actor: ActorId,
        administrator: bool,
        ids: &[Uuid],
        action: StackAction,
    ) -> Result<citadel_platforms::containers::ContainerActionOutcome, StackError> {
        let claims = self
            .store
            .claim_state(actor, administrator, ids, action)
            .await?;
        self.execute_state(actor, action, claims).await
    }

    /// The native worker owns an accepted mutation even after the workflow stops waiting.
    /// No available slot leaves the step unclaimed for the next dispatch turn.
    pub async fn change_state_workflow(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        action: StackAction,
        version: i64,
        node: (Uuid, i32),
    ) -> Result<bool, StackError> {
        if self.shutdown.is_cancelled() {
            return Ok(false);
        }
        let Ok(permit) = self.operations.clone().try_acquire_owned() else {
            return Ok(false);
        };
        let claims = self
            .store
            .claim_workflow_state(actor, administrator, id, action, version, node)
            .await?;
        let service = self.clone();
        let fallback = claims.clone();
        if !self.tasks.spawn(
            "stack.state",
            Box::pin(async move {
                let _permit = permit;
                service
                    .execute_state(actor, action, claims)
                    .await
                    .map(|_| ())
            }),
        ) {
            self.release_state(&fallback, None).await?;
        }
        Ok(true)
    }

    async fn execute_state(
        &self,
        actor: ActorId,
        action: StackAction,
        claims: Vec<crate::StackStateClaim>,
    ) -> Result<citadel_platforms::containers::ContainerActionOutcome, StackError> {
        for claim in &claims {
            self.notifier.changed(claim.stack_id, "processing");
        }
        let cancellation = self.shutdown.child_token();
        let operation_id = claims
            .first()
            .and_then(|claim| claim.operation_id)
            .ok_or_else(|| StackError::Conflict("The Stack operation claim is missing.".into()))?;
        let mut members = Vec::with_capacity(claims.len());
        for claim in &claims {
            let result = tokio::time::timeout(
                self.timeout.min(Duration::from_secs(120)),
                self.runtime
                    .prepare_state(claim, action, operation_id, &cancellation),
            )
            .await
            .unwrap_or_else(|_| {
                Err(StackError::RuntimeRejected(
                    "Stack preflight timed out.".into(),
                ))
            });
            match result {
                Ok(ids) => members.push(ids),
                Err(error) => {
                    let rejection = match &error {
                        StackError::RuntimeRejected(reason) => Some(crate::StackStateRejection {
                            stack_id: claim.stack_id,
                            action,
                            reason,
                        }),
                        _ => None,
                    };
                    self.release_state(&claims, rejection).await?;
                    return Err(error);
                }
            }
        }
        for (index, claim) in claims.iter().enumerate() {
            let deadline = tokio::time::Instant::now() + self.timeout.min(Duration::from_secs(120));
            let outcome = tokio::time::timeout_at(
                deadline,
                self.runtime.change_state(
                    claim.platform_id,
                    &members[index],
                    action,
                    deadline,
                    &cancellation,
                ),
            )
            .await;
            match outcome {
                Ok(Ok(container_ids)) => {
                    self.store
                        .complete_state(
                            actor,
                            claim,
                            state_action_status(action),
                            &container_ids,
                            crate::StackStateOutcome::Completed,
                        )
                        .await?;
                    self.notifier.changed(claim.stack_id, "stateChanged");
                }
                Ok(Err(StackError::PartialState(reason))) => {
                    self.release_state(&claims[index + 1..], None).await?;
                    let observed = tokio::time::timeout_at(
                        deadline,
                        self.runtime.runtime_snapshot(
                            claim.platform_id,
                            &claim.project_name,
                            orchestration(&claim.platform_type),
                            &cancellation,
                        ),
                    )
                    .await;
                    let status = observed
                        .ok()
                        .and_then(Result::ok)
                        .and_then(|snapshot| stable_runtime_status(&snapshot))
                        .unwrap_or(StackReleaseStatus::Unknown);
                    let outcome = format!(
                        "{reason} Workload status after the command: {}.",
                        status.as_str()
                    );
                    self.store
                        .complete_state(
                            actor,
                            claim,
                            status,
                            &[],
                            crate::StackStateOutcome::Failed(&outcome),
                        )
                        .await?;
                    self.notifier.changed(claim.stack_id, "stateReconciled");
                    return Err(batch_state_error(
                        StackError::PartialState(reason),
                        &claims,
                        index,
                        false,
                    ));
                }
                Ok(Err(error)) => {
                    let ambiguous = matches!(error, StackError::Runtime(_) | StackError::Cancelled);
                    let release_from = if ambiguous { index + 1 } else { index };
                    if release_from < claims.len() {
                        let rejection = match &error {
                            StackError::RuntimeRejected(reason) => {
                                Some(crate::StackStateRejection {
                                    stack_id: claim.stack_id,
                                    action,
                                    reason,
                                })
                            }
                            _ => None,
                        };
                        self.release_state(&claims[release_from..], rejection)
                            .await?;
                    }
                    return Err(batch_state_error(error, &claims, index, ambiguous));
                }
                Err(_) => {
                    if index + 1 < claims.len() {
                        self.release_state(&claims[index + 1..], None).await?;
                    }
                    return Err(batch_state_error(StackError::Runtime(
                        "The Stack state operation timed out. Citadel will reconcile its runtime outcome."
                            .to_owned(),
                    ), &claims, index, true));
                }
            }
        }
        Ok(citadel_platforms::containers::ContainerActionOutcome {
            operation_id,
            findings: members
                .into_iter()
                .flat_map(|member| member.findings)
                .collect(),
        })
    }

    async fn release_state(
        &self,
        claims: &[crate::StackStateClaim],
        rejection: Option<crate::StackStateRejection<'_>>,
    ) -> Result<(), StackError> {
        self.store.release_state(claims, rejection).await?;
        for claim in claims {
            self.notifier.changed(claim.stack_id, "stateChanged");
        }
        Ok(())
    }
}

fn batch_state_error(
    error: StackError,
    claims: &[crate::StackStateClaim],
    index: usize,
    ambiguous: bool,
) -> StackError {
    if claims.len() == 1 {
        return error;
    }
    let status = if ambiguous {
        "has an unconfirmed outcome. Citadel will reconcile it"
    } else {
        "failed"
    };
    let mut message = format!(
        "{index} of {} Stack commands completed. The command for Stack {} {status}. Remaining commands skipped: {}.",
        claims.len(),
        claims[index].name,
        claims.len() - index - 1
    );
    if let StackError::RuntimeRejected(reason) | StackError::PartialState(reason) = error {
        message.push(' ');
        message.push_str(&reason);
    }
    StackError::Conflict(message)
}
