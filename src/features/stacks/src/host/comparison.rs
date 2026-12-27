use super::{BindEvidence, Capture};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum BindChangeKind {
    Added,
    Removed,
    SourceChanged,
    OptionsChanged,
    Replaced,
}

/// Only the service and container destination leave the source boundary.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct BindChange {
    pub service: String,
    pub target: String,
    pub kind: BindChangeKind,
}

fn effective(binds: &[BindEvidence]) -> BTreeMap<(&str, &str), &BindEvidence> {
    binds
        .iter()
        .filter(|b| b.effective)
        .map(|b| ((b.service.as_str(), b.target.as_str()), b))
        .collect()
}

// The caller still chooses -p. Never expand a project environment value
// or consult the executor environment to suggest a name.
pub(super) fn project_hint<'a>(
    documents: impl Iterator<Item = &'a str>,
    directory: &str,
) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Header {
        name: Option<String>,
    }
    let mut name = None;
    for text in documents {
        if let Some(value) = serde_yaml_ng::from_str::<Header>(text).ok()?.name {
            name = Some(value);
        }
    }
    let value = name.as_deref().unwrap_or(directory);
    if value.contains('$') {
        return None;
    }
    let normalized = value
        .to_ascii_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .collect::<String>();
    let normalized = normalized.trim_start_matches(['-', '_']);
    (!normalized.is_empty() && normalized.len() <= 63).then(|| normalized.to_owned())
}

impl Capture {
    pub fn suggested_name(&self) -> Option<String> {
        let base = self
            .selection
            .base()
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.selection.project_directory);
        project_hint(self.documents().filter_map(|(_, text)| text), base)
    }

    fn documents(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.inputs
            .iter()
            .filter(|input| input.role == "compose")
            .map(|input| (input.path.as_str(), input.contents.as_deref()))
    }

    /// Only disclose categories, validated service names and counts. Keep
    /// image references, variable names, values and identity proofs private.
    pub fn summary_since(&self, prior: &Self) -> Vec<String> {
        let mut changes = Vec::new();
        let before = &prior.selection;
        let after = &self.selection;
        for (different, label) in [
            (
                before.compose_paths != after.compose_paths,
                "Compose documents or their order changed",
            ),
            (
                before.env_mode != after.env_mode || before.env_file_paths != after.env_file_paths,
                "Project environment mode, files or order changed",
            ),
            (
                before.working_directory != after.working_directory,
                "Compose working directory changed",
            ),
            (before.profiles != after.profiles, "Active profiles changed"),
            (
                before.prebuilt != after.prebuilt
                    || before.common.registry_id != after.common.registry_id,
                "Image or registry selection changed",
            ),
        ] {
            if different {
                changes.push(label.to_owned());
            }
        }
        let mut inputs = BTreeMap::new();
        for input in &prior.inputs {
            inputs.insert((&input.role, &input.path), input);
        }
        let mut counts = BTreeMap::new();
        for input in &self.inputs {
            let change = match inputs.remove(&(&input.role, &input.path)) {
                None => "added",
                Some(old) if input.contents.is_none() && old.contents.is_some() => "now absent",
                Some(old) if input.contents.is_some() && old.contents.is_none() => "now present",
                Some(old) if input.contents != old.contents || input.optional != old.optional => {
                    "changed"
                }
                _ => continue,
            };
            *counts
                .entry((input.role.as_str(), change))
                .or_insert(0usize) += 1;
        }
        for input in inputs.values() {
            *counts.entry((input.role.as_str(), "removed")).or_insert(0) += 1;
        }
        for ((role, change), count) in counts {
            let category = match role {
                "compose" => "Compose documents",
                "project" => "Project environment files",
                "env_file" => "Service environment files",
                "label_file" => "Service label files",
                _ => "Dependencies",
            };
            changes.push(format!("{category} · {count} {change}"));
        }
        let (Some(old), Some(new)) = (&prior.model, &self.model) else {
            changes.push(
                "Only files and mounts could be compared. Service effects are unavailable.".into(),
            );
            return changes;
        };
        for name in old
            .services
            .keys()
            .filter(|name| !new.services.contains_key(*name))
        {
            changes.push(format!("{name} · no longer active"));
        }
        for (name, service) in &new.services {
            let Some(previous) = old.services.get(name) else {
                changes.push(format!(
                    "{name} · newly active · {} replicas",
                    service.replicas
                ));
                continue;
            };
            if previous.replicas != service.replicas {
                changes.push(format!(
                    "{name} · replicas {} → {}",
                    previous.replicas, service.replicas
                ));
            }
            if previous.image != service.image
                || previous.platform != service.platform
                || previous.pull_policy != service.pull_policy
            {
                changes.push(format!("{name} · image, platform or pull policy changed"));
            }
            if previous.privileges != service.privileges {
                changes.push(format!("{name} · review privilege settings"));
            }
            if previous.environment != service.environment {
                changes.push(format!("{name} · environment changed · values hidden"));
            }
            if previous.config_hash != service.config_hash {
                changes.push(format!("{name} · service configuration changed"));
            }
        }
        if old.consumers != new.consumers {
            changes.push("Binding destinations changed".into());
        }
        if old.networks != new.networks || old.volumes != new.volumes {
            changes.push("Network or volume definitions changed".into());
        }
        changes
    }

    pub fn bind_changes_since(&self, prior: &Self) -> Vec<BindChange> {
        use BindChangeKind::*;
        let mut previous = effective(&prior.binds);
        // A winning bind may move to another service or destination while
        // still using the same host object. Compare that evidence by path.
        // An overridden source can become active again. Its last verified
        // identity still matters, even though its old destination did not win.
        let identities: BTreeMap<_, _> = prior
            .binds
            .iter()
            .map(|b| (&b.source, &b.identities))
            .collect();
        let same_documents = std::cell::LazyCell::new(|| self.documents().eq(prior.documents()));
        let mut changes = vec![];
        for (key, current) in effective(&self.binds) {
            let mut record = |kind| {
                changes.push(BindChange {
                    service: current.service.clone(),
                    target: current.target.clone(),
                    kind,
                })
            };
            if identities
                .get(&current.source)
                .is_some_and(|ids| *ids != &current.identities)
            {
                record(Replaced);
            }
            let Some(old) = previous.remove(&key) else {
                record(Added);
                continue;
            };
            if old.source != current.source {
                record(SourceChanged);
            }
            // Older links stored None for both an empty and an absent
            // bind block. Refining that evidence alone is not a file edit.
            let refined_default =
                old.creation.is_none() && current.creation == Some(true) && *same_documents;
            if old.object != current.object
                || old.read_only != current.read_only
                || (old.creation != current.creation && !refined_default)
                || old.directory != current.directory
            {
                record(OptionsChanged);
            }
        }
        changes.extend(previous.into_values().map(|old| BindChange {
            service: old.service.clone(),
            target: old.target.clone(),
            kind: Removed,
        }));
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::project_hint;

    #[test]
    fn project_name_uses_the_last_literal_without_resolving_private_values() {
        let first = "name: one\nservices: {}";
        assert_eq!(
            project_hint([first, "name: two", "services: {}"].into_iter(), "deploy").as_deref(),
            Some("two")
        );
        assert_eq!(
            project_hint(["services: {}"].into_iter(), "_Deploy Site").as_deref(),
            Some("deploysite")
        );
        assert!(project_hint([first, "name: ${PRIVATE}"].into_iter(), "deploy").is_none());
    }
}
