use super::{WorkloadAdmission, WorkloadPolicy};
use chrono::{DateTime, Utc};
use citadel_primitives::ResourceType;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub struct WorkloadTarget {
    pub platform: Uuid,
    pub kind: ResourceType,
    pub id: Uuid,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum LimitMetric {
    Cpu,
    Memory,
    HostNetwork,
    HostDevice,
    HostPath,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct LimitAllowance {
    pub metric: LimitMetric,
    pub maximum: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_request: Option<super::HostRequest>,
    pub service: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
}
pub struct LimitException {
    pub id: Uuid,
    pub allowance: LimitAllowance,
    pub principal: Option<Uuid>,
    pub reason: String,
    pub creator: Uuid,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

pub enum ExceptionChange {
    Grant {
        allowance: LimitAllowance,
        principal: Option<Uuid>,
        reason: String,
    },
    Revoke(Uuid),
}

impl WorkloadAdmission {
    pub fn effective_policy(&self, service: Option<&str>, now: DateTime<Utc>) -> WorkloadPolicy {
        let mut policy = self.policy.clone();
        for grant in &self.allowances {
            if (grant.service.is_some() && grant.service.as_deref() != service)
                || grant.expires_at.is_some_and(|end| end <= now)
            {
                continue;
            }
            let bound = match grant.metric {
                LimitMetric::Cpu => &mut policy.max_nano_cpus,
                LimitMetric::Memory => &mut policy.max_memory_bytes,
                LimitMetric::HostNetwork | LimitMetric::HostDevice | LimitMetric::HostPath => {
                    continue;
                }
            };
            if let (Some(max), Some(approved)) = (bound, grant.maximum) {
                *max = (*max).max(approved);
            }
        }
        policy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allowance_applies_only_to_the_live_bound_for_one_service() {
        let now = Utc::now();
        let mut admission = WorkloadAdmission::default();
        admission.policy.restrict_limits = true;
        admission.policy.max_memory_bytes = Some(1024);
        admission.allowances = vec![LimitAllowance {
            metric: LimitMetric::Memory,
            maximum: Some(2048),
            host_request: None,
            service: Some("database".into()),
            expires_at: Some(now + chrono::Duration::minutes(1)),
        }];
        for (service, time, expected) in [
            (Some("database"), now, 2048),
            (Some("worker"), now, 1024),
            (None, now, 1024),
            (Some("database"), now + chrono::Duration::minutes(1), 1024),
        ] {
            let policy = admission.effective_policy(service, time);
            assert_eq!(policy.max_memory_bytes, Some(expected));
            assert_eq!(policy.max_nano_cpus, None);
            let support = crate::DockerSecurityObservation {
                memory_limit: Some(true),
                ..Default::default()
            };
            assert_eq!(
                policy.uses_raised_limit(&admission.policy, None, Some(2048), &support),
                expected == 2048
            );
            for memory in [None, Some(0), Some(1024), Some(2049)] {
                assert!(!policy.uses_raised_limit(&admission.policy, None, memory, &support));
            }
            for value in [None, Some(0), Some(expected + 1)] {
                let evidence = crate::DockerSecurityObservation {
                    memory_limit: Some(true),
                    ..Default::default()
                };
                assert_eq!(policy.limit_violations(None, value, &evidence).len(), 1);
            }
        }
    }
}
