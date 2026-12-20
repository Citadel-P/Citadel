use super::identity::invalid;
use crate::config::EdgeConfig;
use std::{io, time::Duration};
use tokio::io::AsyncReadExt;
use tonic::transport::{ClientTlsConfig, Endpoint};

pub(super) async fn endpoint(config: &EdgeConfig) -> io::Result<Endpoint> {
    let mut endpoint = Endpoint::from_shared(config.core_url.to_string())
        .map_err(|_| invalid("Invalid Core endpoint"))?
        .connect_timeout(Duration::from_secs(10))
        .http2_keep_alive_interval(Duration::from_secs(30))
        .keep_alive_timeout(Duration::from_secs(10))
        .keep_alive_while_idle(true);
    if config.core_url.scheme() == "https" {
        let mut tls = ClientTlsConfig::new().with_native_roots();
        // The URI includes brackets for IPv6. Rustls verifies the bare IP.
        if let Some(url::Host::Ipv6(address)) = config.core_url.host() {
            tls = tls.domain_name(address.to_string());
        }
        if let Some(path) = &config.core_ca_path {
            const MAX_CA_BYTES: usize = 1024 * 1024;
            let mut pem = Vec::new();
            let read_error = |_| invalid("Could not read CITADEL_EDGE_CORE_CA_CERTIFICATE_PATH");
            tokio::fs::File::open(path)
                .await
                .map_err(read_error)?
                .take(MAX_CA_BYTES as u64 + 1)
                .read_to_end(&mut pem)
                .await
                .map_err(read_error)?;
            if pem.len() > MAX_CA_BYTES {
                return Err(invalid("Core CA bundle exceeds 1 MiB"));
            }
            if pem
                .split(|&b| b == b'\n')
                .any(|line| line.trim_ascii().ends_with(b"PRIVATE KEY-----"))
            {
                return Err(invalid("Core CA bundle must not include private keys"));
            }
            use rustls::pki_types::{CertificateDer, pem::PemObject};
            let mut roots = rustls::RootCertStore::empty();
            for cert in CertificateDer::pem_slice_iter(&pem) {
                let cert = cert.map_err(|_| invalid("Invalid Core CA certificate PEM"))?;
                roots
                    .add(cert)
                    .map_err(|_| invalid("Invalid Core CA certificate"))?;
            }
            if roots.is_empty() {
                return Err(invalid("Core CA file contains no certificates"));
            }
            tls = tls.trust_anchors(roots.roots);
        }
        endpoint = endpoint
            .tls_config(tls)
            .map_err(|_| invalid("Could not configure Core TLS"))?;
    }
    Ok(endpoint)
}
