use std::collections::BTreeMap;

use super::DeploymentError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub use citadel_bindings::sops::UploadedEnvironment as DeploymentSops;
pub use citadel_primitives::UpdateBehavior;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopSignal {
    #[serde(alias = "sigterm")]
    SIGTERM,
    #[serde(alias = "sigkill")]
    SIGKILL,
    #[serde(alias = "sigint")]
    SIGINT,
    #[serde(alias = "sigquit")]
    SIGQUIT,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContainerRestartPolicy {
    #[serde(alias = "no")]
    #[default]
    No,
    #[serde(alias = "always")]
    Always,
    #[serde(alias = "onFailure", alias = "onfailure")]
    OnFailure,
    #[serde(alias = "unlessStopped", alias = "unlessstopped")]
    UnlessStopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "$type")]
pub enum DeploymentImageInfo {
    Local {
        #[serde(rename = "imageId")]
        image_id: String,
    },
    External {
        #[serde(rename = "registryId")]
        registry_id: Uuid,
        #[serde(rename = "imageTag")]
        image_tag: String,
        #[serde(
            rename = "resolvedDigest",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        resolved_digest: Option<String>,
    },
    Build {
        #[serde(rename = "buildProjectId")]
        build_project_id: Uuid,
        #[serde(rename = "redeployOnBuild", default)]
        redeploy_on_build: bool,
        #[serde(
            rename = "resolvedImageReference",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        resolved_image_reference: Option<String>,
        #[serde(
            rename = "resolvedDigest",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        resolved_digest: Option<String>,
        #[serde(
            rename = "resolvedBuildRunId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        resolved_build_run_id: Option<Uuid>,
        #[serde(
            rename = "appliedImageReference",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        applied_image_reference: Option<String>,
        #[serde(
            rename = "appliedDigest",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        applied_digest: Option<String>,
        #[serde(
            rename = "appliedBuildRunId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        applied_build_run_id: Option<Uuid>,
        #[serde(rename = "appliedAt", default, skip_serializing_if = "Option::is_none")]
        applied_at: Option<DateTime<Utc>>,
    },
}

impl DeploymentImageInfo {
    #[must_use]
    pub fn without_provenance(self) -> Self {
        match self {
            Self::External {
                registry_id,
                image_tag,
                ..
            } => Self::External {
                registry_id,
                image_tag,
                resolved_digest: None,
            },
            Self::Build {
                build_project_id,
                redeploy_on_build,
                ..
            } => Self::Build {
                build_project_id,
                redeploy_on_build,
                resolved_image_reference: None,
                resolved_digest: None,
                resolved_build_run_id: None,
                applied_image_reference: None,
                applied_digest: None,
                applied_build_run_id: None,
                applied_at: None,
            },
            local => local,
        }
    }

    #[must_use]
    pub fn preserving_provenance_from(self, current: &Self) -> Self {
        match (self, current) {
            (
                Self::External {
                    registry_id,
                    image_tag,
                    ..
                },
                Self::External {
                    registry_id: current_registry,
                    image_tag: current_tag,
                    ..
                },
            ) if registry_id == *current_registry && image_tag == *current_tag => current.clone(),
            (
                Self::Build {
                    build_project_id,
                    redeploy_on_build,
                    ..
                },
                Self::Build {
                    build_project_id: current_project,
                    resolved_image_reference,
                    resolved_digest,
                    resolved_build_run_id,
                    applied_image_reference,
                    applied_digest,
                    applied_build_run_id,
                    applied_at,
                    ..
                },
            ) if build_project_id == *current_project => Self::Build {
                build_project_id,
                redeploy_on_build,
                resolved_image_reference: resolved_image_reference.clone(),
                resolved_digest: resolved_digest.clone(),
                resolved_build_run_id: *resolved_build_run_id,
                applied_image_reference: applied_image_reference.clone(),
                applied_digest: applied_digest.clone(),
                applied_build_run_id: *applied_build_run_id,
                applied_at: *applied_at,
            },
            (next, _) => next.without_provenance(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nano_cpus: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_limit: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifeCycleSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_as_uid: Option<u32>,
    #[serde(default)]
    pub read_only_root: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_timeout: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_signal: Option<StopSignal>,
    #[serde(default)]
    pub restart_policy: ContainerRestartPolicy,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeploymentSecuritySpec {
    #[serde(default)]
    pub private_cgroup_namespace: bool,
    #[serde(default)]
    pub no_new_privileges: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentSpec {
    pub image: DeploymentImageInfo,
    #[serde(default)]
    pub update_behavior: UpdateBehavior,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_cycle_spec: Option<LifeCycleSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_spec: Option<ResourceSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_spec: Option<DeploymentSecuritySpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volumes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub networks: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_variables: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sops: Option<DeploymentSops>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_files: Option<Vec<citadel_primitives::config_file::ConfigFile>>,
    #[serde(default, skip_serializing)]
    pub environment_import: Vec<citadel_primitives::environment::EnvironmentImport>,
}

impl DeploymentSpec {
    pub fn needs_sops_credential(&self) -> bool {
        self.sops
            .as_ref()
            .is_some_and(|file| file.credential_id.is_none())
    }

    pub fn parse_volume(value: &str) -> Result<(Option<&str>, &str, bool), DeploymentError> {
        let parts = value.split(':').collect::<Vec<_>>();
        if parts.is_empty() || parts.len() > 3 || parts.iter().any(|part| part.is_empty()) {
            return Err(DeploymentError::Validation(format!(
                "Deployment volume '{value}' is invalid."
            )));
        }
        let (source, target, read_only) = match parts.as_slice() {
            [target] => (None, *target, false),
            [source, target] => (Some(*source), *target, false),
            [source, target, mode]
                if mode.eq_ignore_ascii_case("ro") || mode.eq_ignore_ascii_case("rw") =>
            {
                (Some(*source), *target, mode.eq_ignore_ascii_case("ro"))
            }
            _ => {
                return Err(DeploymentError::Validation(format!(
                    "Deployment volume '{value}' is invalid."
                )));
            }
        };
        if !target.starts_with('/') {
            return Err(DeploymentError::Validation(format!(
                "Deployment volume target '{target}' must be an absolute container path."
            )));
        }
        Ok((source, target, read_only))
    }

    pub fn volume_targets(&self) -> Result<Vec<String>, DeploymentError> {
        self.volumes
            .iter()
            .flatten()
            .map(|value| Self::parse_volume(value).map(|(_, target, _)| target.to_owned()))
            .collect()
    }

    pub fn validate(&self) -> Result<(), DeploymentError> {
        match &self.image {
            DeploymentImageInfo::Local { image_id } if image_id.trim().is_empty() => {
                return Err(DeploymentError::Validation(
                    "A local image must be selected.".to_owned(),
                ));
            }
            DeploymentImageInfo::External {
                image_tag,
                registry_id,
                ..
            } => {
                if registry_id.is_nil() || image_tag.trim().is_empty() {
                    return Err(DeploymentError::Validation(
                        "An external image requires a Registry and image reference.".to_owned(),
                    ));
                }
                if image_tag.contains('@') && self.update_behavior != UpdateBehavior::Disabled {
                    return Err(DeploymentError::Validation(
                        "Auto update is unavailable for an image pinned by digest.".to_owned(),
                    ));
                }
            }
            DeploymentImageInfo::Build {
                build_project_id, ..
            } if build_project_id.is_nil() => {
                return Err(DeploymentError::Validation(
                    "A Build Project must be selected.".to_owned(),
                ));
            }
            _ => {}
        }
        if !matches!(self.image, DeploymentImageInfo::External { .. })
            && self.update_behavior != UpdateBehavior::Disabled
        {
            return Err(DeploymentError::Validation(
                "Auto update is available only for external tagged images.".to_owned(),
            ));
        }
        if self
            .life_cycle_spec
            .as_ref()
            .and_then(|value| value.stop_timeout)
            .is_some_and(|value| value < 0)
        {
            return Err(DeploymentError::Validation(
                "Stop timeout cannot be negative.".to_owned(),
            ));
        }
        if let Some(resource) = &self.resource_spec
            && (resource.nano_cpus.is_some_and(|value| value < 0.0)
                || resource.memory_limit.is_some_and(|value| value < 0.0))
        {
            return Err(DeploymentError::Validation(
                "Resource limits cannot be negative.".to_owned(),
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn for_create(mut self) -> Self {
        self.image = self.image.without_provenance();
        self
    }

    /// Prepare an inactive configuration copy without changing ordinary create behavior.
    #[must_use]
    pub fn for_duplicate(self) -> Self {
        let mut copy = self.for_create();
        copy.config_files = None;
        copy.sops = None;
        copy.environment_import.clear();
        copy.update_behavior = UpdateBehavior::Disabled;
        if let DeploymentImageInfo::Build {
            redeploy_on_build, ..
        } = &mut copy.image
        {
            *redeploy_on_build = false;
        }
        copy
    }

    pub fn validate_duplicate(&self) -> Result<(), DeploymentError> {
        if self.sops.is_some() {
            return Err(DeploymentError::Validation(
                "Attach encrypted environment files after duplicating the Deployment.".into(),
            ));
        }
        if self.update_behavior != UpdateBehavior::Disabled
            || matches!(
                self.image,
                DeploymentImageInfo::Build {
                    redeploy_on_build: true,
                    ..
                }
            )
        {
            return Err(DeploymentError::Validation(
                "Configuration copies must have automatic updates and build redeployment disabled. Enable them on the new resource after review.".to_owned(),
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn for_update(mut self, current: &Self) -> Self {
        self.image = self.image.preserving_provenance_from(&current.image);
        self
    }

    pub fn to_storage_value(&self) -> Result<Value, DeploymentError> {
        serde_json::to_value(StoredDeploymentSpec::from(self)).map_err(json_error)
    }

    pub fn from_storage_value(value: Value) -> Result<Self, DeploymentError> {
        serde_json::from_value::<StoredDeploymentSpec>(value)
            .map(Self::from)
            .map_err(json_error)
    }
}

fn json_error(error: serde_json::Error) -> DeploymentError {
    DeploymentError::Storage(format!("invalid persisted Deployment spec: {error}"))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StoredSops {
    path: String,
    revision: String,
    credential_id: Option<Uuid>,
    material_revision: Option<i64>,
    sealed: String,
}

#[derive(Serialize, Deserialize)]
struct StoredDeploymentSpec {
    #[serde(default, rename = "Sops", skip_serializing_if = "Option::is_none")]
    sops: Option<StoredSops>,
    #[serde(
        default,
        rename = "ConfigFiles",
        skip_serializing_if = "Option::is_none"
    )]
    config_files: Option<Vec<citadel_primitives::config_file::ConfigFile>>,
    #[serde(rename = "Image", alias = "image")]
    image: StoredDeploymentImageInfo,
    #[serde(rename = "UpdateBehavior", alias = "updateBehavior")]
    update_behavior: UpdateBehavior,
    #[serde(rename = "LifeCycleSpec", alias = "lifeCycleSpec")]
    life_cycle_spec: Option<StoredLifeCycleSpec>,
    #[serde(rename = "ResourceSpec", alias = "resourceSpec")]
    resource_spec: Option<StoredResourceSpec>,
    #[serde(
        rename = "SecuritySpec",
        alias = "securitySpec",
        skip_serializing_if = "Option::is_none"
    )]
    security_spec: Option<StoredDeploymentSecuritySpec>,
    #[serde(rename = "Labels", alias = "labels")]
    labels: Option<BTreeMap<String, String>>,
    #[serde(rename = "Ports", alias = "ports")]
    ports: Option<Vec<String>>,
    #[serde(rename = "Volumes", alias = "volumes")]
    volumes: Option<Vec<String>>,
    #[serde(rename = "Networks", alias = "networks")]
    networks: Option<Vec<String>>,
    #[serde(rename = "Command", alias = "command")]
    command: Option<Vec<String>>,
    #[serde(rename = "EnvironmentVariables", alias = "environmentVariables")]
    environment_variables: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "$type")]
enum StoredDeploymentImageInfo {
    Local {
        #[serde(rename = "ImageId", alias = "imageId")]
        image_id: String,
    },
    External {
        #[serde(rename = "RegistryId", alias = "registryId")]
        registry_id: Uuid,
        #[serde(rename = "ImageTag", alias = "imageTag")]
        image_tag: String,
        #[serde(rename = "ResolvedDigest", alias = "resolvedDigest")]
        resolved_digest: Option<String>,
    },
    Build {
        #[serde(rename = "BuildProjectId", alias = "buildProjectId")]
        build_project_id: Uuid,
        #[serde(rename = "RedeployOnBuild", alias = "redeployOnBuild", default)]
        redeploy_on_build: bool,
        #[serde(rename = "ResolvedImageReference", alias = "resolvedImageReference")]
        resolved_image_reference: Option<String>,
        #[serde(rename = "ResolvedDigest", alias = "resolvedDigest")]
        resolved_digest: Option<String>,
        #[serde(rename = "ResolvedBuildRunId", alias = "resolvedBuildRunId")]
        resolved_build_run_id: Option<Uuid>,
        #[serde(rename = "AppliedImageReference", alias = "appliedImageReference")]
        applied_image_reference: Option<String>,
        #[serde(rename = "AppliedDigest", alias = "appliedDigest")]
        applied_digest: Option<String>,
        #[serde(rename = "AppliedBuildRunId", alias = "appliedBuildRunId")]
        applied_build_run_id: Option<Uuid>,
        #[serde(rename = "AppliedAt", alias = "appliedAt")]
        applied_at: Option<DateTime<Utc>>,
    },
}

#[derive(Serialize, Deserialize)]
struct StoredResourceSpec {
    #[serde(rename = "NanoCpus", alias = "nanoCpus")]
    nano_cpus: Option<f32>,
    #[serde(rename = "MemoryLimit", alias = "memoryLimit")]
    memory_limit: Option<f32>,
}

#[derive(Serialize, Deserialize)]
struct StoredDeploymentSecuritySpec {
    #[serde(
        default,
        rename = "PrivateCgroupNamespace",
        alias = "privateCgroupNamespace"
    )]
    private_cgroup_namespace: bool,
    #[serde(default, rename = "NoNewPrivileges", alias = "noNewPrivileges")]
    no_new_privileges: bool,
}

#[derive(Serialize, Deserialize)]
struct StoredLifeCycleSpec {
    #[serde(default, rename = "RunAsUid", alias = "runAsUid")]
    run_as_uid: Option<u32>,
    #[serde(default, rename = "ReadOnlyRoot", alias = "readOnlyRoot")]
    read_only_root: bool,
    #[serde(rename = "StopTimeout", alias = "stopTimeout")]
    stop_timeout: Option<i32>,
    #[serde(rename = "StopSignal", alias = "stopSignal")]
    stop_signal: Option<StopSignal>,
    #[serde(rename = "RestartPolicy", alias = "restartPolicy")]
    restart_policy: ContainerRestartPolicy,
}

impl From<&DeploymentSpec> for StoredDeploymentSpec {
    fn from(value: &DeploymentSpec) -> Self {
        Self {
            image: StoredDeploymentImageInfo::from(&value.image),
            update_behavior: value.update_behavior,
            life_cycle_spec: value
                .life_cycle_spec
                .as_ref()
                .map(|item| StoredLifeCycleSpec {
                    stop_timeout: item.stop_timeout,
                    run_as_uid: item.run_as_uid,
                    read_only_root: item.read_only_root,
                    stop_signal: item.stop_signal,
                    restart_policy: item.restart_policy,
                }),
            resource_spec: value.resource_spec.as_ref().map(|item| StoredResourceSpec {
                nano_cpus: item.nano_cpus,
                memory_limit: item.memory_limit,
            }),
            security_spec: value
                .security_spec
                .map(|item| StoredDeploymentSecuritySpec {
                    private_cgroup_namespace: item.private_cgroup_namespace,
                    no_new_privileges: item.no_new_privileges,
                }),
            labels: value.labels.clone(),
            ports: value.ports.clone(),
            volumes: value.volumes.clone(),
            networks: value.networks.clone(),
            command: value.command.clone(),
            sops: value.sops.as_ref().map(|file| StoredSops {
                path: file.path.clone(),
                revision: file.revision.clone(),
                credential_id: file.credential_id,
                material_revision: file.material_revision,
                sealed: file.sealed.clone(),
            }),
            environment_variables: value.environment_variables.clone(),
            config_files: citadel_primitives::config_file::metadata(&value.config_files),
        }
    }
}

impl From<&DeploymentImageInfo> for StoredDeploymentImageInfo {
    fn from(value: &DeploymentImageInfo) -> Self {
        match value {
            DeploymentImageInfo::Local { image_id } => Self::Local {
                image_id: image_id.clone(),
            },
            DeploymentImageInfo::External {
                registry_id,
                image_tag,
                resolved_digest,
            } => Self::External {
                registry_id: *registry_id,
                image_tag: image_tag.clone(),
                resolved_digest: resolved_digest.clone(),
            },
            DeploymentImageInfo::Build {
                build_project_id,
                redeploy_on_build,
                resolved_image_reference,
                resolved_digest,
                resolved_build_run_id,
                applied_image_reference,
                applied_digest,
                applied_build_run_id,
                applied_at,
            } => Self::Build {
                build_project_id: *build_project_id,
                redeploy_on_build: *redeploy_on_build,
                resolved_image_reference: resolved_image_reference.clone(),
                resolved_digest: resolved_digest.clone(),
                resolved_build_run_id: *resolved_build_run_id,
                applied_image_reference: applied_image_reference.clone(),
                applied_digest: applied_digest.clone(),
                applied_build_run_id: *applied_build_run_id,
                applied_at: *applied_at,
            },
        }
    }
}

impl From<StoredDeploymentSpec> for DeploymentSpec {
    fn from(value: StoredDeploymentSpec) -> Self {
        Self {
            image: DeploymentImageInfo::from(value.image),
            update_behavior: value.update_behavior,
            life_cycle_spec: value.life_cycle_spec.map(|item| LifeCycleSpec {
                stop_timeout: item.stop_timeout,
                run_as_uid: item.run_as_uid,
                read_only_root: item.read_only_root,
                stop_signal: item.stop_signal,
                restart_policy: item.restart_policy,
            }),
            resource_spec: value.resource_spec.map(|item| ResourceSpec {
                nano_cpus: item.nano_cpus,
                memory_limit: item.memory_limit,
            }),
            security_spec: value.security_spec.map(|item| DeploymentSecuritySpec {
                private_cgroup_namespace: item.private_cgroup_namespace,
                no_new_privileges: item.no_new_privileges,
            }),
            labels: value.labels,
            ports: value.ports,
            volumes: value.volumes,
            networks: value.networks,
            command: value.command,
            sops: value.sops.map(|file| DeploymentSops {
                path: file.path,
                revision: file.revision,
                credential_id: file.credential_id,
                material_revision: file.material_revision,
                sealed: file.sealed,
                content: None,
            }),
            environment_variables: value.environment_variables,
            config_files: value.config_files,
            environment_import: Vec::new(),
        }
    }
}

impl From<StoredDeploymentImageInfo> for DeploymentImageInfo {
    fn from(value: StoredDeploymentImageInfo) -> Self {
        match value {
            StoredDeploymentImageInfo::Local { image_id } => Self::Local { image_id },
            StoredDeploymentImageInfo::External {
                registry_id,
                image_tag,
                resolved_digest,
            } => Self::External {
                registry_id,
                image_tag,
                resolved_digest,
            },
            StoredDeploymentImageInfo::Build {
                build_project_id,
                redeploy_on_build,
                resolved_image_reference,
                resolved_digest,
                resolved_build_run_id,
                applied_image_reference,
                applied_digest,
                applied_build_run_id,
                applied_at,
            } => Self::Build {
                build_project_id,
                redeploy_on_build,
                resolved_image_reference,
                resolved_digest,
                resolved_build_run_id,
                applied_image_reference,
                applied_digest,
                applied_build_run_id,
                applied_at,
            },
        }
    }
}
