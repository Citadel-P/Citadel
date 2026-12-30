use rustls::crypto::{CryptoProvider, aws_lc_rs};
use std::sync::Arc;

/// Install before database admission, HTTP clients or listeners can select a provider.
pub fn install_provider() -> Result<(), &'static str> {
    aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "Rustls provider already installed before Citadel TLS initialization")
}

/// Embedded listeners can bypass service startup. Reuse an embedding host's
/// provider or initialize once before Rustls builds a server configuration.
pub fn ensure_provider() -> std::io::Result<Arc<CryptoProvider>> {
    if CryptoProvider::get_default().is_none() {
        // A concurrent initializer can win. Always use the installed provider.
        let _ = install_provider();
    }
    CryptoProvider::get_default()
        .cloned()
        .ok_or_else(|| std::io::Error::other("Rustls provider unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::NamedGroup;

    #[test]
    fn embedded_initialization_is_repeatable_but_late_service_selection_fails() {
        let provider = ensure_provider().unwrap();
        assert!(Arc::ptr_eq(&provider, &ensure_provider().unwrap()));
        assert!(install_provider().is_err());
    }

    #[test]
    fn hybrid_is_preferred_with_classical_fallback() {
        let groups = aws_lc_rs::default_provider().kx_groups;
        assert_eq!(groups[0].name(), NamedGroup::X25519MLKEM768);
        assert!(
            groups
                .iter()
                .any(|group| group.name() == NamedGroup::X25519)
        );
    }
}
