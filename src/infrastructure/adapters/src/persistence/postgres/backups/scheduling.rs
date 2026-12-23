use citadel_identity::EntitlementService;
use std::sync::Arc;

/// User schedules are available in every edition. Only Service Accounts need
/// Custom access control. A failed license lookup must not stop User backups.
#[derive(Clone, Default)]
pub struct BackupScheduleAccess(Option<Arc<dyn EntitlementService>>);

impl BackupScheduleAccess {
    pub fn new(entitlements: Arc<dyn EntitlementService>) -> Self {
        Self(Some(entitlements))
    }

    pub(crate) async fn service_accounts_enabled(&self) -> bool {
        match &self.0 {
            Some(service) => service
                .custom_access_control_enabled()
                .await
                .unwrap_or(false),
            None => false,
        }
    }
}
