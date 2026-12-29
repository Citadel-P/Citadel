//! Optional, anonymous GitHub lookups for public workload images. Never use
//! registry credentials or a publisher-supplied URL to make a request.
use super::image_versions::github_repository;
use citadel_platforms::image_updates::{ImageMetadataRecord, ImageUpdateRegistry};
use citadel_primitives::auto_update::ImageUpdateRelease;
use reqwest::{Client, StatusCode, header};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};
use tokio::time::Instant;
use uuid::Uuid;

type ReleaseKey = (Uuid, String, String, String);
type Slot = Arc<tokio::sync::Mutex<Entry>>;
const MISS_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub(super) struct ReleaseCache {
    entries: Mutex<BTreeMap<ReleaseKey, Slot>>,
    client: OnceLock<Option<Client>>,
    retry_at: AtomicI64,
    #[cfg(test)]
    pub(super) endpoint: Option<String>,
}

// Cache only attribution, never a response body. A cached tag commit must
// still be compared with each image's own revision.
#[derive(Default)]
struct Entry {
    until: Option<Instant>,
    failed_at: Option<Instant>,
    etag: Option<header::HeaderValue>,
    missing: bool,
    release: Option<ImageUpdateRelease>,
    commit: Option<TagCommit>,
}

enum TagCommit {
    Verified(String),
    Missing,
}

impl ReleaseCache {
    pub(super) async fn find(
        &self,
        registry: &ImageUpdateRegistry,
        image: &ImageMetadataRecord,
    ) -> Option<ImageUpdateRelease> {
        let repo = github_repository(&image.source)?;
        let revision = image.revision.as_str();
        if !revision.is_empty() && !full_sha(revision) {
            return None;
        }
        let version = &image.version;
        let alternate = version
            .strip_prefix('v')
            .map_or_else(|| format!("v{version}"), str::to_owned);
        let started = Instant::now();
        for tag in [version, &alternate] {
            let slot = self.slot((
                registry.id,
                registry.revision.clone(),
                repo.clone(),
                tag.clone(),
            ))?;
            let mut entry = slot.lock().await;
            // Share a transient failure only with callers already waiting on
            // this lookup. A subsequent check may retry the exact tag.
            if entry.until.is_none_or(|t| t <= Instant::now()) {
                if entry.failed_at.is_some_and(|at| at >= started) {
                    return None;
                }
                if self.refresh(&repo, tag, &mut entry).await.is_none() {
                    entry.failed_at = Some(Instant::now());
                    return None;
                }
            }
            if entry.missing {
                continue;
            }
            let release = entry.release.clone()?;
            if !revision.is_empty() {
                if entry.commit.is_none() {
                    if entry.failed_at.is_some_and(|at| at >= started) {
                        return None;
                    }
                    let Some(commit) = self.tag_commit(&repo, tag).await else {
                        entry.failed_at = Some(Instant::now());
                        return None;
                    };
                    if matches!(commit, TagCommit::Missing) {
                        entry.until = entry.until.map(|t| t.min(Instant::now() + MISS_TTL));
                    }
                    entry.commit = Some(commit);
                }
                if !matches!(&entry.commit, Some(TagCommit::Verified(sha)) if sha.eq_ignore_ascii_case(revision))
                {
                    return None;
                }
            }
            return Some(release);
        }
        None
    }

    // Resolve the exact tag. A branch of the same name or the release's
    // target_commitish cannot establish which commit the image was built from.
    async fn tag_commit(&self, repo: &str, tag: &str) -> Option<TagCommit> {
        #[derive(serde::Deserialize)]
        struct GitObject {
            r#type: String,
            sha: String,
        }
        #[derive(serde::Deserialize)]
        struct Reference {
            r#ref: String,
            object: GitObject,
        }
        #[derive(serde::Deserialize)]
        struct Annotation {
            sha: String,
            object: GitObject,
        }
        let encoded = urlencoding::encode(tag);
        let response = self
            .request(&format!("{repo}/git/ref/tags/{encoded}"), None)
            .await?;
        match response.status() {
            StatusCode::NOT_FOUND => return Some(TagCommit::Missing),
            StatusCode::OK => (),
            _ => return None,
        }
        let Reference { r#ref, mut object } =
            serde_json::from_slice(&read(response, 16 * 1024).await?).ok()?;
        if r#ref != format!("refs/tags/{tag}") {
            return None;
        }
        if object.r#type == "tag" && full_sha(&object.sha) {
            // Annotated tags point to a tag object. Follow one level only and
            // construct the URL here instead of using a URL in the response.
            let response = self
                .request(&format!("{repo}/git/tags/{}", object.sha), None)
                .await?;
            match response.status() {
                StatusCode::NOT_FOUND => return Some(TagCommit::Missing),
                StatusCode::OK => (),
                _ => return None,
            }
            let annotation: Annotation =
                serde_json::from_slice(&read(response, 256 * 1024).await?).ok()?;
            if annotation.sha != object.sha {
                return None;
            }
            object = annotation.object;
        }
        (object.r#type == "commit" && full_sha(&object.sha))
            .then_some(TagCommit::Verified(object.sha))
    }

    fn slot(&self, key: ReleaseKey) -> Option<Slot> {
        let mut entries = self.entries.lock().ok()?;
        if let Some(slot) = entries.get(&key) {
            return Some(slot.clone());
        }
        if entries.len() >= 1024 {
            let old = entries
                .iter()
                .find(|(_, v)| Arc::strong_count(v) == 1)?
                .0
                .clone();
            entries.remove(&old);
        }
        Some(entries.entry(key).or_default().clone())
    }

    async fn refresh(&self, repo: &str, tag: &str, entry: &mut Entry) -> Option<()> {
        #[derive(serde::Deserialize)]
        struct Release {
            tag_name: String,
            html_url: String,
            draft: bool,
            body: Option<String>,
        }
        let path = format!("{repo}/releases/tags/{}", urlencoding::encode(tag));
        let response = self.request(&path, entry.etag.as_ref()).await?;
        let now = Instant::now();
        match response.status() {
            StatusCode::NOT_FOUND => {
                *entry = Entry {
                    missing: true,
                    until: Some(now + MISS_TTL),
                    ..Default::default()
                };
                return Some(());
            }
            StatusCode::NOT_MODIFIED if entry.etag.is_some() => (),
            StatusCode::OK => {
                let etag = response
                    .headers()
                    .get(header::ETAG)
                    .filter(|v| v.len() <= 256)
                    .cloned();
                let page: Release =
                    serde_json::from_slice(&read(response, 256 * 1024).await?).ok()?;
                let expected = format!(
                    "https://github.com/{repo}/releases/tag/{}",
                    urlencoding::encode(tag)
                );
                let valid = !page.draft
                    && page.tag_name == tag
                    && page.html_url == expected
                    && page
                        .body
                        .is_some_and(|body| !body.trim().is_empty() && body.trim() != tag);
                entry.release = valid.then(|| ImageUpdateRelease {
                    repository: repo.into(),
                    tag: tag.into(),
                    url: expected,
                });
                entry.etag = etag;
                entry.missing = false;
            }
            _ => return None,
        }
        // A release can be unchanged even if its Git tag was moved.
        entry.commit = None;
        entry.until = Some(
            now + if entry.release.is_some() {
                Duration::from_secs(6 * 3600)
            } else {
                MISS_TTL
            },
        );
        Some(())
    }

    async fn request(
        &self,
        path: &str,
        etag: Option<&header::HeaderValue>,
    ) -> Option<reqwest::Response> {
        if self.retry_at.load(Ordering::Acquire) > chrono::Utc::now().timestamp() {
            return None;
        }
        let client = self
            .client
            .get_or_init(|| {
                Client::builder()
                    .user_agent("Citadel-Update-Check")
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(3))
                    .pool_max_idle_per_host(1)
                    .build()
                    .ok()
            })
            .as_ref()?;
        let endpoint = "https://api.github.com/repos";
        #[cfg(test)]
        let endpoint = self.endpoint.as_deref().unwrap_or(endpoint);
        let mut req = client
            .get(format!("{endpoint}/{path}"))
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2026-03-10");
        if let Some(etag) = etag {
            req = req.header(header::IF_NONE_MATCH, etag);
        }
        let response = req.send().await.ok()?;
        let get = |key: &str| response.headers().get(key)?.to_str().ok();
        let now = chrono::Utc::now().timestamp();
        let retry = get("retry-after").and_then(|v| {
            v.parse::<i64>()
                .ok()
                .map(|delay| now.saturating_add(delay))
                .or_else(|| {
                    chrono::DateTime::parse_from_rfc2822(v)
                        .ok()
                        .map(|t| t.timestamp())
                })
        });
        let exhausted = get("x-ratelimit-remaining") == Some("0");
        let throttled = matches!(
            response.status(),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN
        );
        if retry.is_some() || exhausted || throttled {
            let reset = get("x-ratelimit-reset")
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|_| exhausted || throttled);
            self.retry_at.fetch_max(
                retry.max(reset).filter(|&t| t > now).unwrap_or(now + 60),
                Ordering::Release,
            );
        }
        Some(response)
    }
}

fn full_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn read(mut response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests;
