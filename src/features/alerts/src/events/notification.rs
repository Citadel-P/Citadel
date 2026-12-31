use super::AlertEvent;
use crate::AlertType;

impl AlertEvent {
    /// Keep a subject to one line, independent of free-form message text and URLs.
    pub fn notification_title(&self) -> String {
        let condition = match self.alert_type.parse::<AlertType>() {
            Ok(kind) => condition(kind),
            Err(_) if self.alert_type == "Verification" => "Channel verification",
            Err(_) => "Alert",
        };
        let resource = self.resource_name.replace(char::is_control, " ");
        let mut chars = resource.trim().chars();
        let mut name: String = chars.by_ref().take(96).collect();
        if chars.next().is_some() {
            name.push('…');
        }
        let name = if name.is_empty() { "Citadel" } else { &name };
        format!("[{}] {name} · {condition}", self.severity)
    }
}

fn condition(kind: AlertType) -> &'static str {
    use AlertType::*;
    match kind {
        PlatformCpuHigh => "High CPU usage",
        PlatformRamHigh => "High memory usage",
        PlatformDiskHigh => "High disk usage",
        PlatformUnreachable => "Platform unreachable",
        PlatformVersionMismatch => "Agent version mismatch",
        PlatformHostSecurityUpdatesAvailable => "Host security updates available",
        PlatformHostUpdateChecksStale => "Host update checks overdue",
        UnmanagedContainerCreated => "Unmanaged container created",
        DeploymentImageUpdateAvailable | StackImageUpdateAvailable => "Image update available",
        DeploymentAutoDeployFailed | StackAutoDeployFailed => "Automatic deployment failed",
        DeploymentAutoUpdated | StackAutoUpdated => "Automatic update succeeded",
        SwarmServiceOperationFailed => "Swarm service operation failed",
        StackServiceAutoDeployFailed => "Service deployment failed",
        StackServiceAutoUpdated => "Service updated automatically",
        StackDriftDetected => "Stack drift detected",
        StackDriftAutoReconciled => "Stack drift reconciled",
        StackGitUpdateAvailable => "Git update available",
        StackGitAutoUpdated => "Git update applied",
        StackGitAutoDeployFailed => "Automatic Git deployment failed",
        StackConfigurationResolutionFailed | DeploymentConfigurationResolutionFailed => {
            "Configuration resolution failed"
        }
        WebhookAuthenticationFailed => "Webhook authentication failed",
        WebhookDispatchFailed => "Webhook dispatch failed",
        WebhookGitRepoSyncFailed => "Webhook repository sync failed",
        WebhookStackGitDeployFailed => "Webhook Stack deployment failed",
        ScriptRunFailed => "Script failed",
        BuildRunFailed => "Build failed",
        WorkflowSucceeded => "Workflow succeeded",
        WorkflowFailed => "Workflow failed",
        WorkflowCancelled => "Workflow cancelled",
        WorkflowUnconfirmed => "Workflow outcome unconfirmed",
        BackupRunFailed => "Backup failed",
        BuildAgentPoolUnavailable => "Build agent pool unavailable",
        LicenseEnteredGracePeriod => "License entered grace period",
        LicenseExpired => "License expired",
        CoreUpdateAvailable => "Core update available",
        AgentUpdatesAvailable => "Agent updates available",
    }
}
