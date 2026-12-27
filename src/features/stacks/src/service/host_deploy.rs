use super::*;
use crate::host::*;

impl StackService {
    pub async fn host_attempts(
        &self,
        caller: SourceCaller,
        stack: Uuid,
    ) -> Result<Vec<HostAttempt>, StackError> {
        require_integration()?;
        self.store.host_sources()?.attempts(caller, stack).await
    }

    /// A lost HTTP response is ambiguous even if the request never reached
    /// Core. Status checks must never fall through to a fresh claim.
    pub async fn host_deployment_status(
        &self,
        caller: SourceCaller,
        request: DeployRequest,
    ) -> Result<DeployReview, StackError> {
        require_integration()?;
        if request.operation.is_nil()
            || request.review.is_none_or(|id| id.is_nil())
            || request.rollback.is_some_and(|id| id.is_nil())
        {
            return Err(StackError::Forbidden);
        }
        self.store
            .host_sources()?
            .deployment_status(caller, request)
            .await?
            .ok_or(StackError::NotFound)
    }

    pub async fn host_deployment(
        &self,
        caller: SourceCaller,
        request: DeployRequest,
    ) -> Result<DeployReview, StackError> {
        require_integration()?;
        if request.operation.is_nil()
            || request.review.is_some_and(|id| id.is_nil())
            || request.rollback.is_some_and(|id| id.is_nil())
        {
            return Err(StackError::Forbidden);
        }
        let stack = request.stack;
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        let Some(StackSpec::Host(selection)) = &current.spec else {
            return Err(StackError::Forbidden);
        };
        let platform = current.platform_id.ok_or(StackError::NotFound)?;
        let host = self.store.host_sources()?;
        let action = SourceAction::Deploy(stack, request.rollback.is_some());
        if let Some(result) = host.deployment_status(caller, request).await? {
            return Ok(result);
        }
        let target = host.authorize_source(caller, platform, action).await?;
        self.check_host_receipts(stack, &target).await?;
        let runtime = self.runtime.host_sources()?;
        let cancel = self.shutdown.child_token();
        let source = if let Some(release) = request.rollback {
            let snapshot = host
                .snapshot(caller, target.clone(), stack, release)
                .await?;
            runtime.frozen(&target, snapshot, cancel.clone()).await
        } else {
            runtime
                .inspect_project(
                    &target,
                    selection,
                    ProjectInspection::Review,
                    cancel.clone(),
                )
                .await
        };
        if host.authorize_source(caller, platform, action).await? != target {
            return Err(StackError::ProjectIdentityChanged);
        }
        let source = source?;
        if !caller.administrator && source.binds.iter().any(|b| b.effective) {
            return Err(StackError::Conflict(
                "Deploying this Stack requires administrator authorization for host binds.".into(),
            ));
        }
        let slot = self
            .operations
            .clone()
            .try_acquire_owned()
            .map_err(|_| StackError::Conflict("Stack execution is busy.".into()))?;
        let store = self.store.clone();
        let runtime = self.runtime.clone();
        let bindings = self.bindings.clone();
        let notifier = self.notifier.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        if !self.tasks.spawn(
            "stack.host.deploy",
            Box::pin(async move {
                let _slot = slot;
                let response = async {
                    let host = store.host_sources()?;
                    let runtime = runtime.host_sources()?;
                    match host.deploy(caller, target, request, source).await? {
                        Deployment::Review(review) => Ok(review),
                        Deployment::Claimed(claim) => {
                            let prepare = async {
                                // Check the installed resources and the normalized workload before
                                // contacting a provider. The executor repeats admission after resolution.
                                runtime.admit_deployment(&claim, &cancel).await?;
                                let mut values = HostValues::default();
                                if !claim.links.is_empty() {
                                    // Admission can outlive a session or grant. Recheck
                                    // before provider access as well as before dispatch.
                                    host.check_deployment_claim(&claim).await?;
                                    let resolved =
                                        bindings.resolve(stack, &[], &claim.links, None).await?;
                                    if resolved.evidence.revisions
                                        != claim.binding_evidence.revisions
                                        || resolved.entries.len() != claim.links.len()
                                    {
                                        return Err(StackError::ProjectIdentityChanged);
                                    }
                                    for entry in &resolved.entries {
                                        if !claim.links.iter().any(|link| {
                                            link.name == entry.name
                                                && entry.secret == link.secret_ref.is_some()
                                        }) || values
                                            .0
                                            .insert(entry.name.clone(), entry.value.to_string())
                                            .is_some()
                                        {
                                            return Err(StackError::ProjectIdentityChanged);
                                        }
                                    }
                                    bindings.verify(stack, &claim.binding_evidence).await?;
                                }
                                if cancel.is_cancelled() {
                                    return Err(StackError::Cancelled);
                                }
                                let mut permit = host.deploy_permit(&claim).await?;
                                permit.values = values;
                                Ok::<_, StackError>(permit)
                            };
                            let mut outcome = match tokio::time::timeout(
                                Duration::from_secs(30),
                                prepare,
                            )
                            .await
                            {
                                Ok(Ok(permit)) => runtime
                                    .launch(&claim, permit, cancel.clone())
                                    .await
                                    .unwrap_or(DeploymentResult::Unknown),
                                _ => DeploymentResult::Rejected,
                            };
                            // A commit acknowledgement can be lost. Prefer a durable
                            // receipt, otherwise recheck without replaying Compose or
                            // resolving credentials. A lost proof stays lost.
                            let mut retries = 0;
                            let settled = loop {
                                if retries > 0 {
                                    if let Ok(Some(receipt)) =
                                        host.deployment_status(caller, request).await
                                        && receipt.outcome.as_deref() != Some("In progress")
                                    {
                                        break receipt;
                                    }
                                    if let DeploymentResult::Finished {
                                        verified, observed, ..
                                    } = &mut outcome
                                        && *verified
                                    {
                                        *verified = tokio::time::timeout(
                                            Duration::from_secs(25),
                                            runtime.frozen(
                                                &claim.target,
                                                claim.private_snapshot()?,
                                                cancel.child_token(),
                                            ),
                                        )
                                        .await
                                        .is_ok_and(|result| {
                                            result.is_ok_and(|source| {
                                                source.project.as_ref() == Some(observed.as_ref())
                                            })
                                        });
                                    }
                                }
                                match host.settle_deployment(&claim, outcome.clone()).await {
                                    Err(StackError::Storage(_)) if retries < 2 => {
                                        retries += 1;
                                        tokio::time::sleep(Duration::from_millis(100 * retries))
                                            .await;
                                    }
                                    result => break result?,
                                }
                            };
                            notifier.changed(stack, "updated");
                            Ok(settled)
                        }
                    }
                }
                .await;
                let _ = tx.send(response);
                Ok(())
            }),
        ) {
            return Err(StackError::Cancelled);
        }
        rx.await.map_err(|_| StackError::Cancelled)?
    }
}

impl StackService {
    pub async fn recover_host_attempt(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        attempt: Uuid,
        review: Option<Uuid>,
    ) -> Result<Option<Uuid>, StackError> {
        require_integration()?;
        if !caller.administrator || attempt.is_nil() {
            return Err(StackError::Forbidden);
        }
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        let Some(StackSpec::Host(selection)) = current.spec.as_ref().cloned() else {
            return Err(StackError::Forbidden);
        };
        let host = self.store.host_sources()?;
        let target = host
            .authorize_source(
                caller,
                current.platform_id.ok_or(StackError::NotFound)?,
                SourceAction::Change(stack),
            )
            .await?;
        let observed = self
            .runtime
            .host_sources()?
            .inventory(&target, &selection, self.shutdown.child_token())
            .await?;
        let pending = host
            .recover_attempt(caller, target, stack, attempt, observed, review)
            .await?;
        if pending.is_none() {
            self.notifier.changed(stack, "updated");
        }
        Ok(pending)
    }
}
