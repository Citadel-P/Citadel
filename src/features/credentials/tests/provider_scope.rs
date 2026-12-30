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

#[test]
fn sops_accepts_only_native_age_identities_without_a_destination() {
    let source = uuid::Uuid::now_v7();
    let mut scope = Scope {
        method: Method::SopsAge,
        destination: String::new(),
        project: None,
        environment: None,
        config: None,
        mount_path: None,
    };
    scope.normalize().unwrap();
    assert!(scope.method.is_private());
    assert!(!scope.method.is_secret_provider());
    assert!(citadel_credentials::validate_target(&scope, "SopsAge", "ghcr.io").is_err());
    assert!(citadel_credentials::git_remote("team/repo", Some(&scope), None).is_err());
    for destination in [
        format!("git:{source}"),
        format!("web:{source}"),
        format!("host:{source}:daemon-01:123:456"),
        format!("host:{source}"),
        format!("host:{source}:file/path:123:456"),
        format!("git:{source}/"),
        "web:".into(),
        "https://git.example".into(),
    ] {
        scope.destination = destination;
        assert!(scope.normalize().is_err());
    }
    scope.destination.clear();
    let encode = |prefix| {
        bech32::encode::<bech32::Bech32>(bech32::Hrp::parse(prefix).unwrap(), &[7; 32])
            .unwrap()
            .to_ascii_uppercase()
    };
    let classic = encode("AGE-SECRET-KEY-");
    let hybrid = encode("AGE-SECRET-KEY-PQ-");
    let mut material = Material {
        username: None,
        secret: format!("# first\r\n{classic}\r\n\r\n# second\n{hybrid}\n"),
    };
    scope.validate_material(&material).unwrap();
    material.username = Some("age".into());
    assert!(scope.validate_material(&material).is_err());
    material.username = None;
    for invalid in [
        "# comments only".into(),
        format!("{classic}\nssh-ed25519 invalid"),
        format!("{classic}\nAGE-SECRET-KEY-1INVALID"),
        format!("{hybrid}X"),
        encode("AGE-SECRET-KEY-1PLUGIN-"),
        format!("{classic}\n").repeat(33),
        format!("#{}\n{classic}", "a".repeat(65536)),
    ] {
        material.secret = invalid;
        assert!(scope.validate_material(&material).is_err());
    }
}
