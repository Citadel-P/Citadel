use citadel_bindings::ExternalReference;
use uuid::Uuid;

#[test]
fn remote_keys_are_exact_and_paths_are_unambiguous() {
    let credential_id = Uuid::from_u128(1);
    let inf = |folder: &str, key: &str| {
        ExternalReference::Infisical {
            credential_id,
            folder: folder.into(),
            key: key.into(),
        }
        .normalized()
    };
    assert_ne!(inf("/", "Key").unwrap(), inf("/", "KEY").unwrap());
    assert_eq!(inf("/a/b", "key").unwrap().path(), Some("/a/b"));
    for folder in [
        "", "relative", "/a//b", "/a/", "/./b", "/a/../b", "/%2e", "/folder ",
    ] {
        assert!(inf(folder, "KEY").is_err());
    }
    for key in ["a/b", " leading", "..", "a%2fb", "trailing ", ""] {
        assert!(inf("/", key).is_err());
    }
    for key in [
        "KEY,OTHER",
        "",
        " KEY",
        "DOPPLER_PROJECT",
        "DOPPLER_CONFIG",
        "DOPPLER_ENVIRONMENT",
    ] {
        assert!(
            ExternalReference::Doppler {
                credential_id,
                key: key.into()
            }
            .normalized()
            .is_err()
        );
    }
}
