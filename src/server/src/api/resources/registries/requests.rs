use super::spec::RegistrySpec;
use crate::api::resources::credentials::requests::{
    Authentication, authentication_patch, reference,
};
use crate::api::resources::registries::views::RegistryStatus;
use citadel_primitives::PatchField;
use serde::Deserialize;
#[cfg(test)]
use serde_json::Value;
use uuid::Uuid;
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewRegistry {
    pub authentication: Authentication,
    pub name: String,
    /// Required for custom registry addresses; inferred for Docker Hub and GitHub.
    #[serde(default)]
    pub registry_host: String,
    #[schema(value_type = crate::api::resources::schema_models::registries::RegistryStatusSchema)]
    pub status: RegistryStatus,
    pub configuration: RegistrySpec,
    pub description: Option<String>,
    #[serde(default)]
    pub tag_ids: Vec<Uuid>,
}

impl From<NewRegistry> for citadel_registries::NewRegistry {
    fn from(value: NewRegistry) -> Self {
        Self {
            credential_id: value.authentication.id(),
            checked_revision: None,
            name: value.name,
            registry_host: value.registry_host,
            status: value.status,
            configuration: serde_json::to_value(value.configuration)
                .expect("registry settings serialize"),
            description: value.description,
            tag_ids: value.tag_ids,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistryPatch {
    pub row_version: Option<i64>,
    #[serde(default, deserialize_with = "authentication_patch")]
    #[schema(value_type=Authentication,required=false)]
    pub authentication: PatchField<Authentication>,
    pub name: Option<String>,
    pub registry_host: Option<String>,
    #[schema(value_type = Option<crate::api::resources::schema_models::registries::RegistryStatusSchema>)]
    pub status: Option<RegistryStatus>,
    #[serde(default)]
    #[schema(value_type = Option<RegistrySpec>, required = false)]
    pub configuration: PatchField<RegistrySpec>,
    #[serde(default)]
    #[schema(value_type = Option<String>, required = false)]
    pub description: PatchField<String>,
    pub tag_ids: Option<Vec<Uuid>>,
}

impl From<RegistryPatch> for citadel_registries::RegistryPatch {
    fn from(value: RegistryPatch) -> Self {
        Self {
            name: value.name,
            registry_host: value.registry_host,
            status: value.status,
            credential_id: reference(value.authentication),
            row_version: value.row_version,
            checked_revision: None,
            configuration: match value.configuration {
                PatchField::Missing => citadel_primitives::PatchField::Missing,
                PatchField::Null => citadel_primitives::PatchField::Null,
                PatchField::Value(value) => citadel_primitives::PatchField::Value(
                    serde_json::to_value(value).expect("registry patch serializes"),
                ),
            },
            description: value.description,
            tag_ids: value.tag_ids,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::resources::registries::examples;

    #[test]
    fn known_registry_hosts_are_inferred_when_omitted_from_requests() {
        for (mut payload, expected) in [
            (examples::dockerhub(), "docker.io"),
            (examples::github(), "ghcr.io"),
        ] {
            payload.as_object_mut().unwrap().remove("registryHost");
            let request: NewRegistry = serde_json::from_value(payload).unwrap();
            let mut input: citadel_registries::NewRegistry = request.into();
            input.validate().unwrap();
            assert_eq!(input.registry_host, expected);
        }
    }

    #[test]
    fn custom_registries_require_a_host() {
        let mut payload = examples::custom();
        payload.as_object_mut().unwrap().remove("registryHost");
        let request: NewRegistry = serde_json::from_value(payload).unwrap();
        let mut input: citadel_registries::NewRegistry = request.into();
        assert!(input.validate().is_err());
    }

    #[test]
    fn registry_request_schema_allows_an_omitted_host() {
        let schema =
            serde_json::to_value(<NewRegistry as utoipa::PartialSchema>::schema()).unwrap();
        assert!(
            !schema["required"]
                .as_array()
                .unwrap()
                .contains(&Value::from("registryHost"))
        );
    }
}
