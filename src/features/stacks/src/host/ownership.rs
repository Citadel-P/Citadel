//! Inventory evidence comes from inspection. A deployment result is deliberately
//! not an input to access decisions.
use crate::StackError;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Slot {
    pub service: String,
    pub replica: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Member {
    pub id: String,
    pub slot: Slot,
    /// Equality includes Engine image, command, effective environment, privileges,
    /// attached resources and the service's complete safety evidence.
    pub evidence: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Inventory {
    pub generation: Uuid,
    pub daemon: String,
    pub revision: i64,
    pub sequence: i64,
    pub members: BTreeMap<String, Member>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Membership {
    // Only the accepted subset can carry authority into the next scan.
    approved: Inventory,
    pub eligible: BTreeSet<String>,
    pub pending: BTreeSet<String>,
    pub retired: BTreeSet<String>,
}

impl Inventory {
    pub fn from_verified(
        generation: Uuid,
        daemon: String,
        revision: i64,
        sequence: i64,
        observed: impl IntoIterator<Item = Member>,
    ) -> Result<Self, StackError> {
        let mut members = BTreeMap::new();
        if daemon.is_empty() || generation.is_nil() || revision < 0 || sequence < 0 {
            return Err(StackError::ProjectIdentityChanged);
        }
        for member in observed {
            if member.id.len() != 64
                || !member
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
                || member.slot.service.is_empty()
                || member.slot.replica == 0
                || members.insert(member.id.clone(), member).is_some()
            {
                return Err(StackError::ProjectIdentityChanged);
            }
        }
        Ok(Self {
            generation,
            daemon,
            revision,
            sequence,
            members,
        })
    }

    /// The caller must bracket inspection with two complete observations.
    /// A failed or partial scan is not an authoritative empty observation.
    pub fn strict(
        &self,
        after: &Self,
        previous: Option<&Membership>,
        reviewed: Option<&Self>,
    ) -> Result<Membership, StackError> {
        let previous = previous.map(|membership| &membership.approved);
        if self != after
            || previous.is_some_and(|prior| {
                self.daemon != prior.daemon
                    || self.generation != prior.generation
                    || self.revision != prior.revision
                    || self.sequence <= prior.sequence
            })
            // The scans bracketing one inspection must match exactly. A
            // confirmation may be a newer scan of the same approved facts.
            || reviewed.is_some_and(|review| review.sequence > self.sequence
                || review.revision!=self.revision
                || review.generation!=self.generation
                || review.daemon!=self.daemon
                || review.members!=self.members)
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        let mut slots = BTreeMap::new();
        for m in self.members.values() {
            *slots.entry(&m.slot).or_insert(0) += 1;
        }
        if reviewed.is_some() && slots.values().any(|count| *count != 1) {
            return Err(StackError::ProjectIdentityChanged);
        }
        let (eligible, pending): (BTreeSet<_>, _) = self.members.keys().cloned().partition(|id| {
            let m = &self.members[id];
            slots[&m.slot] == 1
                && (previous.and_then(|prior| prior.members.get(id)) == Some(m)
                    || reviewed.is_some())
        });
        let mut approved = self.clone();
        approved.members.retain(|id, _| eligible.contains(id));
        let retired = previous
            .into_iter()
            .flat_map(|prior| prior.members.keys())
            .filter(|id| !self.members.contains_key(*id))
            .cloned()
            .collect();
        Ok(Membership {
            approved,
            eligible,
            pending,
            retired,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandOutcome {
    Rejected,
    Failed,
    Unknown,
    Succeeded,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeVerification {
    Unknown,
    Conflict,
    Partial,
    Verified,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseDecision {
    Rejected,
    Failed,
    Unconfirmed,
    Confirmed,
}

pub fn settle(
    command: CommandOutcome,
    verification: RuntimeVerification,
    authority_current: bool,
) -> ReleaseDecision {
    use CommandOutcome as C;
    use RuntimeVerification as V;
    match (command, verification) {
        (C::Rejected, _) => ReleaseDecision::Rejected,
        (C::Unknown, _) | (_, V::Unknown | V::Conflict) => ReleaseDecision::Unconfirmed,
        _ if !authority_current => ReleaseDecision::Unconfirmed,
        (C::Failed, _) | (_, V::Partial) => ReleaseDecision::Failed,
        (C::Succeeded, V::Verified) => ReleaseDecision::Confirmed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scan(sequence: i64, items: &[(&str, &str)]) -> Inventory {
        Inventory::from_verified(
            Uuid::from_u128(1),
            "daemon".into(),
            1,
            sequence,
            items.iter().map(|(id, service)| Member {
                id: id.repeat(64),
                slot: Slot {
                    service: service.to_string(),
                    replica: 1,
                },
                evidence: [1; 32],
            }),
        )
        .unwrap()
    }
    fn admit(initial: Inventory) -> Membership {
        initial.strict(&initial, None, Some(&initial)).unwrap()
    }
    #[test]
    fn repeated_unapproved_observations_do_not_grant_access() {
        let first = scan(1, &[("a", "web")]);
        let pending = first.strict(&first, None, None).unwrap();
        let second = scan(2, &[("a", "web")]);
        let still_pending = second.strict(&second, Some(&pending), None).unwrap();
        assert_eq!(still_pending.pending, pending.pending);
        assert!(still_pending.eligible.is_empty());
        assert!(second.strict(&second, Some(&still_pending), None).is_err());
    }
    #[test]
    fn strict_holds_identical_replacements_and_rejects_stale_review() {
        let old = admit(scan(1, &[("a", "web"), ("f", "worker")]));
        let b = scan(2, &[("b", "web"), ("f", "worker")]);
        let c = scan(3, &[("c", "web"), ("f", "worker")]);
        assert!(b.strict(&c, Some(&old), None).is_err());
        assert!(c.strict(&c, Some(&old), Some(&b)).is_err());
        let delta = c.strict(&c, Some(&old), None).unwrap();
        assert_eq!(delta.eligible, BTreeSet::from(["f".repeat(64)]));
        assert_eq!(delta.retired, BTreeSet::from(["a".repeat(64)]));
        assert_eq!(delta.pending, BTreeSet::from(["c".repeat(64)]));
        assert!(
            c.strict(&c, Some(&old), Some(&c))
                .unwrap()
                .pending
                .is_empty()
        );
    }
    #[test]
    fn confirmation_accepts_only_newer_unchanged_evidence() {
        let preview = scan(4, &[("a", "web")]);
        let current = scan(5, &[("a", "web")]);
        assert!(
            current
                .strict(&current, None, Some(&preview))
                .unwrap()
                .pending
                .is_empty()
        );
        assert!(preview.strict(&preview, None, Some(&current)).is_err());
        let lost = Inventory {
            revision: current.revision + 1,
            ..current.clone()
        };
        assert!(lost.strict(&lost, None, Some(&preview)).is_err());
        assert!(current.strict(&preview, None, Some(&preview)).is_err());
    }
    #[test]
    fn overlapping_slots_suspend_both_and_cannot_be_approved() {
        let old = admit(scan(1, &[("a", "web")]));
        let both = scan(2, &[("a", "web"), ("b", "web")]);
        assert!(
            both.strict(&both, Some(&old), None)
                .unwrap()
                .eligible
                .is_empty()
        );
        assert!(both.strict(&both, Some(&old), Some(&both)).is_err());
    }
    #[test]
    fn confirmed_release_does_not_authorize_an_id() {
        use CommandOutcome as C;
        use RuntimeVerification as V;
        assert_eq!(
            settle(C::Succeeded, V::Verified, true),
            ReleaseDecision::Confirmed
        );
        for (c, v, authorized) in [
            (C::Succeeded, V::Conflict, true),
            (C::Unknown, V::Verified, true),
            (C::Failed, V::Unknown, true),
            (C::Succeeded, V::Verified, false),
        ] {
            assert_eq!(settle(c, v, authorized), ReleaseDecision::Unconfirmed);
        }
        assert_eq!(
            settle(C::Succeeded, V::Partial, true),
            ReleaseDecision::Failed
        );
        let empty = admit(scan(1, &[]));
        let first = scan(2, &[("b", "web")]);
        assert!(
            first
                .strict(&first, Some(&empty), None)
                .unwrap()
                .eligible
                .is_empty()
        );
    }
}
