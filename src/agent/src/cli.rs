//! Local container liveness probe; independent of Core and Docker availability.
use crate::app::AgentError;
use crate::config::{AgentConfig, AgentMode};
use std::time::Duration;

pub async fn healthcheck() -> Result<(), AgentError> {
    let config = AgentConfig::from_environment()?;
    let tls = matches!(config.mode, AgentMode::Direct(ref direct) if direct.tls.is_some());
    let mut client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2));
    if let AgentMode::Direct(direct) = &config.mode
        && let Some(tls) = &direct.tls
    {
        // Trust the installed chain for this loopback probe. Its public DNS name
        // need not include the loopback IP; outbound Core TLS is unchanged.
        let certificate = std::fs::read(&tls.certificate_path)?;
        client = client
            .tls_certs_only(reqwest::Certificate::from_pem_bundle(&certificate)?)
            .tls_danger_accept_invalid_hostnames(true);
    }
    let client = client.build()?;
    let scheme = if tls { "https" } else { "http" };
    let response = client
        .get(format!("{scheme}://127.0.0.1:{}/health", config.port))
        .send()
        .await?
        .error_for_status()?;
    if response.status() != reqwest::StatusCode::OK
        || response.json::<serde_json::Value>().await?["Status"] != "Healthy"
    {
        return Err("Agent health response is not healthy".into());
    }
    Ok(())
}

pub fn direct_key(path: &std::path::Path) -> std::io::Result<citadel_agent_auth::SigningKey> {
    use std::io::{Error, Read};
    let mut file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(Error::other("Direct key must be owner-only"));
        }
    }
    if !meta.is_file() || meta.len() != 32 {
        return Err(Error::other("Expected 32-byte Direct identity"));
    }
    let mut root = zeroize::Zeroizing::new([0; 32]);
    file.read_exact(root.as_mut())?;
    citadel_agent_auth::SigningKey::from_bytes(&root).map_err(Error::other)
}

/// Generate a fresh identity without replacing an installed key.
pub fn init_direct_key(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut seed = zeroize::Zeroizing::new([0; 32]);
    getrandom::fill(seed.as_mut())
        .map_err(|_| std::io::Error::other("Direct key generation failed"))?;
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.write(true).create_new(true).open(path)?;
    file.write_all(seed.as_ref())?;
    file.sync_all()
}
