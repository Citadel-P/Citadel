use crate::{StackError, StackSpecCommon, model::validation};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum HostEnvMode {
    Default,
    Explicit,
    None,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostImages {
    pub registry_id: Uuid,
    #[serde(default)]
    pub prebuilt: Vec<HostPrebuilt>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostPrebuilt {
    pub service: String,
    pub project_id: Uuid,
    pub run_id: Uuid,
    pub reference: String,
}

pub fn pinned(reference: &str) -> bool {
    reference
        .rsplit_once("@sha256:")
        .is_some_and(|(path, digest)| {
            !path.is_empty()
                && path.len() <= 436
                && !path.contains('@')
                && path
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-:".contains(&b))
                && !path.split('/').any(|p| matches!(p, "" | "." | ".."))
                && digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    images: Option<HostImages>,
    root_id: String,
    project_directory: String,
    project_name: String,
    compose_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    working_directory: Option<String>,
    env_mode: HostEnvMode,
    #[serde(default)]
    env_file_paths: Vec<String>,
    #[serde(default)]
    profiles: Vec<String>,
    #[serde(default)]
    destroy_before_deploy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registry_id: Option<Uuid>,
}

// Keep the wire allowlist closed. Flattening StackSpecCommon here would accept
// hooks and managed file references, including on an otherwise empty patch.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "Selection", into = "Selection")]
pub struct HostSpec {
    pub images: Option<HostImages>,
    pub root_id: String,
    pub project_directory: String,
    pub compose_paths: Vec<String>,
    pub working_directory: Option<String>,
    pub env_mode: HostEnvMode,
    pub env_file_paths: Vec<String>,
    pub profiles: Vec<String>,
    pub(crate) common: StackSpecCommon,
}

impl TryFrom<Selection> for HostSpec {
    type Error = StackError;
    fn try_from(s: Selection) -> Result<Self, StackError> {
        let host = Self {
            images: s.images,
            root_id: s.root_id,
            project_directory: s.project_directory,
            compose_paths: s.compose_paths,
            working_directory: s.working_directory,
            env_mode: s.env_mode,
            env_file_paths: s.env_file_paths,
            profiles: s.profiles,
            common: StackSpecCommon {
                project_name: Some(s.project_name),
                registry_id: s.registry_id,
                destroy_before_deploy: s.destroy_before_deploy,
                ..Default::default()
            },
        };
        host.validate()?;
        Ok(host)
    }
}

impl From<HostSpec> for Selection {
    fn from(h: HostSpec) -> Self {
        Self {
            images: h.images,
            root_id: h.root_id,
            project_directory: h.project_directory,
            compose_paths: h.compose_paths,
            working_directory: h.working_directory,
            env_mode: h.env_mode,
            env_file_paths: h.env_file_paths,
            profiles: h.profiles,
            project_name: h.common.project_name.unwrap_or_default(),
            registry_id: h.common.registry_id,
            destroy_before_deploy: h.common.destroy_before_deploy,
        }
    }
}

pub fn valid_root_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

pub fn valid_selector(path: &str) -> bool {
    path.len() <= 1024
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 255
                && part.trim() == part
                && !part.starts_with(['-', '~'])
                && !matches!(part, "." | ".." | ".git" | ".ssh" | ".docker" | ".gnupg")
                && !part.starts_with(".citadel")
        })
}

impl HostSpec {
    pub fn project_name(&self) -> &str {
        self.common.project_name.as_deref().unwrap_or_default()
    }

    pub fn base(&self) -> &str {
        match self.working_directory.as_deref() {
            Some(".") => "",
            Some(base) => base,
            None => self
                .compose_paths
                .first()
                .and_then(|p| p.rsplit_once('/'))
                .map_or("", |(base, _)| base),
        }
    }

    pub fn project_env(&self) -> Vec<String> {
        match self.env_mode {
            HostEnvMode::Default if self.base().is_empty() => vec![".env".into()],
            HostEnvMode::Default => vec![format!("{}/.env", self.base())],
            HostEnvMode::Explicit => self.env_file_paths.clone(),
            HostEnvMode::None => Vec::new(),
        }
    }

    pub fn validate(&self) -> Result<(), StackError> {
        if let Some(images) = &self.images {
            let mut services = HashSet::new();
            if images.registry_id.is_nil()
                || images.prebuilt.len() > 64
                || images.prebuilt.iter().any(|binding| {
                    !services.insert(&binding.service)
                        || binding.service.is_empty()
                        || binding.service.len() > 128
                        || !binding
                            .service
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                        || binding.run_id.is_nil()
                        || binding.project_id.is_nil()
                        || !pinned(&binding.reference)
                })
            {
                return Err(validation(
                    "Choose an authorized registry and a published image digest for each distinct service.",
                ));
            }
        }
        let c = &self.common;
        if c.destroy_before_deploy
            || c.files.is_some()
            || c.file_set_id.is_some()
            || c.pre_deploy.is_some()
            || c.post_deploy.is_some()
            || c.env_file_path.is_some()
            || !c.build_image_bindings.is_empty()
            || c.registry_id.is_some()
        {
            return Err(validation(
                "Host Stacks cannot use destructive deployment, generic registry settings, hooks, builds or managed files.",
            ));
        }
        let project = self.project_name();
        if !valid_root_id(&self.root_id)
            || self.project_directory.contains('/')
            || self.project_directory.starts_with('.')
            || !valid_selector(&self.project_directory)
            || project.is_empty()
            || project.len() > 63
            || !project.as_bytes()[0].is_ascii_alphanumeric()
            || !project
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
        {
            return Err(validation(
                "Invalid Host root, project directory or Compose project name.",
            ));
        }
        if !(1..=16).contains(&self.compose_paths.len())
            || self.env_file_paths.len() > 64
            || self
                .working_directory
                .as_deref()
                .is_some_and(|p| p != "." && !valid_selector(p))
            || (self.env_mode == HostEnvMode::Explicit) == self.env_file_paths.is_empty()
        {
            return Err(validation(
                "Check the Compose selection, base and project environment mode.",
            ));
        }
        let mut paths = HashSet::new();
        for p in &self.compose_paths {
            let name = p.rsplit('/').next().unwrap_or_default();
            if !valid_selector(p)
                || !paths.insert(p.clone())
                || name.starts_with('.')
                || !(name.ends_with(".yml") || name.ends_with(".yaml"))
            {
                return Err(validation(
                    "Select distinct project-relative Compose YAML paths.",
                ));
            }
        }
        for p in self.project_env() {
            if !valid_selector(&p) || !paths.insert(p) {
                return Err(validation(
                    "Select distinct project-relative environment files.",
                ));
            }
        }
        let mut seen = HashSet::new();
        if self.profiles.len() > 64
            || self.profiles.iter().any(|p| {
                p.is_empty()
                    || p.len() > 128
                    || !p.as_bytes()[0].is_ascii_alphanumeric()
                    || !p
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                    || !seen.insert(p)
            })
        {
            return Err(validation("Select distinct, explicit Compose profiles."));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StackSource, StackSpec, StackUpdateState};
    use serde_json::json;

    fn example() -> serde_json::Value {
        json!({"$type":"Host","rootId":"apps","projectDirectory":"photos","projectName":"family_photos",
            "composePaths":["deploy/compose.yaml","overrides/prod.yaml"],"envMode":"Default"})
    }

    #[test]
    fn host_round_trip_preserves_selection_and_defaults() {
        let s: StackSpec = serde_json::from_value(example()).unwrap();
        assert_eq!(s.source(), StackSource::Host);
        assert_eq!(
            s,
            StackSpec::from_storage_value(s.to_storage_value().unwrap()).unwrap()
        );
        assert!(matches!(
            StackUpdateState::new(&s),
            StackUpdateState::Host { .. }
        ));
        let StackSpec::Host(h) = s else { panic!() };
        assert_eq!(h.base(), "deploy");
        assert_eq!(h.project_env(), ["deploy/.env"]);
        assert!(!h.common.destroy_before_deploy);
    }

    #[test]
    fn explicit_root_is_preserved_and_only_valid_as_a_working_directory() {
        let mut input = example();
        input["workingDirectory"] = json!(".");
        let spec: StackSpec = serde_json::from_value(input).unwrap();
        let stored = StackSpec::from_storage_value(spec.to_storage_value().unwrap()).unwrap();
        assert_eq!(spec, stored);
        let StackSpec::Host(host) = stored else {
            panic!()
        };
        assert_eq!(host.working_directory.as_deref(), Some("."));
        assert_eq!(host.base(), "");
        assert_eq!(host.project_env(), [".env"]);
        assert!(!valid_selector("."));
    }

    #[test]
    fn cannot_smuggle_authority_or_escape_selection() {
        for (key, value) in [
            ("projectDirectory", json!("photos/deploy")),
            ("projectName", json!("Photo")),
            ("registryId", json!(Uuid::now_v7())),
            ("ownershipPolicy", json!("Automatic")),
            ("deploymentEnabled", json!(true)),
            ("destroyBeforeDeploy", json!(true)),
            ("preDeploy", json!(null)),
            ("files", json!([])),
            ("composeFile", json!("services: {}")),
            ("envFilePaths", json!([".env"])),
            ("envMode", json!("Explicit")),
            ("profiles", json!(["*"])),
            ("composePaths", json!([".env"])),
            ("composePaths", json!(["foo.yaml", "foo.yaml"])),
            ("workingDirectory", json!("../other")),
            ("workingDirectory", json!("./deploy")),
            ("workingDirectory", json!("deploy/.")),
            ("workingDirectory", json!("")),
        ] {
            let mut input = example();
            input[key] = value;
            assert!(serde_json::from_value::<StackSpec>(input).is_err(), "{key}");
        }
        for p in [
            "/x",
            "./x",
            "a/../b",
            "x//y",
            "-f",
            "a\\b",
            "x\n",
            "x/.citadel/tmp",
            "file://abc",
        ] {
            assert!(!valid_selector(p));
        }
    }
}

/// Private configuration. Only the executor can resolve a host path.
/// A missing identity is allowed solely while checking a proposed directory.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostDirectory {
    pub approval: Uuid,
    pub id: String,
    pub path: String,
    pub identity: Option<String>,
}

pub struct HostDirectories {
    pub roots: Vec<HostRoot>,
    pub managed: Vec<HostDirectory>,
}

pub enum DirectoryChange {
    Add(String),
    Remove(Uuid),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostRoot {
    /// Only returned to Core for a verified, administrator-approved directory.
    pub identity: Option<String>,
    pub id: String,
    /// The installed plugin has passed an isolated version probe.
    pub can_render: bool,
    pub writable: bool,
}
