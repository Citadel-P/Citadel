use std::path::PathBuf;

/// Run one TLS fixture per process. With only this group available a successful
/// handshake cannot silently fall back to classical key exchange.
pub fn install_hybrid_if_requested() -> bool {
    let Some(mode) = std::env::var_os("CITADEL_TEST_HYBRID_TLS") else {
        return false;
    };
    assert_eq!(mode, "1", "set CITADEL_TEST_HYBRID_TLS=1 or leave it unset");
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768];
    let group = provider.kx_groups[0].name();
    provider
        .install_default()
        .expect("run the TLS fixture alone with --exact");
    eprintln!("Test TLS provider AWS-LC, only allowed group {group:?}");
    true
}

pub struct Certificates(pub PathBuf);
impl Certificates {
    pub fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("citadel-agent-tls-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir(&directory).unwrap();
        let fixture = Self(directory);
        let result = std::process::Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=DNS:localhost",
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-keyout",
                "key.pem",
                "-out",
                "cert.pem",
            ])
            .current_dir(&fixture.0)
            .output()
            .expect("openssl is required for TLS tests");
        assert!(result.status.success(), "certificate generation failed");
        fixture
    }
}
impl Drop for Certificates {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
