use super::*;
pub(super) fn referenced_binding_names(
    environment: &[String],
) -> Result<Vec<String>, DeploymentError> {
    citadel_primitives::environment::referenced_names(environment)
        .map_err(DeploymentError::Validation)
}

pub(super) struct ResolvedDeploymentEnvironment {
    pub(super) values: Vec<String>,
    pub(super) snapshots: Vec<DeploymentBindingSnapshot>,
    pub(super) redaction_values: Vec<String>,
}

pub(super) fn build_environment(
    configured: &[String],
    referenced: &[String],
    resolved: &ResolvedDeploymentBindings,
) -> Result<ResolvedDeploymentEnvironment, DeploymentError> {
    let selected = resolved
        .entries
        .iter()
        .filter(|entry| {
            referenced
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&entry.name))
        })
        .collect::<Vec<_>>();
    let output = citadel_primitives::environment::render(
        configured,
        selected
            .iter()
            .map(|entry| (entry.name.as_str(), entry.value.as_str())),
    )
    .map_err(DeploymentError::Validation)?;
    let snapshots = selected
        .iter()
        .map(|entry| entry.snapshot.clone())
        .collect();
    let redaction_values = selected
        .iter()
        .filter(|entry| entry.secret)
        .map(|entry| entry.value.to_string())
        .collect();
    Ok(ResolvedDeploymentEnvironment {
        values: output,
        snapshots,
        redaction_values,
    })
}

pub(super) fn binding_message(resolved: &ResolvedDeploymentBindings) -> String {
    let variables = resolved
        .entries
        .iter()
        .filter(|entry| !entry.secret)
        .count();
    let secrets = resolved.entries.iter().filter(|entry| entry.secret).count();
    if variables == 0 && secrets == 0 {
        "No Citadel variables or secrets were referenced by this Deployment.".to_owned()
    } else {
        format!("Injected {variables} Citadel variable(s) and {secrets} secret(s).")
    }
}

pub(super) fn redact_message(message: &mut String, values: &[String]) {
    for value in values.iter().filter(|value| !value.is_empty()) {
        *message = message.replace(value, "********");
    }
}

pub(super) fn redact_error(mut error: DeploymentError, values: &[String]) -> DeploymentError {
    // Redact the underlying detail, preserving the error kind and its one prefix.
    // Formatting and rewrapping a Runtime error duplicates its display prefix.
    match &mut error {
        DeploymentError::Validation(message)
        | DeploymentError::FieldValidation { message, .. }
        | DeploymentError::Conflict(message)
        | DeploymentError::Runtime(message)
        | DeploymentError::Storage(message) => redact_message(message, values),
        DeploymentError::NotFound
        | DeploymentError::Forbidden
        | DeploymentError::LicenseRequired(_)
        | DeploymentError::Cancelled => {}
    }
    error
}
