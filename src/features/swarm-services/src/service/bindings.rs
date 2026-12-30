use super::*;

pub(super) fn normalize_name(value: &mut String) -> Result<(), SwarmServiceError> {
    *value = value.trim().to_owned();
    if value.is_empty() || value.len() > 100 {
        return Err(validation(
            "Service name must contain between 1 and 100 characters.",
        ));
    }
    Ok(())
}
pub(super) fn normalize_description(value: &mut Option<String>) -> Result<(), SwarmServiceError> {
    *value = citadel_primitives::normalization::optional_text(value.take());
    if value
        .as_ref()
        .is_some_and(|description| description.len() > 500)
    {
        return Err(validation(
            "Service description cannot exceed 500 characters.",
        ));
    }
    Ok(())
}
pub(super) fn referenced_binding_names(
    environment: &[String],
) -> Result<Vec<String>, SwarmServiceError> {
    citadel_primitives::environment::referenced_names(environment)
        .map_err(SwarmServiceError::Validation)
}

pub(super) use citadel_primitives::redaction::redact_message as redact;

pub(super) async fn resolve_environment(
    bindings: &dyn SwarmServiceBindingResolverPort,
    claim: &mut ServiceOperationClaim,
    cancel: &CancellationToken,
) -> Result<(zeroize::Zeroizing<Vec<String>>, String), SwarmServiceError> {
    let referenced = referenced_binding_names(&claim.spec.environment)?;
    let links = citadel_primitives::config_file::links(&claim.spec.config_files)
        .map_err(SwarmServiceError::Validation)?;
    let resolved = bindings
        .resolve(claim.id, &referenced, &links, Some(claim.row_version))
        .await?;
    if !links.is_empty() {
        let variables = resolved
            .entries
            .iter()
            .filter(|e| !e.secret)
            .map(|e| (e.name.to_ascii_lowercase(), e.value.as_str()))
            .collect();
        citadel_primitives::config_file::render(claim.id, &mut claim.spec.config_files, &variables)
            .map_err(SwarmServiceError::Validation)?;
    }
    let selected = resolved
        .entries
        .iter()
        .filter(|entry| {
            referenced
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&entry.name))
        })
        .collect::<Vec<_>>();
    let mut environment = zeroize::Zeroizing::new(
        citadel_primitives::environment::render(
            &claim.spec.environment,
            selected
                .iter()
                .map(|entry| (entry.name.as_str(), entry.value.as_str())),
        )
        .map_err(SwarmServiceError::Validation)?,
    );
    let mut redaction_values = zeroize::Zeroizing::new(
        selected
            .iter()
            .filter(|entry| entry.secret)
            .map(|entry| entry.value.to_string())
            .collect::<Vec<_>>(),
    );
    let mut message = String::new();
    if !selected.is_empty() {
        let secrets = redaction_values.len();
        let variables = selected.len() - secrets;
        message = format!("Injected {variables} Citadel variable(s) and {secrets} secret(s).");
    }

    // Resolve only the dispatch copy. Encrypted dotenv values are literal and
    // must not be interpreted by the ordinary binding renderer.
    let encrypted = if let Some(file) = claim.spec.sops.take() {
        Some(
            file.resolve(
                bindings.sops()?,
                None,
                citadel_bindings::sops::SopsSource::SwarmService(claim.platform_id),
                &environment,
                cancel,
            )
            .await
            .map_err(SwarmServiceError::from_sops)?,
        )
    } else {
        None
    };
    bindings.verify(claim.id, &resolved.evidence).await?;
    if let Some(file) = encrypted {
        file.evidence
            .verify(bindings.sops()?)
            .await
            .map_err(SwarmServiceError::from_sops)?;
        if !message.is_empty() {
            message.push(' ');
        }
        message.push_str(&file.summary());
        file.inject(&mut environment, &mut redaction_values);
        claim
            .spec
            .labels
            .insert(citadel_primitives::SOPS_ENV_LABEL.into(), "true".into());
    } else if message.is_empty() {
        message = "No Citadel variables or secrets were referenced by this Service.".to_owned();
    }
    claim.spec.environment = std::mem::take(&mut *environment);
    Ok((redaction_values, message))
}

pub(super) fn validation(message: &str) -> SwarmServiceError {
    SwarmServiceError::Validation(message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_normalization_retains_service_specific_limits() {
        let mut name = " web service ".to_owned();
        normalize_name(&mut name).unwrap();
        assert_eq!(name, "web service");
        assert!(normalize_name(&mut "a".repeat(101)).is_err());
        let mut description = Some(" \t ".to_owned());
        normalize_description(&mut description).unwrap();
        assert_eq!(description, None);
        assert!(normalize_description(&mut Some("é".repeat(250))).is_ok());
        assert!(normalize_description(&mut Some("é".repeat(251))).is_err());
    }
}
