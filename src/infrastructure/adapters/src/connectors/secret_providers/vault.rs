use super::{
    generated::vault::{VaultLookup, VaultReadResponse},
    http::{self, invalid, payload},
};
use citadel_bindings::{
    ExternalReference, SecretTestResult, SecretValueError,
    secret_providers::{MAX_PROVIDER_BYTES, ProviderReader, Values, VaultRecord},
};
use citadel_credentials::{Material, Method, Scope};
use futures_util::future::BoxFuture;
use std::collections::HashMap;

pub(super) struct VaultProvider {
    pub(super) client: reqwest::Client,
}

impl ProviderReader for VaultProvider {
    fn probe<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        supplied: bool,
    ) -> BoxFuture<'a, Result<SecretTestResult, SecretValueError>> {
        Box::pin(async move {
            if scope.method != Method::VaultKvV2 {
                return Err(invalid());
            }
            self.test_connection(&scope.destination, &material.secret, supplied)
                .await
        })
    }
    fn read<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        keys: &'a [ExternalReference],
    ) -> BoxFuture<'a, Result<Values, SecretValueError>> {
        Box::pin(async move {
            if scope.method != Method::VaultKvV2 {
                return Err(invalid());
            }
            let mut records: HashMap<VaultRecord<'_>, Vec<(usize, String)>> = HashMap::new();
            for (i, key) in keys.iter().enumerate() {
                let ExternalReference::VaultKvV2(reference) = key else {
                    return Err(invalid());
                };
                records
                    .entry(reference.record())
                    .or_default()
                    .push((i, reference.external_key.clone()));
            }
            let mut bytes = 0usize;
            let mut result = vec![None; keys.len()];
            for (record, group) in records {
                let (indices, fields): (Vec<_>, Vec<_>) = group.into_iter().unzip();
                let values = self.read_record(scope, material, record, &fields).await?;
                if values.len() != indices.len() {
                    return Err(invalid());
                }
                for (idx, value) in indices.into_iter().zip(values) {
                    bytes = bytes.saturating_add(value.len());
                    if bytes > MAX_PROVIDER_BYTES {
                        return Err(invalid());
                    }
                    result[idx] = Some(value)
                }
            }
            result.into_iter().map(|v| v.ok_or_else(invalid)).collect()
        })
    }
}

impl VaultProvider {
    async fn test_connection(
        &self,
        address: &str,
        token: &str,
        supplied: bool,
    ) -> Result<SecretTestResult, SecretValueError> {
        let _slot = http::permit().await?;
        let mut url = provider_url(address)
            .map_err(|_| SecretValueError::Validation("Secret provider URL is invalid.".into()))?;
        let mut health_url = url.clone();
        health_url
            .path_segments_mut()
            .map_err(|_| SecretValueError::Validation("Secret provider URL is invalid.".into()))?
            .pop_if_empty()
            .extend(["v1", "sys", "health"]);
        let health = match self.client.get(health_url).send().await {
            Ok(response) => response.status().as_u16(),
            Err(_) => {
                return Ok(SecretTestResult::new(
                    false,
                    "Could not complete the connection test.",
                ));
            }
        };
        if health >= 500 {
            return Ok(SecretTestResult::new(
                false,
                format!("Vault endpoint is reachable but not ready: HTTP {health}."),
            ));
        }
        url.path_segments_mut()
            .map_err(|_| SecretValueError::Validation("Secret provider URL is invalid.".into()))?
            .pop_if_empty()
            .extend(["v1", "auth", "token", "lookup-self"]);
        let response = self
            .client
            .get(url)
            .header("X-Vault-Token", http::sensitive(token)?)
            .send()
            .await;
        Ok(match response {
            Ok(response) if response.status().is_success() => {
                if !payload::<VaultLookup>(response).await.is_ok_and(|v| {
                    let identity = v.data.0;
                    identity.id.is_some_and(|id| !id.0.is_empty())
                        || identity.policies.is_some_and(|p| !p.is_empty())
                }) {
                    return Ok(SecretTestResult::new(
                        false,
                        "Vault returned an invalid token lookup response.",
                    ));
                }
                SecretTestResult::new(
                    true,
                    if supplied {
                        "Token verified."
                    } else {
                        "Token verified using the stored token."
                    },
                )
            }
            Ok(response)
                if matches!(response.status().as_u16(), 404 | 405)
                    && matches!(health, 200 | 429 | 472 | 473) =>
            {
                SecretTestResult::new(
                    false,
                    "Reachable — token verification unavailable. Test access to a secret reference to verify read access.",
                )
            }
            Ok(response) => SecretTestResult::new(
                false,
                format!(
                    "Vault connection test failed: HTTP {}.",
                    response.status().as_u16()
                ),
            ),
            Err(_) => SecretTestResult::new(false, "Could not complete the connection test."),
        })
    }
    async fn read_record(
        &self,
        scope: &Scope,
        material: &Material,
        record: VaultRecord<'_>,
        fields: &[String],
    ) -> Result<Values, SecretValueError> {
        let _slot = http::permit().await?;
        let mut url = provider_url(&scope.destination)?;
        let mount = safe_segments(scope.mount_path.as_deref().ok_or_else(invalid)?)?;
        let path = safe_segments(record.path)?;
        {
            let mut segments = url.path_segments_mut().map_err(|_| {
                SecretValueError::Validation("Secret provider URL is invalid.".into())
            })?;
            segments.pop_if_empty().push("v1");
            for segment in mount {
                segments.push(segment);
            }
            segments.push("data");
            for segment in path {
                segments.push(segment);
            }
        }
        if let Some(version) = record.version {
            url.query_pairs_mut()
                .append_pair("version", &version.to_string());
        }
        let response = self
            .client
            .get(url)
            .header("X-Vault-Token", http::sensitive(&material.secret)?)
            .send()
            .await
            .map_err(http::transport)?;
        if !response.status().is_success() {
            return Err(SecretValueError::External(
                match response.status().as_u16() {
                    403 => "Access denied.",
                    429 => "Rate limited.",
                    _ => "Reference unavailable.",
                }
                .into(),
            ));
        }
        let record = payload::<VaultReadResponse>(response).await?.data.0;
        let data = record.data.0;
        fields
            .iter()
            .map(|field| {
                data.get(field).map(|value| value.0.clone()).ok_or_else(|| {
                    SecretValueError::External("Requested key was not found.".into())
                })
            })
            .collect()
    }
}
fn provider_url(address: &str) -> Result<reqwest::Url, SecretValueError> {
    let url = reqwest::Url::parse(address.trim().trim_end_matches('/'))
        .map_err(|_| SecretValueError::Validation("Secret provider URL is invalid.".into()))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(SecretValueError::Validation(
            "Secret provider URL is invalid.".into(),
        ));
    }
    Ok(url)
}

fn safe_segments(value: &str) -> Result<Vec<&str>, SecretValueError> {
    let segments = value
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    if segments.is_empty()
        || segments
            .iter()
            .any(|segment| matches!(*segment, "." | ".."))
    {
        Err(SecretValueError::Validation(
            "Secret provider path is invalid.".into(),
        ))
    } else {
        Ok(segments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_paths_reject_traversal() {
        assert_eq!(safe_segments("apps/citadel").unwrap(), ["apps", "citadel"]);
        assert!(safe_segments("apps/../admin").is_err());
    }

    #[test]
    fn provider_urls_reject_embedded_credentials_and_non_http_targets() {
        for address in [
            "file:///etc/passwd",
            "https://user:password@vault.test",
            "https://vault.test?token=secret",
            "https://vault.test#fragment",
        ] {
            assert!(provider_url(address).is_err());
        }
        assert!(provider_url("https://vault.test/prefix").is_ok());
    }
}
