//! Fresh, read-only volume evidence; protected mutations still inspect their owner daemon.
use super::{DockerClient, DockerError, projection::DockerVolume};
use citadel_docker_api::models::{ContainerSummary, mount_point::Type};
use futures_util::{StreamExt, stream};
use std::collections::{HashMap, HashSet};

fn mounts_complete(container: &ContainerSummary) -> bool {
    container.mounts.as_ref().is_some_and(|mounts| {
        mounts.iter().all(|mount| match mount.r#type {
            Some(Type::Volume | Type::Cluster) => {
                mount.name.as_ref().is_some_and(|n| !n.is_empty())
            }
            Some(_) => true,
            None => false,
        })
    })
}

// A mount can be newer than the disk usage scan. Positive evidence wins
// in either direction, but incomplete summaries cannot establish zero.
fn reconcile_references(volume: &mut DockerVolume, observed: usize, complete: bool) {
    let usage = volume.usage_data.as_ref();
    let reported = usage.and_then(|v| v["RefCount"].as_i64()).unwrap_or(-1);
    let count = match reported.max(observed as i64) {
        0 if !complete => -1,
        count => count,
    };
    let size = usage.and_then(|v| v["Size"].as_i64());
    if count != reported || (count >= 0 && size.is_none()) {
        volume.usage_data =
            Some(serde_json::json!({"Size": size.unwrap_or(-1), "RefCount": count}));
    }
}

impl DockerClient {
    /// Reuse the protection snapshot, which includes stopped containers. One
    /// container may mount the same volume at several destinations.
    pub(super) fn fill_volume_references<'a>(
        volumes: impl IntoIterator<Item = &'a mut DockerVolume>,
        containers: &[ContainerSummary],
    ) {
        let mut complete = true;
        let mut counts = HashMap::new();
        let mut names = HashSet::new();
        for container in containers {
            complete &= mounts_complete(container);
            names.clear();
            for mount in container.mounts.iter().flatten() {
                if matches!(mount.r#type, Some(Type::Volume | Type::Cluster))
                    && let Some(name) = mount.name.as_deref()
                    && names.insert(name)
                {
                    *counts.entry(name).or_default() += 1;
                }
            }
        }
        for volume in volumes {
            let count = counts
                .get(volume.name.as_str())
                .copied()
                .unwrap_or_default();
            reconcile_references(volume, count, complete);
        }
    }

    pub async fn volume_details(
        &self,
        name: &str,
    ) -> Result<(DockerVolume, Vec<ContainerSummary>), DockerError> {
        let generation = self.daemon_generation();
        let inspect = async {
            let mut volume = self.volume_metadata(name).await?;
            self.fill_volume_usage(std::iter::once(&mut volume), false)
                .await?;
            Ok(volume)
        };
        let (mut volume, containers) = tokio::try_join!(
            inspect,
            self.list_container_models(Some(true), None, Some(false), None)
        )?;
        Self::apply_volume_mounts(std::slice::from_mut(&mut volume), &containers);
        let attached = if !containers.iter().all(mounts_complete) {
            // Keep any positive mount evidence even if the filtered read
            // races a detach or the daemon omits an attachment.
            Self::fill_volume_references(std::iter::once(&mut volume), &containers);
            self.volume_containers(name).await?
        } else {
            containers
                .into_iter()
                .filter(|c| {
                    c.mounts.iter().flatten().any(|m| {
                        m.destination.as_deref() == Some(name)
                            || m.name
                                .as_deref()
                                .filter(|v| !v.is_empty())
                                .or(m.source.as_deref())
                                == Some(name)
                    })
                })
                .collect()
        };
        reconcile_references(&mut volume, attached.len(), true);
        self.check_volume_generation(generation)?;
        Ok((volume, attached))
    }

    /// Names belong to a single contiguous, distinct create-event batch.
    pub async fn observe_created_volumes(
        &self,
        names: Vec<String>,
    ) -> Result<Vec<Option<DockerVolume>>, DockerError> {
        let generation = self.daemon_generation();
        let mut metadata = stream::iter(names)
            .map(|name| async move {
                self.volume_metadata(&name)
                    .await
                    .ok()
                    .filter(|volume| volume.name == name)
            })
            .buffered(4)
            .collect::<Vec<_>>()
            .await;
        if metadata.iter().all(Option::is_none) {
            return Ok(metadata);
        }
        let containers = self
            .list_container_models(Some(true), None, Some(false), None)
            .await?;
        self.fill_volume_usage(metadata.iter_mut().flatten(), true)
            .await?;
        Self::fill_volume_references(metadata.iter_mut().flatten(), &containers);
        let policy = super::volume_content_policy::StorageProtection::from_containers(&containers);
        for volume in metadata.iter_mut().flatten() {
            policy.apply(volume);
        }
        self.check_volume_generation(generation)?;
        Ok(metadata)
    }

    fn check_volume_generation(&self, generation: u64) -> Result<(), DockerError> {
        if self.daemon_generation() != generation {
            return Err(DockerError::ProtocolIo(std::io::Error::other(
                "Docker daemon changed during volume observation",
            )));
        }
        Ok(())
    }
}
