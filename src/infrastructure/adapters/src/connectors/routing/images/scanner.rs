//! DeploymentImageScannerJob: one successful registry observation per unique
//! image each cycle, shared by Deployment, Stack, and managed Service checks.
use crate::connectors::registries::digest_cache::ImageDigestCache;
use crate::persistence::postgres::platforms::image_scan;
use citadel_deployments::DeploymentRuntime;
use citadel_stacks::{StackReleaseSource, StackSpec};
use futures_util::future::BoxFuture;
use sqlx::PgPool;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct ImageScanTask {
    pub platform: Uuid,
    pub registry: Uuid,
    pub reference: String,
}
pub trait ImageScanRuntime: Send + Sync {
    fn inspect<'a>(
        &'a self,
        task: &'a ImageScanTask,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, String>>;
}
impl ImageScanRuntime for crate::connectors::routing::deployments::DeploymentRuntimeRouter {
    fn inspect<'a>(
        &'a self,
        task: &'a ImageScanTask,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            self.remote_image_digest(task.platform, task.registry, &task.reference, cancel)
                .await
                .map(|entry| entry.digest)
                .map_err(|error| error.to_string())
        })
    }
}
pub struct ImageScanner {
    pool: PgPool,
    runtime: Arc<dyn ImageScanRuntime>,
    cache: Arc<ImageDigestCache>,
    git: Option<Arc<citadel_git::GitRepositoryExecutionService>>,
}
impl ImageScanner {
    pub fn new(
        pool: PgPool,
        runtime: Arc<dyn ImageScanRuntime>,
        cache: Arc<ImageDigestCache>,
    ) -> Self {
        Self {
            pool,
            runtime,
            cache,
            git: None,
        }
    }
    pub fn with_git(mut self, git: Arc<citadel_git::GitRepositoryExecutionService>) -> Self {
        self.git = Some(git);
        self
    }
    pub async fn run_cycle(&self, cancel: &CancellationToken) -> Result<usize, sqlx::Error> {
        let (mut tasks, pending) = self.load_tasks(cancel).await?;
        // A slow cycle must never supersede a newer observation made after rotation.
        let started = chrono::Utc::now();
        let scanned = if (tasks.is_empty() && pending.is_empty()) || cancel.is_cancelled() {
            0
        } else {
            let ids: std::collections::BTreeSet<_> = tasks
                .iter()
                .map(|task| task.registry)
                .chain(pending.iter().map(|(_, check)| check.key.registry_id))
                .collect();
            let ids: Vec<_> = ids.into_iter().collect();
            let mut scopes = BTreeMap::new();
            for batch in ids.chunks(256) {
                if cancel.is_cancelled() {
                    return Ok(0);
                }
                scopes.extend(
                    crate::persistence::postgres::registries::pull_configuration::scan_scopes(
                        &self.pool, batch,
                    )
                    .await?,
                );
            }
            tasks.retain_mut(|task| {
                let Some(scope) = scopes.get(&task.registry) else {
                    return false;
                };
                let Ok(reference) = crate::connectors::registries::credentials::scan_reference(
                    scope,
                    &task.reference,
                ) else {
                    return false;
                };
                task.reference = reference;
                true
            });
            for (platform, mut check) in pending {
                if let Some(scope) = scopes.get(&check.key.registry_id)
                    && check.resolve_registry(scope).is_ok()
                {
                    tasks.push(ImageScanTask {
                        platform,
                        registry: check.key.registry_id,
                        reference: check.lookup_reference(),
                    });
                }
            }
            let revisions = scopes
                .into_iter()
                .map(|(id, scope)| (id, scope.revision))
                .collect();
            scan_unique(
                self.runtime.as_ref(),
                &self.cache,
                tasks,
                &revisions,
                started,
                cancel,
            )
            .await
        };
        if !cancel.is_cancelled() {
            self.cache.mark_ready();
        }
        Ok(scanned)
    }
    async fn load_tasks(
        &self,
        cancel: &CancellationToken,
    ) -> Result<
        (
            Vec<ImageScanTask>,
            Vec<(Uuid, citadel_stacks::ManualStackImageCheck)>,
        ),
        sqlx::Error,
    > {
        let mut tasks = Vec::new();
        let mut pending = Vec::new();
        self.external_tasks(false, cancel, &mut tasks).await?;
        let mut after = Uuid::nil();
        while !cancel.is_cancelled() {
            let page = image_scan::stack_images(&self.pool, after).await?;
            let full = page.len() == image_scan::STACK_PAGE as usize;
            for (id, platform, spec, source) in page {
                if cancel.is_cancelled() {
                    return Ok((tasks, pending));
                }
                after = id;
                let Ok(spec) = StackSpec::from_storage_value(spec) else {
                    continue;
                };
                let Ok(source) = source
                    .map(StackReleaseSource::from_storage_value)
                    .transpose()
                else {
                    continue;
                };
                if let Ok(files) = super::super::stacks::update_scanner::applied_compose_files(
                    self.git.as_deref(),
                    &spec,
                    source.as_ref(),
                    cancel,
                )
                .await
                    && let Ok(checks) = citadel_stacks::stack_checks_for_compose(&spec, &files)
                {
                    pending.extend(checks.into_iter().map(|check| (platform, check)));
                }
            }
            if !full {
                break;
            }
        }
        self.external_tasks(true, cancel, &mut tasks).await?;
        Ok((tasks, pending))
    }
    async fn external_tasks(
        &self,
        swarm: bool,
        cancel: &CancellationToken,
        tasks: &mut Vec<ImageScanTask>,
    ) -> Result<(), sqlx::Error> {
        let mut after = Uuid::nil();
        while !cancel.is_cancelled() {
            let page = image_scan::external_images(&self.pool, after, swarm).await?;
            let full = page.len() == image_scan::IMAGE_PAGE as usize;
            for (id, platform, registry, reference) in page {
                after = id;
                if let Some(registry) = registry.and_then(|v| Uuid::parse_str(&v).ok())
                    && let Some(reference) = reference
                {
                    tasks.push(ImageScanTask {
                        platform,
                        registry,
                        reference,
                    });
                }
            }
            if !full {
                break;
            }
        }
        Ok(())
    }
}
async fn scan_unique(
    runtime: &dyn ImageScanRuntime,
    cache: &ImageDigestCache,
    tasks: Vec<ImageScanTask>,
    revisions: &BTreeMap<Uuid, String>,
    started: chrono::DateTime<chrono::Utc>,
    cancel: &CancellationToken,
) -> usize {
    let mut unique = BTreeMap::new();
    for task in tasks {
        if let Some(key) = crate::connectors::registries::digest_cache::key(
            task.platform,
            task.registry,
            &task.reference,
        ) {
            unique.entry(key).or_insert(task);
        }
    }
    let mut count = 0;
    for task in unique.into_values() {
        let revision = if task.registry.is_nil() {
            "anonymous"
        } else if let Some(revision) = revisions.get(&task.registry) {
            revision.as_str()
        } else {
            continue;
        };
        let result = tokio::select! {biased;()=cancel.cancelled()=>break,result=tokio::time::timeout(Duration::from_secs(30),runtime.inspect(&task,cancel))=>result};
        match result {
            Ok(Ok(digest)) => {
                cache.set_revision(
                    task.platform,
                    task.registry,
                    revision.to_owned(),
                    &task.reference,
                    digest,
                    started,
                );
                count += 1;
            }
            _ => {
                cache.failed(task.platform, task.registry, &task.reference, started);
                tracing::warn!(platform_id=%task.platform,"Registry image scan failed")
            }
        }
    }
    count
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    #[derive(Default)]
    struct Runtime(Mutex<Vec<String>>);
    impl ImageScanRuntime for Runtime {
        fn inspect<'a>(
            &'a self,
            task: &'a ImageScanTask,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<String, String>> {
            self.0.lock().unwrap().push(task.reference.clone());
            Box::pin(async move {
                if task.reference == "bad" {
                    Err("unavailable".into())
                } else if task.reference.starts_with("localhost:") {
                    Ok(format!("sha256:{}", task.platform.simple()))
                } else {
                    Ok("sha256:remote".into())
                }
            })
        }
    }
    #[tokio::test]
    async fn anonymous_local_registry_observations_and_failures_are_platform_specific() {
        let runtime = Runtime::default();
        let cache = ImageDigestCache::default();
        let (prod, stage) = (Uuid::now_v7(), Uuid::now_v7());
        let registry = Uuid::nil();
        let reference = "localhost:5000/api:latest";
        let tasks = [prod, stage, prod]
            .into_iter()
            .map(|platform| ImageScanTask {
                platform,
                registry,
                reference: reference.into(),
            })
            .collect();
        let started = chrono::Utc::now();
        assert_eq!(
            scan_unique(
                &runtime,
                &cache,
                tasks,
                &BTreeMap::new(),
                started,
                &CancellationToken::new()
            )
            .await,
            2
        );
        for platform in [prod, stage] {
            let entry = cache
                .get_revision(platform, registry, reference, "anonymous")
                .unwrap();
            assert_eq!(entry.digest, format!("sha256:{}", platform.simple()));
        }
        cache.failed(prod, registry, reference, started);
        assert!(cache.get(prod, registry, reference).is_none());
        assert!(cache.get(stage, registry, reference).is_some());
    }

    #[tokio::test]
    async fn anonymous_checks_survive_revision_filtering_but_never_share_authenticated_entries() {
        let runtime = Runtime::default();
        let cache = ImageDigestCache::default();
        let registry = Uuid::now_v7();
        let reference = "docker.io/library/redis:Release";
        let tasks = [registry, Uuid::nil(), Uuid::nil(), Uuid::now_v7()]
            .into_iter()
            .map(|registry| ImageScanTask {
                platform: Uuid::now_v7(),
                registry,
                reference: reference.into(),
            })
            .collect();
        let started = chrono::Utc::now();
        let scanned = scan_unique(
            &runtime,
            &cache,
            tasks,
            &BTreeMap::from([(registry, "3:7".into())]),
            started,
            &CancellationToken::new(),
        )
        .await;
        assert_eq!(scanned, 2);
        assert!(
            cache
                .get_revision(Uuid::nil(), registry, reference, "3:7")
                .is_some()
        );
        assert!(
            cache
                .get_revision(Uuid::nil(), registry, reference, "3:8")
                .is_none()
        );
        assert!(
            cache
                .get_revision(Uuid::nil(), Uuid::nil(), reference, "anonymous")
                .is_some()
        );
        cache.failed(Uuid::nil(), Uuid::nil(), reference, started);
        assert!(cache.get(Uuid::nil(), Uuid::nil(), reference).is_none());
        assert!(
            cache
                .get_revision(Uuid::nil(), registry, reference, "3:7")
                .is_some()
        );
    }

    #[tokio::test]
    async fn scanner_inspects_unique_image_once_across_platforms_and_continues_after_failure() {
        let runtime = Runtime::default();
        let cache = ImageDigestCache::default();
        let registry = Uuid::now_v7();
        cache.set_revision(
            Uuid::nil(),
            registry,
            "1:2".into(),
            "bad",
            "old".into(),
            chrono::Utc::now(),
        );
        let tasks = ["nginx", "nginx:latest", "bad", "redis"]
            .into_iter()
            .map(|reference| ImageScanTask {
                platform: Uuid::now_v7(),
                registry,
                reference: reference.into(),
            })
            .collect();
        assert_eq!(
            scan_unique(
                &runtime,
                &cache,
                tasks,
                &BTreeMap::from([(registry, "1:2".to_owned())]),
                chrono::Utc::now(),
                &CancellationToken::new()
            )
            .await,
            2
        );
        assert_eq!(runtime.0.lock().unwrap().len(), 3);
        assert_eq!(
            cache.get(Uuid::nil(), registry, "nginx").unwrap().digest,
            "sha256:remote"
        );
        assert_eq!(
            cache.get(Uuid::nil(), registry, "nginx").unwrap().revision,
            "1:2"
        );
        assert!(cache.get(Uuid::nil(), registry, "bad").is_none());
    }
}
