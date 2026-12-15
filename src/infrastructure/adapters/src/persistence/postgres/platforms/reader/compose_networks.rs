//! Parsed Compose references may be shared across readers. SQL still authorizes
//! each owner and validates its release revision in the same statement.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct ComposeNetworks(Mutex<Cache>);

#[derive(Default)]
struct Cache {
    documents: HashMap<Uuid, Arc<Document>>,
    cost: usize,
}

#[derive(Clone)]
pub(super) struct NetworkNames {
    pub literals: Vec<String>,
    /// Docker accepts ID prefixes for network_mode and deployment endpoints.
    /// Compose external network names require an exact match.
    pub docker_references: Vec<String>,
    pub unresolved: bool,
}

pub(super) enum CachedNetworks {
    /// Size and project are known, but a later scan may admit this release.
    Deferred,
    /// None means the source was unavailable or could not be parsed.
    Parsed(Option<NetworkNames>),
}

pub(super) struct Document {
    pub platform: Uuid,
    pub revision: String,
    pub bytes: i32,
    pub project: Option<String>,
    pub networks: CachedNetworks,
    inserted: Instant,
    cost: usize,
}

impl ComposeNetworks {
    pub fn snapshot(&self, platform: Uuid) -> HashMap<Uuid, Arc<Document>> {
        self.0
            .lock()
            .unwrap()
            .documents
            .iter()
            .filter(|(_, doc)| {
                doc.platform == platform && doc.inserted.elapsed() < Duration::from_secs(300)
            })
            .map(|(&id, doc)| (id, doc.clone()))
            .collect()
    }

    pub fn remember(
        &self,
        id: Uuid,
        platform: Uuid,
        revision: String,
        bytes: i32,
        project: Option<String>,
        networks: CachedNetworks,
    ) {
        const LIMIT: usize = 4 * 1024 * 1024;
        let mut cost = project.as_ref().map_or(0, String::capacity) + revision.capacity();
        if let CachedNetworks::Parsed(Some(names)) = &networks {
            for values in [&names.literals, &names.docker_references] {
                cost += values.iter().map(String::capacity).sum::<usize>()
                    + values.capacity() * size_of::<String>();
            }
        }
        if cost > LIMIT {
            return;
        }
        let mut cache = self.0.lock().unwrap();
        if let Some(old) = cache.documents.remove(&id) {
            cache.cost -= old.cost;
        }
        // Keep enough metadata for a full bounded scan, including the overflow row.
        if cache.documents.len() >= 2001 || cache.cost + cost > LIMIT {
            cache.documents.clear();
            cache.cost = 0;
        }
        cache.cost += cost;
        cache.documents.insert(
            id,
            Arc::new(Document {
                platform,
                revision,
                bytes,
                project,
                networks,
                cost,
                inserted: Instant::now(),
            }),
        );
    }
}
