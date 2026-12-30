use super::verification::VerifiedAgentImage;
use citadel_execution::ProcessRunner;
use citadel_updates::{
    OFFICIAL_REPOSITORY, PublishedReleaseManifest, ReleaseArtifactSource, UpdateError,
    VerifiedReleaseArtifact, release_version,
};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

const MAX_MANIFEST: usize = 1024 * 1024;

pub struct GithubReleaseArtifacts {
    client: reqwest::Client,
    pub(super) process: Arc<dyn ProcessRunner>,
    pub(super) verified_agent: tokio::sync::Mutex<Option<VerifiedAgentImage>>,
    api_root: String,
    download_root: String,
}

pub(crate) fn release_client(timeout: Duration) -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .timeout(timeout)
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(1)
        .user_agent("Citadel-Update-Check")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 3 && permitted_redirect(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
}

/// Manifests have an upper bound. Pinned binaries require an exact length,
/// including when the release server streams without a Content-Length.
pub(crate) async fn release_bytes(
    request: reqwest::RequestBuilder,
    sizes: std::ops::RangeInclusive<usize>,
) -> Result<Vec<u8>, UpdateError> {
    let mut response = request.send().await.map_err(|_| unavailable())?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|length| !usize::try_from(length).is_ok_and(|n| sizes.contains(&n)))
    {
        return Err(unavailable());
    }
    let mut body = Vec::with_capacity(*sizes.start());
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if chunk.len() > sizes.end() - body.len() {
            return Err(unavailable());
        }
        body.extend_from_slice(&chunk);
    }
    if !sizes.contains(&body.len()) {
        return Err(unavailable());
    }
    Ok(body)
}

impl GithubReleaseArtifacts {
    pub fn new(process: Arc<dyn ProcessRunner>) -> Result<Self, UpdateError> {
        let client = release_client(Duration::from_secs(15)).map_err(|_| unavailable())?;
        Ok(Self {
            client,
            process,
            verified_agent: Default::default(),
            api_root: format!("https://api.github.com/repos/{OFFICIAL_REPOSITORY}"),
            download_root: format!("https://github.com/{OFFICIAL_REPOSITORY}/releases/download"),
        })
    }

    async fn published_image(&self, version: &str, agent: bool) -> Result<String, UpdateError> {
        let parsed = release_version(version)?;
        let request = self
            .client
            .get(format!("{}/releases/tags/v{version}", self.api_root));
        let publication: Publication =
            serde_json::from_slice(&release_bytes(request, 0..=MAX_MANIFEST).await?)
                .map_err(|_| unavailable())?;
        if publication.draft
            || publication.tag_name != format!("v{version}")
            || publication.prerelease == parsed.pre.is_empty()
            || ["release-manifest.json", "SHA256SUMS"].iter().any(|name| {
                publication
                    .assets
                    .iter()
                    .filter(|asset| asset.name == *name)
                    .count()
                    != 1
            })
        {
            return Err(unavailable());
        }
        // Paths are derived from the requested canonical version and official
        // repository, never asset URLs supplied by downloaded metadata.
        let root = format!("{}/v{version}", self.download_root);
        let manifest = release_bytes(
            self.client.get(format!("{root}/release-manifest.json")),
            0..=MAX_MANIFEST,
        )
        .await?;
        let checksum =
            release_bytes(self.client.get(format!("{root}/SHA256SUMS")), 0..=256).await?;
        let digest: String = Sha256::digest(&manifest)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let expected = format!("{digest}  release-manifest.json");
        if std::str::from_utf8(&checksum).map(str::trim).ok() != Some(expected.as_str()) {
            return Err(unavailable());
        }
        let manifest = serde_json::from_slice::<PublishedReleaseManifest>(&manifest)
            .map_err(|_| unavailable())?;
        if agent {
            manifest.agent_image(version)
        } else {
            manifest.core_image(version)
        }
    }

    pub async fn agent(
        &self,
        version: &str,
        cancellation: &CancellationToken,
    ) -> Result<citadel_updates::AgentUpdateRelease, UpdateError> {
        let image = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Err(UpdateError::Cancelled),
            image = self.published_image(version, true) => image?,
        };
        self.verify_agent_image(version, &image, cancellation)
            .await?;
        Ok(citadel_updates::AgentUpdateRelease {
            version: version.into(),
            image,
        })
    }
}

impl ReleaseArtifactSource for GithubReleaseArtifacts {
    fn verify<'a>(
        &'a self,
        version: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<VerifiedReleaseArtifact, UpdateError>> {
        Box::pin(async move {
            release_version(version)?;
            let image = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(UpdateError::Cancelled),
                image = self.published_image(version, false) => image?,
            };
            if cancellation.is_cancelled() {
                return Err(UpdateError::Cancelled);
            }
            // Await the runner's cancellation cleanup; never detach a verifier.
            self.verify_image(version, &image, cancellation).await?;
            Ok(VerifiedReleaseArtifact {
                version: version.into(),
                image,
            })
        })
    }
}

fn permitted_redirect(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some("github.com" | "release-assets.githubusercontent.com")
        )
}

#[derive(Deserialize)]
struct Publication {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
}

fn unavailable() -> UpdateError {
    UpdateError::Unavailable(
        "The completed official release manifest could not be verified.".into(),
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cache_tests;
