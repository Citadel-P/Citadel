use super::*;

impl NewRegistry {
    pub fn validate(&mut self) -> Result<(), RegistryError> {
        validate_name_identifier(&self.name, "Registry")?;
        self.name = self.name.trim().to_owned();
        validate_description(self.description.as_deref())?;
        let kind = registry_type(&self.configuration)?;
        let fields = self.configuration.as_object().ok_or_else(invalid)?;
        if fields
            .keys()
            .any(|k| !matches!(k.as_str(), "$type" | "nameSpace" | "ownerKind"))
        {
            return Err(invalid());
        }
        match kind.as_str() {
            "DockerHub" => {
                if self.credential_id.is_none() {
                    return Err(invalid());
                }
                self.registry_host = "docker.io".into();
            }
            "GitHub" => {
                if !matches!(
                    self.configuration["ownerKind"].as_str(),
                    Some("User" | "Organization")
                ) {
                    return Err(invalid());
                }
                self.registry_host = "ghcr.io".into();
            }
            _ => {
                self.registry_host =
                    citadel_credentials::registry_authority(self.registry_host.trim())
                        .map_err(|_| invalid())?
            }
        }
        if kind != "Custom" || fields.contains_key("nameSpace") {
            let ns = self.configuration["nameSpace"]
                .as_str()
                .ok_or_else(invalid)?;
            if ns.len() > 255
                || ns.split('/').any(|p| {
                    p.is_empty()
                        || p == "."
                        || p == ".."
                        || !p
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                })
                || kind != "Custom" && ns.contains('/')
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

pub fn validate_name_identifier(name: &str, resource: &str) -> Result<(), RegistryError> {
    let name = name.trim();
    if !(3..=64).contains(&name.len())
        || !name
            .bytes()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, b'-' | b'_'))
    {
        return Err(RegistryError::Validation(format!(
            "{resource} name must contain 3 to 64 letters, numbers, hyphens, or underscores."
        )));
    }
    Ok(())
}

fn invalid() -> RegistryError {
    RegistryError::Validation("Invalid Registry provider, destination or authentication.".into())
}
pub fn registry_type(configuration: &Value) -> Result<String, RegistryError> {
    configuration["$type"]
        .as_str()
        .filter(|s| matches!(*s, "Custom" | "DockerHub" | "GitHub"))
        .map(str::to_owned)
        .ok_or_else(invalid)
}

pub fn validate_description(description: Option<&str>) -> Result<(), RegistryError> {
    if description.is_some_and(|value| value.chars().count() > 600) {
        return Err(RegistryError::Validation(
            "Description cannot exceed 600 characters.".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_validation_normalizes_known_hosts_and_rejects_untyped_credentials() {
        let mut docker_hub = NewRegistry {
            credential_id: Some(Uuid::now_v7()),
            checked_revision: None,
            name: " Docker-Hub ".into(),
            registry_host: "ignored.example".into(),
            status: RegistryStatus::Active,
            configuration: serde_json::json!({
                "$type":"DockerHub",
                "nameSpace":"user"
            }),
            description: None,
            tag_ids: Vec::new(),
        };
        docker_hub.validate().unwrap();
        assert_eq!(docker_hub.name, "Docker-Hub");
        assert_eq!(docker_hub.registry_host, "docker.io");

        docker_hub.configuration = serde_json::json!({"Username":"user"});
        assert!(docker_hub.validate().is_err());
    }
}
