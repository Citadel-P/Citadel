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

impl Capture {
    fn documents(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.inputs
            .iter()
            .filter(|input| input.role == "compose")
            .map(|input| (input.path.as_str(), input.contents.as_deref()))
    }

    pub fn bind_changes_since(&self, prior: &Self) -> Vec<BindChange> {
        use BindChangeKind::*;
        let mut previous = effective(&prior.binds);
        // A winning bind may move to another service or destination while
        // still using the same host object. Compare that evidence by path.
        let identities: BTreeMap<_, _> = previous
            .values()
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
            if old.read_only != current.read_only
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
