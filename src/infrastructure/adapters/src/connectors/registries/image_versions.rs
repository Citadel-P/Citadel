//! OCI labels and annotations describe an image, not its update eligibility.
//! Keep each version, repository and revision from one document.
use citadel_platforms::image_updates::{ImageMetadata, ImageMetadataRecord, ImagePlatform};
use citadel_primitives::auto_update::{ImageUpdateRelease, ImageUpdateTarget};

fn version_like(value: &str) -> bool {
    let v = value.strip_prefix('v').unwrap_or(value);
    let numeric = v.split(['-', '+']).next().unwrap_or_default();
    value.len() <= 128
        && numeric.contains('.')
        && numeric
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b))
        && v.ends_with(|c: char| c.is_ascii_alphanumeric())
}

fn credible_source(value: &str) -> bool {
    value.starts_with("https://")
        && !value.contains(['\\', '@', '?'])
        && url::Url::parse(value).is_ok_and(|url| match url.host_str() {
            Some("github.com") => github_repository(value).is_some(),
            Some(_) => !url.path().trim_matches('/').is_empty(),
            None => false,
        })
}

/// Parse attribution only. Neither the registry nor a workload chooses the
/// endpoint used for an outbound request.
pub(super) fn github_repository(value: &str) -> Option<String> {
    let path = value
        .strip_prefix("https://github.com/")?
        .split('#')
        .next()?
        .trim_end_matches('/');
    let mut parts = path.split('/');
    let owner = parts.next()?;
    let raw_repo = parts.next()?;
    let repo = raw_repo.strip_suffix(".git").unwrap_or(raw_repo);
    if owner.len() > 39
        || !owner.starts_with(|c: char| c.is_ascii_alphanumeric())
        || owner.ends_with('-')
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || repo.len() > 100
        || matches!(repo, "" | "." | "..")
        || !repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return None;
    }
    if let Some(kind) = parts.next()
        && (!matches!(kind, "tree" | "blob")
            || parts.clone().next().is_none()
            || parts.any(|p| {
                matches!(p, "" | "." | "..")
                    || !p
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            }))
    {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

fn compatible(first: &str, second: &str) -> bool {
    let (a, b) = (
        first.trim_start_matches('v'),
        second.trim_start_matches('v'),
    );
    let (base, variant) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    a == b
        || variant
            .strip_prefix(base)
            .is_some_and(|suffix| matches!(suffix, "-alpine" | "-apache" | "-slim"))
}

fn same_repository(a: &str, b: &str) -> bool {
    a == b
        || github_repository(a)
            .zip(github_repository(b))
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(&b))
}

fn candidates(data: &ImageMetadata) -> impl Iterator<Item = &ImageMetadataRecord> + Clone {
    [&data.labels, &data.manifest, &data.descriptor]
        .into_iter()
        .filter_map(Option::as_ref)
        .filter(|r| version_like(&r.version) && credible_source(&r.source))
}

fn select(data: &ImageMetadata) -> Option<&ImageMetadataRecord> {
    let mut candidates = candidates(data);
    let preferred = candidates.clone().next()?;
    // At most three records. A plain version or absent revision in the
    // preferred document must not hide a conflict between the other two.
    while let Some(record) = candidates.next() {
        if candidates.clone().any(|other| {
            !compatible(&record.version, &other.version)
                || (!record.revision.is_empty()
                    && !other.revision.is_empty()
                    && same_repository(&record.source, &other.source)
                    && !record.revision.eq_ignore_ascii_case(&other.revision))
        }) {
            return None;
        }
    }
    Some(preferred)
}

pub(super) fn needs_config(data: &ImageMetadata) -> bool {
    // Official images can point at a packaging Dockerfile using a Git
    // fragment, while config labels identify the application itself.
    select(data).is_none_or(|record| {
        record.source.contains('#')
            || record.source.contains("/tree/")
            || record.source.contains("/blob/")
            || candidates(data).any(|other| !same_repository(&record.source, &other.source))
    })
}

pub(super) fn release_candidate(
    before: &ImageMetadata,
    after: &ImageMetadata,
) -> Option<ImageMetadataRecord> {
    let next = select(after)?;
    let version = next.version.trim_start_matches('v');
    if select(before).is_some_and(|r| r.version.trim_start_matches('v') == version) {
        return None;
    }
    // Verify the complete record when the same repository and release also
    // appear with a revision. Keep the publisher's preferred tag spelling
    // first in the lookup, even when the corroborating record uses a "v".
    if next.revision.is_empty()
        && let Some(record) = candidates(after)
            .find(|r| !r.revision.is_empty() && same_repository(&next.source, &r.source))
    {
        return (record.version.trim_start_matches('v') == version).then(|| ImageMetadataRecord {
            version: next.version.clone(),
            ..record.clone()
        });
    }
    Some(next.clone())
}

pub(super) fn describe(
    platform: ImagePlatform,
    before: &ImageMetadata,
    after: &ImageMetadata,
    release: Option<ImageUpdateRelease>,
) -> ImageUpdateTarget {
    let current = select(before);
    let available = select(after);
    let rebuilt = current.zip(available).is_some_and(|(a, b)| {
        a == b
            && !a.revision.is_empty()
            && before
                .rootfs_digest
                .as_ref()
                .zip(after.rootfs_digest.as_ref())
                .is_some_and(|(a, b)| a != b)
    });
    ImageUpdateTarget {
        os: platform.os,
        architecture: platform.architecture,
        variant: (!platform.variant.is_empty()).then_some(platform.variant),
        current_version: current.map(|v| v.version.clone()),
        available_version: available.map(|v| v.version.clone()),
        rebuilt,
        release,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const APP: &str = "https://github.com/acme/app";
    fn record(version: &str, source: &str) -> Option<ImageMetadataRecord> {
        ImageMetadataRecord::bounded(version, source, &"a".repeat(40))
    }
    fn target() -> ImagePlatform {
        ImagePlatform {
            os: "linux".into(),
            architecture: "arm".into(),
            variant: "v7".into(),
        }
    }

    #[test]
    fn metadata_keeps_version_and_attribution_together() {
        let mut data = ImageMetadata {
            labels: record("24.04", ""),
            manifest: record(
                "v3.8.2",
                "https://github.com/acme/packaging.git#sha:directory",
            ),
            ..Default::default()
        };
        assert!(needs_config(&data));
        assert_eq!(select(&data).unwrap().version, "v3.8.2");
        data.labels = record("v3.8.2", APP);
        data.labels.as_mut().unwrap().revision.clear();
        let candidate = select(&data).unwrap();
        assert_eq!(candidate.source, APP);
        assert!(candidate.revision.is_empty());
        data.manifest = record("3.8.2-alpine", APP);
        assert_eq!(select(&data).unwrap().version, "v3.8.2");
        std::mem::swap(&mut data.labels, &mut data.manifest);
        assert_eq!(select(&data).unwrap().version, "3.8.2-alpine");
        data.manifest = record("3.8.3", APP);
        assert!(select(&data).is_none());
        data.manifest = None;
        data.labels = None;
        data.descriptor = record("2026.12.4", APP);
        assert!(!needs_config(&data));
        assert_eq!(select(&data).unwrap().version, "2026.12.4");
        data.manifest = record("2026.12.4", "https://github.com/acme/packaging");
        assert!(needs_config(&data));
        data.manifest = record("2026.12.4", APP);
        data.manifest.as_mut().unwrap().revision = "f".repeat(40);
        assert!(select(&data).is_none());
    }

    #[test]
    fn a_missing_label_revision_does_not_hide_more_specific_or_conflicting_evidence() {
        let mut data = ImageMetadata {
            labels: ImageMetadataRecord::bounded("2.1", APP, ""),
            manifest: record("2.1", APP),
            descriptor: record("2.1", APP),
            ..Default::default()
        };
        assert_eq!(
            release_candidate(&ImageMetadata::default(), &data)
                .unwrap()
                .revision,
            "a".repeat(40)
        );
        data.descriptor = ImageMetadataRecord::bounded(
            "v2.1",
            "https://github.com/acme/app.git",
            &"b".repeat(40),
        );
        assert!(select(&data).is_none());
        data.manifest = record("2.1-alpine", APP);
        data.descriptor = record("2.1-slim", APP);
        assert!(select(&data).is_none());
    }

    #[test]
    fn rejects_channels_unattributed_values_and_invalid_github_locations() {
        for (ver, source) in [
            ("latest", APP),
            ("main", APP),
            ("24.04", ""),
            ("ac01234ac", APP),
            ("12.0\n", APP),
            ("1.2", "https://u@github.com/org/project"),
            ("1.2", "https://@github.com/org/project"),
            ("1.2", "https://github.com/org"),
            ("1.2", "https://github.com/org/../project"),
            ("2.0", "not a URL"),
        ] {
            assert!(
                select(&ImageMetadata {
                    labels: record(ver, source),
                    ..Default::default()
                })
                .is_none()
            );
        }
        for source in [
            "http://github.com/a/b",
            "https://github.com:443/a/b",
            "https://user@github.com/a/b",
            "https://github.com.invalid/a/b",
            "https://github.com/a/b/releases",
            "https://github.com/a/../third",
            "https://github.com/a/b/blob/../x",
            "https://github.com/a/b%2ftag",
        ] {
            assert!(github_repository(source).is_none(), "{source}");
        }
        for path in [
            "org/image.git#version:docker",
            "org/image/tree/sha",
            "org/image/blob/main/Dockerfile",
            "org/image/",
        ] {
            assert_eq!(
                github_repository(&format!("https://github.com/{path}")).as_deref(),
                Some("org/image")
            );
        }
    }

    #[test]
    fn no_version_ordering_or_rebuild_inference_from_digests_alone() {
        let data = ImageMetadata {
            labels: record("4.0.20.3014-ls11", APP),
            rootfs_digest: Some("old".into()),
            ..Default::default()
        };
        let mut next = ImageMetadata {
            labels: record("4.0.20.3014-ls10", APP),
            ..Default::default()
        };
        let view = describe(target(), &data, &next, None);
        assert_eq!(view.variant.as_deref(), Some("v7"));
        assert_eq!(view.available_version.as_deref(), Some("4.0.20.3014-ls10"));
        assert!(!view.rebuilt);
        next.labels = data.labels.clone();
        assert!(release_candidate(&data, &next).is_none());
        assert!(!describe(target(), &data, &next, None).rebuilt);
        next.rootfs_digest = Some("other".into());
        assert!(describe(target(), &data, &next, None).rebuilt);
        next.labels.as_mut().unwrap().revision.clear();
        assert!(!describe(target(), &data, &next, None).rebuilt);
    }
}
