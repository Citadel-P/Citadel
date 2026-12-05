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
pub enum ExceptionKind {
    Cpu,
    Memory,
    HostNetwork,
    HostDevice,
    HostPath,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct LimitAllowance {
    pub metric: ExceptionKind,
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
    /// The first instant at which a required exception loses its last covering grant.
    pub fn required_grant_deadline(
        &self,
        service: Option<&str>,
        cpu: Option<i64>,
        memory: Option<i64>,
        requests: &[super::HostRequest],
    ) -> Option<DateTime<Utc>> {
        if self.policy.mode != super::PolicyMode::Enforced {
            return None;
        }
        fn coverage_end<'a>(
            grants: impl Iterator<Item = &'a LimitAllowance>,
        ) -> Option<DateTime<Utc>> {
            let mut end = None;
            for grant in grants {
                let expiry = grant.expires_at?;
                end = Some(end.map_or(expiry, |last: DateTime<Utc>| last.max(expiry)));
            }
            end
        }
        let limits = [
            (ExceptionKind::Cpu, cpu, self.policy.max_nano_cpus),
            (ExceptionKind::Memory, memory, self.policy.max_memory_bytes),
        ];
        let limit_deadlines = limits.into_iter().filter_map(|(metric, actual, bound)| {
            let actual = actual?;
            if !self.policy.restrict_limits || actual <= bound? {
                return None;
            }
            coverage_end(self.allowances.iter().filter(|g| {
                g.metric == metric
                    && (g.service.is_none() || g.service.as_deref() == service)
                    && g.maximum.is_some_and(|max| max >= actual)
            }))
        });
        limit_deadlines
            .chain(requests.iter().filter_map(|request| {
                coverage_end(self.allowances.iter().filter(|g| {
                    g.metric == request.metric
                        && g.service == request.service
                        && g.host_request.as_ref() == Some(request)
                }))
            }))
            .min()
    }

    pub fn effective_policy(&self, service: Option<&str>, now: DateTime<Utc>) -> WorkloadPolicy {
        let mut policy = self.policy.clone();
        for grant in &self.allowances {
            if (grant.service.is_some() && grant.service.as_deref() != service)
                || grant.expires_at.is_some_and(|end| end <= now)
            {
                continue;
            }
            let bound = match grant.metric {
                ExceptionKind::Cpu => &mut policy.max_nano_cpus,
                ExceptionKind::Memory => &mut policy.max_memory_bytes,
                ExceptionKind::HostNetwork
                | ExceptionKind::HostDevice
                | ExceptionKind::HostPath => {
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
    fn only_a_required_grant_sets_the_replacement_deadline() {
        let now = Utc::now();
        let later = now + chrono::Duration::minutes(1);
        let mut a = WorkloadAdmission::default();
        a.policy.restrict_limits = true;
        a.policy.max_memory_bytes = Some(1024);
        let grant = |service: &str, until| LimitAllowance {
            metric: ExceptionKind::Memory,
            maximum: Some(4096),
            host_request: None,
            service: Some(service.into()),
            expires_at: until,
        };
        a.allowances = vec![
            grant("db", Some(now)),
            grant("db", Some(later)),
            grant("web", Some(now)),
        ];
        let deadline = |a: &WorkloadAdmission, mem| {
            a.required_grant_deadline(Some("db"), None, Some(mem), &[])
        };
        assert_eq!(deadline(&a, 2048), Some(later));
        assert_eq!(deadline(&a, 1024), None);
        for mode in [
            super::super::PolicyMode::Evaluate,
            super::super::PolicyMode::Disabled,
        ] {
            a.policy.mode = mode;
            assert_eq!(deadline(&a, 2048), None);
        }
        a.policy.mode = super::super::PolicyMode::Enforced;
        a.allowances.push(grant("db", None));
        assert_eq!(deadline(&a, 2048), None);
    }

    #[test]
    fn allowance_applies_only_to_the_live_bound_for_one_service() {
        let now = Utc::now();
        let mut admission = WorkloadAdmission::default();
        admission.policy.restrict_limits = true;
        admission.policy.max_memory_bytes = Some(1024);
        admission.allowances = vec![LimitAllowance {
            metric: ExceptionKind::Memory,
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
