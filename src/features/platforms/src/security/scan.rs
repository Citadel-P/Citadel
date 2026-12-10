//! Periodic read-only checks share the resource scheduler and its cancellation scope.
use super::{LimitAllowance, PolicyError, WorkloadAdmission, WorkloadPolicy};
use crate::{RuntimeCapabilityError, RuntimeErrorKind};
use chrono::{DateTime, Utc};
use futures_util::{StreamExt, future::BoxFuture, stream};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ScanTarget {
    pub id: String,
    pub node: Option<String>,
    pub service: Option<String>,
    pub version: Option<i64>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct ScanProgress {
    pub raised_limits: bool,
    pub membership: String,
    pub fingerprint: String,
    pub context: Option<String>,
    pub offset: usize,
    pub reasons: BTreeSet<String>,
    pub truncated: bool,
    pub oldest: Option<DateTime<Utc>>,
    pub partial: bool,
}

pub struct ScanClaim {
    pub platform: Uuid,
    pub id: Uuid,
    pub attempt: Uuid,
    pub generation: i64,
    pub revision: i64,
    pub policy: WorkloadPolicy,
    pub allowances: Vec<LimitAllowance>,
    pub expires: Option<DateTime<Utc>>,
    pub project: Option<String>,
    pub daemon: Option<String>,
    pub host_approvals: Vec<(String, Option<String>)>,
    pub stack: bool,
    pub template: bool,
    pub targets: Vec<ScanTarget>,
    pub progress: ScanProgress,
}

pub struct Observation {
    pub host_deviations: Vec<String>,
    pub context: String,
    pub fingerprint: String,
    pub complete: bool,
    pub reasons: Vec<String>,
    pub at: DateTime<Utc>,
}
pub trait WorkloadObserver: Send + Sync {
    fn verify_members<'a>(
        &'a self,
        work: &'a ScanClaim,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>>;
    fn observe<'a>(
        &'a self,
        work: &'a ScanClaim,
        target: &'a ScanTarget,
        policy: WorkloadPolicy,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Observation, RuntimeCapabilityError>>;
}
pub trait ScanStore: Send + Sync {
    fn platforms(&self) -> BoxFuture<'_, Result<Vec<Uuid>, PolicyError>>;
    fn due(&self, platform: Uuid) -> BoxFuture<'_, Result<Vec<Uuid>, PolicyError>>;
    fn claim(
        &self,
        platform: Uuid,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Option<ScanClaim>, PolicyError>>;
    fn finish<'a>(
        &'a self,
        claim: &'a ScanClaim,
        outcome: &'static str,
    ) -> BoxFuture<'a, Result<(), PolicyError>>;
    fn notify(&self, platform: Uuid) -> BoxFuture<'_, Result<(), PolicyError>>;
    fn defer_platform(&self, platform: Uuid) -> BoxFuture<'_, Result<(), PolicyError>>;
}
pub struct WorkloadScanService {
    pub store: Arc<dyn ScanStore>,
    pub runtime: Arc<dyn WorkloadObserver>,
}
impl WorkloadScanService {
    pub async fn run(&self, cancel: &CancellationToken) -> Result<usize, PolicyError> {
        let platforms = self.store.platforms().await?;
        let batches = stream::iter(platforms.into_iter().map(|platform| async move {
            let mut checked = 0;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
            for id in self.store.due(platform).await? {
                if tokio::time::Instant::now() >= deadline {
                    break;
                }
                if cancel.is_cancelled() {
                    break;
                }
                let Some(mut work) = self.store.claim(platform, id).await? else {
                    continue;
                };
                if checked == 0 {
                    self.store.notify(platform).await?;
                }
                let result = tokio::time::timeout_at(
                    deadline,
                    check_workload(self.runtime.as_ref(), &mut work, cancel),
                )
                .await;
                let unavailable = matches!(
                    result,
                    Err(_)
                        | Ok(Err(RuntimeCapabilityError {
                            kind: RuntimeErrorKind::Unavailable | RuntimeErrorKind::Timeout,
                            ..
                        }))
                );
                self.store
                    .finish(
                        &work,
                        result.ok().and_then(Result::ok).unwrap_or("Unverified"),
                    )
                    .await?;
                checked += 1;
                if unavailable {
                    self.store.defer_platform(platform).await?;
                    break;
                }
            }
            if checked > 0 {
                self.store.notify(platform).await?;
            }
            Ok::<_, PolicyError>(checked)
        }))
        .buffer_unordered(2)
        .collect::<Vec<_>>();
        tokio::select! {
            biased;
            () = cancel.cancelled() => Ok(0),
            results = batches => results.into_iter().sum(),
        }
    }
}
async fn check_workload(
    runtime: &dyn WorkloadObserver,
    w: &mut ScanClaim,
    cancel: &CancellationToken,
) -> Result<&'static str, RuntimeCapabilityError> {
    if w.targets.is_empty()
        || (w.stack
            && (w.project.is_none()
                || w.targets
                    .iter()
                    .any(|t| t.service.as_deref().is_none_or(str::is_empty))))
        || (!w.stack && w.targets.len() != 1)
    {
        return Ok("Unverified");
    }
    if w.stack {
        runtime.verify_members(w, cancel).await?;
    }
    use sha2::{Digest, Sha256};
    let membership = Sha256::digest(
        serde_json::to_vec(&(
            &w.targets,
            &w.project,
            w.generation,
            w.revision,
            &w.allowances,
            &w.host_approvals,
        ))
        .expect("serializable targets"),
    )
    .iter()
    .map(|b| format!("{b:02x}"))
    .collect::<String>();
    if w.progress.membership != membership
        || w.progress
            .oldest
            .is_some_and(|t| t + chrono::Duration::minutes(30) <= Utc::now())
    {
        w.progress = ScanProgress {
            membership,
            ..Default::default()
        };
    }
    let admission = WorkloadAdmission {
        policy: w.policy.clone(),
        allowances: w.allowances.clone(),
        ..Default::default()
    };
    for index in w.progress.offset..(w.progress.offset + 8).min(w.targets.len()) {
        let target = &w.targets[index];
        let policy = admission.effective_policy(target.service.as_deref(), Utc::now());
        w.progress.raised_limits |= policy.restrict_limits && policy != w.policy;
        match runtime.observe(w, target, policy, cancel).await {
            Ok(result) => {
                if w.progress
                    .context
                    .as_ref()
                    .is_some_and(|s| s != &result.context)
                {
                    return Ok("Pending");
                }
                w.progress.context = Some(result.context);
                w.progress.fingerprint = Sha256::digest(
                    format!("{}{}", w.progress.fingerprint, result.fingerprint).as_bytes(),
                )
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
                w.progress.oldest = Some(w.progress.oldest.map_or(result.at, |t| t.min(result.at)));
                w.progress.partial |= !result.complete;
                let mut reasons = result.reasons;
                if w.host_approvals.iter().any(|(metric, service)| {
                    service == &target.service && result.host_deviations.contains(metric)
                }) {
                    reasons.push("Needs review — the host-access approval could not be verified against this runtime.".into());
                }
                for reason in reasons {
                    let reason = match &target.service {
                        Some(s) => format!("{s} — {reason}"),
                        None => reason,
                    };
                    w.progress.reasons.insert(reason);
                    if w.progress.reasons.len() > 64 {
                        w.progress.truncated = true;
                        w.progress.reasons.pop_last();
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind,
                    RuntimeErrorKind::Unavailable | RuntimeErrorKind::Timeout
                ) =>
            {
                return Err(e);
            }
            Err(_) => w.progress.partial = true,
        }
        w.progress.offset = index + 1;
    }
    Ok(if w.progress.offset < w.targets.len() {
        "Continuing"
    } else if w.progress.partial {
        "Unverified"
    } else {
        "Complete"
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    struct Observer {
        calls: Mutex<Vec<String>>,
        incomplete: Option<String>,
    }
    impl WorkloadObserver for Observer {
        fn verify_members<'a>(
            &'a self,
            _: &'a ScanClaim,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
            Box::pin(async { Ok(()) })
        }
        fn observe<'a>(
            &'a self,
            _: &'a ScanClaim,
            target: &'a ScanTarget,
            _: WorkloadPolicy,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<Observation, RuntimeCapabilityError>> {
            Box::pin(async move {
                self.calls.lock().unwrap().push(target.id.clone());
                Ok(Observation {
                    host_deviations: vec![],
                    at: Utc::now(),
                    complete: Some(&target.id) != self.incomplete.as_ref(),
                    context: "owner".into(),
                    fingerprint: "sample".into(),
                    reasons: vec!["Enable read-only root filesystem.".into()],
                })
            })
        }
    }
    fn stack() -> ScanClaim {
        ScanClaim {
            platform: Uuid::nil(),
            id: Uuid::nil(),
            attempt: Uuid::nil(),
            generation: 1,
            revision: 0,
            policy: WorkloadPolicy::default(),
            allowances: vec![],
            expires: None,
            project: Some("project".into()),
            daemon: Some("host".into()),
            host_approvals: vec![],
            stack: true,
            template: false,
            progress: ScanProgress::default(),
            targets: (0..10)
                .map(|id| ScanTarget {
                    id: id.to_string(),
                    node: None,
                    service: Some("web".into()),
                    version: None,
                })
                .collect(),
        }
    }
    #[tokio::test]
    async fn large_stack_resumes_and_preserves_partial_coverage() {
        let cancel = CancellationToken::new();
        for incomplete in [None, Some("2".into())] {
            let expected = if incomplete.is_some() {
                "Unverified"
            } else {
                "Complete"
            };
            let observer = Observer {
                calls: Default::default(),
                incomplete,
            };
            let mut work = stack();
            assert_eq!(
                check_workload(&observer, &mut work, &cancel).await.unwrap(),
                "Continuing"
            );
            let first = work.progress.oldest;
            assert_eq!(work.progress.offset, 8);
            assert_eq!(
                check_workload(&observer, &mut work, &cancel).await.unwrap(),
                expected
            );
            assert_eq!(work.progress.oldest, first);
            assert_eq!(work.progress.reasons.len(), 1);
            assert_eq!(
                observer.calls.into_inner().unwrap(),
                work.targets
                    .iter()
                    .map(|t| t.id.clone())
                    .collect::<Vec<_>>()
            );
        }
    }
    #[tokio::test]
    async fn changed_target_set_discards_earlier_slices() {
        let cancel = CancellationToken::new();
        let observer = Observer {
            calls: Default::default(),
            incomplete: None,
        };
        let mut work = stack();
        assert_eq!(
            check_workload(&observer, &mut work, &cancel).await.unwrap(),
            "Continuing"
        );
        work.targets[0].id = "replacement".into();
        assert_eq!(
            check_workload(&observer, &mut work, &cancel).await.unwrap(),
            "Continuing"
        );
        assert_eq!(observer.calls.lock().unwrap()[8], "replacement");
        work.targets.clear();
        assert_eq!(
            check_workload(&observer, &mut work, &cancel).await.unwrap(),
            "Unverified"
        );
    }
}
