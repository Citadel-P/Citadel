use super::wire::{Object, SecretString};
use super::{
    generated::{doppler::*, infisical::*},
    http::{self, invalid, payload, transport},
};
use citadel_bindings::{
    ExternalReference, SecretTestResult, SecretValueError as Error,
    secret_providers::{ProviderReader, Values},
};
use citadel_credentials::{Material, Method, Scope};
use futures_util::{StreamExt, TryStreamExt, future::BoxFuture, stream};
use reqwest::{Client, Url, header::AUTHORIZATION};
use std::time::Duration;
use tokio::time::Instant;
use zeroize::Zeroizing;

const MAX_KEYS: usize = 64;
const MAX_URL: usize = 4096;
const MANAGED: [&str; 2] = ["DOPPLER_PROJECT", "DOPPLER_CONFIG"];

pub struct RemoteReader {
    client: Client,
    #[cfg(test)]
    fixture: Option<Url>,
}
impl RemoteReader {
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            client: http::client()?,
            #[cfg(test)]
            fixture: None,
        })
    }
    fn doppler_get(&self, url: Url) -> reqwest::RequestBuilder {
        #[cfg(test)]
        if let Some(base) = &self.fixture {
            let mut local = base.clone();
            local.set_path(url.path());
            local.set_query(url.query());
            return self.client.get(local);
        }
        self.client.get(url)
    }
    async fn login(
        &self,
        scope: &Scope,
        material: &Material,
    ) -> Result<(SecretString, Option<Instant>), Error> {
        let _slot = http::permit().await?;
        let url = format!("{}/api/v1/auth/universal-auth/login", scope.destination);
        let start = Instant::now();
        let token: InfisicalToken = payload(
            self.client
                .post(url)
                .json(&InfisicalLogin {
                    client_id: material.username.as_deref().ok_or_else(invalid)?,
                    client_secret: &material.secret,
                })
                .send()
                .await
                .map_err(transport)?,
        )
        .await?;
        if !token.token_type.eq_ignore_ascii_case("Bearer")
            || token.access_token.0.is_empty()
            || !token.access_token.0.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(invalid());
        }
        // Zero means no configured limit. Never reuse a token beyond this operation.
        let expiry = [token.expires_in, token.access_token_max_ttl]
            .into_iter()
            .filter(|v| *v != 0)
            .min()
            .map(|s| {
                start
                    .checked_add(Duration::from_secs(s))
                    .ok_or_else(invalid)
            })
            .transpose()?;
        check_expiry(expiry)?;
        Ok((token.access_token, expiry))
    }

    async fn infisical(
        &self,
        scope: &Scope,
        material: &Material,
        keys: &[ExternalReference],
    ) -> Result<Values, Error> {
        let (token, expiry) = self.login(scope, material).await?;
        let auth = bearer(&token.0)?;
        let project = scope.project.as_deref().ok_or_else(invalid)?;
        let env = scope.environment.as_deref().ok_or_else(invalid)?;
        let requests = stream::iter((0..keys.len()).map(|i| {
            let reference = &keys[i];
            let auth = auth.clone();
            async move {
                let folder = reference.path().ok_or_else(invalid)?;
                let mut url = Url::parse(&scope.destination).map_err(|_| invalid())?;
                url.path_segments_mut()
                    .map_err(|_| invalid())?
                    .pop_if_empty()
                    .extend(["api", "v4", "secrets", reference.key()]);
                url.query_pairs_mut().extend_pairs([
                    ("projectId", project),
                    ("environment", env),
                    ("secretPath", folder),
                    ("type", "shared"),
                    ("viewSecretValue", "true"),
                    ("includeImports", "false"),
                    ("expandSecretReferences", "true"),
                ]);
                let _slot = http::permit().await?;
                check_expiry(expiry)?;
                let value: InfisicalRead = payload(
                    self.client
                        .get(url)
                        .header(AUTHORIZATION, auth)
                        .send()
                        .await
                        .map_err(transport)?,
                )
                .await?;
                let Object(entry) = value.secret;
                if entry.workspace != project
                    || entry.environment != env
                    || entry.secret_path != folder
                    || entry.secret_key != reference.key()
                    || entry.r#type != "shared"
                    || entry.secret_value_hidden
                {
                    return Err(invalid());
                }
                Ok((i, vec![entry.secret_value.0]))
            }
        }));
        collect(requests, keys.len()).await
    }

    async fn doppler(
        &self,
        scope: &Scope,
        material: &Material,
        keys: &[ExternalReference],
    ) -> Result<Values, Error> {
        let project = scope.project.as_deref().ok_or_else(invalid)?;
        let config = scope.config.as_deref().ok_or_else(invalid)?;
        let auth = bearer(&material.secret)?;
        let chunks = chunks(project, config, keys)?;
        let requests = stream::iter(chunks.into_iter().map(|(url, range)| {
            let auth = auth.clone();
            async move {
                let _slot = http::permit().await?;
                let result: DopplerListResponse = payload(
                    self.doppler_get(url)
                        .header(AUTHORIZATION, auth)
                        .send()
                        .await
                        .map_err(transport)?,
                )
                .await?;
                let mut entries = result.secrets.0;
                for (id, expected) in MANAGED.into_iter().zip([project, config]) {
                    let Object(entry) = entries.remove(id).ok_or_else(|| {
                        Error::External(
                            "Doppler omitted the project or config required to verify access."
                                .into(),
                        )
                    })?;
                    if entry.computed.0.as_str() != expected {
                        return Err(Error::External(
                            "The Doppler Service Token does not match the saved project or config."
                                .into(),
                        ));
                    }
                }
                // Managed metadata can include the environment even on filtered reads.
                // Several configs can share it, so it cannot establish the credential scope.
                entries.remove("DOPPLER_ENVIRONMENT");
                let values = keys[range.clone()]
                    .iter()
                    .map(|k| {
                        entries
                            .remove(k.key())
                            .map(|Object(entry)| entry.computed.0)
                            .ok_or_else(|| {
                                Error::External(
                                    "Requested key is missing or access was denied.".into(),
                                )
                            })
                    })
                    .collect::<Result<Values, _>>()?;
                if !entries.is_empty() {
                    return Err(Error::External(
                        "Doppler returned unrequested secrets. The response was rejected.".into(),
                    ));
                }
                Ok((range.start, values))
            }
        }));
        collect(requests, keys.len()).await
    }
}
// Drop outstanding requests on the first failure, even if an earlier read is slow.
async fn collect<F>(
    requests: impl futures_util::Stream<Item = F>,
    len: usize,
) -> Result<Values, Error>
where
    F: std::future::Future<Output = Result<(usize, Values), Error>>,
{
    let mut result = vec![None; len];
    let mut bytes = 0usize;
    let pending = requests.buffer_unordered(4);
    futures_util::pin_mut!(pending);
    while let Some((start, values)) = pending.try_next().await? {
        for (index, value) in (start..).zip(values) {
            bytes = bytes.saturating_add(value.len());
            if bytes > citadel_bindings::secret_providers::MAX_PROVIDER_BYTES {
                return Err(invalid());
            }
            result[index] = Some(value);
        }
    }
    result.into_iter().map(|v| v.ok_or_else(invalid)).collect()
}
fn check_expiry(expiry: Option<Instant>) -> Result<(), Error> {
    if expiry.is_some_and(|t| t <= Instant::now()) {
        return Err(Error::External("Provider login expired.".into()));
    }
    Ok(())
}
fn bearer(token: &str) -> Result<reqwest::header::HeaderValue, Error> {
    http::sensitive(&Zeroizing::new(format!("Bearer {token}")))
}
type Chunk = (Url, std::ops::Range<usize>);
fn chunks(project: &str, config: &str, keys: &[ExternalReference]) -> Result<Vec<Chunk>, Error> {
    let mut chunks = vec![];
    let mut start = 0;
    while start < keys.len() {
        let mut end = keys.len().min(start + MAX_KEYS);
        loop {
            let names = keys[start..end]
                .iter()
                .map(ExternalReference::key)
                .chain(MANAGED)
                .collect::<Vec<_>>()
                .join(",");
            let mut url = Url::parse("https://api.doppler.com/v3/configs/config/secrets")
                .map_err(|_| invalid())?;
            url.query_pairs_mut().extend_pairs([
                ("project", project),
                ("config", config),
                ("include_dynamic_secrets", "false"),
                ("include_managed_secrets", "true"),
                ("secrets", names.as_str()),
            ]);
            if url.as_str().len() <= MAX_URL {
                chunks.push((url, start..end));
                start = end;
                break;
            }
            if end == start + 1 {
                return Err(Error::Validation("Provider request too long.".into()));
            }
            end = start + (end - start) / 2;
        }
    }
    Ok(chunks)
}
impl ProviderReader for RemoteReader {
    fn probe<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
    ) -> BoxFuture<'a, Result<SecretTestResult, Error>> {
        Box::pin(async move {
            let message = match scope.method {
                Method::Infisical => {
                    self.login(scope, material).await?;
                    "Infisical login verified. Use Test access on a binding to check the project, environment and secret."
                }
                Method::Doppler => {
                    let _slot = http::permit().await?;
                    let resp = self
                        .doppler_get(
                            Url::parse("https://api.doppler.com/v3/me").map_err(|_| invalid())?,
                        )
                        .header(AUTHORIZATION, bearer(&material.secret)?)
                        .send()
                        .await
                        .map_err(transport)?;
                    let unknown = || {
                        SecretTestResult::new(
                            false,
                            "Token verification unavailable. Test access to a secret reference.",
                        )
                    };
                    if matches!(resp.status().as_u16(), 403..=405) {
                        return Ok(unknown());
                    }
                    let identity: DopplerIdentity = payload(resp).await?;
                    if [identity.slug, identity.r#type]
                        .iter()
                        .flatten()
                        .all(|v| v.trim().is_empty())
                    {
                        return Ok(unknown());
                    }
                    "Authentication verified. Test access to confirm the selected scope."
                }
                _ => return Err(invalid()),
            };
            Ok(SecretTestResult::new(true, message))
        })
    }
    fn read<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        keys: &'a [ExternalReference],
    ) -> BoxFuture<'a, Result<Values, Error>> {
        Box::pin(async move {
            if keys.is_empty() {
                return Ok(vec![]);
            }
            match scope.method {
                Method::Infisical => self.infisical(scope, material, keys).await,
                Method::Doppler => self.doppler(scope, material, keys).await,
                _ => Err(invalid()),
            }
        })
    }
}

#[cfg(test)]
mod tests;
