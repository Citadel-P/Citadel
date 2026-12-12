use super::{HostCapacity, PolicyError, Protection, WorkloadPolicy};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleOverride {
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", deny_unknown_fields)]
pub enum CeilingOverride {
    On { maximum: i64 },
    Off {},
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkloadOverrides {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub protections: BTreeMap<Protection, RuleOverride>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<CeilingOverride>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<CeilingOverride>,
}

impl WorkloadOverrides {
    pub fn resolve(&self, platform: &WorkloadPolicy) -> Result<WorkloadPolicy, PolicyError> {
        platform.validate().map_err(PolicyError::Invalid)?;
        let mut policy = platform.clone();
        for (rule, choice) in &self.protections {
            if *rule == Protection::EngineControlMount {
                return Err(PolicyError::Invalid(
                    "Engine-control mounts are always protected.",
                ));
            }
            match choice {
                RuleOverride::On => policy.protections.insert(*rule),
                RuleOverride::Off => policy.protections.remove(rule),
            };
        }
        let ceiling = |setting, inherited| match setting {
            Some(CeilingOverride::On { maximum }) => Some(maximum),
            Some(CeilingOverride::Off {}) => None,
            None if platform.restrict_limits => inherited,
            None => None,
        };
        policy.max_nano_cpus = ceiling(self.cpu, platform.max_nano_cpus);
        policy.max_memory_bytes = ceiling(self.memory, platform.max_memory_bytes);
        policy.restrict_limits =
            policy.max_nano_cpus.is_some() || policy.max_memory_bytes.is_some();
        policy.validate().map_err(PolicyError::Invalid)?;
        Ok(policy)
    }

    pub fn count(&self) -> usize {
        self.protections.len()
            + usize::from(self.cpu.is_some())
            + usize::from(self.memory.is_some())
    }

    pub fn only_removes_from(&self, saved: &Self) -> bool {
        self.protections
            .iter()
            .all(|(rule, choice)| saved.protections.get(rule) == Some(choice))
            && self.cpu.is_none_or(|v| Some(v) == saved.cpu)
            && self.memory.is_none_or(|v| Some(v) == saved.memory)
    }

    pub fn validate_change(
        &self,
        saved: &Self,
        baseline: &WorkloadPolicy,
        capacity: HostCapacity,
        reason: &str,
    ) -> Result<(), PolicyError> {
        let before = saved.resolve(baseline)?;
        let after = self.resolve(baseline)?;
        // Validate newly pinned maxima even if they equal the baseline. Inheriting
        // again must remain possible when a previously saved limit exceeds capacity.
        let mut unchanged = after.clone();
        if self.cpu != saved.cpu && matches!(self.cpu, Some(CeilingOverride::On { .. })) {
            unchanged.max_nano_cpus = None;
        }
        if self.memory != saved.memory && matches!(self.memory, Some(CeilingOverride::On { .. })) {
            unchanged.max_memory_bytes = None;
        }
        after
            .validate_ceilings(&unchanged, capacity)
            .map_err(PolicyError::Invalid)?;
        let weaker = |old: Option<i64>, new: Option<i64>| {
            old.is_some_and(|max| new.is_none_or(|value| value > max))
        };
        let relaxed = !before.protections.is_subset(&after.protections)
            || weaker(before.max_memory_bytes, after.max_memory_bytes)
            || weaker(before.max_nano_cpus, after.max_nano_cpus);
        if reason.trim().chars().count() > 500 || (relaxed && reason.trim().is_empty()) {
            return Err(PolicyError::Invalid(
                "Enter a reason of 1–500 characters when relaxing a protection or ceiling.",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct WorkloadTarget {
    pub platform: uuid::Uuid,
    pub kind: citadel_primitives::ResourceType,
    pub id: uuid::Uuid,
}

#[cfg(test)]
mod tests {
    use super::super::PolicyMode;
    use super::*;

    #[test]
    fn pinning_and_independent_ceilings_follow_only_inherited_settings() {
        let mut base = WorkloadPolicy {
            max_nano_cpus: Some(2_000_000_000),
            ..Default::default()
        };
        let pinned = WorkloadOverrides {
            protections: [(Protection::Privileged, RuleOverride::On)].into(),
            memory: Some(CeilingOverride::On { maximum: 4 << 30 }),
            ..Default::default()
        };
        assert_eq!(pinned.resolve(&base).unwrap().max_nano_cpus, None);
        base.restrict_limits = true;
        base.protections.remove(&Protection::Privileged);
        let effective = pinned.resolve(&base).unwrap();
        assert!(effective.protections.contains(&Protection::Privileged));
        assert_eq!(effective.max_nano_cpus, base.max_nano_cpus);
        assert_eq!(effective.max_memory_bytes, Some(4 << 30));
        assert!(
            !WorkloadOverrides::default()
                .resolve(&base)
                .unwrap()
                .protections
                .contains(&Protection::Privileged)
        );
        base.mode = PolicyMode::Disabled;
        assert!(
            WorkloadOverrides::default()
                .validate_change(&pinned, &base, HostCapacity::default(), " ")
                .is_err()
        );
    }

    #[test]
    fn reject_locked_and_unknown_fields_even_when_pinning_on() {
        let locked = WorkloadOverrides {
            protections: [(Protection::EngineControlMount, RuleOverride::On)].into(),
            ..Default::default()
        };
        assert!(locked.resolve(&WorkloadPolicy::default()).is_err());
        for value in [
            r#"{"mode":"Disabled"}"#,
            r#"{"memory":{"state":"Off","maximum":42}}"#,
            r#"{"cpu":{"state":"On"}}"#,
        ] {
            assert!(serde_json::from_str::<WorkloadOverrides>(value).is_err());
        }
    }
}
