//! Collect candidate evidence from the owning node. Only the rendered service decides placement.
use super::*;
use citadel_platforms::{
    PlatformInfoPort, VolumeObservation, VolumeObservationPort, security::WorkerVolumes,
};
use std::collections::{BTreeMap, BTreeSet};

fn candidates(source: &StackApplySource, project: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut candidates = BTreeMap::<String, BTreeSet<String>>::new();
    for file in &source.files {
        if !source.compose_paths.contains(&file.relative_path) {
            continue;
        }
        let Ok(document) = serde_yaml_ng::from_slice::<Value>(&file.content) else {
            continue;
        };
        let Some(services) = document["services"].as_object() else {
            continue;
        };
        for service in services.values() {
            let Some(node) = citadel_platforms::security::pinned_node(
                &service["deploy"]["placement"]["constraints"],
            ) else {
                continue;
            };
            for mount in service["volumes"].as_array().into_iter().flatten() {
                let key = mount
                    .as_str()
                    .and_then(|v| v.split_once(':').map(|(key, _)| key))
                    .or_else(|| {
                        (mount["type"] == "volume")
                            .then(|| mount["source"].as_str())
                            .flatten()
                    });
                let Some(key) = key else { continue };
                let Some(def) = document["volumes"].get(key) else {
                    continue;
                };
                let name = def["name"].as_str().map(str::to_owned).unwrap_or_else(|| {
                    if def["external"] == true {
                        key.to_owned()
                    } else {
                        format!("{project}_{key}")
                    }
                });
                if name.is_empty()
                    || name.len() > 255
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
                {
                    continue;
                }
                candidates.entry(node.to_owned()).or_default().insert(name);
            }
        }
    }
    candidates
}

impl StackRuntimeRouter {
    pub(super) async fn worker_volumes(
        &self,
        claim: &StackOperationClaim,
        source: &StackApplySource,
        cancel: &CancellationToken,
    ) -> Result<Vec<WorkerVolumes>, StackError> {
        let candidates = candidates(source, &claim.project_name);
        let mut evidence = Vec::new();
        if candidates.values().map(BTreeSet::len).sum::<usize>()
            > citadel_platforms::containers::MAX_CONTAINER_BATCH
        {
            return Ok(evidence);
        }
        for (node, names) in candidates {
            let Ok(super::super::platforms::runtime::Runtime::Edge(worker)) = self
                .runtime
                .resolve(claim.platform_id, Some(&node), true, cancel)
                .await
            else {
                continue;
            };
            let started = chrono::Utc::now();
            let info = worker.get_info(cancel).await;
            if !info.is_ok_and(|i| {
                i.swarm.is_some_and(|s| {
                    s.node_id == node
                        && !s.control_available
                        && s.local_node_state.eq_ignore_ascii_case("active")
                })
            }) {
                continue;
            }
            let mut verified = BTreeSet::new();
            for name in names {
                if cancel.is_cancelled() {
                    return Err(StackError::Cancelled);
                }
                if worker
                    .observe_volume(&name, VolumeObservation::ContentProtection, cancel)
                    .await
                    .is_ok_and(|v| {
                        v.name == name
                            && v.content_access_allowed == Some(true)
                            && v.driver == "local"
                            && v.options.is_empty()
                    })
                {
                    verified.insert(name);
                }
            }
            if !verified.is_empty() {
                evidence.push(WorkerVolumes {
                    node,
                    names: verified,
                    checked_at: started,
                });
            }
        }
        Ok(evidence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_stacks::StackSourceFile;

    #[test]
    fn only_query_literal_node_pins_and_declared_named_volumes() {
        let path = "compose.yaml".to_owned();
        let doc = r#"
services:
  db:
    deploy: { placement: { constraints: ["node.id == worker1"] } }
    volumes: [data:/data, shared:/shared, /tmp:/work]
  unpinned:
    volumes: [other:/tmp]
  conflicting:
    deploy: { placement: { constraints: ["node.id == worker1", "node.id == worker2"] } }
    volumes: [other:/tmp]
volumes: { data: {}, shared: {external: true}, other: {} }
"#;
        let source = StackApplySource {
            host: None,
            config_volumes: Default::default(),
            protected_dotenv: false,
            private_environment: false,
            generated_env_path: None,
            files: vec![StackSourceFile {
                relative_path: path.clone(),
                content: doc.as_bytes().to_vec(),
            }],
            compose_paths: vec![path],
            env_file_paths: vec![],
            working_directory: ".".into(),
            labels_override_path: None,
            resolved_commit_sha: None,
        };
        assert_eq!(
            candidates(&source, "dbstack"),
            BTreeMap::from([(
                "worker1".into(),
                BTreeSet::from(["dbstack_data".into(), "shared".into()])
            )])
        );
    }
}
