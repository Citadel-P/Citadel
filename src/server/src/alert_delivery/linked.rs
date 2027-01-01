use crate::api::resources::alerts::views::notification_path;
use citadel_alerts::{AlertDelivery, AlertError, AlertEvent};
use futures_util::future::BoxFuture;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub struct LinkedAlertDelivery {
    inner: Arc<dyn AlertDelivery>,
    public_url: String,
}

impl LinkedAlertDelivery {
    pub fn new(inner: Arc<dyn AlertDelivery>, public_url: String) -> Self {
        Self { inner, public_url }
    }
}

fn duration(ms: u64) -> String {
    let seconds = ms / 1_000;
    match seconds {
        0 => format!("{ms}ms"),
        1..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, seconds / 60 % 60),
    }
}

impl AlertDelivery for LinkedAlertDelivery {
    fn send<'a>(
        &'a self,
        url: &'a str,
        event: &'a AlertEvent,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), AlertError>> {
        Box::pin(async move {
            let mut notification = event.clone();
            let workflow = event.alert_type.starts_with("Workflow");
            let scheme = url.split_once("://").map_or("", |(scheme, _)| scheme);
            let discord = scheme.eq_ignore_ascii_case("discord");
            // New outcomes carry display data captured at completion. Pending
            // deliveries from before the change still have their full message.
            if workflow
                && let (Some(name), Some(ms), Some(summary)) = (
                    event.info["WorkflowName"].as_str(),
                    event.info["DurationMs"].as_u64(),
                    event.info["Summary"].as_str(),
                )
            {
                let elapsed = duration(ms);
                if discord || scheme.eq_ignore_ascii_case("smtp") {
                    notification.message = format!("{name} · {elapsed}\n{summary}");
                } else {
                    // Some transports ignore the title. Keep the Stack and
                    // outcome in the body for those destinations.
                    notification
                        .message
                        .push_str(&format!("\nDuration {elapsed}"));
                }
            }
            if let Some(path) = notification_path(event) {
                let link = format!("{}{path}", self.public_url.trim_end_matches('/'));
                if workflow && discord {
                    notification
                        .message
                        .push_str(&format!("\n[View alert]({link})"));
                } else {
                    notification.message.push('\n');
                    notification.message.push_str(&link);
                }
            }
            self.inner.send(url, &notification, cancellation).await
        })
    }
}
