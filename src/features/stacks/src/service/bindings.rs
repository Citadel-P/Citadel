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
    source: &crate::StackApplySource,
) -> Result<(Vec<String>, Vec<String>), StackError> {
    let mut values = BTreeMap::new();
    for binding in &resolved.entries {
        values.insert(binding.name.to_ascii_lowercase(), binding);
    }
    let mut environment = Vec::with_capacity(model.variables.len());
    let mut redactions = resolved
        .entries
        .iter()
        .filter(|entry| entry.secret)
        .map(|entry| entry.value.to_string())
        .collect::<Vec<_>>();
    redactions.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut selected = BTreeSet::new();
    let mut remaining = 12 * 1024 * 1024usize;
    // The executor renders the captured Host files with native Compose, including
    // its built-in variables and dotenv grammar. Only overlay resolved bindings.
    // Git and Web Editor still check project keys after SOPS decryption. A
    // service-only env_file cannot satisfy Compose interpolation.
    let native = source.host.is_some() && source.private_environment;
    for path in &source.env_file_paths {
        let file = source
            .files
            .iter()
            .find(|f| f.relative_path == *path)
            .ok_or_else(|| validation(&format!("Missing Compose environment file '{path}'.")))?;
        if native {
            continue;
        }
        remaining = remaining
            .checked_sub(file.content.len())
            .ok_or_else(crate::environment::invalid)?;
        let text = std::str::from_utf8(&file.content).map_err(|_| crate::environment::invalid())?;
        let entries = crate::environment::parse(text, &mut remaining).map_err(|_| {
            validation(&format!(
                "Invalid assignment in Compose environment file '{path}'."
            ))
        })?;
        for entry in entries {
            if let Some((key, value)) = entry.split_once('=') {
                selected.insert(key.to_owned());
                if !source.private_environment && !value.is_empty() {
                    redactions.push(value.to_owned());
                }
            }
        }
    }
    for name in &model.variables {
        let Some(binding) = values.get(&name.to_ascii_lowercase()) else {
            if native || selected.contains(name) || model.optional_variables.contains(name) {
                continue;
            }
            return Err(validation(&format!(
                "Stack references undefined Citadel variable or secret '{name}'."
            )));
        };
        environment.push(format!("{name}={}", binding.value.as_str()));
    }
    Ok((environment, redactions))
}

pub(super) fn redact(mut message: String, secrets: &[String]) -> String {
    for value in secrets.iter().filter(|value| !value.is_empty()) {
        if message.contains(value) {
            if value.contains('*') || message.len() > 65536 {
                return "Sensitive output hidden.".into();
            }
            message = message.replace(value, "********");
        }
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

#[cfg(test)]
mod environment_tests {
    use super::*;
    #[test]
    fn only_project_files_satisfy_required_variables() {
        let mut source = crate::StackApplySource {
            host: None,
            files: vec![crate::StackSourceFile {
                relative_path: ".env".into(),
                content: b"TAG=test\r\n".to_vec(),
            }],
            compose_paths: vec![],
            env_file_paths: vec![],
            working_directory: ".".into(),
            resolved_commit_sha: None,
            labels_override_path: None,
            protected_dotenv: false,
            private_environment: true,
            generated_env_path: None,
            config_volumes: Default::default(),
        };
        let model =
            crate::parse_compose(
                &["services: {web: {image: 'caddy:${TAG:?sentinel}'}}".to_owned()],
            )
            .unwrap();
        let bindings = crate::ResolvedStackBindings {
            evidence: Default::default(),
            entries: vec![],
        };
        let error = resolve_environment(&model, &bindings, &source).unwrap_err();
        assert!(!error.to_string().contains("sentinel"));
        let protected = crate::parse_compose(&[
            "services: {web: {image: caddy, env_file: .env, environment: {VERSION: '${TAG}', MODE: '${MODE:-dev}'}}}".into(),
        ])
        .unwrap();
        let mut decrypted = source.clone();
        decrypted.protected_dotenv = true;
        let error = resolve_environment(&protected, &bindings, &decrypted).unwrap_err();
        assert!(error.to_string().contains("TAG"));
        decrypted.env_file_paths.push(".env".into());
        let (environment, redactions) =
            resolve_environment(&protected, &bindings, &decrypted).unwrap();
        assert!(environment.is_empty() && redactions.is_empty());
        let file_only = crate::ResolvedStackBindings {
            evidence: Default::default(),
            entries: vec![crate::StackBinding {
                name: "PRIVATE_KEY".into(),
                value: "sentinel".to_owned().into(),
                secret: true,
                snapshot: crate::ResourceBindingSnapshot {
                    name: "PRIVATE_KEY".into(),
                    scope: "Stack".into(),
                    kind: "Secret".into(),
                    value: "********".into(),
                    secret_id: None,
                    secret_delivery_mode: None,
                    target_path: None,
                },
            }],
        };
        let no_vars = crate::parse_compose(&["services: {web: {image: caddy}}".into()]).unwrap();
        let (environment, redactions) = resolve_environment(&no_vars, &file_only, &source).unwrap();
        assert!(environment.is_empty());
        assert_eq!(redact("x-sentinel-y".into(), &redactions), "x-********-y");
        source.env_file_paths.push(".env".into());
        assert!(
            resolve_environment(&model, &bindings, &source)
                .unwrap()
                .0
                .is_empty()
        );
        source.host = Some(Default::default());
        source.files[0].content = b"TAG: test\n".to_vec();
        let compose = crate::parse_compose(&[
            "services: {web: {image: 'nginx:${TAG}', hostname: '${COMPOSE_PROJECT_NAME}'}}".into(),
        ])
        .unwrap();
        assert!(
            resolve_environment(&compose, &bindings, &source)
                .unwrap()
                .0
                .is_empty()
        );
    }
}
