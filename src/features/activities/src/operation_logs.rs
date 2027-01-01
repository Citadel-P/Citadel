//! Per-attempt diagnostic output. Only the owner of the claimed job records
//! events. Dropping an HTTP reader cannot stop or resubmit that job.
use crate::ActivityError;
use chrono::{DateTime, Utc};
use futures_util::future::BoxFuture;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;

const LIMIT: usize = 5 * 1024 * 1024;
const LINE: usize = 4096;
const OVERHEAD: usize = 64;

#[derive(Clone, Debug)]
pub struct Entry {
    pub sequence: i32,
    pub created_at: DateTime<Utc>,
    pub stage: Option<String>,
    pub severity: String,
    pub message: String,
    pub kind: String,
    pub truncated: bool,
}

pub struct Page {
    pub entries: Vec<Entry>,
    pub has_more: bool,
    pub expired: bool,
}

// The entry budget includes at least OVERHEAD bytes for every line.
pub const MAX_ENTRIES: i64 = (LIMIT / OVERHEAD) as i64;

pub trait OperationLogStore: Send + Sync {
    fn append<'a>(
        &'a self,
        id: &'a str,
        rows: &'a [Entry],
    ) -> BoxFuture<'a, Result<(), ActivityError>>;
}

#[derive(Clone)]
pub struct OperationLogs {
    store: Arc<dyn OperationLogStore>,
    changed: Arc<dyn Fn(&str) + Send + Sync>,
}

impl OperationLogs {
    pub fn new(
        store: Arc<dyn OperationLogStore>,
        changed: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            store,
            changed: Arc::new(changed),
        }
    }

    // The owner joins the drain alongside execution. Database latency never
    // blocks progress delivery and the queue cannot outlive the job.
    pub fn writer(&self, id: String) -> (Writer, impl Future<Output = ()> + use<>) {
        let (tx, mut rx) = mpsc::channel(1024);
        let logs = self.clone();
        let drain = async move {
            let mut rows = Vec::with_capacity(32);
            while let Some(first) = rx.recv().await {
                rows.push(first);
                let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
                while rows.len() < 32 {
                    match tokio::time::timeout_at(deadline, rx.recv()).await {
                        Ok(Some(row)) => rows.push(row),
                        _ => break,
                    }
                }
                let result =
                    tokio::time::timeout(Duration::from_secs(2), logs.store.append(&id, &rows))
                        .await;
                if !matches!(result, Ok(Ok(()))) {
                    // Never replay an ambiguous commit or change the job outcome.
                    tracing::warn!(operation=%id, "Could not persist operation logs");
                    break;
                }
                (logs.changed)(&id);
                rows.clear();
            }
        };
        (
            Writer {
                tx,
                remaining: LIMIT,
                sequence: 0,
                stage: None,
                in_private_key: false,
                terminal: false,
                truncated: false,
            },
            drain,
        )
    }
}

pub struct Writer {
    tx: mpsc::Sender<Entry>,
    remaining: usize,
    sequence: i32,
    stage: Option<String>,
    in_private_key: bool,
    terminal: bool,
    truncated: bool,
}

impl Writer {
    pub fn push(&mut self, stage: Option<&str>, severity: &str, message: &str) {
        self.record(stage, severity, message, "output");
    }

    pub fn finding(&mut self, message: &str) {
        self.record(None, "warning", message, "policy");
    }

    pub fn finish(&mut self, stage: Option<&str>, severity: &str, message: &str) {
        self.record(stage, severity, message, "terminal");
    }

    fn record(&mut self, stage: Option<&str>, severity: &str, message: &str, kind: &str) {
        if self.terminal {
            return;
        }
        self.terminal = kind == "terminal";
        if let Some(stage) = stage {
            self.stage = Some(stage.to_owned());
        }
        let private = self.in_private_key
            || (message.contains("-----BEGIN ") && message.contains("PRIVATE KEY-----"));
        if private {
            self.in_private_key =
                !(message.contains("-----END ") && message.contains("PRIVATE KEY-----"));
        }
        if self.tx.is_closed()
            || (!self.terminal && (self.remaining == 0 || message.trim().is_empty()))
        {
            return;
        }
        let mut text = if private {
            "Sensitive output hidden.".to_owned()
        } else {
            safe_message(message, &mut self.truncated)
        };
        let mut level = match severity {
            "error" | "warning" | "success" => severity,
            _ => "info",
        };
        let metadata = OVERHEAD + self.stage.as_ref().map_or(0, String::len);
        let cost = text.len() + metadata;
        // Reserve both bytes and queue slots for an omission notice and
        // the final diagnostic. Continue tracking stage and redaction state.
        if !self.terminal {
            let full = self.tx.capacity() <= 2;
            if full || cost + LINE + 2 * metadata + 128 > self.remaining {
                text = if full {
                    "Log buffer filled. Intermediate output was omitted."
                } else {
                    "Log limit reached (5 MiB). Intermediate output was omitted."
                }
                .into();
                level = "warning";
                self.truncated = true;
                self.remaining = 0;
            } else {
                self.remaining -= cost;
            }
        }
        self.sequence += 1;
        let _ = self.tx.try_send(Entry {
            sequence: self.sequence,
            created_at: Utc::now(),
            stage: self.stage.clone(),
            severity: level.into(),
            message: text,
            kind: if self.remaining == 0 && !self.terminal {
                "output"
            } else {
                kind
            }
            .into(),
            truncated: self.truncated,
        });
    }

    pub async fn forward<T>(
        mut self,
        mut input: mpsc::Receiver<T>,
        output: mpsc::Sender<T>,
        record: impl Fn(&mut Self, &T),
    ) {
        // This is the only sender. Leave the final slot for completion even
        // if the HTTP body or an automatic update reader stops draining.
        while let Some(item) = input.recv().await {
            record(&mut self, &item);
            if self.terminal || output.capacity() > 1 {
                let _ = output.try_send(item);
            }
        }
    }
}

/// Apply the same redaction to bounded activity fields and log messages.
/// Preserve whitespace in configuration snapshots for accurate comparisons.
pub fn redact_sensitive_text(input: &str) -> &str {
    let lower = input.to_ascii_lowercase();
    if lower.contains("authorization:")
        || lower.contains("bearer ")
        || lower.contains("private key")
        || lower.contains("--password ")
        || lower.contains("--token ")
        || (lower.contains("://") && lower.contains('@'))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-'))
            .any(|token| {
                !token.is_empty() && citadel_primitives::is_sensitive_environment_name(token)
            })
            && (lower.contains('=') || lower.contains(':'))
    {
        return "Sensitive output hidden.";
    }
    input
}

fn safe_message(input: &str, truncated: &mut bool) -> String {
    if input.len() > 65536 {
        *truncated = true;
        return "Oversized diagnostic omitted.".into();
    }
    let mut text = redact_sensitive_text(input).trim_end().replace('\0', "�");
    if text.len() > LINE {
        *truncated = true;
        text.truncate(text.floor_char_boundary(LINE - 3));
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture(Mutex<Vec<Entry>>);
    impl OperationLogStore for Capture {
        fn append<'a>(
            &'a self,
            _: &'a str,
            rows: &'a [Entry],
        ) -> BoxFuture<'a, Result<(), ActivityError>> {
            Box::pin(async move {
                assert!(rows.len() <= 32);
                self.0.lock().unwrap().extend_from_slice(rows);
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn logs_survive_disconnect_and_notify_only_after_the_batch_commits() {
        let saved = Arc::new(Capture::default());
        let observer = saved.clone();
        let (writer, drain) = OperationLogs::new(saved.clone(), move |id| {
            assert_eq!(id, "attempt");
            assert!(!observer.0.lock().unwrap().is_empty());
        })
        .writer("attempt".into());
        let (tx, rx) = mpsc::channel(4);
        let (out, reader) = mpsc::channel(1);
        drop(reader);
        let job = async move {
            for i in 1..=90 {
                tx.send(format!("row {i}")).await.unwrap();
            }
        };
        tokio::join!(
            job,
            drain,
            writer.forward(rx, out, |log, text| log.push(None, "info", text))
        );
        let entries = saved.0.lock().unwrap();
        assert_eq!(entries.len(), 90);
        for (index, entry) in entries.iter().enumerate() {
            assert_eq!(entry.sequence as usize, index + 1);
            assert_eq!(entry.message, format!("row {}", index + 1));
        }
    }

    #[tokio::test]
    async fn bounds_and_masks_output_before_storage() {
        let saved = Arc::new(Capture::default());
        let (mut writer, drain) =
            OperationLogs::new(saved.clone(), |_| {}).writer("attempt".into());
        for line in [
            "API_KEY=value",
            "Authorization: Bearer abc",
            "https://user:secret@example.com",
            "-----BEGIN PRIVATE KEY-----",
            "sensitive",
            "-----END PRIVATE KEY-----",
        ] {
            writer.push(None, "info", line);
        }
        writer.push(Some("apply"), "info", &"界".repeat(3000));
        writer.remaining = 150;
        writer.push(None, "info", "next line");
        writer.push(Some("save"), "info", "after cutoff");
        writer.finish(None, "error", "final error");
        drop(writer);
        drain.await;
        let entries = saved.0.lock().unwrap();
        assert!(
            entries[..6]
                .iter()
                .all(|e| e.message == "Sensitive output hidden.")
        );
        assert!(entries[6].message.len() <= LINE && entries[6].truncated);
        assert_eq!(entries.len(), 9);
        assert!(entries[7].message.contains("Log limit"));
        assert_eq!(entries[8].stage.as_deref(), Some("save"));
        assert_eq!(entries[8].message, "final error");
        assert_eq!(entries[8].kind, "terminal");
        assert!(entries[8].truncated);
    }

    #[tokio::test]
    async fn stalled_storage_and_reader_cannot_hold_execution_or_drop_completion() {
        let saved = Arc::new(Capture::default());
        let (writer, drain) = OperationLogs::new(saved.clone(), |_| {}).writer("attempt".into());
        let (tx, rx) = mpsc::channel(32);
        let (out, mut reader) = mpsc::channel(32);
        let job = async move {
            for i in 1..=2000 {
                tx.send(i).await.unwrap();
            }
        };
        // Neither the database nor the reader advances until the job finishes.
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                job,
                writer.forward(rx, out, |log, n| {
                    if *n == 2000 {
                        log.finish(None, "success", "done");
                    } else {
                        log.push(None, "info", "progress");
                    }
                })
            );
        })
        .await
        .unwrap();
        let mut last = None;
        while let Some(n) = reader.recv().await {
            last = Some(n);
        }
        assert_eq!(last, Some(2000));
        drain.await;
        let entries = saved.0.lock().unwrap();
        assert!(entries.last().unwrap().truncated);
        assert_eq!(entries.last().unwrap().message, "done");
    }
}
