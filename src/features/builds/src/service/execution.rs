use super::*;
use crate::runs::logs;

impl BuildService {
    pub async fn workflow_project(&self, id: Uuid) -> Result<BuildProject, BuildError> {
        let project = self.store.get(id).await?;
        if !project.enabled {
            return Err(BuildError::Conflict("Build Project is disabled.".into()));
        }
        // Workflows checks the actual trigger at admission and dispatch.
        self.ensure_builder_entitlements(&project).await?;
        Ok(project)
    }

    pub async fn queue_workflow(
        &self,
        actor: ActorId,
        id: Uuid,
        revision: i64,
        step: (Uuid, i32),
    ) -> Result<(), BuildError> {
        let project = self.workflow_project(id).await?;
        if project.row_version != revision {
            return Err(BuildError::Conflict("Build Project changed.".into()));
        }
        self.store
            .enqueue_workflow(actor, id, revision, step)
            .await?;
        self.changed(BuildChange::ProjectRuns(id));
        Ok(())
    }

    pub async fn next_retry_at(&self) -> Result<Option<chrono::DateTime<chrono::Utc>>, BuildError> {
        self.store.next_retry_at().await
    }

    pub async fn process_one(&self, shutdown: &CancellationToken) -> Result<bool, BuildError> {
        let preparation = tokio::select! {
            () = shutdown.cancelled() => return Ok(false),
            permit = self.preparation.clone().acquire_owned() => permit.map_err(|_| BuildError::Conflict("Build preparation is closed.".into()))?,
        };
        let Some(claim) = self.claim_next().await? else {
            return Ok(false);
        };
        self.execute_claim(claim, preparation, shutdown).await?;
        Ok(true)
    }

    pub async fn execute_claim(
        &self,
        claim: BuildClaim,
        preparation: tokio::sync::OwnedSemaphorePermit,
        shutdown: &CancellationToken,
    ) -> Result<(), BuildError> {
        let cancellation = shutdown.child_token();
        self.active
            .lock()
            .map_err(|_| BuildError::Storage("Build cancellation state is poisoned.".to_owned()))?
            .insert(claim.run.id, cancellation.clone());
        let active = ActiveRun {
            entries: &self.active,
            id: claim.run.id,
        };
        let logs = logs::PersistedBuildLogs::new(
            self.store.clone(),
            claim.run.id,
            claim.attempt_id,
            self.on_log.clone(),
        );
        let execution = async {
            let access = if claim.community_workflow {
                self.ensure_builder_entitlements(&claim.project).await
            } else {
                self.ensure_execution_entitlements(&claim.project, &claim.run.trigger)
                    .await
            };
            if let Err(error) = access {
                return BuildExecutionResult {
                    status: crate::BuildRunStatus::Failed,
                    exit_code: None,
                    image_digest: None,
                    resolved_commit_sha: None,
                    image_references: vec![],
                    error_code: Some("build.entitlement".into()),
                    error_message: Some(error.to_string()),
                    logs: vec![],
                };
            }
            self.executor
                .execute_with_preparation(&claim, &logs, &cancellation, Some(preparation))
                .await
        };
        tokio::pin!(execution);
        let result = tokio::select! {
            result = &mut execution => result,
            () = tokio::time::sleep(std::time::Duration::from_secs(claim.run.timeout_seconds as u64)) => {
                cancellation.cancel();
                // Executors must observe cancellation and finish child cleanup before the
                // claim is persisted as terminal. This prevents detached Docker/Git work.
                let _ = execution.await;
                BuildExecutionResult {
                    status: crate::BuildRunStatus::TimedOut,
                    exit_code: None,
                    image_digest: None,
                    resolved_commit_sha: None,
                    image_references: vec![],
                    error_code: Some("build.timeout".to_owned()),
                    error_message: Some("Build Run exceeded its configured timeout.".to_owned()),
                    logs: vec![BuildLog {
                        stream: "stderr".to_owned(),
                        message: "Build Run exceeded its configured timeout.".to_owned(),
                    }],
                }
            }
        };
        drop(active);
        let observation = if self.alerts.is_some()
            && matches!(
                result.status,
                crate::BuildRunStatus::Failed | crate::BuildRunStatus::TimedOut
            ) {
            Some({
                let message = result
                    .error_message
                    .as_deref()
                    .unwrap_or("Build Run failed.");
                AlertObservation {
                    alert_type: "BuildRunFailed".to_owned(),
                    info: serde_json::json!({
                        "RunId": claim.run.id,
                        "Trigger": claim.run.trigger,
                        "Status": result.status,
                        "ExitCode": result.exit_code,
                        "ErrorMessage": message,
                        "HumanMessage": message,
                    }),
                    resource_id: claim.project.id,
                    resource_name: claim.project.name.clone(),
                    resource_type: "Build".to_owned(),
                    deduplication_component: claim.run.id.to_string(),
                    observed_at: Utc::now(),
                    value: None,
                    matched: true,
                }
            })
        } else {
            None
        };
        let confirmed = citadel_execution::persist_completion(
            claim.run.id,
            shutdown,
            |e| matches!(e, BuildError::Storage(_)),
            || async {
                if self
                    .store
                    .finish(&claim, &result, observation.as_ref())
                    .await?
                {
                    return Ok(true);
                }
                // A no-op is definitive: the guarded transaction checked currentrunid.
                // Readback distinguishes a committed/later terminal result from an
                // obsolete, still nonterminal claim; neither may be overwritten.
                match self.store.get_run(claim.run.id).await {
                    Ok(run) => Ok(run.status.is_terminal()
                        || (result.status == crate::BuildRunStatus::Queued
                            && run.status == crate::BuildRunStatus::Queued
                            && run.resolved_commit_sha == result.resolved_commit_sha)),
                    Err(BuildError::NotFound) => Ok(false),
                    Err(error) => Err(error),
                }
            },
        )
        .await?;
        if confirmed == Some(true) {
            self.changed(BuildChange::ProjectRuns(claim.project.id));
        }
        Ok(())
    }

    pub async fn cancel(&self, id: Uuid) -> Result<(), BuildError> {
        if let Some(token) = self
            .active
            .lock()
            .map_err(|_| BuildError::Storage("Build cancellation state is poisoned.".to_owned()))?
            .get(&id)
            .cloned()
        {
            token.cancel();
            return Ok(());
        }
        if self.store.cancel_queued(id).await? {
            Ok(())
        } else {
            Err(BuildError::Conflict("Build Run is not active.".to_owned()))
        }
    }
}

// Local cancellation bookkeeping is not the durable claim or executor reservation.
// Remove it even if the controller future is dropped; recovery still owns the run.
struct ActiveRun<'a> {
    entries: &'a std::sync::Mutex<std::collections::HashMap<Uuid, CancellationToken>>,
    id: Uuid,
}
impl Drop for ActiveRun<'_> {
    fn drop(&mut self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(&self.id);
        }
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;

    #[tokio::test]
    async fn abandoned_controller_removes_only_its_local_cancellation_entry() {
        let entries = std::sync::Mutex::new(std::collections::HashMap::new());
        let other = Uuid::now_v7();
        entries
            .lock()
            .unwrap()
            .insert(other, CancellationToken::new());
        for _ in 0..8 {
            let id = Uuid::now_v7();
            let entered = tokio::sync::Notify::new();
            {
                let controller = async {
                    entries.lock().unwrap().insert(id, CancellationToken::new());
                    let _active = ActiveRun {
                        entries: &entries,
                        id,
                    };
                    entered.notify_one();
                    std::future::pending::<()>().await;
                };
                tokio::pin!(controller);
                tokio::select! {
                    () = &mut controller => unreachable!(),
                    () = entered.notified() => {},
                }
                assert_eq!(entries.lock().unwrap().len(), 2);
            }
            let entries = entries.lock().unwrap();
            assert_eq!(entries.len(), 1);
            assert!(!entries[&other].is_cancelled());
        }
    }
}
