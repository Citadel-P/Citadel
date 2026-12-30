use super::generated::doppler::*;
use super::http::{self, bearer, invalid, payload, transport};
use super::reader::collect;
use super::wire::Object;
use citadel_bindings::{
    ExternalReference, SecretTestResult, SecretValueError as Error,
    secret_providers::{ProviderReader, Values},
};
use citadel_credentials::{Material, Method, Scope};
use futures_util::{future::BoxFuture, stream};
use reqwest::{Client, Url, header::AUTHORIZATION};
const MAX_KEYS: usize = 64;
pub(super) const MAX_URL: usize = 4096;
const MANAGED: [&str; 2] = ["DOPPLER_PROJECT", "DOPPLER_CONFIG"];

pub(super) struct DopplerProvider {
    pub(super) client: Client,
    #[cfg(test)]
    pub(super) fixture: Option<Url>,
}

impl ProviderReader for DopplerProvider {
    fn probe<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        _: bool,
    ) -> BoxFuture<'a, Result<SecretTestResult, Error>> {
        Box::pin(async move {
            if scope.method != Method::Doppler {
                return Err(invalid());
            }
            let _slot = http::permit().await?;
            let resp = self
                .doppler_get(Url::parse("https://api.doppler.com/v3/me").map_err(|_| invalid())?)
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
            Ok(SecretTestResult::new(
                true,
                "Authentication verified. Test access to confirm the selected scope.",
            ))
        })
    }
    fn read<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        keys: &'a [ExternalReference],
    ) -> BoxFuture<'a, Result<Values, Error>> {
        Box::pin(async move {
            if scope.method != Method::Doppler
                || keys.iter().any(|key| key.method() != scope.method)
            {
                return Err(invalid());
            }
            if keys.is_empty() {
                return Ok(vec![]);
            }
            self.fetch(scope, material, keys).await
        })
    }
}
impl DopplerProvider {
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
    async fn fetch(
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
type Chunk = (Url, std::ops::Range<usize>);
pub(super) fn chunks(
    project: &str,
    config: &str,
    keys: &[ExternalReference],
) -> Result<Vec<Chunk>, Error> {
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
