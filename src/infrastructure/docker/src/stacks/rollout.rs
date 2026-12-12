use super::*;
use std::time::Duration;

// Keep only recognized, fixed explanations outside the command future. A
// timeout drops the command and its raw buffers, but not the last diagnostic.
#[derive(Default)]
pub(super) struct Diagnostics {
    pub(super) stdout: Option<&'static str>,
    pub(super) stderr: Option<&'static str>,
    timed_out: bool,
}

impl Diagnostics {
    pub(super) async fn run(
        &mut self,
        command: Command,
        cancellation: &CancellationToken,
        progress: Option<&citadel_stacks::StackProgress>,
        timeout: Option<Duration>,
    ) -> Result<StackRuntimeResult, StackError> {
        let process = collect_process(command, cancellation, progress, self);
        let result = match timeout {
            None => process.await?,
            Some(limit) => match tokio::time::timeout(limit, process).await {
                Ok(result) => result?,
                Err(_) => {
                    self.timed_out = true;
                    return Ok(StackRuntimeResult {
                        status: StackReleaseStatus::Failed,
                        messages: vec![],
                    });
                }
            },
        };
        // A later hook can fail independently of a successful Docker command.
        if result.status == StackReleaseStatus::Healthy {
            *self = Self::default();
        }
        Ok(result)
    }

    pub(super) async fn report(
        self,
        result: &mut StackRuntimeResult,
        progress: Option<&citadel_stacks::StackProgress>,
    ) {
        let reason = self.stderr.or(self.stdout);
        let message = if self.timed_out {
            format!(
                "Swarm deployment timed out after 5 minutes. {}",
                reason.unwrap_or("Check the service tasks and node availability in Swarm.")
            )
        } else if let Some(reason) = reason {
            reason.into()
        } else {
            return;
        };
        let item = StackProgressItem::system(format!("Error: {message}"));
        if let Some(progress) = progress {
            progress.send(item.clone()).await;
        }
        result.messages.push(item);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn swarm_timeout_reports_only_the_known_failure() {
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg("echo 'no suitable node (insufficient resources on private-node)' >&2; exec sleep 60")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut diagnostics = Diagnostics::default();
        let mut result = diagnostics
            .run(
                command,
                &CancellationToken::new(),
                None,
                Some(Duration::from_secs(1)),
            )
            .await
            .unwrap();
        diagnostics.report(&mut result, None).await;
        assert_eq!(result.status, StackReleaseStatus::Failed);
        let message = result.messages[0].error_detail().unwrap();
        assert!(message.contains("timed out") && message.contains("insufficient resources"));
        assert!(!message.contains("private-node"));
    }
}
