use super::*;

impl StackProgressItem {
    /// Only a remedy rendered from a known rule may bypass free-text redaction.
    /// The prefix includes the service name and may already be masked by an Agent.
    pub fn redact_message(&mut self, secrets: &[String]) {
        self.message = self.message.take().map(|message| {
            if matches!(
                self.event_type,
                StackApplyEventType::PolicyFinding | StackApplyEventType::CommandCompleted
            ) && let Some(remedy) = self
                .policy_rule
                .as_ref()
                .and_then(crate::StackPolicyRule::remedy)
            {
                let suffix = format!(": {}.", remedy.trim_end_matches('.'));
                if let Some(prefix) = message.strip_suffix(&suffix) {
                    return format!("{}{suffix}", redact(prefix.to_owned(), secrets));
                }
            }
            redact(message, secrets)
        });
    }
}

impl StackProgress {
    pub fn new(
        sender: mpsc::Sender<StackProgressItem>,
        secrets: Vec<String>,
        cancellation: CancellationToken,
    ) -> Self {
        Self {
            apply: None,
            sender,
            secrets,
            cancellation,
        }
    }

    pub async fn send(&self, mut item: StackProgressItem) {
        // Core sends its own terminal receipt after saving the release outcome.
        if self.apply.is_some() && item.event_type == StackApplyEventType::CommandCompleted {
            return;
        }
        item.redact_message(&self.secrets);
        if item.event_type == StackApplyEventType::PolicyFinding
            && let (Some(claim), Some(reason)) = (&self.apply, item.message.as_deref())
            && let Err(error) = claim
                .store
                .record_apply_finding(claim.stack, claim.release, claim.version, reason)
                .await
        {
            tracing::warn!(stack_id=%claim.stack, %error, "Could not checkpoint Stack policy finding");
        }
        tokio::select! {
            biased;
            () = self.cancellation.cancelled() => {},
            _ = self.sender.send(item) => {},
        }
    }
}

pub(super) const fn state_action_status(action: StackAction) -> StackReleaseStatus {
    match action {
        StackAction::Start | StackAction::Resume | StackAction::Restart => {
            StackReleaseStatus::Healthy
        }
        StackAction::Stop => StackReleaseStatus::Stopped,
        StackAction::Pause => StackReleaseStatus::Paused,
    }
}

pub(super) fn resolve_environment(
    model: &ComposeModel,
    resolved: &ResolvedStackBindings,
) -> Result<(Vec<String>, Vec<String>), StackError> {
    let mut values = BTreeMap::new();
    for binding in &resolved.entries {
        values.insert(binding.name.to_ascii_lowercase(), binding);
    }
    let mut environment = Vec::with_capacity(model.variables.len());
    let mut redactions = Vec::new();
    for name in &model.variables {
        let Some(binding) = values.get(&name.to_ascii_lowercase()) else {
            if model.optional_variables.contains(name) {
                continue;
            }
            return Err(validation(&format!(
                "Stack references undefined Citadel variable or secret '{name}'."
            )));
        };
        environment.push(format!("{name}={}", binding.value.as_str()));
        if binding.secret {
            redactions.push(binding.value.to_string());
        }
    }
    Ok((environment, redactions))
}

pub(super) fn redact(mut message: String, secrets: &[String]) -> String {
    for value in secrets.iter().filter(|value| !value.is_empty()) {
        message = message.replace(value, "********");
    }
    message
}

pub(super) fn redact_runtime_messages(result: &mut StackRuntimeResult, secrets: &[String]) {
    for item in &mut result.messages {
        item.redact_message(secrets);
        item.severity = item
            .severity
            .take()
            .map(|severity| redact(severity, secrets));
    }
}

pub(super) fn orchestration(
    platform_type: &citadel_platforms::PlatformKind,
) -> StackOrchestrationMode {
    match platform_type {
        citadel_platforms::PlatformKind::Docker => StackOrchestrationMode::DockerCompose,
        citadel_platforms::PlatformKind::DockerSwarm => StackOrchestrationMode::DockerSwarm,
    }
}

pub(super) fn drift_project_name(id: Uuid, name: &str, spec: Option<&StackSpec>) -> String {
    spec.and_then(|spec| spec.common().project_name.clone())
        .unwrap_or_else(|| crate::normalize_project_name(name, id))
}

#[must_use]
pub fn import_runtime_fingerprint(claim: &StackImportClaim) -> String {
    compose_digest(&[
        claim.platform_id.to_string(),
        claim.project_name.clone(),
        claim
            .orphaned_owner_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
        format!("{:?}", claim.import_kind),
        claim.service_names.join("\n"),
        claim.runtime_fingerprint.clone(),
    ])
}
