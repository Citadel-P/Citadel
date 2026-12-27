use super::*;
use crate::host::*;
use citadel_platforms::containers::ContainerActionOutcome;

impl StackService {
    pub async fn change_host_state(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        action: StackAction,
    ) -> Result<ContainerActionOutcome, StackError> {
        require_integration()?;
        let (platform, selection) = self
            .host_selection(caller, stack)
            .await?
            .ok_or(StackError::Forbidden)?;
        let target = self
            .store
            .host_sources()?
            .authorize_source(caller, platform, SourceAction::Control(stack))
            .await?;
        let permit = self.reserve_operation_capacity()?;
        let service = self.clone();
        self.run_operation("stack.state", permit, async move {
            service
                .execute_approved_state(caller, stack, action, target, selection)
                .await
        })
        .await
    }

    // A linked project's release status does not identify which containers
    // are owned. Each member needs a fresh permit immediately before dispatch.
    async fn execute_approved_state(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        action: StackAction,
        target: Target,
        selection: HostSpec,
    ) -> Result<ContainerActionOutcome, StackError> {
        let cancel = self.shutdown.child_token();
        let repository = self.store.host_sources()?;
        let runtime = self.runtime.host_sources()?;
        let boot = runtime
            .inventory(&target, &selection, cancel.child_token())
            .await?
            .boot;
        let claim = repository
            .claim_control(caller, stack, target, action, boot)
            .await?;
        let mut completed = 0;
        let mut uncertain = false;
        let result = async {
            let prepared = runtime.prepare_control(&claim, &cancel).await?;
            if prepared.ids.iter().ne(claim.batch.members.keys()) {
                return Err(StackError::ProjectIdentityChanged);
            }
            for index in 0..prepared.ids.len() {
                if cancel.is_cancelled() {
                    return Err(StackError::Cancelled);
                }
                let permit = repository.permit_control(&claim, index).await?;
                uncertain = true;
                let changed = runtime
                    .control(&claim.target, permit, cancel.child_token())
                    .await?;
                uncertain = false;
                if !changed {
                    return Err(StackError::ProjectIdentityChanged);
                }
                completed += 1;
            }
            Ok(ContainerActionOutcome {
                operation_id: claim.operation,
                findings: prepared.findings,
            })
        }
        .await;
        repository
            .finish_control(&claim, completed, uncertain)
            .await?;
        self.notifier.changed(stack, "stateChanged");
        if result.is_err() && (completed > 0 || uncertain) {
            let total = claim.batch.members.len();
            return Err(StackError::PartialState(format!(
                "Verified {completed} of {total} approved containers. Check the current state before continuing."
            )));
        }
        result
    }

    pub async fn change_state(
        &self,
        actor: ActorId,
        administrator: bool,
        ids: &[Uuid],
        action: StackAction,
    ) -> Result<ContainerActionOutcome, StackError> {
        let ids = ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if ids.is_empty() || ids.len() > 100 {
            return Err(validation("Between 1 and 100 Stack IDs are required."));
        }
        let permit = self
            .operations
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| StackError::Cancelled)?;
        let service = self.clone();
        self.run_operation("stack.state", permit, async move {
            service
                .execute_state(actor, administrator, &ids, action)
                .await
        })
        .await
    }

    async fn execute_state(
        &self,
        actor: ActorId,
        administrator: bool,
        ids: &[Uuid],
        action: StackAction,
    ) -> Result<ContainerActionOutcome, StackError> {
        let claims = self
            .store
            .claim_state(actor, administrator, ids, action)
            .await?;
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
        Ok(ContainerActionOutcome {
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
