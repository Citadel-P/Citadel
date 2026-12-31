use crate::Run;
use citadel_backups::{
    BackupRun, BackupRunItemStatus, BackupRunStatus, BackupSnapshotAvailability,
    policies::read_models::{BackupPreviewResource, BackupSourcePreview},
    spec::BackupSourceSpec,
};
use citadel_primitives::health::{
    HealthStatus, WorkloadHealth, WorkloadHealthStatus, observed_status,
};

pub(super) fn snapshots(b: &BackupRun, run: &Run) -> Option<Vec<String>> {
    if Some(b.id) != run.backup
        || Some(b.backup_policy_id) != run.targets.policy
        || b.triggered_by_actor_id != run.actor.value()
        || !matches!(b.source_snapshot,BackupSourceSpec::Stack{stack_id} if Some(stack_id)==run.targets.stack)
        || b.status != BackupRunStatus::Succeeded
        || b.completed_at.is_none()
        || b.exit_code.is_some_and(|code| code != 0)
        || b.error_code.is_some()
        || b.error_message.is_some()
        || !b.warnings.is_empty()
        || b.snapshot_availability != BackupSnapshotAvailability::Available
        || b.items.is_empty()
    {
        return None;
    }
    let mut ids = Vec::new();
    for item in &b.items {
        if item.status != BackupRunItemStatus::Succeeded
            || item.backup_run_id != b.id
            || item.completed_at.is_none()
            || item.exit_code.is_some_and(|code| code != 0)
            || item.error_code.is_some()
            || item.error_message.is_some()
        {
            return None;
        }
        ids.push(
            item.restic_snapshot_id
                .as_ref()
                .filter(|v| !v.trim().is_empty())?
                .clone(),
        );
    }
    ids.sort();
    Some(ids)
}

pub(super) fn covers(b: &BackupRun, p: &BackupSourcePreview) -> bool {
    if !matches!((&b.source_snapshot, &p.resource),
        (BackupSourceSpec::Stack {stack_id}, BackupPreviewResource::Stack {id,..}) if stack_id == id)
        || !p.warnings.is_empty()
        || p.volumes.is_empty()
        || p.volumes.len() != b.items.len()
    {
        return false;
    }
    // Consume each backed-up mount once. Two preview rows must never
    // both match one item while leaving a different mount unchecked.
    let mut mounts = std::collections::BTreeSet::new();
    for item in &b.items {
        let (kind, name) = match item.host_path.as_deref() {
            Some(path) => ("BindMount", path),
            None => ("DockerVolume", item.volume_name.as_str()),
        };
        if item.platform_id != p.platform_id
            || name.trim().is_empty()
            || !mounts.insert((kind, name, item.docker_node_id.as_deref()))
        {
            return false;
        }
    }
    p.volumes.iter().all(|v| {
        mounts.remove(&(
            v.kind.as_str(),
            v.name.as_str(),
            v.docker_node_id.as_deref(),
        ))
    })
}

pub(super) fn ready(h: &WorkloadHealth, now: i64) -> bool {
    h.status == WorkloadHealthStatus::Healthy
        && h.coverage_complete
        && !h.members_truncated
        && h.valid_until.is_some_and(|until| until > now)
        && !h.members.is_empty()
        && h.members.iter().all(|m| {
            m.status == HealthStatus::Healthy
                && m.available
                && m.docker_container_id
                    .as_ref()
                    .is_some_and(|id| !id.trim().is_empty())
                && observed_status(m.observation.as_ref(), &m.state, m.available, now)
                    == HealthStatus::Healthy
                && m.observation
                    .as_ref()
                    .is_some_and(|o| o.failing_streak.unwrap_or_default() == 0)
        })
}

pub(super) fn healthy(h: &WorkloadHealth, ids: &[String], after: i64, now: i64) -> bool {
    if !ready(h, now) || h.members.len() != ids.len() {
        return false;
    }
    let mut expected = ids.iter().collect::<std::collections::BTreeSet<_>>();
    expected.len() == ids.len()
        && h.members.iter().all(|m| {
            m.docker_container_id
                .as_ref()
                .is_some_and(|id| expected.remove(id))
                && m.observation.as_ref().is_some_and(|o| {
                    o.observed_at > after
                        && o.last_check_at.as_deref().is_none_or(|stamp| {
                            chrono::DateTime::parse_from_rfc3339(stamp).is_ok_and(|at| {
                                at.timestamp_millis() > after && at.timestamp_millis() <= now
                            })
                        })
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_primitives::health::HealthMember;

    #[test]
    fn requires_exact_members_fresh_after_the_committed_release() {
        let member: HealthMember = serde_json::from_value(serde_json::json!({
            "status":"Healthy","dockerContainerId":"new","platformId":uuid::Uuid::nil(),
            "name":"api","service":"api","state":"running","available":true,
            "observation":{"configuration":"Enabled","observedAt":101,"result":"Healthy"}
        }))
        .unwrap();
        let mut h = WorkloadHealth {
            status: WorkloadHealthStatus::Healthy,
            coverage_complete: true,
            members: vec![member],
            valid_until: Some(200),
            ..Default::default()
        };
        let ids = vec!["new".into()];
        assert!(healthy(&h, &ids, 100, 102));
        assert!(!healthy(&h, &ids, 101, 102));
        assert!(!healthy(&h, &ids, 100, 200));
        assert!(!healthy(&h, &["old".into()], 100, 102));
        let observation = |h: &mut WorkloadHealth, stamp: &str| {
            h.members[0].observation.as_mut().unwrap().last_check_at = Some(stamp.into());
        };
        observation(&mut h, "1970-01-01T00:00:00.099Z");
        assert!(!healthy(&h, &ids, 100, 102));
        observation(&mut h, "1970-01-01T00:00:00.101Z");
        assert!(healthy(&h, &ids, 100, 102));
        h.members[0].observation.as_mut().unwrap().failing_streak = Some(1);
        assert!(!healthy(&h, &ids, 100, 102));
        h.members[0].observation.as_mut().unwrap().failing_streak = Some(0);
        h.members_truncated = true;
        assert!(!healthy(&h, &ids, 100, 102));
        h.members_truncated = false;
        h.coverage_complete = false;
        assert!(!healthy(&h, &ids, 100, 102));
        h.coverage_complete = true;
        h.members[0].status = HealthStatus::NoCheck;
        assert!(!healthy(&h, &ids, 100, 102));
    }
}
