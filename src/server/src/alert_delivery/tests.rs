use super::LinkedAlertDelivery;
use crate::api::resources::alerts::views::AlertEventView;
use chrono::Utc;
use citadel_alerts::{AlertDelivery, AlertError, AlertEvent};
use futures_util::future::BoxFuture;
use serde_json::json;
use std::sync::Arc;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Default)]
struct Capture(Mutex<Vec<AlertEvent>>);
impl AlertDelivery for Capture {
    fn send<'a>(
        &'a self,
        _: &'a str,
        event: &'a AlertEvent,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), AlertError>> {
        Box::pin(async move {
            self.0.lock().unwrap().push(event.clone());
            Ok(())
        })
    }
}

fn example_event(
    kind: &str,
    alert_type: &str,
    info: serde_json::Value,
    resource: Uuid,
) -> AlertEvent {
    AlertEvent {
        id: Uuid::now_v7(),
        alert_rule_id: Uuid::now_v7(),
        alert_type: alert_type.into(),
        severity: citadel_alerts::AlertSeverity::Critical,
        status: citadel_alerts::AlertEventStatus::Active,
        message: "Failure details".into(),
        info,
        resource_id: Some(resource),
        resource_name: "Resource".into(),
        resource_type: kind.into(),
        acknowledged_by_actor_id: None,
        acknowledged_at: None,
        resolved_by_actor_id: None,
        resolved_at: None,
        actor_id: None,
        actor_name: None,
        actor_type: None,
        resolution_note: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    }
}

#[tokio::test]
async fn notifications_link_to_shared_alerts_or_resources_without_modifying_stored_messages() {
    let capture = Arc::new(Capture::default());
    let delivery = LinkedAlertDelivery::new(capture.clone(), "https://citadel.example/".into());
    let resource = Uuid::now_v7();
    let run = Uuid::now_v7();
    for (kind, alert_type, info, path) in [
        (
            "Stack",
            "WorkflowFailed",
            json!({"WorkflowRunId":run}),
            Some(format!("/stacks/edit/{resource}")),
        ),
        (
            "BackupPolicy",
            "BackupRunFailed",
            json!({"RunId":run}),
            Some(format!("/backup-policies/edit/{resource}?runId={run}#runs")),
        ),
        (
            "Deployment",
            "DeploymentAutoDeployFailed",
            json!({}),
            Some(format!("/deployments/edit/{resource}")),
        ),
        (
            "Platform",
            "PlatformUnreachable",
            json!({"ResourcePath":"https://untrusted.example/"}),
            Some(format!("/platforms/edit/{resource}")),
        ),
        (
            "BackupPolicy",
            "BackupRunFailed",
            json!({"RunId":"not-a-uuid"}),
            Some(format!("/backup-policies/edit/{resource}")),
        ),
        ("Webhook", "WebhookDispatchFailed", json!({}), None),
    ] {
        let event = example_event(kind, alert_type, info, resource);
        assert_eq!(
            AlertEventView::try_from(event.clone())
                .unwrap()
                .resource_path,
            path
        );
        delivery
            .send("unused", &event, &CancellationToken::new())
            .await
            .unwrap();
        let events = capture.0.lock().unwrap();
        let sent = events.last().unwrap();
        assert_eq!(
            sent.message,
            match path {
                _ if alert_type == "WorkflowFailed" => format!(
                    "Failure details\nhttps://citadel.example/alerts/{}",
                    event.id
                ),
                Some(path) => format!("Failure details\nhttps://citadel.example{path}"),
                None => "Failure details".into(),
            }
        );
        assert_eq!(sent.info, event.info);
        assert_eq!(event.message, "Failure details");
    }
}

#[tokio::test]
async fn workflow_delivery_sends_one_summary_with_the_shared_alert_link() {
    let capture = Arc::new(Capture::default());
    let delivery = LinkedAlertDelivery::new(capture.clone(), "https://citadel.example/".into());
    let mut event = example_event(
        "Stack",
        "WorkflowCancelled",
        json!({
            "WorkflowName": "Back up and deploy",
            "WorkflowRunId": Uuid::now_v7(),
            "DurationMs": 67100,
            "Summary": "Backup cancelled. Deployment skipped."
        }),
        Uuid::now_v7(),
    );
    event.severity = citadel_alerts::AlertSeverity::Info;
    event.resource_name = "workflow-test".into();
    event.message =
        "Back up and deploy · workflow-test · Cancelled\nBackup cancelled. Deployment skipped."
            .into();
    let link = format!("https://citadel.example/alerts/{}", event.id);
    for url in [
        "discord://demo@123",
        "smtp://user@host",
        "generic://example.org",
    ] {
        delivery
            .send(url, &event, &CancellationToken::new())
            .await
            .unwrap();
    }
    let sent = capture.0.lock().unwrap();
    assert_eq!(sent.len(), 3);
    let summary = "Back up and deploy · 1m 7s\nBackup cancelled. Deployment skipped.";
    assert_eq!(
        sent[0].notification_title(),
        "[Info] workflow-test · Workflow cancelled"
    );
    assert_eq!(sent[0].message, format!("{summary}\n[View alert]({link})"));
    assert_eq!(sent[1].message, format!("{summary}\n{link}"));
    assert_eq!(
        sent[2].message,
        format!("{}\nDuration 1m 7s\n{link}", event.message)
    );
    assert!(!event.message.contains(&link));
}

#[test]
fn subjects_use_the_condition_and_a_bounded_single_line_resource_name() {
    let mut event = example_event("Stack", "WorkflowFailed", json!({}), Uuid::now_v7());
    for (kind, condition) in [
        ("WorkflowFailed", "Workflow failed"),
        ("WorkflowUnconfirmed", "Workflow outcome unconfirmed"),
        ("WorkflowSucceeded", "Workflow succeeded"),
        ("BackupRunFailed", "Backup failed"),
        ("DeploymentImageUpdateAvailable", "Image update available"),
        ("BuildRunFailed", "Build failed"),
        ("PlatformUnreachable", "Platform unreachable"),
        ("Verification", "Channel verification"),
        ("UnknownInternalKind", "Alert"),
    ] {
        event.alert_type = kind.into();
        assert_eq!(
            event.notification_title(),
            format!("[Critical] Resource · {condition}")
        );
    }
    event.alert_type = "WorkflowFailed".into();
    event.resource_name = format!(" api\r\n{}", "🦀".repeat(300));
    let title = event.notification_title();
    assert!(!title.contains(char::is_control));
    assert!(title.encode_utf16().count() <= 256);
    assert!(title.ends_with("… · Workflow failed"));
    event.resource_name.clear();
    assert_eq!(
        event.notification_title(),
        "[Critical] Citadel · Workflow failed"
    );
}
