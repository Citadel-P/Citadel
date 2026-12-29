//! Share image inventory only within one scheduled page, keyed by resolved daemon binding.
use super::{DockerClient, PlatformTarget, StackError, update_scanner::runtime_failure};
use crate::connectors::agent::execution::AgentExecutionClient;
use crate::connectors::containers::inspection::verified_image_reference;
use crate::connectors::containers::ownership::{Owner, owner};
use crate::persistence::postgres::stacks::runtime_inventory::ProjectEvidence;
use citadel_platforms::{ConnectorKind, RuntimeContainerSummary};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(PartialEq)]
struct Binding {
    connector: ConnectorKind,
    address: String,
    node: Option<String>,
    session: Option<Uuid>,
}

impl Binding {
    fn resolve(
        target: &PlatformTarget,
        peer: Option<&AgentExecutionClient>,
    ) -> Result<Self, StackError> {
        Ok(Self {
            connector: target.connector,
            address: target.address.clone(),
            node: target.node_id.clone(),
            session: match peer {
                Some(AgentExecutionClient::Edge(s)) if s.is_closed() => {
                    return Err(StackError::Cancelled);
                }
                Some(AgentExecutionClient::Edge(s)) => Some(s.id),
                _ => None,
            },
        })
    }
}

#[derive(Default)]
pub(super) struct BatchObservations {
    standalone: Mutex<BTreeMap<Uuid, (Binding, Arc<StackImageInventory>)>>,
    swarm: Mutex<BTreeMap<Uuid, (Binding, Arc<SwarmImageInventory>)>>,
}

#[derive(Default)]
pub(super) struct SwarmImageInventory {
    pub(super) services: OnceCell<BTreeMap<String, Vec<citadel_platforms::RuntimeSwarmService>>>,
    pub(super) placement: OnceCell<(
        Vec<citadel_platforms::RuntimeSwarmNode>,
        Vec<citadel_platforms::RuntimeSwarmTask>,
    )>,
}

impl BatchObservations {
    pub(super) fn swarm(
        &self,
        target: &PlatformTarget,
        peer: Option<&AgentExecutionClient>,
    ) -> Result<Arc<SwarmImageInventory>, StackError> {
        let binding = Binding::resolve(target, peer)?;
        let mut entries = self.swarm.lock().unwrap();
        if let Some((_, value)) = entries.get(&target.id).filter(|(key, _)| *key == binding) {
            return Ok(value.clone());
        }
        let value = Arc::new(SwarmImageInventory::default());
        entries.insert(target.id, (binding, value.clone()));
        Ok(value)
    }
}

#[derive(Default)]
pub(super) struct StackImageInventory {
    owned: BTreeMap<(String, String), BTreeSet<String>>,
    legacy: BTreeMap<(String, String), BTreeSet<String>>,
    projects: BTreeMap<String, BTreeMap<String, Member>>,
    pub(super) images: BTreeMap<String, Vec<String>>,
}

struct Member {
    service: String,
    image: String,
    image_id: String,
    owner: Result<Option<Owner>, ()>,
}

#[derive(Default)]
pub(super) struct RuntimeImages<'a> {
    pub references: BTreeMap<String, String>,
    pub ids: BTreeMap<String, BTreeSet<String>>,
    unresolved: Vec<(&'a str, &'a Member)>,
}

impl<'a> RuntimeImages<'a> {
    fn record_reference(&mut self, service: &str, reference: &str) -> Result<(), StackError> {
        let current = self.references.entry(service.to_owned()).or_default();
        if current.is_empty() {
            current.push_str(reference);
        } else if current != reference {
            // Never choose a tag from one replica of a mixed rollout.
            return Err(StackError::Conflict("The Stack has replicas with different image references. Finish the rollout before checking images.".into()));
        }
        Ok(())
    }

    pub(super) async fn resolve_missing<F>(
        &mut self,
        spec: &citadel_stacks::StackSpec,
        files: &[String],
        imported: bool,
        inspect: impl Fn(&'a str) -> F,
    ) -> Result<(), StackError>
    where
        F: Future<Output = Result<serde_json::Value, StackError>> + Send,
    {
        if self.unresolved.is_empty() {
            return Ok(());
        }
        let needed =
            citadel_stacks::ManualStackImageCheck::runtime_services(spec, files, imported)?;
        for (id, member) in std::mem::take(&mut self.unresolved) {
            if !needed.contains(&member.service) {
                continue;
            }
            if id.is_empty() || member.image_id.is_empty() {
                return Err(changed_members());
            }
            let inspection = inspect(id).await?;
            let reference = verified_image_reference(&inspection, id, &member.image_id)
                .ok_or_else(|| {
                    StackError::Conflict(format!(
                        "Docker could not confirm the image reference for service '{}'.",
                        member.service
                    ))
                })?;
            self.record_reference(&member.service, reference)?;
        }
        Ok(())
    }
}

pub(super) fn changed_members() -> StackError {
    StackError::Conflict(
        "Docker project membership changed. Review the imported Stack before checking images."
            .into(),
    )
}

impl StackImageInventory {
    /// Project labels scope the lookup. An imported workload can retain
    /// orphan labels, so also check the exact IDs and owner reviewed at import.
    pub(super) fn verified_images(
        &self,
        stack: Uuid,
        project: &str,
        evidence: Option<&ProjectEvidence>,
    ) -> Result<RuntimeImages<'_>, StackError> {
        let members = self.projects.get(project);
        let expected = evidence.map(|e| e.containers.iter().collect::<BTreeSet<_>>());
        if let Some(expected) = &expected
            && (expected.is_empty() || members.is_none_or(|m| m.len() != expected.len()))
        {
            return Err(changed_members());
        }
        let mut images = RuntimeImages::default();
        for (id, member) in members.into_iter().flatten() {
            if let (Some(evidence), Some(expected)) = (evidence, &expected) {
                if !expected.contains(id)
                    || !member
                        .owner
                        .is_ok_and(|value| super::verified_member(evidence, stack, id, value))
                {
                    return Err(changed_members());
                }
            } else if member.owner != Ok(Some(Owner::Stack(stack))) {
                continue;
            }
            // Docker's list can report just the image ID after its tag moves.
            // Defer inspection until ownership of the entire project is verified.
            let image = member.image.trim();
            if image == member.image_id
                || (image.len() >= 12 && image.bytes().all(|c| c.is_ascii_hexdigit()))
                || citadel_platforms::image_reference::repository(image).is_none()
            {
                images.unresolved.push((id, member));
                images.references.entry(member.service.clone()).or_default();
            } else {
                images.record_reference(&member.service, image)?;
            }
            images
                .ids
                .entry(member.service.clone())
                .or_default()
                .insert(member.image_id.clone());
        }
        Ok(images)
    }

    pub(super) fn service_images(
        &self,
        stack: &str,
        project: &str,
        service: &str,
    ) -> impl Iterator<Item = &String> {
        self.owned
            .get(&(stack.into(), service.into()))
            .into_iter()
            .flatten()
            .chain(
                self.legacy
                    .get(&(project.into(), service.into()))
                    .into_iter()
                    .flatten(),
            )
    }
    pub(super) async fn observe(
        docker: &DockerClient,
        target: &PlatformTarget,
        peer: Option<&AgentExecutionClient>,
        batch: Option<&BatchObservations>,
        manual_scope: Option<(&str, &str)>,
        cancel: &CancellationToken,
    ) -> Result<Arc<Self>, StackError> {
        let binding = Binding::resolve(target, peer)?;
        if let Some(batch) = batch
            && let Some((_, inventory)) = batch
                .standalone
                .lock()
                .unwrap()
                .get(&target.id)
                .filter(|(key, _)| *key == binding)
        {
            return Ok(inventory.clone());
        }
        let list = |label: Option<String>| async move {
            if let Some(peer) = peer {
                let result = match label {
                    Some(label) => peer.list_containers_by_label(&label, cancel).await,
                    None => peer.list_containers(cancel).await,
                };
                result.map_err(runtime_failure)
            } else {
                let filters = label.map(|label| serde_json::json!({"label":[label]}).to_string());
                Ok(docker
                    .list_containers_filtered(true, filters.as_deref())
                    .await
                    .map_err(runtime_failure)?
                    .into_iter()
                    .map(citadel_docker::client::runtime::map_container)
                    .collect())
            }
        };
        let inventory = async {
            let containers = if let Some((stack, project)) = manual_scope {
                let mut containers = list(Some(format!("com.citadel.stack-id={stack}"))).await?;
                containers
                    .extend(list(Some(format!("com.docker.compose.project={project}"))).await?);
                containers
            } else {
                list(None).await?
            };
            let images = if let Some(peer) = peer {
                peer.image_digests(cancel).await.map_err(runtime_failure)?
            } else {
                docker
                    .image_digest_catalog()
                    .await
                    .map_err(runtime_failure)?
            };
            let mut inventory = Self {
                images,
                ..Default::default()
            };
            for container in containers {
                inventory.insert(container);
            }
            Ok(Arc::new(inventory))
        };
        let inventory = tokio::select! {biased; ()=cancel.cancelled()=>return Err(StackError::Cancelled),result=inventory=>result}?;
        if let Some(batch) = batch {
            batch
                .standalone
                .lock()
                .unwrap()
                .insert(target.id, (binding, Arc::clone(&inventory)));
        }
        Ok(inventory)
    }
    fn insert(&mut self, container: RuntimeContainerSummary) {
        let mut labels = container.labels;
        if let Some(project) = labels.get("com.docker.compose.project") {
            let owner = if container.is_system
                || container.is_swarm_task
                || labels
                    .get("com.docker.compose.oneoff")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true"))
                || labels
                    .get("com.docker.compose.service")
                    .is_none_or(String::is_empty)
            {
                Err(())
            } else {
                owner(&labels).map_err(|_| ())
            };
            self.projects.entry(project.clone()).or_default().insert(
                container.id,
                Member {
                    service: labels
                        .get("com.docker.compose.service")
                        .cloned()
                        .unwrap_or_default(),
                    image: container.image,
                    image_id: container.image_id.clone(),
                    owner,
                },
            );
        }
        let Some(service) = labels.remove("com.docker.compose.service") else {
            return;
        };
        if let Some(owner) = labels.remove("com.citadel.stack-id") {
            self.owned
                .entry((owner, service))
                .or_default()
                .insert(container.image_id);
        } else if !labels.contains_key("com.citadel.deployment-id")
            && let Some(project) = labels.remove("com.docker.compose.project")
        {
            self.legacy
                .entry((project, service))
                .or_default()
                .insert(container.image_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn container(id: &str, former: Option<Uuid>) -> RuntimeContainerSummary {
        let mut labels = BTreeMap::from([
            ("com.docker.compose.service".into(), "web".into()),
            ("com.docker.compose.project".into(), "demo".into()),
        ]);
        if let Some(owner) = former {
            labels.insert("com.citadel.managed".into(), "true".into());
            labels.insert("com.citadel.stack-id".into(), owner.to_string());
        }
        RuntimeContainerSummary {
            id: id.into(),
            image_id: "sha256:one".into(),
            image: "nginx:stable".into(),
            labels,
            ..Default::default()
        }
    }

    #[test]
    fn imports_require_reviewed_ids_and_consistent_ownership() {
        let stack = Uuid::now_v7();
        for former_owner in [None, Some(Uuid::now_v7())] {
            let evidence = ProjectEvidence {
                containers: vec!["one".into()],
                former_owner,
                ..Default::default()
            };
            let verified = |inventory: &StackImageInventory| {
                inventory
                    .verified_images(stack, "demo", Some(&evidence))
                    .map(|_| ())
            };
            let mut inventory = StackImageInventory::default();
            assert!(verified(&inventory).is_err());
            inventory.insert(container("two", former_owner));
            assert!(verified(&inventory).is_err());
            inventory.insert(container("one", former_owner));
            assert!(verified(&inventory).is_err());
            let mut inventory = StackImageInventory::default();
            inventory.insert(container("one", Some(Uuid::now_v7())));
            assert!(verified(&inventory).is_err());
            let mut protected = container("one", former_owner);
            protected.is_system = true;
            inventory.insert(protected);
            assert!(verified(&inventory).is_err());
            inventory.insert(container("one", former_owner));
            let verified = inventory
                .verified_images(stack, "demo", Some(&evidence))
                .unwrap();
            assert_eq!(verified.references["web"], "nginx:stable");
            assert_eq!(verified.ids["web"], BTreeSet::from(["sha256:one".into()]));
        }
    }

    #[test]
    fn never_guess_a_tag_from_disagreeing_replicas() {
        let mut inventory = StackImageInventory::default();
        inventory.insert(container("one", None));
        let mut second = container("two", None);
        second.image = "nginx:alpine".into();
        inventory.insert(second);
        let evidence = ProjectEvidence {
            containers: vec!["one".into(), "two".into()],
            ..Default::default()
        };
        assert!(
            inventory
                .verified_images(Uuid::now_v7(), "demo", Some(&evidence))
                .is_err()
        );
    }

    fn host_spec() -> citadel_stacks::StackSpec {
        serde_json::from_value(json!({
            "$type": "Host", "host": {"directory": "/srv/demo", "composePaths": ["compose.yaml"]},
            "registryId": Uuid::now_v7(), "projectName": "demo"
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn imported_stack_recovers_the_original_tag_only_for_id_only_members() {
        let mut inventory = StackImageInventory::default();
        let mut proxy = container("proxy-id", None);
        proxy
            .labels
            .insert("com.docker.compose.service".into(), "proxy".into());
        proxy.image_id = format!("sha256:{}", "a".repeat(64));
        proxy.image = proxy.image_id.clone();
        let image_id = proxy.image_id.clone();
        inventory.insert(proxy);
        inventory.insert(container("web-id", None));
        let mut pinned = container("pinned-id", None);
        pinned
            .labels
            .insert("com.docker.compose.service".into(), "pinned".into());
        pinned.image = pinned.image_id.clone();
        inventory.insert(pinned);
        let evidence = ProjectEvidence {
            host: true,
            containers: vec!["proxy-id".into(), "web-id".into(), "pinned-id".into()],
            ..Default::default()
        };
        let mut images = inventory
            .verified_images(Uuid::now_v7(), "demo", Some(&evidence))
            .unwrap();
        let files = ["services:\n  proxy:\n    image: traefik:latest\n  web:\n    image: nginx:stable\n  pinned:\n    image: busybox@sha256:abc".to_owned()];
        images
            .resolve_missing(&host_spec(), &files, true, async |id| {
                assert_eq!(id, "proxy-id");
                Ok(json!({"id": id, "image": image_id, "config": {"image": "traefik:v3.8"}}))
            })
            .await
            .unwrap();
        assert_eq!(images.references["proxy"], "traefik:v3.8");
        assert_eq!(images.ids["proxy"], BTreeSet::from([image_id]));
        assert_eq!(images.references["web"], "nginx:stable");
    }

    #[tokio::test]
    async fn interpolated_replicas_must_confirm_the_same_tag_and_identity() {
        let stack = Uuid::now_v7();
        let mut inventory = StackImageInventory::default();
        inventory.insert(container("one", Some(stack)));
        let mut second = container("two", Some(stack));
        second.image = "00c9734983e7".into();
        inventory.insert(second);
        let files = ["services:\n  web:\n    image: nginx:${TAG}".to_owned()];
        for (id, image, tag, valid) in [
            ("two", "sha256:one", "nginx:stable", true),
            ("other", "sha256:one", "nginx:stable", false),
            ("two", "sha256:other", "nginx:stable", false),
            ("two", "sha256:one", "nginx:alpine", false),
            ("two", "sha256:one", "sha256:one", false),
            ("two", "sha256:one", "", false),
        ] {
            let mut images = inventory.verified_images(stack, "demo", None).unwrap();
            let result = images
                .resolve_missing(&host_spec(), &files, false, async |requested| {
                    assert_eq!(requested, "two");
                    Ok(json!({"Id": id, "Image": image, "Config": {"Image": tag}}))
                })
                .await;
            assert_eq!(result.is_ok(), valid, "{id} {image} {tag}");
        }
    }

    #[tokio::test]
    async fn swarm_inventory_is_lazy_and_scoped_to_the_page_and_connection() {
        let page = BatchObservations::default();
        let mut target = PlatformTarget {
            id: Uuid::now_v7(),
            connector: ConnectorKind::Local,
            address: "first".into(),
            node_id: None,
            standalone: false,
            status: citadel_primitives::PlatformStatus::Online,
        };
        let first = page.swarm(&target, None).unwrap();
        first
            .services
            .get_or_init(|| async { BTreeMap::new() })
            .await;
        let second = page.swarm(&target, None).unwrap();
        assert!(second.services.initialized());
        assert!(!second.placement.initialized());
        assert!(
            !BatchObservations::default()
                .swarm(&target, None)
                .unwrap()
                .services
                .initialized()
        );
        target.address = "replacement".into();
        assert!(!page.swarm(&target, None).unwrap().services.initialized());
    }
    #[test]
    fn stopped_members_keep_explicit_ownership_and_deduplicate_legacy_matches() {
        let mut inventory = StackImageInventory::default();
        for (image, owner, project, deployment) in [
            ("owned", Some("one"), "misleading", None),
            ("foreign", Some("two"), "shared", None),
            ("legacy", None, "shared", None),
            ("legacy", None, "shared", None),
            ("deployment", None, "shared", Some("other")),
        ] {
            let mut labels = BTreeMap::from([
                ("com.docker.compose.service".into(), "web".into()),
                ("com.docker.compose.project".into(), project.into()),
            ]);
            if let Some(id) = owner {
                labels.insert("com.citadel.stack-id".into(), id.into());
            }
            if let Some(id) = deployment {
                labels.insert("com.citadel.deployment-id".into(), id.into());
            }
            inventory.insert(RuntimeContainerSummary {
                labels,
                image_id: image.into(),
                state: "exited".into(),
                ..Default::default()
            });
        }
        assert_eq!(
            inventory
                .service_images("one", "shared", "web")
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["owned", "legacy"]
        );
    }
}
