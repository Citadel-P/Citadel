use super::*;

#[test]
fn deployment_activities_compare_sops_changes_without_disclosing_binding_details() {
    use serde_json::json;
    let mut spec = json!({"Sops":{
        "Path":"demo.env","Revision":"abc","Sealed":"private",
        "CredentialId":Uuid::now_v7(),"MaterialRevision":1
    }});
    let current = snapshot(Uuid::now_v7(), "app", Uuid::now_v7(), None, spec.clone());
    let previous = |spec: &Value| {
        apply_result(Some(spec.clone()), None, None, &[])
            .unwrap()
            .previous_spec
            .unwrap()
    };
    let marker = current.spec["Sops"]["BindingRevision"].as_str().unwrap();
    assert_ne!(marker, spec["Sops"]["CredentialId"].as_str().unwrap());
    assert_eq!(
        current.spec,
        json!({"Sops":{"Revision":"abc","Connected":true,"BindingRevision":marker}})
    );
    assert_eq!(previous(&spec), current.spec);
    spec["Sops"]["CredentialId"] = json!(Uuid::now_v7());
    let rebound = previous(&spec);
    assert_ne!(rebound, current.spec);
    spec["Sops"]["MaterialRevision"] = json!(2);
    assert_ne!(previous(&spec), rebound);
    spec["Sops"]["CredentialId"] = Value::Null;
    assert_eq!(
        previous(&spec),
        json!({"Sops":{"Revision":"abc","Connected":false,"BindingRevision":null}})
    );
}

#[test]
fn permission_decoding_rejects_invalid_hierarchy_and_preserves_admin() {
    assert!(decode_permission(false, 7, 63).is_err());
    assert!(decode_permission(false, 3, 4).is_err());
    assert_eq!(
        decode_permission(true, 0, 0).unwrap(),
        EffectivePermission::Administrator
    );
}

#[test]
fn duplicate_names_remain_bounded() {
    let name = duplicate_name(&"x".repeat(80), "copy-100");
    assert!(name.len() <= 64);
    assert!(name.ends_with("-copy-100"));
}

#[test]
fn only_host_bind_mounts_emit_warning() {
    assert!(has_likely_host_bind(Some(&["./data:/data".to_owned()])));
    assert!(has_likely_host_bind(Some(&["/srv/data:/data".to_owned()])));
    assert!(!has_likely_host_bind(Some(&["named:/data".to_owned()])));
}
