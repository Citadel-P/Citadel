use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use citadel_primitives::auto_update::ImageContentComparison;
use uuid::Uuid;

pub const STACK_UPDATE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

use crate::ImageUpdateState;
use crate::RecreateStackOnNewImageState;
use crate::StackError;
use crate::StackReleaseStatus;
use crate::StackSpec;
use crate::StackUpdateBehavior;
use crate::StackUpdateState;
use crate::parse_compose;
use crate::validation;

/// Transient evidence for a Stack image check. A single selected Registry
/// determines which references use its credentials and which are anonymous.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackRegistryObservation {
    pub registry_id: Uuid,
    pub revision: String,
    pub oldest_checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct StackUpdateCheck {
    /// Manual checks synchronize first and have no scheduled revision pair.
    pub git_association: Option<(Uuid, i64)>,
    pub state: StackUpdateState,
    pub registry: Option<StackRegistryObservation>,
}

impl From<StackUpdateState> for StackUpdateCheck {
    fn from(state: StackUpdateState) -> Self {
        Self {
            state,
            git_association: None,
            registry: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StackImageKey {
    pub registry_id: Uuid,
    pub repository: String,
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualStackImageCheck {
    pub service_name: String,
    pub image_name: String,
    pub key: StackImageKey,
    /// The reference is available only after reading verified runtime members.
    pub from_inventory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackImageUpdateItem {
    pub service_name: String,
    pub image_name: String,
    pub current_digest: String,
    pub remote_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualStackUpdateEvaluation {
    pub state: StackUpdateState,
    pub available_updates: Vec<StackImageUpdateItem>,
    pub newly_detected_updates: Vec<StackImageUpdateItem>,
    pub baselines_created: usize,
}

pub fn build_manual_stack_checks(
    stack: &crate::Stack,
    scheduled: bool,
) -> Result<Vec<ManualStackImageCheck>, StackError> {
    let spec = stack.spec.as_ref().ok_or(StackError::NotFound)?;
    let StackSpec::WebEditor { compose_file, .. } = spec else {
        return Err(validation(
            "Git Stack image checks require the applied Compose files.",
        ));
    };
    build_stack_image_checks(stack, scheduled, std::slice::from_ref(compose_file))
}

/// Builds image checks from the applied Compose definition, regardless of source.
pub fn build_stack_image_checks(
    stack: &crate::Stack,
    scheduled: bool,
    compose_files: &[String],
) -> Result<Vec<ManualStackImageCheck>, StackError> {
    ManualStackImageCheck::for_runtime(stack, scheduled, compose_files, None)
}

impl ManualStackImageCheck {
    /// Limit fallback container inspections to services whose tag must come
    /// from Docker. The normal list-only path needs no extra Compose parse.
    pub fn runtime_services(
        spec: &StackSpec,
        compose_files: &[String],
        imported: bool,
    ) -> Result<BTreeSet<String>, StackError> {
        Ok(checkable_images(spec, compose_files)?
            .filter_map(|(name, image)| (imported || image.contains('$')).then_some(name))
            .collect())
    }

    /// Compose interpolation happens at the executor. Only Docker's observed
    /// reference can tell us which tag an imported or interpolated service uses.
    pub fn for_runtime(
        stack: &crate::Stack,
        scheduled: bool,
        compose_files: &[String],
        images: Option<&BTreeMap<String, String>>,
    ) -> Result<Vec<Self>, StackError> {
        if stack.control_state == citadel_primitives::ResourceControlState::Processing {
            return Err(StackError::Conflict(
                "The Stack is currently processing another operation.".into(),
            ));
        }
        let spec = stack.spec.as_ref().ok_or(StackError::NotFound)?;
        let (StackSpec::Host {
            update_behavior, ..
        }
        | StackSpec::Git {
            update_behavior, ..
        }
        | StackSpec::WebEditor {
            update_behavior, ..
        }) = spec;
        if scheduled && *update_behavior == StackUpdateBehavior::Disabled {
            return Err(validation(
                "Scheduled update checks are disabled for this Stack.",
            ));
        }
        let allowed = if scheduled {
            matches!(
                stack.status,
                StackReleaseStatus::Healthy | StackReleaseStatus::Degraded
            )
        } else {
            matches!(
                stack.status,
                StackReleaseStatus::Healthy
                    | StackReleaseStatus::Degraded
                    | StackReleaseStatus::Stopped
                    | StackReleaseStatus::Paused
            )
        };
        if !allowed {
            return Err(StackError::Conflict(
                "The Stack release state does not support update checks.".to_owned(),
            ));
        }
        compose_checks(
            spec,
            compose_files,
            stack.import_reference.is_some(),
            images,
        )
    }
}

/// Extracts tagged external images from a Stack definition after eligibility was checked.
pub fn stack_checks_for_compose(
    spec: &StackSpec,
    compose_files: &[String],
) -> Result<Vec<ManualStackImageCheck>, StackError> {
    compose_checks(spec, compose_files, false, None)
}

fn checkable_images<'a>(
    spec: &'a StackSpec,
    compose_files: &[String],
) -> Result<impl Iterator<Item = (String, String)> + 'a, StackError> {
    let model = parse_compose(compose_files)?;
    let active = match spec {
        StackSpec::Host {
            snapshot: Some(disk),
            services,
            ..
        } => {
            // Protected files are captured before Compose can merge overrides
            // and evaluate profiles. The release has the verified membership.
            Some(if disk.encrypted_paths.is_empty() {
                &disk.services
            } else {
                services
            })
        }
        _ => None,
    };
    let build_services = spec
        .common()
        .build_image_bindings
        .iter()
        .map(|binding| binding.service_name.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    Ok(model.services.into_iter().filter_map(move |service| {
        let declared = service.image?;
        if declared.contains('@')
            || build_services.contains(&service.name.to_ascii_lowercase())
            || active.is_some_and(|services| !services.contains(&service.name))
        {
            return None;
        }
        Some((service.name, declared))
    }))
}

fn compose_checks(
    spec: &StackSpec,
    compose_files: &[String],
    imported: bool,
    images: Option<&BTreeMap<String, String>>,
) -> Result<Vec<ManualStackImageCheck>, StackError> {
    let common = spec.common();
    let registry_id = common
        .registry_id
        .filter(|id| !id.is_nil())
        .ok_or_else(|| validation("The Stack has no Registry configured."))?;
    let mut checks = Vec::new();
    for (name, declared) in checkable_images(spec, compose_files)? {
        let from_inventory = imported || declared.contains('$');
        let image = if from_inventory {
            // Static registry prefetch has no verified runtime references.
            let Some(images) = images else { continue };
            let observed = images.get(&name);
            // Partial imports can legitimately omit inactive services.
            if imported && observed.is_none() {
                continue;
            }
            // Docker can return an image ID when a tag has moved. Clearing a
            // previous alert would be incorrect without the original reference.
            let observed = observed
                .filter(|value| citadel_platforms::image_reference::repository(value).is_some())
                .ok_or_else(|| {
                    StackError::Conflict(format!(
                        "Docker could not confirm the image reference for service '{name}'."
                    ))
                })?;
            observed.clone()
        } else {
            declared
        };
        let Some((repository, tag)) = split_tagged_image(&image) else {
            continue;
        };
        checks.push(ManualStackImageCheck {
            service_name: name,
            image_name: image,
            from_inventory,
            key: StackImageKey {
                registry_id,
                repository,
                tag,
            },
        });
    }
    Ok(checks)
}

pub fn evaluate_manual_stack_updates(
    previous: &StackUpdateState,
    checks: &[ManualStackImageCheck],
    remote_digests: &BTreeMap<StackImageKey, (String, DateTime<Utc>)>,
    deployed_digests: Option<&BTreeMap<String, String>>,
    content_changes: Option<&BTreeMap<String, ImageContentComparison>>,
) -> ManualStackUpdateEvaluation {
    let prior = match previous {
        StackUpdateState::WebEditor {
            recreate_stack_on_new_image_state,
        }
        | StackUpdateState::Git {
            recreate_stack_on_new_image_state,
            ..
        } => &recreate_stack_on_new_image_state.auto_update_states,
    }
    .iter()
    .map(|state| (state_key(&state.service_name, &state.image_name), state))
    .collect::<BTreeMap<_, _>>();
    let mut next = Vec::new();
    let mut available = Vec::new();
    let mut newly_detected = Vec::new();
    let mut baselines = 0;
    for check in checks {
        let Some((remote, checked_at)) = remote_digests
            .get(&check.key)
            .filter(|(value, _)| !value.trim().is_empty())
        else {
            continue;
        };
        let key = state_key(&check.service_name, &check.image_name);
        let previous = prior.get(&key).copied();
        let same_remote = previous.filter(|state| {
            state
                .remote_digest
                .as_deref()
                .is_some_and(|digest| citadel_primitives::image_digests_equal(digest, remote))
        });
        let deployed = deployed_digests
            .and_then(|values| values.get(&key))
            .filter(|value| !value.trim().is_empty());
        let current = if let Some(deployed) = deployed {
            deployed.clone()
        } else if let Some(previous) =
            previous.filter(|state| !state.current_digest.trim().is_empty())
        {
            previous.current_digest.clone()
        } else {
            baselines += 1;
            remote.clone()
        };
        let update_available = match content_changes {
            Some(changes) => match changes.get(&key) {
                Some(comparison) => comparison.changed,
                None => continue,
            },
            None => !citadel_primitives::image_digests_equal(&current, remote),
        };
        next.push(ImageUpdateState {
            service_name: check.service_name.clone(),
            image_name: check.image_name.clone(),
            current_digest: current.clone(),
            remote_digest: Some(remote.clone()),
            // A scheduled scan may reuse the same tag observed before a direct check.
            last_checked_at: same_remote
                .map_or(*checked_at, |state| state.last_checked_at.max(*checked_at)),
            update_available,
            image_details: content_changes
                .and_then(|m| m.get(&key))
                .filter(|comparison| comparison.changed)
                .map(|comparison| comparison.image_details.clone())
                .unwrap_or_default(),
        });
        if update_available {
            let item = StackImageUpdateItem {
                service_name: check.service_name.clone(),
                image_name: check.image_name.clone(),
                current_digest: current,
                remote_digest: remote.clone(),
            };
            if !same_remote.is_some_and(|state| state.update_available) {
                newly_detected.push(item.clone());
            }
            available.push(item);
        }
    }
    let mut state = previous.clone();
    let (StackUpdateState::Git {
        recreate_stack_on_new_image_state,
        ..
    }
    | StackUpdateState::WebEditor {
        recreate_stack_on_new_image_state,
    }) = &mut state;
    *recreate_stack_on_new_image_state = RecreateStackOnNewImageState {
        auto_update_states: next,
    };
    ManualStackUpdateEvaluation {
        state,
        available_updates: available,
        newly_detected_updates: newly_detected,
        baselines_created: baselines,
    }
}

pub fn state_key(service: &str, image: &str) -> String {
    format!("{service}\n{image}")
}

impl ManualStackImageCheck {
    /// Compose owns the image path. A Registry only supplies authorization.
    /// Keep image_name unchanged for matching the deployed service and its history.
    pub fn resolve_registry(
        &mut self,
        selected: &citadel_platforms::image_updates::ImageUpdateRegistry,
    ) -> Result<(), StackError> {
        use citadel_platforms::image_reference::{
            canonical_reference, matches_registry, reference_host, registry_host,
        };
        let image = &self.image_name;
        let reference = canonical_reference(image);
        let host = reference_host(image);
        if image.len() > 2048
            || image.contains(['\\', '?', '#', '%'])
            || image.chars().any(|c| c.is_control() || c.is_whitespace())
            || image.split('/').any(|p| matches!(p, "" | "." | ".."))
            || reference_host(&reference) != host
        {
            return Err(validation("Invalid Compose image reference."));
        }
        let registry_id = if host != registry_host(&selected.host) {
            Uuid::nil()
        } else if selected.id == self.key.registry_id
            && matches_registry(&reference, &selected.host, selected.namespace.as_deref())
        {
            selected.id
        } else {
            return Err(validation(
                "The Compose image is outside the configured Registry namespace.",
            ));
        };
        let (repository, tag) = split_tagged_image(&reference)
            .ok_or_else(|| validation("Invalid Compose image reference."))?;
        self.key = StackImageKey {
            registry_id,
            repository,
            tag,
        };
        Ok(())
    }

    pub fn lookup_reference(&self) -> String {
        format!("{}:{}", self.key.repository, self.key.tag)
    }
}

fn split_tagged_image(image: &str) -> Option<(String, String)> {
    if image.contains('@') || image.contains('$') {
        return None;
    }
    let last_slash = image.rfind('/');
    let colon = image.rfind(':');
    let (repository, tag) =
        match colon.filter(|colon| last_slash.is_none_or(|slash| *colon > slash)) {
            Some(colon) => (&image[..colon], &image[colon + 1..]),
            None => (image, "latest"),
        };
    (!repository.trim().is_empty() && !tag.trim().is_empty())
        .then(|| (repository.to_owned(), tag.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StackDriftPolicy, StackSource};
    use citadel_tags::TagSummary;

    #[test]
    fn imported_and_interpolated_services_check_runtime_tags_only() {
        let definition = r#"services:
  web:
    image: nginx:${NGINX_TAG}
  cache:
    image: redis:next
  proxy:
    image: caddy:latest
  pin:
    image: repo@sha256:abcdef
  api:
    image: api:latest
"#;
        let mut stack = stack(StackUpdateBehavior::Notify, definition, true);
        let images = BTreeMap::from([
            ("web".into(), "nginx:stable".into()),
            ("cache".into(), "redis:7".into()),
            ("pin".into(), "repo:tag".into()),
            ("api".into(), "api:latest".into()),
        ]);
        let files = [definition.to_owned()];
        let checks =
            ManualStackImageCheck::for_runtime(&stack, true, &files, Some(&images)).unwrap();
        assert!(
            checks
                .iter()
                .any(|c| c.image_name == "nginx:stable" && c.from_inventory)
        );
        assert!(
            checks
                .iter()
                .any(|c| c.image_name == "redis:next" && !c.from_inventory)
        );
        stack.has_applied = false;
        stack.import_reference = Some(crate::StackImportReference {
            project: "demo".into(),
            services: images.keys().cloned().collect(),
            swarm: false,
            git: None,
        });
        let checks =
            ManualStackImageCheck::for_runtime(&stack, true, &files, Some(&images)).unwrap();
        assert_eq!(checks.len(), 2);
        assert!(checks.iter().all(|c| c.from_inventory));
        assert!(checks.iter().any(|c| c.image_name == "redis:7"));
        assert!(checks.iter().any(|c| c.image_name == "nginx:stable"));
    }

    #[test]
    fn unavailable_runtime_tag_does_not_turn_into_a_clean_check() {
        let definition = "services:\n  web:\n    image: nginx:${TAG}\n";
        let stack = stack(StackUpdateBehavior::Notify, definition, false);
        let files = [definition.to_owned()];
        assert!(
            build_stack_image_checks(&stack, true, &files)
                .unwrap()
                .is_empty()
        );
        for images in [
            BTreeMap::new(),
            BTreeMap::from([("web".into(), "sha256:abc".into())]),
        ] {
            assert!(matches!(
                ManualStackImageCheck::for_runtime(&stack, true, &files, Some(&images)),
                Err(StackError::Conflict(_))
            ));
        }
    }

    #[test]
    fn host_image_checks_follow_the_applied_profiles() {
        let mut spec: StackSpec = serde_json::from_value(serde_json::json!({
            "$type":"Host", "host":{"directory":"/srv/apps","composePaths":["compose.yaml"]},
            "registryId":Uuid::now_v7(),"projectName":"app"
        }))
        .unwrap();
        let StackSpec::Host { snapshot, .. } = &mut spec else {
            panic!()
        };
        *snapshot = Some(crate::host::HostSnapshot {
            services: vec!["web".into()],
            ..Default::default()
        });
        let files = ["services:
  web:
    image: nginx:stable
  debug:
    profiles: [debug]
    image: busybox:latest"
            .to_owned()];
        let checks = stack_checks_for_compose(&spec, &files).unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].service_name, "web");
        let StackSpec::Host {
            snapshot: Some(disk),
            services,
            ..
        } = &mut spec
        else {
            panic!()
        };
        disk.encrypted_paths.push(".env".into());
        disk.services.push("debug".into());
        services.push("web".into());
        assert_eq!(stack_checks_for_compose(&spec, &files).unwrap(), checks);
    }

    #[test]
    fn update_behavior_support_matches_platform_and_source() {
        use citadel_platforms::PlatformKind;
        for behavior in [
            StackUpdateBehavior::Disabled,
            StackUpdateBehavior::Notify,
            StackUpdateBehavior::StackAutoDeploy,
            StackUpdateBehavior::ServiceAutoDeploy,
        ] {
            let mut value = stack(
                behavior,
                "services:\n  web:\n    image: nginx:alpine\n",
                false,
            );
            let spec = value.spec.as_ref().unwrap();
            assert!(spec.validate_update_behavior(PlatformKind::Docker).is_ok());
            assert_eq!(
                spec.validate_update_behavior(PlatformKind::DockerSwarm)
                    .is_ok(),
                behavior != StackUpdateBehavior::ServiceAutoDeploy
            );
            value.platform_type = PlatformKind::DockerSwarm;
            assert!(build_manual_stack_checks(&value, false).is_ok());
            assert_eq!(
                build_manual_stack_checks(&value, true).is_ok(),
                behavior != StackUpdateBehavior::Disabled
            );
            let git: StackSpec = serde_json::from_value(serde_json::json!({"$type":"Git", "gitRepoId":Uuid::now_v7(), "branch":"main", "composePaths":["compose.yml"], "updateBehavior":behavior})).unwrap();
            assert_eq!(
                git.validate_update_behavior(PlatformKind::Docker).is_ok(),
                behavior != StackUpdateBehavior::ServiceAutoDeploy
            );
            assert_eq!(
                git.validate_update_behavior(PlatformKind::DockerSwarm)
                    .is_ok(),
                behavior != StackUpdateBehavior::ServiceAutoDeploy
            );
        }
    }

    #[test]
    fn check_builder_allows_disabled_on_demand_and_excludes_pinned_and_build_images() {
        let stack = stack(
            StackUpdateBehavior::Disabled,
            "services:\n  api:\n    image: example/api:latest\n  worker:\n    image: example/worker\n  pinned:\n    image: redis@sha256:abc\n",
            true,
        );
        assert!(build_manual_stack_checks(&stack, true).is_err());
        let checks = build_manual_stack_checks(&stack, false).unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].service_name, "worker");
        assert_eq!(checks[0].key.tag, "latest");
    }

    #[test]
    fn evaluator_creates_a_baseline_then_reports_only_a_changed_digest_once() {
        let stack = stack(
            StackUpdateBehavior::Notify,
            "services:\n  api:\n    image: nginx:latest\n",
            false,
        );
        let checks = build_manual_stack_checks(&stack, false).unwrap();
        let first = BTreeMap::from([(
            checks[0].key.clone(),
            ("sha256:first".to_owned(), Utc::now()),
        )]);
        let baseline =
            evaluate_manual_stack_updates(&stack.stack_update_state, &checks, &first, None, None);
        assert_eq!(baseline.baselines_created, 1);
        assert!(baseline.available_updates.is_empty());
        let second = BTreeMap::from([(
            checks[0].key.clone(),
            ("sha256:second".to_owned(), Utc::now()),
        )]);
        let changed = evaluate_manual_stack_updates(&baseline.state, &checks, &second, None, None);
        assert_eq!(changed.baselines_created, 0);
        assert_eq!(changed.available_updates.len(), 1);
        assert_eq!(changed.newly_detected_updates.len(), 1);
        let repeated = evaluate_manual_stack_updates(&changed.state, &checks, &second, None, None);
        assert_eq!(repeated.available_updates.len(), 1);
        assert!(repeated.newly_detected_updates.is_empty());
    }

    #[test]
    fn equivalent_digest_forms_do_not_trigger_stack_updates_or_repeat_notifications() {
        let stack = stack(
            StackUpdateBehavior::Notify,
            "services:\n  api:\n    image: nginx:latest\n",
            false,
        );
        let checks = build_manual_stack_checks(&stack, false).unwrap();
        let deployed = BTreeMap::from([(
            state_key(&checks[0].service_name, &checks[0].image_name),
            "nginx@sha256:ABC".to_owned(),
        )]);
        let remote =
            BTreeMap::from([(checks[0].key.clone(), ("sha256:abc".to_owned(), Utc::now()))]);
        let equal = evaluate_manual_stack_updates(
            &stack.stack_update_state,
            &checks,
            &remote,
            Some(&deployed),
            None,
        );
        assert!(equal.available_updates.is_empty());
        assert!(equal.newly_detected_updates.is_empty());
        assert_eq!(equal.baselines_created, 0);

        let checked_at = Utc::now();
        let changed_remote = BTreeMap::from([(
            checks[0].key.clone(),
            ("nginx@sha256:new".to_owned(), checked_at),
        )]);
        let changed = evaluate_manual_stack_updates(
            &equal.state,
            &checks,
            &changed_remote,
            Some(&deployed),
            None,
        );
        assert_eq!(changed.newly_detected_updates.len(), 1);
        let bare_remote = BTreeMap::from([(
            checks[0].key.clone(),
            (
                "sha256:NEW".to_owned(),
                checked_at - chrono::Duration::minutes(5),
            ),
        )]);
        // A later metadata lookup can succeed without generating a new notification.
        let details = citadel_primitives::auto_update::ImageUpdateTarget {
            os: "linux".into(),
            architecture: "amd64".into(),
            variant: None,
            current_version: None,
            available_version: Some("v2.1".into()),
            rebuilt: false,
            release: None,
        };
        let descriptions = BTreeMap::from([(
            state_key(&checks[0].service_name, &checks[0].image_name),
            ImageContentComparison {
                changed: true,
                image_details: vec![details.clone()],
            },
        )]);
        let repeated = evaluate_manual_stack_updates(
            &changed.state,
            &checks,
            &bare_remote,
            Some(&deployed),
            Some(&descriptions),
        );
        assert_eq!(repeated.available_updates.len(), 1);
        assert!(repeated.newly_detected_updates.is_empty());
        let StackUpdateState::WebEditor {
            recreate_stack_on_new_image_state,
        } = repeated.state
        else {
            unreachable!()
        };
        assert_eq!(
            recreate_stack_on_new_image_state.auto_update_states[0].image_details,
            [details]
        );
        assert_eq!(
            recreate_stack_on_new_image_state.auto_update_states[0].last_checked_at,
            checked_at
        );
    }

    #[test]
    fn equivalent_platform_content_preserves_real_digests_without_update_notifications() {
        let stack = stack(
            StackUpdateBehavior::Notify,
            "services:\n  api:\n    image: nginx:latest\n",
            false,
        );
        let checks = build_manual_stack_checks(&stack, false).unwrap();
        let key = state_key(&checks[0].service_name, &checks[0].image_name);
        let deployed = BTreeMap::from([(key.clone(), "sha256:old-index".into())]);
        let remote = BTreeMap::from([(
            checks[0].key.clone(),
            ("sha256:new-index".into(), Utc::now()),
        )]);
        let content = BTreeMap::from([(key, ImageContentComparison::default())]);
        let result = evaluate_manual_stack_updates(
            &stack.stack_update_state,
            &checks,
            &remote,
            Some(&deployed),
            Some(&content),
        );
        assert!(result.available_updates.is_empty() && result.newly_detected_updates.is_empty());
        assert_eq!(result.baselines_created, 0);
        let StackUpdateState::WebEditor {
            recreate_stack_on_new_image_state,
        } = result.state
        else {
            unreachable!()
        };
        let image = &recreate_stack_on_new_image_state.auto_update_states[0];
        assert_eq!(image.current_digest, "sha256:old-index");
        assert_eq!(image.remote_digest.as_deref(), Some("sha256:new-index"));
        assert!(!image.update_available);
    }

    #[test]
    fn git_images_use_supplied_compose_and_preserve_commit_observation() {
        let mut stack = stack(StackUpdateBehavior::Notify, "services: {}", true);
        let common = stack.spec.as_ref().unwrap().common().clone();
        let mut spec: StackSpec = serde_json::from_value(serde_json::json!({
            "$type":"Git", "gitRepoId":Uuid::now_v7(), "branch":"main",
            "commitSha":"a".repeat(40), "composePaths":["compose.yml"], "updateBehavior":"Notify"
        }))
        .unwrap();
        *spec.common_mut() = common;
        stack.stack_source = StackSource::Git;
        stack.stack_update_state = StackUpdateState::new(&spec);
        let pinned = "a".repeat(40);
        stack
            .stack_update_state
            .record_applied_commit(&pinned, Some(&pinned), Utc::now());
        stack.spec = Some(spec);
        let original = stack.stack_update_state.clone();
        let checks = build_stack_image_checks(&stack, true, &[
            "services:\n  api:\n    image: app:latest\n  web:\n    image: nginx:old\n  pinned:\n    image: redis@sha256:abc\n  variable:\n    image: ${IMAGE}\n".into(),
            "services:\n  web:\n    image: nginx:alpine\n".into(),
        ]).unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].image_name, "nginx:alpine");
        let mut checks = checks;
        let scope = citadel_platforms::image_updates::ImageUpdateRegistry {
            id: checks[0].key.registry_id,
            host: "ghcr.io".into(),
            namespace: Some("example-org".into()),
            revision: "1:1".into(),
        };
        checks[0].resolve_registry(&scope).unwrap();
        assert!(checks[0].key.registry_id.is_nil());
        assert_eq!(
            checks[0].lookup_reference(),
            "docker.io/library/nginx:alpine"
        );
        let remote = BTreeMap::from([(checks[0].key.clone(), ("sha256:new".into(), Utc::now()))]);
        let deployed = BTreeMap::from([(state_key("web", "nginx:alpine"), "sha256:old".into())]);
        let result =
            evaluate_manual_stack_updates(&original, &checks, &remote, Some(&deployed), None);
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state,
            recreate_stack_on_new_image_state,
        } = result.state
        else {
            panic!("must retain Git state")
        };
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state: expected,
            ..
        } = original
        else {
            unreachable!()
        };
        assert_eq!(recreate_stack_on_new_commit_state, expected);
        assert!(recreate_stack_on_new_image_state.auto_update_states[0].update_available);
        assert_eq!(result.baselines_created, 0);
    }

    #[test]
    fn only_a_fresh_branch_lookup_clears_a_pending_update_at_the_same_sha() {
        let now = Utc::now();
        let mut state = StackUpdateState::Git {
            recreate_stack_on_new_image_state: Default::default(),
            recreate_stack_on_new_commit_state: crate::RecreateStackOnNewCommitState {
                current_commit_sha: "old".into(),
                remote_commit_sha: Some("new".into()),
                change: Some(crate::StackGitChange::Configuration),
                last_checked_at: now,
            },
        };
        let expected = state.clone();
        assert!(!state.record_applied_commit("old", Some("old"), now + chrono::Duration::hours(2)));
        assert_eq!(state, expected);

        let observed = now + chrono::Duration::hours(3);
        assert!(state.record_applied_commit("old", None, observed));
        let StackUpdateState::Git {
            recreate_stack_on_new_commit_state: commit,
            ..
        } = state
        else {
            unreachable!()
        };
        assert_eq!(commit.current_commit_sha, "old");
        assert!(commit.remote_commit_sha.is_none());
        assert!(commit.change.is_none());
        assert_eq!(commit.last_checked_at, observed);
    }

    #[test]
    fn compose_names_are_absolute_before_registry_selection() {
        let stack = stack(
            StackUpdateBehavior::Notify,
            "services:\n  api:\n    image: ghcr.io/example-org/api:Latest\n  cache:\n    image: redis:7\n  db:\n    image: docker.io/library/postgres:19\n  extra:\n    image: ghcr.io:5000/example-org/test:RC\n",
            false,
        );
        let scope = citadel_platforms::image_updates::ImageUpdateRegistry {
            id: stack.spec.as_ref().unwrap().common().registry_id.unwrap(),
            host: "ghcr.io".into(),
            namespace: Some("example-org".into()),
            revision: "1:1".into(),
        };
        let mut checks = build_manual_stack_checks(&stack, false).unwrap();
        assert_eq!(checks.len(), 4);
        for check in &mut checks {
            check.resolve_registry(&scope).unwrap();
            let (registry, reference) = match check.service_name.as_str() {
                "api" => (scope.id, "ghcr.io/example-org/api:Latest"),
                "cache" => (Uuid::nil(), "docker.io/library/redis:7"),
                "db" => (Uuid::nil(), "docker.io/library/postgres:19"),
                "extra" => (Uuid::nil(), "ghcr.io:5000/example-org/test:RC"),
                _ => unreachable!(),
            };
            assert_eq!(check.key.registry_id, registry);
            assert_eq!(check.lookup_reference(), reference);
        }
        let mut rejected = build_manual_stack_checks(&stack, false).unwrap().remove(0);
        for image in [
            "ghcr.io/example-org2/api",
            "ghcr.io/example-org/../other",
            "ghcr.io/other/api",
        ] {
            rejected.image_name = image.into();
            assert!(rejected.resolve_registry(&scope).is_err());
        }
    }

    fn stack(update_behavior: StackUpdateBehavior, compose: &str, build_api: bool) -> crate::Stack {
        let id = Uuid::now_v7();
        let registry_id = Uuid::now_v7();
        let spec = StackSpec::WebEditor {
            compose_file: compose.to_owned(),
            update_behavior,
            common: crate::StackSpecCommon {
                registry_id: Some(registry_id),
                destroy_before_deploy: false,
                build_image_bindings: if build_api {
                    vec![crate::StackBuildImageBinding {
                        service_name: "api".to_owned(),
                        build_project_id: Uuid::now_v7(),
                        redeploy_on_build: false,
                        resolved_image_reference: None,
                        resolved_digest: None,
                        resolved_build_run_id: None,
                        applied_image_reference: None,
                        applied_digest: None,
                        applied_build_run_id: None,
                        applied_at: None,
                    }]
                } else {
                    Vec::new()
                },
                ..Default::default()
            },
        };
        crate::Stack {
            last_applied_git_commit: None,
            git_drift_spec: None,
            files_pending: false,
            import_reference: None,
            has_applied: true,
            has_pending_desired_changes: false,
            needs_sops_credential: false,
            binding_status: None,
            catalog_git: None,
            published_ports: Default::default(),
            probe_health: Default::default(),
            id,
            name: "stack".to_owned(),
            description: None,
            stack_source: StackSource::WebEditor,
            stack_update_state: StackUpdateState::new(&spec),
            drift_policy: StackDriftPolicy::default(),

            control_state: citadel_primitives::ResourceControlState::Idle,
            current_stack_release_id: Uuid::now_v7(),
            row_version: 0,

            audit: citadel_primitives::AuditMetadata {
                created_at: Utc::now(),
                created_by_actor_id: citadel_primitives::ActorId::new(Uuid::now_v7()),
            },

            status: StackReleaseStatus::Healthy,
            platform_type: citadel_platforms::PlatformKind::Docker,
            platform_id: Some(Uuid::now_v7()),
            has_copied_storage: false,
            version: Some("1".to_owned()),
            spec: Some(spec),
            source: None,
            resource_bindings: None,
            platform_status: citadel_primitives::PlatformStatus::Online,
            platform_name: Some("local".to_owned()),
            tags: Vec::<TagSummary>::new(),
            latest_activity: None,
        }
    }
}
