use citadel_primitives::PatchField;
impl crate::RegistryPatch {
    pub fn apply_to(&self, old: &crate::RegistryDetails) -> crate::NewRegistry {
        crate::NewRegistry {
            name: self.name.clone().unwrap_or_else(|| old.name.clone()),
            description: self.description.merge_optional(old.description.as_ref()),
            status: self.status.unwrap_or(old.status),
            registry_host: self
                .registry_host
                .clone()
                .unwrap_or_else(|| old.registry_host.clone()),
            credential_id: self
                .credential_id
                .merge_optional(old.credential_id.as_ref()),
            configuration: match &self.configuration {
                PatchField::Missing => old.configuration.clone(),
                PatchField::Null => serde_json::Value::Null,
                PatchField::Value(v) => v.clone(),
            },
            checked_revision: self.checked_revision,
            tag_ids: self
                .tag_ids
                .clone()
                .unwrap_or_else(|| old.tags.iter().map(|t| t.id).collect()),
        }
    }
}
