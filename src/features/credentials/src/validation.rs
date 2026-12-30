use crate::{CredentialError as Error, Material, Method, Scope};
use url::Url;

fn unencrypted_key(key: &str) -> bool {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use zeroize::Zeroizing;
    let mut lines = key.trim().lines();
    let Some(header) = lines.next() else {
        return false;
    };
    let Some(footer) = lines.next_back() else {
        return false;
    };
    if !matches!(
        header,
        "-----BEGIN OPENSSH PRIVATE KEY-----"
            | "-----BEGIN RSA PRIVATE KEY-----"
            | "-----BEGIN EC PRIVATE KEY-----"
            | "-----BEGIN PRIVATE KEY-----"
    ) || footer != header.replace("BEGIN", "END")
    {
        return false;
    }
    let encoded = Zeroizing::new(lines.collect::<String>());
    let Ok(bytes) = STANDARD.decode(encoded.as_bytes()).map(Zeroizing::new) else {
        return false;
    };
    if header.contains("OPENSSH") {
        bytes.len() > 64
            && bytes.starts_with(b"openssh-key-v1\0\x00\x00\x00\x04none\x00\x00\x00\x04none")
    } else {
        bytes.len() > 32 && bytes.first() == Some(&0x30)
    }
}

fn valid_sops_identities(secret: &str) -> bool {
    use bech32::{Bech32, primitives::decode::CheckedHrpstring};
    if secret.len() > 65536 || secret.contains('\0') {
        return false;
    }
    let mut keys = 0;
    for line in secret
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        keys += 1;
        if keys > 32
            || !matches!(
                line.rsplit_once('1'),
                Some(("AGE-SECRET-KEY-" | "AGE-SECRET-KEY-PQ-", _))
            )
        {
            return false;
        }
        // Both native identity formats encode a 32-byte seed. Validate the
        // checksum without allocating another copy of the key.
        let Ok(parsed) = CheckedHrpstring::new::<Bech32>(line) else {
            return false;
        };
        let data = parsed.data_part_ascii_no_checksum();
        if data.len() != 52 || !matches!(data.last(), Some(b'Q' | b'S')) {
            return false;
        }
    }
    keys > 0
}

fn invalid() -> Error {
    Error::Validation("Invalid credential destination or incompatible target.".into())
}

pub fn registry_authority(value: &str) -> Result<String, Error> {
    if value.contains(['/', '@', '?', '#', '\\', '%'])
        || value.ends_with(':')
        || value.chars().any(char::is_whitespace)
    {
        return Err(invalid());
    }
    let parsed = Url::parse(&format!("https://{value}")).map_err(|_| invalid())?;
    if parsed.host_str().is_none() || parsed.port() == Some(0) {
        return Err(invalid());
    }
    // Docker treats a bare first path component as a Docker Hub namespace.
    // Keep an explicit port, including 443, because it identifies a registry.
    let mut authority = parsed[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
    if value
        .rsplit_once(':')
        .is_some_and(|(_, port)| port.parse::<u16>() == Ok(443))
    {
        authority.push_str(":443");
    }
    if !authority.contains(['.', ':']) && authority != "localhost" {
        return Err(Error::Validation(
            "Use a registry domain name, localhost or an explicit host:port.".into(),
        ));
    }
    Ok(authority)
}
impl Scope {
    pub fn normalize(&mut self) -> Result<(), Error> {
        let target = self.destination.trim().trim_end_matches('/');
        if self.method != Method::VaultKvV2 && self.mount_path.is_some() {
            return Err(invalid());
        }
        let valid_scope = |field: &Option<String>| {
            field.as_ref().is_some_and(|v| {
                !v.is_empty()
                    && v.len() <= 255
                    && v.trim() == v
                    && !v.chars().any(char::is_control)
                    && !v.contains(['/', '\\', '?', '#'])
            })
        };
        match self.method {
            Method::Infisical
                if valid_scope(&self.project)
                    && valid_scope(&self.environment)
                    && self.config.is_none() => {}
            Method::Doppler
                if valid_scope(&self.project)
                    && valid_scope(&self.config)
                    && self.environment.is_none() => {}
            Method::Infisical | Method::Doppler => return Err(invalid()),
            _ if self.project.is_some() || self.environment.is_some() || self.config.is_some() => {
                return Err(invalid());
            }
            _ => {}
        }
        self.destination = match self.method {
            Method::SopsAge if self.destination.is_empty() => String::new(),
            Method::Doppler if self.destination == "https://api.doppler.com" => {
                self.destination.clone()
            }
            Method::Infisical => {
                let raw = self
                    .destination
                    .strip_prefix("https://")
                    .ok_or_else(invalid)?;
                let url = Url::parse(&self.destination).map_err(|_| invalid())?;
                if self.destination.len() > 512
                    || raw.starts_with('/')
                    || raw.split('/').next().is_some_and(|host| host.ends_with(':'))
                    // URL encoding a proxy prefix would create an endpoint rejected
                    // when the sealed scope is loaded and validated again.
                    || url.path().contains('%')
                    || raw.contains(['%', '?', '#', '\\', '@'])
                    || raw.chars().any(|c| c.is_control() || c.is_whitespace())
                    || !raw.is_ascii()
                    || raw
                        .strip_suffix('/')
                        .unwrap_or(raw)
                        .split('/')
                        .any(|s| matches!(s, "" | "." | ".."))
                    || url
                        .path()
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .is_some_and(|s| s.eq_ignore_ascii_case("api"))
                    || url.host_str().is_none()
                    || url.port() == Some(0)
                {
                    return Err(invalid());
                }
                url.as_str().trim_end_matches('/').to_owned()
            }

            Method::VaultKvV2 => {
                let url = Url::parse(target).map_err(|_| invalid())?;
                if target.len() > 512
                    || !(target.starts_with("https://") || target.starts_with("http://"))
                    || url.host_str().is_none()
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.query().is_some()
                    || url.fragment().is_some()
                    || target.contains('\\')
                    || target.chars().any(char::is_whitespace)
                    || url.port() == Some(0)
                {
                    return Err(invalid());
                }
                let mount = self
                    .mount_path
                    .as_deref()
                    .ok_or_else(invalid)?
                    .trim_matches(|c: char| c == '/' || c.is_whitespace());
                if mount.is_empty()
                    || mount.len() > 512
                    || mount.split('/').any(|s| matches!(s, "" | "." | ".."))
                    || mount.contains(['?', '#', '\\', '%'])
                    || mount.chars().any(char::is_control)
                {
                    return Err(Error::Validation("Enter a valid KV mount path.".into()));
                }
                self.mount_path = Some(mount.into());
                target.to_owned()
            }
            Method::DockerHub if target.eq_ignore_ascii_case("docker.io") => "docker.io".into(),
            Method::GitHub if target.eq_ignore_ascii_case("ghcr.io") => "ghcr.io".into(),
            Method::Custom => registry_authority(target)?,
            Method::Basic | Method::Token | Method::SshKey => {
                let (scheme, authority) = target.split_once("://").ok_or_else(invalid)?;
                if !matches!(
                    (self.method, scheme),
                    (Method::Basic | Method::Token, "https" | "http") | (Method::SshKey, "ssh")
                ) || authority.contains(['/', '@', '?', '#', '\\', '%'])
                    || authority.ends_with(':')
                    || authority.chars().any(char::is_whitespace)
                {
                    return Err(invalid());
                }
                let u = Url::parse(target).map_err(|_| invalid())?;
                let host = u.host_str().ok_or_else(invalid)?.to_ascii_lowercase();
                let port = match (scheme, u.port()) {
                    (_, Some(0)) => return Err(invalid()),
                    ("ssh", Some(22)) | (_, None) => String::new(),
                    (_, Some(p)) => format!(":{p}"),
                };
                format!("{scheme}://{host}{port}")
            }
            _ => return Err(invalid()),
        };
        Ok(())
    }
    pub fn validate_material(&self, m: &Material) -> Result<(), Error> {
        if self.method == Method::SopsAge {
            return if m.username.is_none() && valid_sops_identities(&m.secret) {
                Ok(())
            } else {
                Err(Error::Validation(
                    "Provide up to 32 native age identities or a valid age keys.txt (64 KiB maximum).".into(),
                ))
            };
        }
        let user = m.username.as_deref().unwrap_or_default();
        let valid_user = if matches!(
            self.method,
            Method::Token | Method::VaultKvV2 | Method::Doppler
        ) {
            m.username.is_none()
        } else {
            !user.is_empty()
                && user.len() <= 255
                && !user.starts_with('-')
                && user
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-+@".contains(&c))
        };
        let valid_secret = match self.method {
            Method::SshKey => unencrypted_key(&m.secret) && !user.contains('@'),
            Method::DockerHub | Method::GitHub => m.secret.len() >= 10,
            Method::Infisical => {
                m.secret.trim() == m.secret && !m.secret.chars().any(char::is_control)
            }
            Method::Doppler => {
                m.secret
                    .strip_prefix("dp.st.")
                    .and_then(|v| v.split_once('.'))
                    .is_some_and(|(scope, token)| !scope.is_empty() && !token.is_empty())
                    && m.secret.bytes().all(|b| b.is_ascii_graphic())
            }
            Method::VaultKvV2 => m.secret.bytes().all(|b| b.is_ascii_graphic()),
            Method::Custom => m.secret.len() >= 6,
            _ => true,
        };
        if !valid_user
            || !valid_secret
            || m.secret.trim().is_empty()
            || m.secret.len() > 65536
            || m.secret.contains('\0')
        {
            return Err(Error::Validation(
                "Provide valid login material for this method. Encrypted SSH keys are unsupported."
                    .into(),
            ));
        }
        Ok(())
    }
}

pub fn validate_target(scope: &Scope, provider: &str, host: &str) -> Result<(), Error> {
    if scope.method.usage() != "Registry"
        || scope.method.name() != provider
        || registry_authority(host)? != scope.destination
    {
        return Err(invalid());
    }
    Ok(())
}

/// Resolve a remote once for persistence validation and again for the actual operation.
pub fn git_remote(
    value: &str,
    scope: Option<&Scope>,
    username: Option<&str>,
) -> Result<String, Error> {
    let value = value.trim();
    if value.is_empty()
        || value.starts_with(['-', '/'])
        || value.contains(['?', '#', '\\', '\0'])
        || value.chars().any(char::is_whitespace)
    {
        return Err(invalid());
    }
    if value.starts_with("file://") && scope.is_none() {
        let local = Url::parse(value).map_err(|_| invalid())?;
        if local.host().is_none() {
            return Ok(value.into());
        }
        return Err(invalid());
    }
    if value.contains('%') || value.split('/').any(|p| matches!(p, "." | "..")) {
        return Err(invalid());
    }
    let raw = if value.contains("://") {
        value.to_owned()
    } else if let Some((server, path)) = value.split_once(':') {
        if !server.contains('@') || server.contains('/') || path.starts_with('/') {
            return Err(invalid());
        }
        format!("ssh://{server}/{path}")
    } else {
        let s = scope.ok_or_else(invalid)?;
        if value.contains("..") || value.contains('@') {
            return Err(invalid());
        }
        format!("{}/{value}", s.destination)
    };
    let mut u = Url::parse(&raw).map_err(|_| invalid())?;
    if u.password().is_some()
        || u.host().is_none()
        || u.path().trim_matches('/').is_empty()
        || u.port() == Some(0)
    {
        return Err(invalid());
    }
    match u.scheme() {
        "http" | "https"
            if u.username().is_empty()
                && !raw
                    .split_once("://")
                    .unwrap()
                    .1
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .contains('@') => {}
        "ssh" if scope.is_some() => {
            if let Some(user) = username {
                if !u.username().is_empty() && u.username() != user {
                    return Err(invalid());
                }
                u.set_username(user).map_err(|_| invalid())?;
            }
        }
        _ => return Err(invalid()),
    }
    if let Some(s) = scope {
        let mut actual = Scope {
            project: None,
            environment: None,
            config: None,
            mount_path: None,
            method: s.method,
            destination: format!(
                "{}://{}",
                u.scheme(),
                &u[url::Position::BeforeHost..url::Position::AfterPort]
            ),
        };
        actual.normalize()?;
        if &actual != s || s.method.usage() != "Git" {
            return Err(invalid());
        }
    }
    Ok(u.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vault_settings_use_the_same_bounds_for_probe_and_save() {
        let mut scope = Scope {
            method: Method::VaultKvV2,
            destination: "https://vault.example/".into(),
            project: None,
            environment: None,
            config: None,
            mount_path: Some(" / kv / ".into()),
        };
        scope.normalize().unwrap();
        assert_eq!(scope.mount_path.as_deref(), Some("kv"));
        scope.mount_path = Some("x".repeat(512));
        scope.normalize().unwrap();
        scope.mount_path = Some("x".repeat(513));
        assert!(scope.normalize().is_err());
        scope.mount_path = Some("kv".into());
        scope.destination = format!("https://vault.example/{}", "a".repeat(512));
        assert!(scope.normalize().is_err());
    }
    #[test]
    fn registry_authorities_must_be_unambiguous_to_docker() {
        assert!(registry_authority("private").is_err());
        assert_eq!(registry_authority("private:443").unwrap(), "private:443");
        assert_eq!(registry_authority("LOCALHOST").unwrap(), "localhost");
        assert_eq!(registry_authority("[::1]:5000").unwrap(), "[::1]:5000");
    }

    #[test]
    fn ssh_requires_a_key_and_matching_login() {
        let scope = Scope {
            project: None,
            environment: None,
            config: None,
            mount_path: None,
            method: Method::SshKey,
            destination: "ssh://git.example".into(),
        };
        let remote = "git@git.example:org/project";
        assert!(git_remote(remote, None, None).is_err());
        assert!(git_remote(remote, Some(&scope), Some("other")).is_err());
        assert_eq!(
            git_remote(remote, Some(&scope), Some("git")).unwrap(),
            "ssh://git@git.example/org/project"
        );
        assert!(scope.validate_material(&Material { username: Some("git".into()), secret: "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----".into() }).is_err());
    }
    #[test]
    fn target_is_bound_to_transport_host_and_port() {
        let scope = Scope {
            project: None,
            environment: None,
            config: None,
            mount_path: None,
            method: Method::Token,
            destination: "https://git.example".into(),
        };
        for url in [
            "http://git.example/a",
            "https://git.example:444/a",
            "https://git.example.invalid/a",
            "https://user@git.example/a",
            "file:///tmp/x",
            "git@git.example:a",
        ] {
            assert!(git_remote(url, Some(&scope), None).is_err())
        }
        assert_eq!(
            git_remote("org/repo", Some(&scope), None).unwrap(),
            "https://git.example/org/repo"
        );
    }
}
