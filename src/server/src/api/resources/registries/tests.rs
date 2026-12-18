use super::{
    examples,
    requests::{NewRegistry, RegistryPatch},
};
use serde_json::json;

#[test]
fn provider_examples_keep_login_out_of_settings() {
    for payload in [
        examples::dockerhub(),
        examples::github(),
        examples::custom(),
    ] {
        let request: NewRegistry = serde_json::from_value(payload.clone()).unwrap();
        let mut registry: citadel_registries::NewRegistry = request.into();
        registry.validate().unwrap();
        assert_eq!(registry.configuration, payload["configuration"]);
        for key in [
            "password",
            "userName",
            "pat",
            "authEnabled",
            "ghcrAuthEnabled",
            "secretAccessKey",
            "credentialId",
        ] {
            let mut invalid = payload.clone();
            invalid["configuration"][key] = json!("forbidden");
            assert!(serde_json::from_value::<NewRegistry>(invalid.clone()).is_err());
            assert!(
                serde_json::from_value::<RegistryPatch>(
                    json!({"configuration":invalid["configuration"]})
                )
                .is_err()
            );
        }
    }
}
#[test]
fn authentication_patch_distinguishes_omission_selection_and_detach() {
    use citadel_primitives::PatchField;
    for invalid in [
        json!({"authentication":{"kind":"Anonymous","credentialId":uuid::Uuid::now_v7()}}),
        json!({"authentication":null}),
        json!({"authentication":{"kind":"Credential"}}),
        json!({"credentialId":null}),
    ] {
        assert!(serde_json::from_value::<RegistryPatch>(invalid).is_err());
    }
    let patch = |v| {
        citadel_registries::RegistryPatch::from(serde_json::from_value::<RegistryPatch>(v).unwrap())
    };
    assert!(matches!(
        patch(json!({})).credential_id,
        PatchField::Missing
    ));
    assert!(matches!(
        patch(json!({"authentication":{"kind":"Anonymous"}})).credential_id,
        PatchField::Null
    ));
    assert!(matches!(
        patch(json!({"authentication":examples::dockerhub()["authentication"]})).credential_id,
        PatchField::Value(_)
    ));
}
