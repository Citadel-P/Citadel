use citadel_credentials::{Material, Method, Scope};

#[test]
fn infisical_requires_exact_https_scope_and_both_login_fields() {
    let mut scope = Scope {
        method: Method::Infisical,
        destination: "https://identity.test/Team/".into(),
        project: Some("payments".into()),
        environment: Some("prod".into()),
        config: None,
        mount_path: None,
    };
    scope.normalize().unwrap();
    assert_eq!(scope.destination, "https://identity.test/Team");
    let stored = scope.clone();
    scope.normalize().unwrap();
    assert_eq!(scope.destination, stored.destination);
    let mut material = Material {
        username: None,
        secret: "fixture".into(),
    };
    assert!(scope.validate_material(&material).is_err());
    material.username = Some("identity".into());
    scope.validate_material(&material).unwrap();
    for raw in [
        "http://private",
        "https://user@private",
        "https://private/api/",
        "https://private/path/../escape",
        "https://private/%2F",
        "https://private/prefix<test>",
        "https://private:/prefix",
        "https://private//prefix",
        "https://private?query",
        "https://private#fragment",
    ] {
        scope.destination = raw.into();
        assert!(scope.normalize().is_err());
    }
}

#[test]
fn doppler_requires_config_service_token_and_fixed_origin() {
    let mut scope = Scope {
        method: Method::Doppler,
        destination: "https://api.doppler.com".into(),
        project: Some("payments".into()),
        environment: None,
        config: Some("prod".into()),
        mount_path: None,
    };
    scope.normalize().unwrap();
    let mut material = Material {
        username: None,
        secret: "dp.st.prod.fixture".into(),
    };
    scope.validate_material(&material).unwrap();
    for invalid in [
        "dp.pt.fixture",
        "dp.ct.fixture",
        "dp.sa.fixture",
        "dp.st.",
        "dp.st.prod.",
        "dp.st.prod.a b",
    ] {
        material.secret = invalid.into();
        assert!(scope.validate_material(&material).is_err());
    }
    scope.destination.push_str(".example.test");
    assert!(scope.normalize().is_err());
}
