//! Verified workload state used to close only the update that an alert describes.
use chrono::{DateTime, Utc};
use citadel_primitives::image_digests_equal;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct AppliedImage {
    pub digest: String,
    /// Only successful comparisons supply a remote digest.
    pub remote_digest: Option<String>,
    pub update_available: bool,
}

impl AppliedImage {
    fn remote(&self) -> Option<&str> {
        self.remote_digest
            .as_deref()
            .filter(|digest| !digest.trim().is_empty())
    }

    fn pending(&self, target: &str) -> bool {
        self.update_available
            && self
                .remote()
                .is_some_and(|remote| image_digests_equal(remote, target))
    }

    fn matches(&self, target: &str) -> bool {
        !self.digest.trim().is_empty()
            && !target.trim().is_empty()
            && (image_digests_equal(&self.digest, target)
                || (!self.update_available
                    && self
                        .remote()
                        .is_some_and(|remote| image_digests_equal(remote, target))))
    }
}

#[derive(Debug, Clone)]
pub struct AppliedStackImage {
    pub service: String,
    pub image: String,
    pub applied: AppliedImage,
    pub checked_at: DateTime<Utc>,
}

impl AppliedStackImage {
    fn for_target<'a>(images: &'a [Self], target: &'a Value) -> Option<(&'a Self, &'a str)> {
        let service = target.get("ServiceName")?.as_str()?;
        let image = target.get("ImageName")?.as_str()?;
        let latest = target.get("LatestDigest")?.as_str()?;
        if service.trim().is_empty() || image.trim().is_empty() || latest.trim().is_empty() {
            return None;
        }
        let actual = images
            .iter()
            .find(|i| i.service == service && i.image == image)?;
        Some((actual, latest))
    }
}

#[derive(Debug, Clone)]
pub enum VerifiedUpdate {
    DeploymentImage(AppliedImage),
    StackImages(Vec<AppliedStackImage>),
    StackGit {
        current: String,
        remote: Option<String>,
        checked_at: DateTime<Utc>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateResolution {
    Applied,
    StackTargetChanged,
    GitSourceRecovered,
}

pub fn is_update_available(alert_type: &str) -> bool {
    matches!(
        alert_type,
        "DeploymentImageUpdateAvailable" | "StackImageUpdateAvailable" | "StackGitUpdateAvailable"
    )
}

impl VerifiedUpdate {
    pub const fn alert_type(&self) -> &'static str {
        match self {
            Self::DeploymentImage(_) => "DeploymentImageUpdateAvailable",
            Self::StackImages(_) => "StackImageUpdateAvailable",
            Self::StackGit { .. } => "StackGitUpdateAvailable",
        }
    }

    /// Rechecking a queued closure must preserve an incident that recurred
    /// before the worker ran, even if its deduplication key and ID never changed.
    pub fn pending_again(&self, info: &Value) -> bool {
        match self {
            Self::DeploymentImage(image) => info
                .get("LatestImage")
                .and_then(Value::as_str)
                .is_some_and(|target| image.pending(target)),
            Self::StackImages(images) => {
                info.get("Updates")
                    .and_then(Value::as_array)
                    .is_some_and(|updates| {
                        updates.iter().any(|target| {
                            AppliedStackImage::for_target(images, target)
                                .is_some_and(|(actual, latest)| actual.applied.pending(latest))
                        })
                    })
            }
            Self::StackGit { remote, .. } => remote.as_deref().is_some_and(|sha| {
                info.get("RemoteCommitSha")
                    .and_then(Value::as_str)
                    .is_some_and(|target| sha.eq_ignore_ascii_case(target))
            }),
        }
    }

    pub fn resolution(&self, info: &Value, reported_at: DateTime<Utc>) -> Option<UpdateResolution> {
        match self {
            Self::DeploymentImage(image) => image
                .matches(info.get("LatestImage")?.as_str()?)
                .then_some(UpdateResolution::Applied),
            Self::StackGit {
                current,
                remote,
                checked_at,
            } => {
                let target = info.get("RemoteCommitSha")?.as_str()?;
                if current.trim().is_empty() || target.trim().is_empty() {
                    return None;
                }
                if current.eq_ignore_ascii_case(target) {
                    return Some(UpdateResolution::Applied);
                }
                // A broken revision is usually repaired in a different commit.
                // Keep ordinary update alerts tied to their exact target.
                (info["GitSourceUnavailable"] == true
                    && remote.is_none()
                    && *checked_at > reported_at)
                    .then_some(UpdateResolution::GitSourceRecovered)
            }
            Self::StackImages(images) => {
                let updates = info
                    .get("Updates")?
                    .as_array()
                    .filter(|items| !items.is_empty())?;
                let mut resolution = UpdateResolution::Applied;
                for target in updates {
                    let (actual, latest) = AppliedStackImage::for_target(images, target)?;
                    if actual.applied.matches(latest) {
                        continue;
                    }
                    // A moving tag can skip the advertised digest. Require a later
                    // check of this same service/tag, a changed deployment baseline
                    // and a verified up-to-date result before retiring that target.
                    let previous = target.get("CurrentDigest")?.as_str()?;

                    if actual.checked_at <= reported_at
                        || previous.trim().is_empty()
                        || actual.applied.update_available
                        || actual.applied.remote().is_none()
                        || actual.applied.digest.trim().is_empty()
                        || image_digests_equal(previous, &actual.applied.digest)
                    {
                        return None;
                    }
                    resolution = UpdateResolution::StackTargetChanged;
                }
                Some(resolution)
            }
        }
    }
}

#[cfg(test)]
mod tests;
