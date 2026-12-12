//! Periodic read-only checks share the resource scheduler and its cancellation scope.
use super::{PolicyError, WorkloadPolicy};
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
    pub membership: String,
    pub fingerprint: String,
    pub context: Option<String>,
    pub offset: usize,
    pub reasons: BTreeSet<String>,
    pub truncated: bool,
    pub oldest: Option<DateTime<Utc>>,
    pub partial: bool,
    #[serde(default)]
    pub issue: Option<String>,
}

impl ScanProgress {
    fn record_issue(&mut self, reason: &'static str, service: Option<&str>) {
        self.partial = true;
        self.issue.get_or_insert_with(|| match service {
            Some(name)
                if !name.is_empty()
                    && name.len() <= 128
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) =>
            {
                format!("Service {name}: {reason}")
            }
            _ => reason.to_owned(),
        });
    }
}

fn inspection_issue(kind: RuntimeErrorKind) -> &'static str {
    match kind {
        RuntimeErrorKind::Unavailable => "The platform connector was unavailable.",
        RuntimeErrorKind::Timeout => "The runtime inspection timed out.",
        RuntimeErrorKind::NotFound => "The expected runtime was not found.",
        RuntimeErrorKind::Conflict => {
            "Citadel could not verify the workload identity or current runtime evidence."
        }
        RuntimeErrorKind::Authentication | RuntimeErrorKind::PermissionDenied => {
            "The connector could not authorize this inspection."
        }
        _ => "The runtime could not provide the required evidence.",
    }
}

pub struct ScanClaim {
    pub platform: Uuid,
    pub id: Uuid,
    pub attempt: Uuid,
    pub generation: i64,
    pub revision: i64,
    pub policy: WorkloadPolicy,
    pub project: Option<String>,
    pub daemon: Option<String>,
    pub stack: bool,
    pub template: bool,
    pub targets: Vec<ScanTarget>,
    pub progress: ScanProgress,
}

pub struct Observation {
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
                let (outcome, unavailable) = inspect_until(
                    self.runtime.as_ref(),
                    &mut work,
                    cancel,
                    deadline,
                    checked == 0,
                )
                .await;
                self.store.finish(&work, outcome).await?;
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
async fn inspect_until(
    runtime: &dyn WorkloadObserver,
    work: &mut ScanClaim,
    cancel: &CancellationToken,
    deadline: tokio::time::Instant,
    first: bool,
) -> (&'static str, bool) {
    let start = (work.progress.offset, work.progress.oldest);
    match tokio::time::timeout_at(deadline, check_workload(runtime, work, cancel)).await {
        Ok(Ok(outcome)) => (outcome, false),
        Ok(Err(error)) => {
            work.progress
                .record_issue(inspection_issue(error.kind), None);
            (
                "Unverified",
                matches!(
                    error.kind,
                    RuntimeErrorKind::Unavailable | RuntimeErrorKind::Timeout
                ),
            )
        }
        // Only the first workload had a full budget. Retrying a stalled
        // inspection as a continuation would keep a manual run open forever.
        Err(_) if first && (work.progress.offset, work.progress.oldest) == start => {
            work.progress
                .record_issue(inspection_issue(RuntimeErrorKind::Timeout), None);
            ("Unverified", false)
        }
        Err(_) => ("Continuing", false),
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
        w.progress.record_issue(
            "Citadel could not verify the expected workload members in platform inventory.",
            None,
        );
        return Ok("Unverified");
    }
    if w.stack {
        runtime.verify_members(w, cancel).await?;
    }
    use sha2::{Digest, Sha256};
    let membership = Sha256::digest(
        serde_json::to_vec(&(&w.targets, &w.project, w.generation, w.revision))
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
    for index in w.progress.offset..(w.progress.offset + 8).min(w.targets.len()) {
        let target = &w.targets[index];
        match runtime.observe(w, target, w.policy.clone(), cancel).await {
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
                if !result.complete {
                    w.progress.record_issue(
                        "The runtime did not provide all required evidence.",
                        target.service.as_deref(),
                    );
                }
                for reason in result.reasons {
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
                w.progress
                    .record_issue(inspection_issue(e.kind), target.service.as_deref());
                return Err(e);
            }
            Err(error) => w
                .progress
                .record_issue(inspection_issue(error.kind), target.service.as_deref()),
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
        delay: std::time::Duration,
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
                tokio::time::sleep(self.delay).await;
                self.calls.lock().unwrap().push(target.id.clone());
                Ok(Observation {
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
            project: Some("project".into()),
            daemon: Some("host".into()),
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
                delay: Default::default(),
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
                work.progress
                    .issue
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Service web: ")),
                expected == "Unverified"
            );
            assert_eq!(
                observer.calls.into_inner().unwrap(),
                work.targets
                    .iter()
                    .map(|t| t.id.clone())
                    .collect::<Vec<_>>()
            );
        }
    }
    #[derive(Default)]
    struct DispatchStore {
        progress: Mutex<std::collections::BTreeMap<Uuid, serde_json::Value>>,
        finished: Mutex<Vec<(Uuid, &'static str, usize)>>,
        earlier_workload: bool,
    }

    impl ScanStore for DispatchStore {
        fn platforms(&self) -> BoxFuture<'_, Result<Vec<Uuid>, PolicyError>> {
            Box::pin(async { Ok(vec![Uuid::nil()]) })
        }
        fn due(&self, _: Uuid) -> BoxFuture<'_, Result<Vec<Uuid>, PolicyError>> {
            Box::pin(async {
                let mut ids = Vec::new();
                if self.earlier_workload {
                    ids.push(Uuid::from_u128(1));
                }
                ids.push(Uuid::nil());
                ids.retain(|id| {
                    !self
                        .finished
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|r| r.0 == *id && r.1 == "Complete")
                });
                Ok(ids)
            })
        }
        fn claim(
            &self,
            _: Uuid,
            id: Uuid,
        ) -> BoxFuture<'_, Result<Option<ScanClaim>, PolicyError>> {
            Box::pin(async move {
                let mut work = stack();
                work.id = id;
                if !id.is_nil() {
                    work.targets.truncate(6);
                }
                if let Some(saved) = self.progress.lock().unwrap().remove(&id) {
                    work.progress = serde_json::from_value(saved).unwrap();
                }
                Ok(Some(work))
            })
        }
        fn finish<'a>(
            &'a self,
            work: &'a ScanClaim,
            outcome: &'static str,
        ) -> BoxFuture<'a, Result<(), PolicyError>> {
            Box::pin(async move {
                self.finished
                    .lock()
                    .unwrap()
                    .push((work.id, outcome, work.progress.offset));
                if outcome == "Continuing" {
                    self.progress
                        .lock()
                        .unwrap()
                        .insert(work.id, serde_json::to_value(&work.progress).unwrap());
                }
                Ok(())
            })
        }
        fn notify(&self, _: Uuid) -> BoxFuture<'_, Result<(), PolicyError>> {
            Box::pin(async { Ok(()) })
        }
        fn defer_platform(&self, _: Uuid) -> BoxFuture<'_, Result<(), PolicyError>> {
            panic!("dispatch budget must not mark the platform unavailable")
        }
    }

    #[tokio::test(start_paused = true)]
    async fn full_dispatch_without_progress_reports_an_unverified_check() {
        let store = Arc::new(DispatchStore::default());
        let service = WorkloadScanService {
            store: store.clone(),
            runtime: Arc::new(Observer {
                calls: Default::default(),
                incomplete: None,
                delay: std::time::Duration::from_secs(31),
            }),
        };
        service.run(&CancellationToken::new()).await.unwrap();
        assert_eq!(
            *store.finished.lock().unwrap(),
            [(Uuid::nil(), "Unverified", 0)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn dispatch_budget_resumes_at_first_unfinished_target() {
        for (earlier_workload, delay_ms, expected) in [
            (false, 4000, vec![("Continuing", 7), ("Complete", 10)]),
            (
                true,
                4000,
                vec![("Continuing", 1), ("Continuing", 8), ("Complete", 10)],
            ),
            // The first workload consumes 27s, leaving too little time for one target.
            (
                true,
                4500,
                vec![("Continuing", 0), ("Continuing", 6), ("Complete", 10)],
            ),
        ] {
            let store = Arc::new(DispatchStore {
                earlier_workload,
                ..Default::default()
            });
            let observer = Arc::new(Observer {
                calls: Default::default(),
                incomplete: None,
                delay: std::time::Duration::from_millis(delay_ms),
            });
            let service = WorkloadScanService {
                store: store.clone(),
                runtime: observer.clone(),
            };
            let cancel = CancellationToken::new();
            for _ in 0..3 {
                service.run(&cancel).await.unwrap();
            }
            let outcomes: Vec<_> = store
                .finished
                .lock()
                .unwrap()
                .iter()
                .filter(|(id, _, _)| id.is_nil())
                .map(|(_, outcome, offset)| (*outcome, *offset))
                .collect();
            assert_eq!(outcomes, expected);
            let calls = observer.calls.lock().unwrap();
            assert_eq!(
                calls[if earlier_workload { 6 } else { 0 }..],
                (0..10).map(|id| id.to_string()).collect::<Vec<_>>()
            );
        }
    }

    #[tokio::test]
    async fn changed_target_set_discards_earlier_slices() {
        let cancel = CancellationToken::new();
        let observer = Observer {
            calls: Default::default(),
            incomplete: None,
            delay: Default::default(),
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
