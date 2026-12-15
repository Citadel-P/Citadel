//! Check S3 from the admitted execution host before starting a long snapshot.
use super::*;

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

impl ResticOperation<'_> {
    // Config contains repository metadata. Never publish its contents as progress.
    fn quiet_probe(&self) -> Self {
        Self {
            progress: None,
            ..self.clone()
        }
    }

    pub(super) async fn probe_repository(
        &self,
        repository: &BackupRepository,
        target: Option<(&AgentExecutionClient, Uuid)>,
        cancellation: &CancellationToken,
    ) -> Result<(), String> {
        let probe = self.quiet_probe();
        let result = if let Some((agent, platform)) = target {
            probe
                .run_agent_repository_admitted(
                    agent,
                    platform,
                    repository,
                    vec!["cat".into(), "config".into()],
                    PROBE_TIMEOUT,
                    cancellation,
                )
                .await
                .map(|_| ())
        } else {
            let name = format!("citadel-backup-check-{}", Uuid::now_v7().simple());
            let (mut args, env) = self.base_args(&name, repository).await?;
            args.extend([
                self.executor.image.clone().into(),
                "cat".into(),
                "config".into(),
            ]);
            let result = probe.execute(args, env, PROBE_TIMEOUT, cancellation).await;
            self.cleanup(&name).await?;
            result.map(|_| ())
        };
        result.map_err(|error| probe_failure(&error, cancellation))
    }

    pub(super) async fn probe_system_repository(
        &self,
        repository: &OsString,
        environment: &[(OsString, OsString)],
        cancellation: &CancellationToken,
    ) -> Result<(), String> {
        let mut request = ProcessRequest::new(self.executor.restic.clone())
            .args([
                OsString::from("-r"),
                repository.clone(),
                "cat".into(),
                "config".into(),
            ])
            .limits(ProcessLimits {
                timeout: PROBE_TIMEOUT,
                maximum_stdout_bytes: self.executor.maximum_output,
                maximum_stderr_bytes: self.executor.maximum_output,
                output_limit_policy: OutputLimitPolicy::Truncate,
            });
        for (key, value) in environment {
            request = request.env(key, value);
        }
        let output = self
            .quiet_probe()
            .run_observed(request, cancellation)
            .await
            .map_err(|error| probe_failure(&error.to_string(), cancellation))?;
        if output.succeeded() {
            Ok(())
        } else {
            Err(probe_failure(
                &String::from_utf8_lossy(&output.stderr),
                cancellation,
            ))
        }
    }
}

fn probe_failure(error: &str, cancellation: &CancellationToken) -> String {
    if cancellation.is_cancelled() {
        return "Backup cancelled while checking the repository.".into();
    }
    let lower = error.to_ascii_lowercase();
    if lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("deadline exceeded")
    {
        return "The S3 repository check timed out. Make sure the storage service is running and reachable from the backup host, then validate the repository before retrying.".into();
    }
    if lower.contains("connection refused")
        || lower.contains("no such host")
        || lower.contains("network is unreachable")
    {
        return "The backup host could not reach the S3 repository. Check the endpoint, DNS and network access, then validate the repository before retrying.".into();
    }
    if lower.contains("access denied")
        || lower.contains("accessdenied")
        || lower.contains("invalidaccesskeyid")
        || lower.contains("signaturedoesnotmatch")
    {
        return "S3 denied access to the repository. Check the access keys and bucket permissions, then validate the repository before retrying.".into();
    }
    if lower.contains("repository does not exist") {
        return "No Restic repository was found. Check the S3 bucket and prefix. Initialize the repository only if this is a new destination.".into();
    }
    if lower.contains("wrong password") {
        return "Restic could not unlock the repository. Check its password and validate the repository before retrying.".into();
    }
    // Restic errors can include the repository URL or a response from the
    // storage provider. Do not copy arbitrary server output into Activities.
    "Could not read the S3 repository configuration. Check the backup host and validate the repository before retrying.".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_unreachable_storage_from_missing_repositories_and_cancellation() {
        let token = CancellationToken::new();
        let timeout = citadel_execution::ProcessError::Timeout(PROBE_TIMEOUT).to_string();
        let message = probe_failure(&timeout, &token);
        assert!(message.contains("timed out") && message.contains("storage service is running"));
        for (error, hint) in [
            ("AccessDenied", "bucket permissions"),
            ("Fatal: repository does not exist", "bucket and prefix"),
            ("wrong password or no key found", "password"),
        ] {
            assert!(probe_failure(error, &token).contains(hint));
        }
        let redacted = redact("Fatal: wrong password or no key found. Sensitive details");
        assert!(!redacted.contains("Sensitive details"));
        assert!(probe_failure(&redacted, &token).contains("unlock"));
        let unknown = probe_failure("unexpected response: private-url", &token);
        assert!(!unknown.contains("private-url"));
        token.cancel();
        assert!(probe_failure(&timeout, &token).contains("cancelled"));
    }
}
