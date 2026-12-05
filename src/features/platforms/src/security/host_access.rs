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
        // The image fingerprint cannot attest to executable content supplied by other volume writers.
        let has_volume = if service.is_some() {
            config["volumes_from"]
                .as_array()
                .is_some_and(|sources| !sources.is_empty())
                || config["volumes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|m| m["type"] == "volume")
        } else {
            config["HostConfig"]["Mounts"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|m| m["Type"] == "volume")
        };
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
        for (service, config) in [
            (
                None,
                json!({"HostConfig":{"Mounts":[{"Type":"volume","ReadOnly":true}]}}),
            ),
            (
                Some("web"),
                json!({"volumes":[{"type":"volume","read_only":true}]}),
            ),
            (Some("web"), json!({"volumes_from":["writer"]})),
        ] {
            assert!(
                admission
                    .host_request(LimitMetric::HostNetwork, service, "host", &image, &config)
                    .is_none()
            );
            assert!(
                admission
                    .host_request(
                        LimitMetric::HostNetwork,
                        service,
                        "host",
                        &image,
                        &json!({})
                    )
                    .is_some()
            );
        }
    }
}
