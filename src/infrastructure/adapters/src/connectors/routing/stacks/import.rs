use super::*;
use crate::connectors::containers::ownership::{Owner, owner};
use citadel_stacks::host::{HOST_SOURCE_LABEL, HostSelection};
use std::collections::BTreeMap;
use std::path::Path;

impl StackRuntimeRouter {
    pub(super) async fn orphaned_stack_owner(
        &self,
        owners: &[Option<Owner>],
    ) -> Result<Option<Uuid>, StackError> {
        let Some(Some(Owner::Stack(id))) = owners.iter().find(|owner| owner.is_some()) else {
            if owners.iter().any(Option::is_some) {
                return Err(StackError::Conflict(
                    "The project has unsupported Citadel ownership labels.".into(),
                ));
            }
            return Ok(None);
        };
        if owners.iter().any(|owner| *owner != Some(Owner::Stack(*id))) {
            return Err(StackError::Conflict(
                "The project contains mixed Citadel owners or unmanaged workloads.".into(),
            ));
        }
        if crate::persistence::postgres::stacks::runtime_inventory::stack_exists(&self.pool, *id)
            .await?
        {
            return Err(StackError::Conflict(
                "The project is owned by an existing Citadel Stack.".into(),
            ));
        }
        Ok(Some(*id))
    }

    pub(super) async fn compose_import(
        &self,
        platform_id: Uuid,
        project: &str,
        allowed_owner: Option<Uuid>,
        discovered: Option<&HostSelection>,
        cancel: &CancellationToken,
    ) -> Result<Option<StackImportClaim>, StackError> {
        // A Host review only concerns one project. Asking for an entire
        // Platform can exceed the Agent's response limit on a busy daemon.
        let mut containers = self
            .containers_with_label(
                platform_id,
                &format!("com.docker.compose.project={project}"),
                cancel,
            )
            .await?;
        containers.retain(|c| {
            c.labels
                .get("com.docker.compose.project")
                .is_some_and(|p| p == project)
        });
        containers.sort_by(|a, b| a.id.cmp(&b.id));
        if containers.is_empty() && discovered.is_none() {
            return Ok(None);
        }
        crate::persistence::postgres::stacks::runtime_inventory::validate_import_containers(
            &self.pool,
            platform_id,
            project,
            containers.iter().map(|c| c.id.clone()).collect(),
            allowed_owner,
        )
        .await?;
        // A files-only link also requires agreement with persisted inventory.
        if containers.is_empty() {
            return Ok(None);
        }
        let mut owners = Vec::new();
        let mut grouped = BTreeMap::<String, ComposeProjectRuntimeService>::new();
        let mut hash = Sha256::new();
        for container in &containers {
            if container.is_system || container.is_swarm_task {
                return Err(StackError::Conflict(
                    "System or Swarm task containers cannot be imported as a Compose project."
                        .into(),
                ));
            }
            owners.push(
                owner(&container.labels).map_err(|message| StackError::Conflict(message.into()))?,
            );
            hash.update(serde_json::to_vec(&container.labels).map_err(runtime_io)?);
            let name = container
                .labels
                .get("com.docker.compose.service")
                .filter(|name| !name.is_empty())
                .ok_or_else(|| {
                    StackError::Conflict(
                        "Compose service labels are missing. Refresh the Platform and retry."
                            .into(),
                    )
                })?;
            let service =
                grouped
                    .entry(name.clone())
                    .or_insert_with(|| ComposeProjectRuntimeService {
                        name: name.clone(),
                        image: Some(container.image.clone()),
                        container_count: 0,
                        states: Vec::new(),
                    });
            service.container_count += 1;
            service.states.push(container.state.clone());
        }
        let orphaned_owner_id = if let Some(current) = allowed_owner {
            let evidence =
                crate::persistence::postgres::stacks::runtime_inventory::project_evidence(
                    &self.pool,
                    current,
                    platform_id,
                    project,
                )
                .await?;
            // Only unlabelled candidates can be added by this explicit review.
            if !evidence.host
                || containers.iter().zip(&owners).any(|(c, owner)| {
                    owner.is_some() && !verified_member(&evidence, current, &c.id, *owner)
                })
            {
                return Err(StackError::ProjectInUse);
            }
            evidence.former_owner
        } else {
            self.orphaned_stack_owner(&owners).await?
        };
        if let Some(host) = discovered {
            // Only a unanimous former Stack owner can account for private
            // staging paths. Never infer ownership from a directory name.
            let former_source = if containers
                .iter()
                .any(|c| c.labels.contains_key(HOST_SOURCE_LABEL))
            {
                orphaned_owner_id
                    .and_then(|owner| host.source_fingerprint(platform_id, owner, project))
            } else {
                None
            };
            let mut needs_review = false;
            for container in &containers {
                match check_discovered_source(&container.labels, host, former_source.as_deref()) {
                    Err(StackError::HostImportReviewRequired) => needs_review = true,
                    result => result?,
                }
            }
            if needs_review {
                return Err(StackError::HostImportReviewRequired);
            }
        }
        if allowed_owner.is_some() || discovered.is_some() {
            hash.update(
                serde_json::to_vec(
                    &containers
                        .iter()
                        .map(|c| (&c.id, &c.name, &c.image, &c.state))
                        .collect::<Vec<_>>(),
                )
                .map_err(runtime_io)?,
            );
        }
        Ok(Some(StackImportClaim {
            git_source: None,
            service_ids: Vec::new(),
            orphaned_owner_id,
            platform_id,
            platform_name: String::new(),
            project_name: project.into(),
            import_kind: StackImportKind::ComposeProject,
            runtime_fingerprint: hash
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            service_names: grouped.keys().cloned().collect(),
            container_ids: containers.iter().map(|c| c.id.clone()).collect(),
            container_names: containers.iter().map(|c| c.name.clone()).collect(),
            services: grouped.into_values().collect(),
        }))
    }
}

// Discovery infers the project from disk. Unlike an explicit single-project
// import, a name match alone cannot override conflicting Docker evidence.
fn check_discovered_source(
    labels: &BTreeMap<String, String>,
    host: &HostSelection,
    former_source: Option<&str>,
) -> Result<(), StackError> {
    if labels
        .get("com.docker.compose.oneoff")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    {
        return Err(StackError::Conflict(
            "The project contains one-off containers. Review it in Add Stack.".into(),
        ));
    }
    let dir = labels.get("com.docker.compose.project.working_dir");
    let files = labels.get("com.docker.compose.project.config_files");
    if former_source.is_some() || labels.contains_key(HOST_SOURCE_LABEL) {
        if former_source == labels.get(HOST_SOURCE_LABEL).map(String::as_str)
            && let (Some(dir), Some(files)) = (dir, files)
            && staged_host_files(dir, files, host)
        {
            return Ok(());
        }
        return Err(StackError::Conflict(
            "The previous Stack used a different Host selection. Review the project in Add Stack."
                .into(),
        ));
    }
    let different_dir = dir.is_some_and(|dir| Path::new(dir) != Path::new(&host.directory));
    let different_files = files.is_some_and(|files| {
        let expected = host
            .compose_paths
            .iter()
            .map(|file| format!("{}/{file}", host.directory))
            .collect::<Vec<_>>()
            .join(",");
        files != &expected
    });
    if different_dir || different_files {
        if labels.contains_key("com.citadel.stack-id")
            && let (Some(dir), Some(files)) = (dir, files)
            && staged_host_files(dir, files, host)
        {
            return Err(StackError::HostImportReviewRequired);
        }
        return Err(StackError::Conflict(
            "Docker reports different project paths. Review the project in Add Stack.".into(),
        ));
    }
    Ok(())
}

// Local Core and Agents use different private roots. Compare the ordered
// inputs relative to that root and allow only the overlays Apply generates.
// No path supplied by Docker is opened.
fn staged_host_files(working: &str, files: &str, host: &HostSelection) -> bool {
    let root = if host.base().is_empty() {
        working
    } else if let Some(root) = working.strip_suffix(&format!("/{}", host.base())) {
        root
    } else {
        return false;
    };
    let path = Path::new(root);
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let local = name
        .strip_prefix("citadel-stack-run-")
        .and_then(|ids| ids.split_once('-'))
        .is_some_and(|(first, second)| {
            Uuid::parse_str(first).is_ok() && Uuid::parse_str(second).is_ok()
        });
    let agent = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|dir| dir == "runs")
        && Uuid::parse_str(name).is_ok();
    if !path.is_absolute() || !(local || agent) || root.split('/').any(|p| matches!(p, "." | ".."))
    {
        return false;
    }
    let mut files = files.split(',').peekable();
    for file in &host.compose_paths {
        if files.next() != Some(format!("{root}/{file}").as_str()) {
            return false;
        }
    }
    files.next_if_eq(&format!("{root}/.citadel/citadel.build-images.yml").as_str());
    let private_dir = files
        .peek()
        .and_then(|file| file.rsplit_once('/'))
        .map(|(dir, _)| dir)
        .filter(|dir| {
            dir.starts_with('/')
                && !dir.split('/').any(|p| matches!(p, "." | ".."))
                && dir
                    .rsplit('/')
                    .next()
                    .is_some_and(|name| name.starts_with(".tmp"))
        });
    let private = |file: &str, name: &str| {
        private_dir.is_some_and(|dir| file.rsplit_once('/') == Some((dir, name)))
    };
    files.next_if(|file| private(file, "host-paths.json"));
    files.next_if(|file| private(file, "network-labels.json"));
    files.next().is_some_and(|file| {
        file == format!("{root}/.citadel/citadel.labels.yml") || private(file, "ownership.yaml")
    }) && files.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_host_requires_the_original_selection_and_ordered_staged_files() {
        let host = HostSelection {
            directory: "/srv/web".into(),
            target: "daemon:1:42".into(),
            compose_paths: vec!["compose.yaml".into(), "compose.override.yml".into()],
            ..Default::default()
        };
        let platform = Uuid::now_v7();
        let owner = Uuid::now_v7();
        let fingerprint = host.source_fingerprint(platform, owner, "web").unwrap();
        let generated = citadel_stacks::create_ownership_labels_override(
            &["services: {web: {image: nginx}, cache: {image: redis}}".into()],
            owner,
            Uuid::now_v7(),
            false,
            Some(&fingerprint),
        )
        .unwrap();
        assert!(!generated.contains(&host.directory) && !generated.contains(&host.target));
        let document: Value = serde_yaml_ng::from_str(&generated).unwrap();
        let mut labels: BTreeMap<String, String> =
            serde_json::from_value(document["services"]["web"]["labels"].clone()).unwrap();
        assert_eq!(
            document["services"]["cache"]["labels"][HOST_SOURCE_LABEL],
            fingerprint
        );
        let dir = "com.docker.compose.project.working_dir";
        let files = "com.docker.compose.project.config_files";
        let local = format!(
            "/tmp/citadel-stack-run-{}-{}",
            Uuid::now_v7().simple(),
            Uuid::now_v7().simple()
        );
        let agent = format!("/data/runs/{}", Uuid::now_v7());
        for root in [&local, &agent] {
            labels.insert(dir.into(), root.clone());
            let inputs = format!("{root}/compose.yaml,{root}/compose.override.yml");
            let staged = format!(
                "{inputs},/tmp/.tmpABC/host-paths.json,/tmp/.tmpABC/network-labels.json,{root}/.citadel/citadel.labels.yml"
            );
            labels.insert(files.into(), staged.clone());
            let check = |labels: &BTreeMap<_, _>, expected: Option<&str>| {
                check_discovered_source(labels, &host, expected)
            };
            assert!(check(&labels, Some(&fingerprint)).is_ok());
            assert!(check(&labels, None).is_err());
            labels.insert(
                files.into(),
                format!("{inputs},{root}/.citadel/citadel.build-images.yml,{root}/.citadel/citadel.labels.yml"),
            );
            assert!(check(&labels, Some(&fingerprint)).is_ok());
            labels.insert(files.into(), staged.clone());
            for other in [
                HostSelection {
                    directory: "/other/web".into(),
                    ..host.clone()
                },
                HostSelection {
                    target: "daemon:1:99".into(),
                    ..host.clone()
                },
                HostSelection {
                    profiles: vec!["extra".into()],
                    ..host.clone()
                },
            ] {
                let expected = other.source_fingerprint(platform, owner, "web");
                assert!(check_discovered_source(&labels, &other, expected.as_deref()).is_err());
            }
            for wrong in [
                staged.replace(
                    &inputs,
                    &format!("{root}/compose.override.yml,{root}/compose.yaml"),
                ),
                staged.replace("network-labels.json", "other.json"),
                staged.replace(".tmpABC/network", ".tmpXYZ/network"),
                format!("{staged},/tmp/extra.yml"),
            ] {
                labels.insert(files.into(), wrong);
                assert!(check(&labels, Some(&fingerprint)).is_err());
            }
            labels.insert(
                files.into(),
                format!("{inputs},/tmp/.tmpABC/ownership.yaml"),
            );
            assert!(check(&labels, Some(&fingerprint)).is_ok());
            let mut unmarked = labels.clone();
            unmarked.remove(HOST_SOURCE_LABEL);
            assert!(check(&unmarked, Some(&fingerprint)).is_err());
            assert!(matches!(
                check(&unmarked, None),
                Err(StackError::HostImportReviewRequired)
            ));
            labels.insert("com.docker.compose.oneoff".into(), "True".into());
            assert!(check(&labels, Some(&fingerprint)).is_err());
            labels.remove("com.docker.compose.oneoff");
        }
    }

    #[test]
    fn discovery_rejects_mismatched_paths_and_one_off_containers() {
        let host = HostSelection {
            directory: "/srv/web".into(),
            compose_paths: vec!["compose.yaml".into(), "compose.override.yml".into()],
            ..Default::default()
        };
        let files = "com.docker.compose.project.config_files";
        let dir = "com.docker.compose.project.working_dir";
        let mut labels = BTreeMap::from([
            (
                files.into(),
                "/srv/web/compose.yaml,/srv/web/compose.override.yml".into(),
            ),
            (dir.into(), "/srv/web".into()),
        ]);
        assert!(check_discovered_source(&labels, &host, None).is_ok());
        labels.insert(files.into(), "/srv/web/compose.yaml".into());
        assert!(check_discovered_source(&labels, &host, None).is_err());
        labels.remove(files);
        labels.insert(dir.into(), "/other/web".into());
        assert!(check_discovered_source(&labels, &host, None).is_err());
        labels.remove(dir);
        labels.insert("com.docker.compose.oneoff".into(), "True".into());
        assert!(check_discovered_source(&labels, &host, None).is_err());
    }
}
