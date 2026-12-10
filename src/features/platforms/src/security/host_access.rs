//! Approval identity for a specific effective workload configuration.
use super::{ExceptionKind, WorkloadAdmission};
use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostRequest {
    pub metric: ExceptionKind,
    pub service: Option<String>,
    pub access: String,
    pub image: String,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_definition: Option<String>,
}

/// Display the exact attachment submitted for review after owning-daemon path verification.
pub fn bind_access(source: &str, target: &str, read_only: bool) -> String {
    format!(
        "{source} → {target} ({})",
        if read_only { "read-only" } else { "read-write" }
    )
}

impl HostRequest {
    /// Serialize only the reviewed fields for the authenticated Agent response.
    pub fn evidence(&self) -> String {
        serde_json::to_string(self).expect("host request is serializable")
    }
}

impl WorkloadAdmission {
    pub fn host_request(
        &self,
        metric: ExceptionKind,
        service: Option<&str>,
        access: &str,
        image: &str,
        config: &serde_json::Value,
        has_volume: bool,
    ) -> Option<HostRequest> {
        // A reviewed image cannot attest to executable content supplied by other volume writers.
        if has_volume {
            return None;
        }
        let key = self.review_key?;
        if !super::immutable_image(image) {
            return None;
        }
        let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).ok()?;
        let mut config = config.clone();
        config.sort_all_objects();
        let input = serde_json::to_vec(&(metric, service, access, image, config)).ok()?;
        mac.update(&input);
        let mut fingerprint = String::with_capacity(64);
        for byte in mac.finalize().into_bytes() {
            write!(fingerprint, "{byte:02x}").expect("write to string");
        }
        Some(HostRequest {
            metric,
            service: service.map(str::to_owned),
            access: access.to_owned(),
            image: image.to_owned(),
            fingerprint,
            checked_commit: None,
            checked_definition: None,
        })
    }

    pub fn approves_host_request(&self, request: &HostRequest) -> bool {
        self.allowances.iter().any(|grant| {
            grant.matches_host_request(request)
                && grant.expires_at.is_none_or(|end| end > Utc::now())
        })
    }
}

impl super::LimitAllowance {
    pub(super) fn matches_host_request(&self, request: &HostRequest) -> bool {
        self.metric == request.metric
            && self.service == request.service
            && self.host_request.as_ref().is_some_and(|approved| {
                approved.fingerprint == request.fingerprint
                    && approved.image == request.image
                    && approved.access == request.access
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn host_approval_excludes_shared_volume_content_even_when_mounted_read_only() {
        let admission = WorkloadAdmission {
            review_key: Some(uuid::Uuid::now_v7()),
            ..Default::default()
        };
        let image = format!("sha256:{}", "a".repeat(64));
        for service in [None, Some("web")] {
            assert!(
                admission
                    .host_request(
                        ExceptionKind::HostNetwork,
                        service,
                        "host",
                        &image,
                        &json!({}),
                        true
                    )
                    .is_none()
            );
            assert!(
                admission
                    .host_request(
                        ExceptionKind::HostNetwork,
                        service,
                        "host",
                        &image,
                        &json!({}),
                        false
                    )
                    .is_some()
            );
        }
    }
}
