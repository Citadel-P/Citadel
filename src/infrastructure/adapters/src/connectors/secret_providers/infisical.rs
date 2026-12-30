use super::http::{self, bearer, invalid, payload, transport};
use super::reader::collect;
use super::wire::Object;
use super::{generated::infisical::*, wire::SecretString};
use citadel_bindings::{
    ExternalReference, SecretTestResult, SecretValueError as Error,
    secret_providers::{ProviderReader, Values},
};
use citadel_credentials::{Material, Method, Scope};
use futures_util::{future::BoxFuture, stream};
use reqwest::{Client, Url, header::AUTHORIZATION};
use std::time::Duration;
use tokio::time::Instant;

pub(super) struct InfisicalProvider {
    pub(super) client: Client,
}

impl ProviderReader for InfisicalProvider {
    fn probe<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        _: bool,
    ) -> BoxFuture<'a, Result<SecretTestResult, Error>> {
        Box::pin(async move {
            if scope.method != Method::Infisical {
                return Err(invalid());
            }
            self.login(scope, material).await?;
            Ok(SecretTestResult::new(
                true,
                "Infisical login verified. Use Test access on a binding to check the project, environment and secret.",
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
            if scope.method != Method::Infisical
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
impl InfisicalProvider {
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

    async fn fetch(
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
}
pub(super) fn check_expiry(expiry: Option<Instant>) -> Result<(), Error> {
    if expiry.is_some_and(|t| t <= Instant::now()) {
        return Err(Error::External("Provider login expired.".into()));
    }
    Ok(())
}
