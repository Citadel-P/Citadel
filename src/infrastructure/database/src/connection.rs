//! PostgreSQL transport settings shared by Core, migrations and recovery.
use sqlx::{
    ConnectOptions,
    postgres::{PgConnectOptions, PgSslMode},
};
use url::Url;

pub fn connection_options(database_url: &str) -> Result<PgConnectOptions, sqlx::Error> {
    let url = Url::parse(database_url).map_err(sqlx::Error::config)?;
    let tls = PostgresTls::from_url(&url)
        .map_err(|message| sqlx::Error::Configuration(message.into()))?;
    let mut options = PgConnectOptions::from_url(&url)?;
    // SQLx keeps URL brackets, but Rustls expects the bare IPv6 address.
    if let Some(url::Host::Ipv6(address)) = url.host()
        && Some(options.get_host()) == url.host_str()
    {
        options = options.host(&address.to_string());
    }
    // Before SQLx had a TLS backend its implicit "prefer" used plaintext.
    // Preserve that default only for SQLx. libpq keeps its own negotiation.
    if tls.mode.is_none() {
        return Ok(options.ssl_mode(PgSslMode::Disable));
    }
    // SQLx's verify-ca verifier needs a process default even before Core
    // starts its HTTP listener (including standalone migrations and restores).
    if matches!(options.get_ssl_mode(), PgSslMode::VerifyCa) {
        citadel_tls::ensure_provider().map_err(sqlx::Error::config)?;
    }
    Ok(options)
}

#[derive(Default)]
pub struct PostgresTls {
    pub mode: Option<String>,
    pub root_cert: Option<String>,
    pub client_cert: Option<String>,
    pub client_key: Option<String>,
}

impl PostgresTls {
    pub fn requires_tls(&self) -> bool {
        matches!(
            self.mode.as_deref(),
            Some("require" | "verify-ca" | "verify-full")
        )
    }

    pub fn from_url(url: &Url) -> Result<Self, &'static str> {
        let mut tls = Self::default();
        for (name, value) in url.query_pairs() {
            let field = match name.as_ref() {
                "sslmode" | "ssl-mode" => &mut tls.mode,
                "sslrootcert" | "ssl-root-cert" | "ssl-ca" => &mut tls.root_cert,
                "sslcert" | "ssl-cert" => &mut tls.client_cert,
                "sslkey" | "ssl-key" => &mut tls.client_key,
                _ if name.to_ascii_lowercase().starts_with("ssl") => {
                    return Err("unsupported PostgreSQL TLS option");
                }
                _ => continue,
            };
            if field.is_some() || value.trim().is_empty() || value.contains(['\0', '\n', '\r']) {
                return Err("invalid or duplicate PostgreSQL TLS option");
            }
            *field = Some(value.into_owned());
        }
        // SQLx also reads these libpq defaults. URL values take precedence.
        for (field, name) in [
            (&mut tls.mode, "PGSSLMODE"),
            (&mut tls.root_cert, "PGSSLROOTCERT"),
            (&mut tls.client_cert, "PGSSLCERT"),
            (&mut tls.client_key, "PGSSLKEY"),
        ] {
            if field.is_none()
                && let Some(value) = std::env::var_os(name)
            {
                *field = Some(
                    value
                        .into_string()
                        .map_err(|_| "invalid PostgreSQL TLS setting")?,
                );
            }
        }
        if let Some(mode) = &mut tls.mode {
            mode.make_ascii_lowercase();
            mode.parse::<PgSslMode>()
                .map_err(|_| "invalid PostgreSQL sslmode")?;
        }
        if tls.requires_tls()
            && (url
                .host_str()
                .is_none_or(|host| host.to_ascii_lowercase().starts_with("%2f"))
                || url
                    .query_pairs()
                    .any(|(key, _)| matches!(key.as_ref(), "host" | "hostaddr")))
        {
            return Err("PostgreSQL TLS requires a TCP host in the URL authority");
        }
        // libpq's system trust store is only available with verify-full.
        if tls.mode.as_deref() == Some("verify-ca") && tls.root_cert.is_none() {
            return Err("PostgreSQL verify-ca requires an explicit sslrootcert CA file");
        }
        // libpq may verify a CA with "require", whereas SQLx ignores it.
        if tls.root_cert.is_some()
            && !matches!(tls.mode.as_deref(), Some("verify-ca" | "verify-full"))
        {
            return Err("PostgreSQL sslrootcert requires sslmode=verify-ca or verify-full");
        }
        for path in [&tls.root_cert, &tls.client_cert, &tls.client_key]
            .into_iter()
            .flatten()
        {
            if !std::path::Path::new(path).is_absolute() {
                return Err("use absolute paths for PostgreSQL TLS files");
            }
        }
        if tls.client_cert.is_some() != tls.client_key.is_some() {
            return Err("set PostgreSQL sslcert and sslkey together");
        }
        if tls.client_cert.is_some() && !tls.requires_tls() {
            return Err("PostgreSQL client certificates require an explicit TLS connection");
        }
        Ok(tls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlx_preserves_explicit_modes_and_uses_plaintext_only_by_default() {
        if crate::test_support::rerun_without_pg_tls() {
            return;
        }
        let mode = |query: &str| {
            connection_options(&format!("postgres://user:pass@db/data{query}"))
                .unwrap()
                .get_ssl_mode()
        };
        assert!(matches!(mode(""), PgSslMode::Disable));
        assert!(matches!(mode("?sslmode=prefer"), PgSslMode::Prefer));
        assert!(matches!(mode("?sslmode=require"), PgSslMode::Require));
        assert!(matches!(
            mode("?ssl-mode=verify-full"),
            PgSslMode::VerifyFull
        ));
        assert!(matches!(
            mode("?sslmode=verify-ca&sslrootcert=/ca"),
            PgSslMode::VerifyCa
        ));
        let provider = rustls::crypto::CryptoProvider::get_default().unwrap();
        assert_eq!(
            provider.kx_groups[0].name(),
            rustls::NamedGroup::X25519MLKEM768
        );
        let ipv6 = connection_options("postgres://u:p@[::1]/db?sslmode=verify-full").unwrap();
        assert_eq!(ipv6.get_host(), "::1");
    }

    #[test]
    fn verify_ca_requires_a_ca_even_when_selected_by_environment() {
        let url = Url::parse("postgres://user:pass@db/data").unwrap();
        if let Ok(case) = std::env::var("CITADEL_TEST_VERIFY_CA") {
            assert_eq!(PostgresTls::from_url(&url).is_ok(), case == "explicit");
            return;
        }
        for case in ["missing", "explicit"] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "connection::tests::verify_ca_requires_a_ca_even_when_selected_by_environment",
                ])
                .env("CITADEL_TEST_VERIFY_CA", case)
                .env("PGSSLMODE", "verify-ca")
                .env_remove("PGSSLROOTCERT")
                .env_remove("PGSSLCERT")
                .env_remove("PGSSLKEY");
            if case == "explicit" {
                child.env("PGSSLROOTCERT", "/test/ca.pem");
            }
            assert!(child.status().unwrap().success());
        }
    }

    #[test]
    fn sqlx_rejects_a_ca_without_certificate_verification() {
        if crate::test_support::rerun_without_pg_tls() {
            return;
        }
        for query in [
            "sslmode=verify-ca",
            "sslrootcert=/ca",
            "ssl-mode=require&ssl-ca=/ca",
            "sslmode=prefer&sslrootcert=/ca",
            "sslmode=disable&sslrootcert=/ca",
        ] {
            let url = format!("postgres://user:pass@db/data?{query}");
            assert!(matches!(
                connection_options(&url),
                Err(sqlx::Error::Configuration(_))
            ));
        }
    }
}
