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

pub(super) fn redact(mut message: String, values: &[String]) -> String {
    for value in values.iter().filter(|value| !value.is_empty()) {
        message = message.replace(value, "********");
    }
    message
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
