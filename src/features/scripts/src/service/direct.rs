use super::*;

impl ScriptService {
    pub fn subscribe_progress(&self) -> tokio::sync::broadcast::Receiver<ScriptProgress> {
        self.progress.subscribe()
    }

    pub async fn queue_workflow(
        &self,
        actor: ActorId,
        id: Uuid,
        version: i64,
        node: (Uuid, i32),
        inputs: crate::ScriptValues,
    ) -> Result<(), ScriptError> {
        let script = self
            .store
            .execution_specs(&[id])
            .await?
            .remove(&id)
            .ok_or(ScriptError::NotFound)?;
        if script.row_version != version {
            return Err(ScriptError::Conflict(
                "Script changed after workflow start.".into(),
            ));
        }
        if matches!(script.executor, ScriptExecutor::Automatic) {
            self.ensure_automated_operations().await?;
        }
        self.options.validate_execution(script.timeout_seconds)?;
        // The queue resolves defaults under the same lock as the pinned code.
        let args = Value::Object(inputs.into_iter().collect());
        self.store
            .enqueue_workflow(actor, id, version, node, &args)
            .await?;
        self.changed(Some(id));
        Ok(())
    }

    pub async fn run(
        self: &Arc<Self>,
        actor: ActorId,
        id: Uuid,
        trigger: &str,
        args: &Value,
        timeout_seconds: Option<i32>,
        draft: Option<&ScriptDraft>,
    ) -> Result<mpsc::Receiver<ScriptProgress>, ScriptError> {
        self.run_tracked(actor, id, trigger, args, timeout_seconds, draft)
            .await
            .map(|(_, receiver)| receiver)
    }

    pub async fn run_tracked(
        self: &Arc<Self>,
        actor: ActorId,
        id: Uuid,
        trigger: &str,
        args: &Value,
        timeout_seconds: Option<i32>,
        draft: Option<&ScriptDraft>,
    ) -> Result<(Uuid, mpsc::Receiver<ScriptProgress>), ScriptError> {
        if let Some(draft) = draft
            && (trigger != "Test" || draft.code.trim().is_empty() || draft.code.len() > 256 * 1024)
        {
            return Err(ScriptError::Validation(
                "Draft code is only accepted for tests and must contain between 1 byte and 256 KiB.".into(),
            ));
        }
        let script = self.store.get(id).await?;
        if matches!(script.executor, ScriptExecutor::Automatic) {
            self.ensure_automated_operations().await?;
        }
        let configured = timeout_seconds.unwrap_or(script.timeout_seconds);
        self.options.validate_execution(configured)?;
        let service = self.clone();
        let trigger = trigger.to_owned();
        let args = args.clone();
        let draft = draft.cloned();
        let (started, ready) = tokio::sync::oneshot::channel();
        // The process owns admission even if HTTP disappears during the commit.
        // Execution belongs to the queue workers, not to this progress viewer.
        if !self.tasks.spawn(
            "scripts.progress",
            Box::pin(async move {
                let mut updates = service.progress.subscribe();
                let mut changes = service.state_changed.subscribe();
                let run = match service
                    .store
                    .enqueue_with_draft(actor, id, &trigger, &args, timeout_seconds, draft.as_ref())
                    .await
                {
                    Ok(run) => run,
                    Err(error) => {
                        let _ = started.send(Err(error));
                        return Ok(());
                    }
                };
                service.changed(Some(id));
                let (sender, receiver) = mpsc::channel(16);
                let _ = sender.try_send(ScriptProgress::state(&run, ScriptRunStatus::Queued));
                let _ = started.send(Ok((run.id,receiver)));
                // A terminal database read also covers queued cancellation and a
                // completion that raced admission or overflowed the progress ring.
                let mut refresh = tokio::time::interval(Duration::from_secs(30));
                refresh.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        () = service.shutdown.cancelled() => break,
                        () = sender.closed() => break,
                        update = updates.recv() => match update {
                            Ok(item) if item.run_id == Some(run.id) => {
                                let terminal = item.status.is_some_and(is_terminal);
                                if terminal {
                                    let _ = tokio::time::timeout(Duration::from_secs(5), sender.send(item)).await;
                                    break;
                                }
                                // Slow viewers never backpressure execution.
                                let _ = sender.try_send(item);
                                continue;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {},
                            _ => continue,
                        },
                        _ = changes.changed() => {},
                        _ = refresh.tick() => {},
                    }
                    if is_terminal(service.store.run_status(id, run.id).await?) {
                        let current = service.store.get_run(id, run.id).await?;
                        let result = ScriptRunResult {
                            outputs: current.outputs,
                            status: current.status,
                            exit_code: current.exit_code,
                            logs: current.logs.unwrap_or_default(),
                            error: current.error_message,
                        };
                        let _ = tokio::time::timeout(Duration::from_secs(5), sender.send(ScriptProgress::completed(&run, &result))).await;
                        break;
                    }
                }
                Ok(())
            }),
        ) {
            return Err(ScriptError::Conflict("Server is shutting down.".into()));
        }
        ready
            .await
            .map_err(|_| ScriptError::Storage("Script admission was interrupted.".into()))?
    }
}

fn is_terminal(status: ScriptRunStatus) -> bool {
    !matches!(status, ScriptRunStatus::Queued | ScriptRunStatus::Running)
}
