//! Incremental native output. The shared event queue only holds byte
//! cursors. Authorized group readers resolve them against a bounded tail.
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TAIL: usize = 16 * 1024;
const GAP: &str = "\n[Live output may be incomplete]\n";
const MAX_RUNS: usize = 128;
type Key = (&'static str, Uuid);

struct Preview {
    updated: Instant,
    text: String,
    stream: Uuid,
    sequence: u64,
    flushed: u64,
}

#[derive(Default)]
pub(super) struct RunOutput(BTreeMap<Key, Preview>);

impl RunOutput {
    pub(super) fn append(&mut self, key: Key, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        if self.0.len() >= MAX_RUNS
            && !self.0.contains_key(&key)
            && let Some(oldest) = self
                .0
                .iter()
                .min_by_key(|(_, entry)| entry.updated)
                .map(|(key, _)| *key)
        {
            self.0.remove(&oldest);
        }
        let entry = self.0.entry(key).or_insert_with(|| Preview {
            updated: Instant::now(),
            text: String::new(),
            stream: Uuid::now_v7(),
            sequence: 0,
            flushed: 0,
        });
        entry.updated = Instant::now();
        entry.push(chunk);
    }

    pub(super) fn lagged(&mut self, kind: &str) {
        // Broadcast reports a lost count, without identifying which runs
        // were affected. Keep the existing tail but separate later output.
        for ((source, _), entry) in &mut self.0 {
            if *source == kind && !entry.text.ends_with(GAP) {
                entry.push(GAP);
            }
        }
    }

    pub(super) fn flush(&mut self) -> Vec<(Key, Uuid, u64)> {
        self.0
            .retain(|_, entry| entry.updated.elapsed() < Duration::from_secs(300));
        self.0
            .iter_mut()
            .filter_map(|(key, entry)| {
                let after = std::mem::replace(&mut entry.flushed, entry.sequence);
                (after != entry.sequence).then_some((*key, entry.stream, after))
            })
            .collect()
    }

    // A join, a new preview after expiry or an overwritten cursor needs the
    // complete retained tail. A read may include progress since this flush,
    // so consecutive deltas can overlap and share an end sequence.
    pub(super) fn frame(&self, (kind, id): Key, cursor: Option<(Uuid, u64)>) -> serde_json::Value {
        let Some(entry) = self.0.get(&(kind, id)) else {
            return serde_json::json!({"kind":kind,"id":id,"stream":Uuid::nil(),"sequence":0,"after":null,"logs":""});
        };
        let first = entry.sequence - entry.text.len() as u64;
        let delta = cursor.and_then(|(stream, after)| {
            if stream != entry.stream || after == 0 {
                return None;
            }
            let offset = usize::try_from(after.checked_sub(first)?).ok()?;
            Some((Some(after), entry.text.get(offset..)?))
        });
        let (after, logs) = delta.unwrap_or((None, entry.text.as_str()));
        serde_json::json!({"kind":kind,"id":id,"stream":entry.stream,"sequence":entry.sequence,"after":after,"logs":logs})
    }
}

impl Preview {
    fn push(&mut self, chunk: &str) {
        self.sequence += chunk.len() as u64;
        let start = chunk.ceil_char_boundary(chunk.len().saturating_sub(TAIL));
        if start > 0 {
            self.text.clear();
        }
        let keep = &chunk[start..];
        let discard = (self.text.len() + keep.len()).saturating_sub(TAIL);
        if discard > 0 {
            self.text.drain(..self.text.ceil_char_boundary(discard));
        }
        self.text.push_str(keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_is_bounded_scoped_and_coalesced() {
        let mut output = RunOutput::default();
        let id = Uuid::now_v7();
        let key = ("Script", id);
        output.append(key, &"é".repeat(TAIL));
        output.append(key, "x");
        assert_eq!(
            output.frame(key, None)["logs"].as_str().unwrap().len(),
            TAIL - 1
        );
        assert_eq!(output.frame(("Backup", id), None)["logs"], "");
        assert_eq!(output.frame(key, None)["sequence"], (TAIL * 2 + 1) as u64);
        assert_eq!(
            output
                .flush()
                .iter()
                .map(|(key, _, _)| *key)
                .collect::<Vec<_>>(),
            vec![key]
        );
        assert!(output.flush().is_empty());
        for _ in 0..MAX_RUNS {
            output.append(("Backup", Uuid::now_v7()), "line");
        }
        assert_eq!(output.0.len(), MAX_RUNS);
    }

    #[test]
    fn lost_output_separates_chunks_only_for_the_affected_source() {
        let mut output = RunOutput::default();
        let id = Uuid::now_v7();
        let key = ("Script", id);
        output.append(key, "before");
        output.append(("Backup", id), "other");
        output.flush();
        output.lagged("Script");
        output.lagged("Script");
        assert_eq!(
            output
                .flush()
                .iter()
                .map(|(key, _, _)| *key)
                .collect::<Vec<_>>(),
            vec![key]
        );
        output.append(key, "after");
        assert_eq!(output.frame(key, None)["logs"], format!("before{GAP}after"));
        assert_eq!(output.frame(("Backup", id), None)["logs"], "other");
        output.append(key, &format!("é{}", "z".repeat(TAIL - 1)));
        assert_eq!(output.frame(key, None)["logs"], "z".repeat(TAIL - 1));
    }

    #[test]
    fn deltas_use_utf8_offsets_and_reset_after_rotation_or_eviction() {
        let key = ("Backup", Uuid::now_v7());
        let mut output = RunOutput::default();
        output.append(key, "é");
        let (_, stream, base) = output.flush()[0];
        assert_eq!(base, 0);
        let first = output.frame(key, Some((stream, base)));
        assert!(first["after"].is_null());
        assert_eq!(first["sequence"], 2);
        output.append(key, "✅");
        let (_, _, after) = output.flush()[0];
        let delta = output.frame(key, Some((stream, after)));
        assert_eq!(delta["after"], 2);
        assert_eq!(delta["sequence"], 5);
        assert_eq!(delta["logs"], "✅");
        assert_eq!(output.frame(key, None)["logs"], "é✅");
        assert!(output.frame(key, Some((stream, 1)))["after"].is_null());
        output.append(key, &"a".repeat(TAIL));
        let reset = output.frame(key, Some((stream, after)));
        assert!(reset["after"].is_null());
        assert_eq!(reset["sequence"], (TAIL + 5) as u64);
        output.0.clear();
        output.append(key, "restarted");
        let fresh = output.frame(key, Some((stream, after)));
        assert!(fresh["after"].is_null());
        assert_ne!(fresh["stream"], first["stream"]);
        assert_eq!(fresh["logs"], "restarted");
    }
}
