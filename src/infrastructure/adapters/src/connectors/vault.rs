use super::secret_providers::{
    http::{self, payload},
    vault::{VaultLookup, VaultReadResponse},
};
use citadel_bindings::{BindingError, SecretTestResult, SecretValueError};
#[derive(Clone)]
pub(crate) struct VaultClient {
    client: reqwest::Client,
}

use citadel_bindings::secret_providers::{Values, VaultKvV2, VaultRead};
use futures_util::future::BoxFuture;
impl VaultKvV2 for VaultClient {
    fn probe<'a>(
        &'a self,
        address: &'a str,
        token: &'a str,
        supplied: bool,
    ) -> BoxFuture<'a, Result<SecretTestResult, BindingError>> {
        Box::pin(self.test_connection(address, token, supplied))
    }
    fn read<'a>(
        &'a self,
        request: VaultRead<'a>,
    ) -> BoxFuture<'a, Result<Values, SecretValueError>> {
        Box::pin(self.resolve(request))
    }
}
pub fn reader() -> Result<std::sync::Arc<dyn VaultKvV2>, SecretValueError> {
    Ok(std::sync::Arc::new(VaultClient::new()?))
}
impl VaultClient {
    pub(crate) fn new() -> Result<Self, SecretValueError> {
        let client = http::client()?;
        Ok(Self { client })
    }
    pub(crate) async fn test_connection(
        &self,
        address: &str,
        token: &str,
        supplied: bool,
    ) -> Result<SecretTestResult, BindingError> {
        let _slot = http::permit().await.map_err(|_| BindingError::Credential)?;
        let mut url = provider_url(address)
            .map_err(|_| BindingError::Validation("Secret provider URL is invalid.".into()))?;
        let mut health_url = url.clone();
        health_url
            .path_segments_mut()
            .map_err(|_| BindingError::Validation("Secret provider URL is invalid.".into()))?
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
            .map_err(|_| BindingError::Validation("Secret provider URL is invalid.".into()))?
            .pop_if_empty()
            .extend(["v1", "auth", "token", "lookup-self"]);
        let response = self
            .client
            .get(url)
            .header(
                "X-Vault-Token",
                http::sensitive(token).map_err(|_| BindingError::Credential)?,
            )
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
    pub(crate) async fn resolve(&self, request: VaultRead<'_>) -> Result<Values, SecretValueError> {
        let _slot = http::permit().await?;
        let mut url = provider_url(request.address)?;
        let mount = safe_segments(request.mount)?;
        let path = safe_segments(request.path)?;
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
        if let Some(version) = request.version {
            url.query_pairs_mut()
                .append_pair("version", &version.to_string());
        }
        let response = self
            .client
            .get(url)
            .header("X-Vault-Token", http::sensitive(request.token)?)
            .send()
            .await
            .map_err(|e| {
                SecretValueError::External(
                    if e.is_timeout() {
                        "Request timed out."
                    } else {
                        "Provider unavailable."
                    }
                    .into(),
                )
            })?;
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
        request
            .fields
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
