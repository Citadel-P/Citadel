//! Approval identity for a specific effective workload configuration.
use super::{LimitMetric, WorkloadAdmission};
use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostRequest {
    pub metric: LimitMetric,
    pub service: Option<String>,
    pub access: String,
    pub image: String,
    pub fingerprint: String,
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
        metric: LimitMetric,
        service: Option<&str>,
        access: &str,
        image: &str,
        config: &serde_json::Value,
    ) -> Option<HostRequest> {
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
        })
    }

    pub fn approves_host_request(&self, request: &HostRequest) -> bool {
        self.allowances.iter().any(|grant| {
            grant.host_request.as_ref() == Some(request)
                && grant.service == request.service
                && grant.metric == request.metric
                && grant.expires_at.is_none_or(|end| end > Utc::now())
        })
    }
}
