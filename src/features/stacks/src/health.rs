use crate::StackSpec;
use citadel_primitives::health::HealthRequirement;
use serde_yaml_ng::Value;
use std::collections::BTreeSet;

/// Only an immutable applied Web Editor definition can establish Compose membership.
/// Git source text that was not retained must remain unknown on reads. Compose interpolates
/// scalar values only, so variables elsewhere (ports, images) cannot change membership.
pub fn compose_requirements(applied: Option<&StackSpec>) -> Option<Vec<HealthRequirement>> {
    let text = applied?.compose_file()?;
    if text.len() > 2 * 1024 * 1024 {
        return None;
    }
    let mut doc: Value = serde_yaml_ng::from_str(text).ok()?;
    resolve_merges(&mut doc)?;
    if doc.get("include").is_some() {
        return None;
    }
    let services = doc.get("services")?.as_mapping()?;
    if applied?.common().env_file_path.is_some()
        && services.values().any(|s| s.get("profiles").is_some())
    {
        return None;
    }
    let mut jobs = BTreeSet::new();
    for service in services.values() {
        if service
            .get("profiles")
            .and_then(Value::as_sequence)
            .is_some_and(|p| p.iter().any(|p| p.as_str().is_none_or(|p| p.contains('$'))))
        {
            return None;
        }
        if let Some(dependencies) = service.get("depends_on").and_then(Value::as_mapping) {
            for (name, condition) in dependencies {
                let condition = condition.get("condition").and_then(Value::as_str);
                if condition.is_some_and(|c| c.contains('$')) {
                    return None;
                }
                if condition == Some("service_completed_successfully") {
                    jobs.insert(name.as_str()?.to_owned());
                }
            }
        }
    }
    services
        .iter()
        .filter(|(_, service)| {
            service
                .get("profiles")
                .and_then(Value::as_sequence)
                .is_none_or(|p| p.is_empty())
        })
        .map(|(name, service)| {
            if service.get("extends").is_some() {
                return None;
            }
            let name = name.as_str()?;
            let replicas = match service
                .get("deploy")
                .and_then(|d| d.get("replicas"))
                .or_else(|| service.get("scale"))
            {
                None => 1,
                Some(value) => usize::try_from(value.as_u64()?).ok()?,
            };
            Some(HealthRequirement {
                service: name.into(),
                replicas,
                completed_job: jobs.contains(name),
            })
        })
        .collect()
}

/// Resolve YAML merge keys the way Compose does: every merge source is resolved
/// before it is merged, the node's own keys win, and earlier sources in a merge
/// sequence win over later ones. An unsupported merge value leaves membership unknown.
fn resolve_merges(value: &mut Value) -> Option<()> {
    resolve_merges_at(value, 0)
}

fn resolve_merges_at(value: &mut Value, depth: usize) -> Option<()> {
    if depth > 64 {
        return None;
    }
    match value {
        Value::Mapping(map) => {
            for (_, child) in map.iter_mut() {
                resolve_merges_at(child, depth + 1)?;
            }
            let Some(sources) = map.remove("<<") else {
                return Some(());
            };
            let sources = match sources {
                Value::Mapping(source) => vec![source],
                Value::Sequence(items) => items
                    .into_iter()
                    .map(|item| match item {
                        Value::Mapping(source) => Some(source),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?,
                _ => return None,
            };
            for source in sources {
                for (key, value) in source {
                    if !map.contains_key(&key) {
                        map.insert(key, value);
                    }
                }
            }
        }
        Value::Sequence(items) => {
            for item in items {
                resolve_merges_at(item, depth + 1)?;
            }
        }
        Value::Tagged(tagged) => resolve_merges_at(&mut tagged.value, depth + 1)?,
        _ => {}
    }
    Some(())
}

pub fn assess(
    members: Vec<citadel_primitives::health::HealthMember>,
    applied: Option<&StackSpec>,
    services: Option<Vec<citadel_primitives::health::AppliedServiceHealth>>,
    status: crate::StackReleaseStatus,
    online: bool,
    progressing: bool,
    now: i64,
) -> citadel_primitives::health::WorkloadHealth {
    use citadel_primitives::health::*;
    let requirements = if let Some(services) = &services {
        if services.is_empty()
            || services.iter().any(|s| {
                s.stale
                    || s.ownership == "OwnershipConflict"
                    || s.stack_service_count
                        .as_ref()
                        .and_then(|v| v.parse::<usize>().ok())
                        != Some(services.len())
                    || s.release_id.is_none()
                    || s.release_id != services[0].release_id
                    || !matches!(
                        s.mode.to_ascii_lowercase().as_str(),
                        "replicated" | "global"
                    )
                    || (s.desired == 0 && !s.mode.eq_ignore_ascii_case("replicated"))
            })
        {
            None
        } else {
            Some(
                services
                    .iter()
                    .map(|s| HealthRequirement {
                        service: s.service.clone(),
                        replicas: s.desired,
                        completed_job: false,
                    })
                    .collect(),
            )
        }
    } else {
        compose_requirements(applied)
    };
    let zero_scaled = requirements
        .as_ref()
        .is_some_and(|rs| !rs.is_empty() && rs.iter().all(|r| r.replicas == 0))
        && members.is_empty()
        && services
            .as_ref()
            .is_none_or(|ss| ss.iter().all(|s| s.running == 0));
    let never_applied = status == crate::StackReleaseStatus::Created;
    assess_health(
        HealthAssessmentInput {
            requirements: if never_applied {
                Some(vec![])
            } else {
                requirements
            },
            members,
            available: online,
            inactive: zero_scaled || never_applied,
            progressing: progressing
                || services.as_ref().is_some_and(|ss| {
                    ss.iter()
                        .any(|s| matches!(s.update_state.as_str(), "updating" | "rollback_started"))
                }),
            operation_failed: matches!(
                status,
                crate::StackReleaseStatus::Failed | crate::StackReleaseStatus::TimedOut
            ) || services.as_ref().is_some_and(|ss| {
                ss.iter()
                    .any(|s| matches!(s.update_state.as_str(), "paused" | "rollback_paused"))
            }),
            ownership_conflict: services
                .as_ref()
                .is_some_and(|ss| ss.iter().any(|s| s.ownership == "OwnershipConflict")),
        },
        now,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_primitives::health::*;
    fn spec(text: &str) -> StackSpec {
        StackSpec::WebEditor {
            compose_file: text.into(),
            update_behavior: crate::StackUpdateBehavior::Disabled,
            common: Default::default(),
        }
    }
    #[test]
    fn applied_compose_distinguishes_jobs_profiles_and_replicas() {
        let applied = spec(
            "services:\n  api:\n    image: api\n    deploy: {replicas: 3}\n    depends_on:\n      migration: {condition: service_completed_successfully}\n  migration: {image: migration}\n  debug: {image: debug, profiles: [debug]}\n",
        );
        let requirements = compose_requirements(Some(&applied)).unwrap();
        assert_eq!(requirements.len(), 2);
        assert_eq!(
            requirements
                .iter()
                .find(|r| r.service == "api")
                .unwrap()
                .replicas,
            3
        );
        assert!(
            requirements
                .iter()
                .find(|r| r.service == "migration")
                .unwrap()
                .completed_job
        );
    }
    #[test]
    fn unresolved_or_unretained_topology_stays_unknown() {
        assert!(compose_requirements(None).is_none());
        assert!(compose_requirements(Some(&spec("services: {api: {extends: base}}"))).is_none());
        for membership in [
            "services: {api: {image: api, deploy: {replicas: '${REPLICAS}'}}}",
            "services: {api: {image: api, scale: '${SCALE:-2}'}}",
            "services: {api: {image: api, profiles: ['${PROFILE}']}}",
            "services: {api: {image: api, depends_on: {db: {condition: '${CONDITION}'}}}, db: {image: db}}",
        ] {
            assert!(
                compose_requirements(Some(&spec(membership))).is_none(),
                "{membership}"
            );
        }
    }
    #[test]
    fn interpolated_values_outside_membership_keep_known_topology() {
        let applied = spec(
            "services:\n  api:\n    image: '${IMAGE:-api}'\n    ports: ['127.0.0.1:${PORT:-8000}:8000']\n    depends_on: {db: {condition: service_healthy}}\n  db: {image: db}\n",
        );
        let requirements = compose_requirements(Some(&applied)).unwrap();
        assert_eq!(requirements.len(), 2);
        assert!(
            requirements
                .iter()
                .all(|r| r.replicas == 1 && !r.completed_job)
        );
    }
    fn observed_member(service: &str, probe: HealthStatus) -> HealthMember {
        HealthMember {
            stop_requested_at: None,
            status: HealthStatus::Unknown,
            container_id: None,
            docker_container_id: Some("counter-1".into()),
            task_id: None,
            platform_id: uuid::Uuid::nil(),
            node_id: None,
            name: "counter-1".into(),
            service: service.into(),
            state: "Running".into(),
            available: true,
            completed_job: false,
            observation: Some(ContainerHealthObservation {
                configuration: CheckConfiguration::Enabled,
                result: Some(probe),
                observed_at: 1_000,
                last_check_at: None,
                failing_streak: None,
                exit_code: None,
                oom_killed: None,
                restart_count: None,
                started_at: None,
                finished_at: None,
            }),
        }
    }

    #[test]
    fn merged_replicas_determine_standalone_health_coverage() {
        for (capacity, expected, missing) in [
            ("{replicas: 3}", Some(3), Some(2)),
            ("{replicas: '${REPLICAS:-3}'}", None, None),
            ("invalid-merge", None, None),
        ] {
            let applied = spec(&format!(
                "x-capacity: &capacity {capacity}\nservices:\n  api:\n    image: '${{IMAGE:-nginx}}'\n    deploy:\n      <<: *capacity\n"
            ));
            assert_eq!(
                compose_requirements(Some(&applied)).map(|r| r[0].replicas),
                expected
            );
            let health = assess(
                vec![observed_member("api", HealthStatus::Healthy)],
                Some(&applied),
                None,
                crate::StackReleaseStatus::Healthy,
                true,
                false,
                1_000,
            );
            assert_eq!(health.expected, expected);
            assert_eq!(health.missing, missing);
            assert!(!health.coverage_complete);
        }
    }

    #[test]
    fn chained_merge_fragments_resolve_replicas() {
        let applied = spec(
            "x-size: &size\n  deploy: {replicas: 3}\nx-app: &app\n  <<: *size\n  image: nginx\nservices:\n  api:\n    <<: *app\n    image: nginx\n",
        );
        assert_eq!(
            compose_requirements(Some(&applied)).map(|r| r[0].replicas),
            Some(3)
        );
        let health = assess(
            vec![observed_member("api", HealthStatus::Healthy)],
            Some(&applied),
            None,
            crate::StackReleaseStatus::Healthy,
            true,
            false,
            1_000,
        );
        assert_eq!(health.expected, Some(3));
        assert_eq!(health.missing, Some(2));
        assert!(!health.coverage_complete);

        let overridden = spec(
            "x-size: &size\n  deploy: {replicas: 3}\nx-app: &app\n  <<: *size\n  deploy: {replicas: 2}\nservices:\n  api:\n    <<: *app\n    image: nginx\n",
        );
        assert_eq!(
            compose_requirements(Some(&overridden)).map(|r| r[0].replicas),
            Some(2)
        );
    }

    #[test]
    fn merge_sequences_resolve_each_source_before_precedence() {
        let assess_one = |order: &str| {
            let applied = spec(&format!(
                "x-base: &base {{replicas: 3}}\nx-first: &first {{<<: *base}}\nx-second: &second {{replicas: 1}}\nservices:\n  api:\n    image: nginx\n    deploy: {{<<: [{order}]}}\n"
            ));
            assess(
                vec![observed_member("api", HealthStatus::Healthy)],
                Some(&applied),
                None,
                crate::StackReleaseStatus::Healthy,
                true,
                false,
                1_000,
            )
        };
        let first = assess_one("*first, *second");
        assert_eq!(first.expected, Some(3));
        assert_eq!(first.missing, Some(2));
        assert!(!first.coverage_complete);
        let second = assess_one("*second, *first");
        assert_eq!(second.expected, Some(1));
        assert_eq!(second.missing, Some(0));
        for invalid in ["<<: replicas", "<<: [*base, replicas]"] {
            let applied = spec(&format!(
                "x-base: &base {{replicas: 3}}\nservices:\n  api:\n    image: nginx\n    deploy: {{{invalid}}}\n"
            ));
            assert!(compose_requirements(Some(&applied)).is_none(), "{invalid}");
        }
    }

    #[test]
    fn successful_apply_does_not_override_observed_container_health() {
        let applied = spec("services: {counter: {image: 'python:3.13-alpine'}}");
        for (probe, expected) in [
            (HealthStatus::Starting, WorkloadHealthStatus::Starting),
            (HealthStatus::Unhealthy, WorkloadHealthStatus::Unhealthy),
            (HealthStatus::Healthy, WorkloadHealthStatus::Healthy),
        ] {
            let member = observed_member("counter", probe);
            let health = assess(
                vec![member],
                Some(&applied),
                None,
                crate::StackReleaseStatus::Healthy,
                true,
                false,
                1_000,
            );
            assert_eq!(health.status, expected);
            assert!(health.coverage_complete);
        }
    }
    #[test]
    fn missing_swarm_service_and_mixed_release_never_establish_complete_topology() {
        let service = AppliedServiceHealth {
            service: "api".into(),
            mode: "replicated".into(),
            desired: 1,
            running: 0,
            stale: false,
            update_state: String::new(),
            ownership: String::new(),
            stack_service_count: Some("2".into()),
            release_id: Some("release".into()),
        };
        let result = assess(
            vec![],
            None,
            Some(vec![service.clone()]),
            crate::StackReleaseStatus::Healthy,
            true,
            false,
            1_000,
        );
        assert_eq!(result.expected, None);
        let mut other = service.clone();
        other.service = "db".into();
        other.release_id = Some("old".into());
        assert_eq!(
            assess(
                vec![],
                None,
                Some(vec![service.clone(), other.clone()]),
                crate::StackReleaseStatus::Healthy,
                true,
                false,
                1_000
            )
            .expected,
            None
        );
        other.release_id = service.release_id.clone();
        assert_eq!(
            assess(
                vec![],
                None,
                Some(vec![service, other]),
                crate::StackReleaseStatus::Healthy,
                true,
                false,
                1_000
            )
            .missing,
            Some(2)
        );
    }
}
