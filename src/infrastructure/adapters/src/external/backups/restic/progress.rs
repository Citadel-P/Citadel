//! Compact only Restic's progress telemetry, before charging the live and saved log budgets.
use serde::Deserialize;

#[derive(Default)]
pub(super) struct ProgressFilter {
    last: Option<(u8, bool)>,
}

#[derive(Deserialize)]
struct Status<'a> {
    message_type: &'a str,
    percent_done: f64,
    files_done: Option<u64>,
    total_files: Option<u64>,
}

impl ProgressFilter {
    pub(super) fn keep(&mut self, stream: &str, message: &str) -> bool {
        if stream != "stdout" || !message.starts_with('{') || !message.contains("\"percent_done\"")
        {
            return true;
        }
        let Ok(status) = serde_json::from_str::<Status>(message) else {
            return true;
        };
        if status.message_type != "status" || !(0.0..=1.0).contains(&status.percent_done) {
            return true;
        }
        // Restic can report 100% of bytes while still finishing the last files.
        // Each subprocess gets its own filter, including each volume in a policy.
        let files_done = status.files_done.is_some() && status.files_done == status.total_files;
        let milestone = ((status.percent_done * 100.0).floor() as u8, files_done);
        self.last.replace(milestone) != Some(milestone)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{agent_output_logs, observe_output};
    use citadel_backups::BackupLog;
    use citadel_execution::ProcessChunk;
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn repeated_progress_is_compacted_before_both_log_budgets() {
        let mut lines = vec![
            r#"{"message_type":"status","percent_done":1,"files_done":2,"total_files":4}"#
                .to_owned(),
        ];
        for n in 0..116 {
            lines.push(format!(
                r#"{{"message_type":"status","percent_done":1,"files_done":4,"total_files":4,"seconds_elapsed":{}}}"#,
                n / 60
            ));
        }
        lines.push(r#"{"message_type":"summary","total_files_processed":4}"#.to_owned());
        lines.push(r#"[{"keep":[{}],"remove":null}]"#.to_owned());
        let stdout = lines.join("\n");
        let saved = agent_output_logs(stdout.as_bytes(), b"", 8192, 512);
        assert_eq!(
            saved.iter().map(|line| &line.message).collect::<Vec<_>>(),
            [&lines[0], &lines[1], &lines[117], &lines[118]]
        );
        let output = Arc::new(Mutex::new(Vec::new()));
        let captured = output.clone();
        let sink: Arc<dyn Fn(BackupLog) + Send + Sync> =
            Arc::new(move |log| captured.lock().unwrap().push(log.message));
        let (sender, receiver) = tokio::sync::mpsc::channel(2);
        for bytes in [&stdout.as_bytes()[..15], &stdout.as_bytes()[15..]] {
            sender
                .send(ProcessChunk {
                    stream: "stdout",
                    bytes: bytes.to_vec(),
                })
                .await
                .unwrap();
        }
        drop(sender);
        observe_output(receiver, &sink, 8192, 512).await;
        assert_eq!(
            *output.lock().unwrap(),
            saved
                .into_iter()
                .map(|line| line.message)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn only_status_updates_within_the_same_percentage_are_skipped() {
        let mut filter = super::ProgressFilter::default();
        for (percent, keep) in [
            (0.01, true),
            (0.014, false),
            (0.02, true),
            (1.0, true),
            (0.0, true),
        ] {
            let frame = format!(r#"{{"message_type":"status","percent_done":{percent}}}"#);
            assert_eq!(filter.keep("stdout", &frame), keep);
            assert!(filter.keep("stderr", &frame));
        }
        for line in [
            "warning",
            r#"{"message_type":"error","percent_done":0}"#,
            r#"{"message_type":"warning","percent_done":0}"#,
            r#"{"message_type":"status","percent_done":0"#,
            r#"{"message_type":"status","percent_done":-1}"#,
            r#"{"message_type":"summary"}"#,
        ] {
            assert!(filter.keep("stdout", line));
            assert!(filter.keep("stdout", line));
        }
    }
}
