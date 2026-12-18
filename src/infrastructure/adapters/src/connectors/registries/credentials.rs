use crate::persistence::postgres::registries::pull_configuration::PullConfiguration;
use base64::Engine;
use citadel_credentials::{CredentialService, Material};
use citadel_platforms::image_reference::{reference_host, registry_host, with_default_tag};
use serde::Serialize;
use zeroize::Zeroizing;
const INVALID: &str = "Registry credentials unavailable or incompatible with this destination.";

pub(crate) async fn login(
    registry: &PullConfiguration,
    credentials: Option<&CredentialService>,
) -> Result<Option<Material>, &'static str> {
    if registry.status == "Disabled" {
        return Err(INVALID);
    }
    let Some(id) = registry.credential_id else {
        return Ok(None);
    };
    let kind = registry.configuration["$type"].as_str().ok_or(INVALID)?;
    let (version, m) = credentials
        .ok_or(INVALID)?
        .resolve_registry(id, kind, &registry.host)
        .await
        .map_err(|_| INVALID)?;
    if version != registry.material_revision {
        return Err(INVALID);
    }
    Ok(Some(m))
}
pub(crate) fn qualify(
    registry: &PullConfiguration,
    reference: &str,
) -> Result<String, &'static str> {
    qualify_reference(
        &registry.host,
        registry.configuration["nameSpace"].as_str(),
        reference,
    )
}

pub(super) fn qualify_reference(
    host: &str,
    namespace: Option<&str>,
    reference: &str,
) -> Result<String, &'static str> {
    let image = reference.trim();
    let host = registry_host(host);
    if !host.contains(['.', ':']) && host != "localhost" {
        return Err(INVALID);
    }
    let explicit = citadel_platforms::image_reference::explicit_host(image).is_some();
    if image.is_empty()
        || image.len() > 2048
        || image.contains(['\\', '?', '#', '%'])
        || image.chars().any(|c| c.is_control() || c.is_whitespace())
        || image
            .rsplit_once('/')
            .is_some_and(|(path, _)| path.contains('@'))
        || image.split('/').any(|p| matches!(p, "" | "." | ".."))
        || explicit && reference_host(image) != host
    {
        return Err(INVALID);
    }
    let path = if explicit {
        image.split_once('/').ok_or(INVALID)?.1
    } else {
        image
    };
    let ns = namespace.unwrap_or_default();
    if !ns.is_empty() && !path.starts_with(&format!("{ns}/")) {
        if explicit || path.contains('/') {
            return Err(INVALID);
        }
        return Ok(with_default_tag(format!("{host}/{ns}/{path}")));
    }
    if explicit {
        return Ok(with_default_tag(format!("{host}/{path}")));
    }
    if host == "docker.io" {
        Ok(with_default_tag(image.into()))
    } else {
        Ok(with_default_tag(format!("{host}/{image}")))
    }
}
/// Deployment and Service inputs can be Registry-relative. Resolve their scope
/// before sharing a cache key with a fully qualified Compose image.
pub(crate) fn scan_reference(
    scope: &citadel_platforms::image_updates::ImageUpdateRegistry,
    reference: &str,
) -> Result<String, &'static str> {
    let image = qualify_reference(&scope.host, scope.namespace.as_deref(), reference)?;
    Ok(citadel_platforms::image_reference::canonical_reference(
        &image,
    ))
}

pub(crate) async fn registry_auth(
    registry: &PullConfiguration,
    credentials: Option<&CredentialService>,
    reference: &str,
) -> Result<Option<Zeroizing<String>>, &'static str> {
    // The caller must dispatch the resolved image, never the unqualified input.
    if !citadel_platforms::image_reference::matches_registry(
        reference,
        &registry.host,
        registry.configuration["nameSpace"].as_str(),
    ) {
        return Err(INVALID);
    }
    qualify(registry, reference)?;
    let Some(material) = login(registry, credentials).await? else {
        return Ok(None);
    };
    #[derive(Serialize)]
    struct Auth<'a> {
        username: &'a str,
        password: &'a str,
        serveraddress: &'a str,
    }
    let bytes = Zeroizing::new(
        serde_json::to_vec(&Auth {
            username: material.username.as_deref().ok_or(INVALID)?,
            password: &material.secret,
            serveraddress: &registry.host,
        })
        .map_err(|_| INVALID)?,
    );
    Ok(Some(Zeroizing::new(
        base64::engine::general_purpose::STANDARD.encode(&*bytes),
    )))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qualification_preserves_explicit_ports_and_canonicalizes_hub_aliases() {
        assert!(qualify_reference("private", None, "app").is_err());
        assert!(qualify_reference("docker.io", None, "Private/app").is_err());
        assert!(qualify_reference("docker.io", None, "user@host/app").is_err());
        assert_eq!(
            qualify_reference("private:443", None, "app:Release").unwrap(),
            "private:443/app:Release"
        );
        assert_eq!(
            qualify_reference("docker.io", None, "index.docker.io/org/app").unwrap(),
            "docker.io/org/app:latest"
        );
        assert!(qualify_reference("private:443", None, "private:5000/org/app").is_err());
    }
    #[test]
    fn qualification_checks_owner_and_host() {
        let r = PullConfiguration {
            name: "test".into(),
            host: "ghcr.io".into(),
            status: "Active".into(),
            credential_id: None,
            configuration: serde_json::json!({"$type":"GitHub","nameSpace":"example"}),
            association_version: 1,
            material_revision: 0,
        };
        assert_eq!(qualify(&r, "app:V1").unwrap(), "ghcr.io/example/app:V1");
        for bad in [
            "ghcr.io/examples/app",
            "other.test/example/app",
            "ghcr.io/example/../other/app",
        ] {
            assert!(qualify(&r, bad).is_err())
        }
    }
}
