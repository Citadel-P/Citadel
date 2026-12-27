//! Storage protection is evaluated by the owning daemon, including stopped
//! containers. Names and cached Core inventory are not a security boundary.
use super::{DockerClient, DockerError, projection::DockerVolume};
use citadel_docker_api::models::ContainerSummary;
use std::{collections::HashSet, path::PathBuf};

/// Protected mounts are shared only within one read-only admission operation.
#[derive(Default)]
pub(crate) struct OperationMounts {
    storage: tokio::sync::OnceCell<StorageProtection>,
    project: Option<ProjectProjection>,
    host_data: HashSet<PathBuf>,
}

struct ProjectProjection {
    executor: String,
    source: PathBuf,
    destination: PathBuf,
    writable: bool,
}
impl OperationMounts {
    // Only Host operations supply exact data grants from the executor's
    // configuration. Ordinary container actions have an empty set.
    #[cfg(target_os = "linux")]
    pub(crate) fn with_host_data(mut self, paths: impl Iterator<Item = PathBuf>) -> Self {
        self.host_data = paths.collect();
        self
    }

    fn protected_home(&self, path: &std::path::Path) -> bool {
        let home = std::path::Path::new("/home");
        home.starts_with(path) || (path.starts_with(home) && !self.host_data.contains(path))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn host_project(
        executor: String,
        source: PathBuf,
        destination: PathBuf,
        writable: bool,
    ) -> Self {
        Self {
            project: Some(ProjectProjection {
                executor,
                source,
                destination,
                writable,
            }),
            ..Default::default()
        }
    }
    async fn get(&self, docker: &DockerClient) -> Result<&StorageProtection, DockerError> {
        self.storage
            .get_or_try_init(|| async {
                let containers = docker
                    .list_container_models(Some(true), None, Some(false), None)
                    .await?;
                Ok(StorageProtection::for_operation(
                    &containers,
                    self.project.as_ref(),
                ))
            })
            .await
    }
}
impl DockerClient {
    /// Local-driver storage has a different identity on every Swarm node.
    pub async fn verify_swarm_storage_placement(
        &self,
        constraints: &serde_json::Value,
    ) -> Result<(), &'static str> {
        let info = self
            .info()
            .await
            .map_err(|_| "Cannot verify the Swarm manager identity for this mount.")?;
        self.verify_manager_placement(constraints, &info, &mut None)
            .await
    }

    /// The manager can attest local storage and kernel capabilities only for itself.
    pub(crate) async fn verify_manager_placement(
        &self,
        constraints: &serde_json::Value,
        info: &super::projection::DockerInfo,
        manager_is_only_node: &mut Option<Result<(), &'static str>>,
    ) -> Result<(), &'static str> {
        let swarm = info
            .swarm
            .as_ref()
            .filter(|s| s.control_available && !s.node_id.is_empty())
            .ok_or("Cannot verify the Swarm manager identity.")?;
        if constraints
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .filter_map(|v| v.split_once("=="))
            .any(|(key, value)| key.trim() == "node.id" && value.trim() == swarm.node_id)
        {
            return Ok(());
        }
        if let Some(result) = *manager_is_only_node {
            return result;
        }
        let result = match self.list_swarm_nodes().await {
            Ok(nodes) if nodes.len() == 1 && nodes[0].id == swarm.node_id => Ok(()),
            Ok(_) => Err(
                "Cannot verify the target node. Constrain the service to the verified manager node ID.",
            ),
            Err(_) => Err("Cannot verify storage placement against current Swarm membership."),
        };
        *manager_is_only_node = Some(result);
        result
    }

    /// Bind sources must be checked on the Unix daemon host that will perform the mount.
    pub async fn verify_workload_binds(&self, sources: &[String]) -> Result<(), &'static str> {
        self.verify_binds_in_operation(sources, &OperationMounts::default())
            .await
    }
    pub(crate) async fn verify_binds_in_operation(
        &self,
        sources: &[String],
        snapshot: &OperationMounts,
    ) -> Result<(), &'static str> {
        if sources.is_empty() {
            return Ok(());
        }
        if sources.len() > 256 || !matches!(self.endpoint(), super::DockerEndpoint::Unix(_)) {
            return Err("Cannot verify bind sources on this Docker host. Use a managed volume.");
        }
        let info = self
            .info()
            .await
            .map_err(|_| "Citadel could not inspect the Docker data directory to check this bind mount. Check daemon access or use a managed volume.")?;
        let data = std::path::Path::new(&info.docker_root_dir);
        if !data.is_absolute() {
            return Err(
                "Docker did not report an absolute data directory. Use a managed volume so the workload does not need a host path.",
            );
        }
        let protected = snapshot.get(self).await.map_err(|_| "Citadel could not inspect container mounts to check the host path. Check daemon access or use a managed volume.")?;
        if protected.incomplete {
            return Err(
                "Docker returned incomplete mount information. Use a managed volume or retry once the daemon can report the mounts.",
            );
        }
        let root = tokio::fs::canonicalize(self.host_disk.root())
            .await
            .map_err(|_| "The host filesystem projection is unavailable. Use a managed volume.")?;
        for source in sources {
            crate::bind_mount::validate_bind_path(source).map_err(
                |_| "Select a normalized application data path outside system directories.",
            )?;
            let path = std::path::Path::new(source);
            let overlaps =
                |other: &std::path::Path| path.starts_with(other) || other.starts_with(path);
            if crate::stacks::exposes_socket(source, self.endpoint()).unwrap_or(true)
                || overlaps(data)
                || snapshot.protected_home(path)
                || protected.bind_sources.iter().any(|other| overlaps(other))
                || [
                    "/etc",
                    "/boot",
                    "/usr",
                    "/lib",
                    "/lib64",
                    "/bin",
                    "/sbin",
                    "/root",
                    "/var/spool",
                    "/var/lib/systemd",
                    "/var/lib/containers",
                ]
                .iter()
                .any(|other| overlaps(std::path::Path::new(other)))
            {
                return Err(
                    "The mount overlaps protected host storage. Use a managed application volume.",
                );
            }
            let projected = root.join(path.strip_prefix("/").map_err(|_| "Invalid host path.")?);
            let resolved = tokio::fs::canonicalize(&projected)
                .await
                .map_err(|_| "Citadel could not resolve the bind source. Check that the path exists on the Docker host and is accessible.")?;
            let metadata = tokio::fs::metadata(&resolved)
                .await
                .map_err(|_| "Citadel could not inspect the bind source. Choose an accessible regular file or directory on the Docker host.")?;
            if resolved != projected || !(metadata.is_dir() || metadata.is_file()) {
                return Err(
                    "Select an existing, canonical regular file or directory on the Docker host.",
                );
            }
        }
        Ok(())
    }

    /// Reuse one snapshot of protected mounts for every named volume in the operation.
    /// For each source, track whether it must exist and whether every attachment is read-only.
    pub async fn verify_workload_volumes(
        &self,
        names: &std::collections::BTreeMap<String, (bool, bool)>,
        access: citadel_platforms::security::WorkloadStorageAccess,
    ) -> Result<(), WorkloadVolumeError> {
        self.verify_volumes_in_operation(names, access, &OperationMounts::default())
            .await
    }
    pub(crate) async fn verify_volumes_in_operation(
        &self,
        names: &std::collections::BTreeMap<String, (bool, bool)>,
        access: citadel_platforms::security::WorkloadStorageAccess,
        snapshot: &OperationMounts,
    ) -> Result<(), WorkloadVolumeError> {
        if names.is_empty() {
            return Ok(());
        }
        let generation = self.daemon_generation();
        let mut volumes = Vec::new();
        for (name, &(required, read_only)) in names {
            match self.volume_metadata(name).await {
                Ok(volume) if &volume.name == name => {
                    if !access.allows(read_only) {
                        return Err(WorkloadVolumeError::PermissionDenied);
                    }
                    volumes.push(volume);
                }
                Err(DockerError::Api { status, .. })
                    if status == reqwest::StatusCode::NOT_FOUND && !required => {}
                _ => {
                    return Err(
                        "Citadel could not inspect an attached volume. Verify that it exists and is accessible on the owning daemon.".into(),
                    );
                }
            }
        }
        if !volumes.is_empty() {
            let policy = snapshot.get(self).await.map_err(|_| "Citadel could not check which volumes contain protected data. Verify that the daemon can report its containers and mounts.")?;
            for volume in &mut volumes {
                policy.apply(volume);
            }
        }
        if self.daemon_generation() != generation {
            return Err(
                "The Docker daemon changed during the volume check. Retry so Citadel can verify the current mounts.".into(),
            );
        }
        if volumes
            .iter()
            .any(|v| v.content_access_allowed != Some(true))
        {
            return Err(
                "The workload references protected storage or an unverifiable volume backing store. Choose a dedicated local application volume.".into(),
            );
        }
        Ok(())
    }

    pub(super) async fn apply_volume_content_policy(
        &self,
        volumes: &mut [DockerVolume],
    ) -> Result<Vec<ContainerSummary>, DockerError> {
        if volumes.is_empty() {
            return Ok(Vec::new());
        }
        // One metadata-only request for the batch; no filesystem scans or
        // per-volume container inspections. all=true also protects stopped Core.
        let containers = self
            .list_container_models(Some(true), None, Some(false), None)
            .await?;
        Self::apply_volume_mounts(volumes, &containers);
        Ok(containers)
    }

    pub(super) fn apply_volume_mounts(
        volumes: &mut [DockerVolume],
        containers: &[ContainerSummary],
    ) {
        let policy = StorageProtection::from_containers(containers);
        for volume in volumes {
            policy.apply(volume);
        }
    }
}

pub enum WorkloadVolumeError {
    PermissionDenied,
    Verification(&'static str),
}

impl WorkloadVolumeError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::PermissionDenied => {
                "Attaching an existing volume requires Platform Read and Volume Download. Writable mounts also require Volume Write."
            }
            Self::Verification(message) => message,
        }
    }
}

impl From<&'static str> for WorkloadVolumeError {
    fn from(message: &'static str) -> Self {
        Self::Verification(message)
    }
}

#[derive(Default)]
pub(super) struct StorageProtection {
    volumes: HashSet<String>,
    bind_sources: HashSet<PathBuf>,
    incomplete: bool,
}

impl StorageProtection {
    pub(super) fn apply(&self, volume: &mut DockerVolume) {
        volume.is_system = self.is_system(volume);
        // Deletion also relies on this distinction. A custom driver can deny
        // browsing even when the system mount check completed successfully.
        volume.content_access_allowed = if volume.is_system {
            Some(false)
        } else if self.incomplete
            || (!self.bind_sources.is_empty()
                && !std::path::Path::new(&volume.mountpoint).is_absolute())
        {
            None
        } else {
            Some(volume.driver == "local" && volume.options.is_empty())
        };
    }
    pub(super) fn from_containers(containers: &[ContainerSummary]) -> Self {
        Self::for_operation(containers, None)
    }
    fn for_operation(containers: &[ContainerSummary], project: Option<&ProjectProjection>) -> Self {
        let mut policy = Self::default();
        for container in containers {
            let Some(labels) = &container.labels else {
                continue;
            };
            let role = labels
                .get("com.citadel.system-role")
                .map(|s| s.to_ascii_lowercase());
            // Temporary helpers mount customer data and must not classify it as
            // system storage. All other explicitly marked system roles qualify.
            if matches!(role.as_deref(), Some("volume-helper" | "backup-helper")) {
                continue;
            }
            let system = labels
                .get("com.citadel.system")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
                || role.as_ref().is_some_and(|v| !v.is_empty());
            if !system {
                continue;
            }
            let Some(mounts) = &container.mounts else {
                policy.incomplete = true;
                continue;
            };
            for mount in mounts {
                if mount.r#type.is_none() {
                    policy.incomplete = true;
                }
                if mount.r#type == Some(citadel_docker_api::models::mount_point::Type::Volume) {
                    match mount.name.as_ref().filter(|name| !name.is_empty()) {
                        Some(name) => {
                            policy.volumes.insert(name.clone());
                        }
                        None => policy.incomplete = true,
                    }
                }
                if mount.r#type == Some(citadel_docker_api::models::mount_point::Type::Bind) {
                    // A Host command already proved this exact mapping by
                    // inspecting the running executor and both mount tables.
                    // Do not infer access from a role or a path alone.
                    if project.is_some_and(|p| {
                        container.id.as_ref() == Some(&p.executor)
                            && mount.rw == Some(p.writable)
                            && mount.source.as_deref().map(std::path::Path::new)
                                == Some(p.source.as_path())
                            && mount.destination.as_deref().map(std::path::Path::new)
                                == Some(p.destination.as_path())
                    }) {
                        continue;
                    }
                    // Core's documented read-only host telemetry mount does not
                    // make every workload volume system storage.
                    // Rootless installations can expose just the daemon data
                    // root at /host/<absolute source>, rather than all of '/'.
                    if mount.rw == Some(false)
                        && mount
                            .source
                            .as_deref()
                            .zip(mount.destination.as_deref())
                            .is_some_and(|(source, destination)| {
                                telemetry_mount(source, destination)
                            })
                    {
                        continue;
                    }
                    match mount.source.as_ref().map(PathBuf::from) {
                        Some(path) if path.is_absolute() => {
                            policy.bind_sources.insert(path);
                        }
                        _ => policy.incomplete = true,
                    }
                }
            }
        }
        policy
    }

    fn is_system(&self, volume: &DockerVolume) -> bool {
        let location = std::path::Path::new(&volume.mountpoint);
        volume
            .labels
            .get("com.citadel.system")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
            || volume
                .labels
                .get("com.citadel.system-role")
                .is_some_and(|v| !v.is_empty())
            || self.volumes.contains(&volume.name)
            || (location.is_absolute()
                && self
                    .bind_sources
                    .iter()
                    .any(|source| location.starts_with(source) || source.starts_with(location)))
    }

    #[cfg(test)]
    fn allows(&self, volume: &DockerVolume) -> bool {
        let mut volume = volume.clone();
        self.apply(&mut volume);
        volume.content_access_allowed == Some(true)
    }
}

fn telemetry_mount(source: &str, destination: &str) -> bool {
    let path = std::path::Path::new(source);
    path.is_absolute()
        && !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && path.strip_prefix("/").is_ok_and(|relative| {
            std::path::Path::new(destination) == std::path::Path::new("/host").join(relative)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[cfg(target_os = "linux")]
    fn home_storage_exception_is_exact_and_local_to_the_host_operation() {
        let data = std::path::Path::new("/home/alex/docker/photos/data");
        assert!(OperationMounts::default().protected_home(data));
        let grants = OperationMounts::default().with_host_data(std::iter::once(data.to_owned()));
        assert!(!grants.protected_home(data));
        assert!(grants.protected_home(&data.join("child")));
        assert!(grants.protected_home(data.parent().unwrap()));
        assert!(grants.protected_home(&data.with_file_name("other")));
        assert!(grants.protected_home(std::path::Path::new("/home")));
    }

    fn volume(name: &str) -> DockerVolume {
        DockerVolume {
            name: name.into(),
            driver: "local".into(),
            mountpoint: format!("/var/lib/docker/volumes/{name}/_data"),
            ..Default::default()
        }
    }

    #[test]
    fn system_mounts_are_protected_regardless_of_names_state_or_role_casing() {
        for role in [
            "core",
            "database",
            "agent",
            "edge-agent",
            "swarm-node-agent",
            "CORE",
        ] {
            let container = serde_json::from_value(json!({
                "State": "exited", "Labels": {"com.citadel.system-role": role},
                "Mounts": [{"Type":"volume", "Name":"custom-secrets", "Destination":"/app/data"},
                    {"Type":"bind", "Source":"/", "Destination":"/host", "RW":false}]
            }))
            .unwrap();
            let policy = StorageProtection::from_containers(&[container]);
            assert!(policy.is_system(&volume("custom-secrets")));
            assert!(!policy.is_system(&volume("workload")));
            assert!(!policy.allows(&volume("custom-secrets")));
            assert!(policy.allows(&volume("workload")));
            assert!(
                StorageProtection::default().allows(&volume("custom-secrets")),
                "protection is daemon-local"
            );
        }
    }

    #[test]
    fn host_projection_is_specific_to_the_verified_executor_and_exact_mount() {
        let projection = ProjectProjection {
            executor: "a".repeat(64),
            source: "/srv/compose".into(),
            destination: "/mnt/stack-roots/apps".into(),
            writable: true,
        };
        let row = |id: &str, dest: &str, rw: bool| {
            serde_json::from_value(json!({
            "Id":id.repeat(64),"Labels":{"com.citadel.system-role":"core"},
            "Mounts":[{"Type":"bind","Source":"/srv/compose","Destination":dest,"RW":rw},
                      {"Type":"bind","Source":"/srv/compose/private","Destination":"/app/data","RW":true}]
        })).unwrap()
        };
        let path = std::path::Path::new("/srv/compose");
        let mounted = row("a", "/mnt/stack-roots/apps", true);
        assert!(
            StorageProtection::from_containers(std::slice::from_ref(&mounted))
                .bind_sources
                .contains(path)
        );
        let own =
            StorageProtection::for_operation(std::slice::from_ref(&mounted), Some(&projection));
        assert!(!own.bind_sources.contains(path));
        assert!(own.bind_sources.contains(&path.join("private")));
        for other in [
            row("b", "/mnt/stack-roots/apps", true),
            row("a", "/mnt/stack-roots/other", true),
            row("a", "/mnt/stack-roots/apps", false),
        ] {
            assert!(
                StorageProtection::for_operation(&[mounted.clone(), other], Some(&projection))
                    .bind_sources
                    .contains(path)
            );
        }
    }

    #[test]
    fn helpers_do_not_lock_workload_volumes_and_explicit_labels_protect_detached_storage() {
        for role in ["backup-helper", "volume-helper"] {
            let container = serde_json::from_value(json!({
                "Labels":{"com.citadel.system":"true", "com.citadel.system-role":role},
                "Mounts":[{"Type":"volume", "Name":"workload"}]
            }))
            .unwrap();
            let policy = StorageProtection::from_containers(&[container]);
            assert!(policy.allows(&volume("workload")));
            assert!(!policy.is_system(&volume("workload")));
        }
        let mut detached = volume("detached");
        detached
            .labels
            .insert("com.citadel.system".into(), "TRUE".into());
        assert!(StorageProtection::default().is_system(&detached));
        assert!(!StorageProtection::default().allows(&detached));
        let mut plugin = volume("customer-data");
        plugin.driver = "plugin".into();
        assert!(!StorageProtection::default().allows(&plugin));
        assert!(!StorageProtection::default().is_system(&plugin));
    }

    #[test]
    fn system_bind_mounts_cannot_expose_the_same_data_through_a_named_volume() {
        for source in [
            "/var/lib/docker/volumes/private/_data",
            "/var/lib/docker/volumes/private/_data/keys",
        ] {
            let container = serde_json::from_value(json!({
                "Labels":{"com.citadel.system-role":"core"},
                "Mounts":[{"Type":"bind", "Source":source, "Destination":"/app/data"}]
            }))
            .unwrap();
            let policy = StorageProtection::from_containers(&[container]);
            let mut private = volume("private");
            policy.apply(&mut private);
            assert!(private.is_system);
            assert_eq!(private.content_access_allowed, Some(false));
            assert!(
                policy.allows(&volume("private-other")),
                "compare path components, not prefixes"
            );
            let mut unknown = volume("unknown");
            unknown.mountpoint.clear();
            policy.apply(&mut unknown);
            assert_eq!(unknown.content_access_allowed, None);
        }
    }

    #[test]
    fn aliases_plugins_and_incomplete_inventory_fail_closed() {
        let mut alias = volume("alias");
        alias.options.insert(
            "device".into(),
            "/var/lib/docker/volumes/private/_data".into(),
        );
        assert!(!StorageProtection::default().allows(&alias));
        alias.options.clear();
        alias.driver = "plugin".into();
        assert!(!StorageProtection::default().allows(&alias));
        for mounts in [json!(null), json!([{"Type":"volume"}]), json!([{}])] {
            let container = serde_json::from_value(json!({
                "Labels":{"com.citadel.system-role":"core"}, "Mounts":mounts
            }))
            .unwrap();
            let mut workload = volume("workload");
            StorageProtection::from_containers(&[container]).apply(&mut workload);
            assert!(!workload.is_system);
            assert_eq!(workload.content_access_allowed, None);
        }
    }

    #[test]
    fn rootless_read_only_telemetry_does_not_protect_every_workload_volume() {
        let root = "/home/citadel-demo/.local/share/docker";
        let container = serde_json::from_value(json!({
            "Labels":{"com.citadel.system-role":"core"},
            "Mounts":[
                {"Type":"bind", "Source":root, "Destination":format!("/host{root}"), "RW":false},
                {"Type":"volume", "Name":"core-data", "Destination":"/app/data"},
                {"Type":"bind", "Source":format!("{root}/volumes/private/_data"), "Destination":"/app/keys", "RW":false}
            ]
        })).unwrap();
        let policy = StorageProtection::from_containers(&[container]);
        for (name, allowed) in [
            ("example-rustfs_data", true),
            ("core-data", false),
            ("private", false),
        ] {
            let mut v = volume(name);
            v.mountpoint = format!("{root}/volumes/{name}/_data");
            assert_eq!(policy.allows(&v), allowed, "{name}");
        }
        for (destination, rw) in [
            (format!("/host{root}"), true),
            ("/host/data".into(), false),
            ("/app/data".into(), false),
        ] {
            let container = serde_json::from_value(json!({
                "Labels":{"com.citadel.system-role":"core"},
                "Mounts":[{"Type":"bind", "Source":root, "Destination":destination, "RW":rw}]
            }))
            .unwrap();
            let mut v = volume("workload");
            v.mountpoint = format!("{root}/volumes/workload/_data");
            assert!(!StorageProtection::from_containers(&[container]).allows(&v));
        }
        assert!(!telemetry_mount("relative", "/host/relative"));
        assert!(!telemetry_mount(
            "/data/../private",
            "/host/data/../private"
        ));
    }
}
