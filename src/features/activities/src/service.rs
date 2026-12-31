use crate::ActivityAccess;
use crate::ActivityError;
use crate::read_models::*;
use crate::repository::*;
use std::sync::Arc;
use uuid::Uuid;
fn valid_receipt(id: &str) -> bool {
    !id.is_empty() && id.len() <= 96 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub struct ActivityService {
    store: Arc<dyn ActivityQueryStore>,
}

impl ActivityService {
    #[must_use]
    pub fn new(store: Arc<dyn ActivityQueryStore>) -> Self {
        Self { store }
    }

    pub async fn operations(
        &self,
        principal: &ActivityAccess,
        filter: OperationFilter,
    ) -> Result<OperationPage, ActivityError> {
        if filter.page < 1
            || !(1..=200).contains(&filter.page_size)
            || filter
                .since
                .zip(filter.until)
                .is_some_and(|(start, end)| start >= end)
            || filter.id.as_deref().is_some_and(|id| !valid_receipt(id))
            || filter.resource_type.as_deref().is_some_and(|kind| {
                !matches!(
                    kind,
                    "Platform"
                        | "Stack"
                        | "Deployment"
                        | "Script"
                        | "BackupPolicy"
                        | "Build"
                        | "SwarmService"
                )
            })
            || filter.kind.as_deref().is_some_and(|kind| {
                !matches!(
                    kind,
                    "Stack"
                        | "Rollback"
                        | "Deployment"
                        | "Pull"
                        | "Backup"
                        | "Restore"
                        | "Script"
                        | "Build"
                        | "Copy"
                        | "SwarmService"
                )
            })
            || filter.status.as_deref().is_some_and(|status| {
                !matches!(
                    status,
                    "Running"
                        | "Queued"
                        | "Succeeded"
                        | "Failed"
                        | "Warning"
                        | "Unconfirmed"
                        | "Cancelled"
                )
            })
        {
            return Err(ActivityError::Validation(
                "Invalid operation history filters.".into(),
            ));
        }
        self.store.operations(principal, filter).await
    }

    pub async fn operation_logs(
        &self,
        principal: &ActivityAccess,
        id: &str,
        before: Option<i32>,
        all: bool,
    ) -> Result<crate::operation_logs::Page, ActivityError> {
        if (all && before.is_some()) || before.is_some_and(|cursor| cursor <= 0) {
            return Err(ActivityError::Validation("Invalid log cursor.".into()));
        }
        if !valid_receipt(id) {
            return Err(ActivityError::NotFound);
        }
        self.store
            .operation_logs(principal, id, before, all)
            .await?
            .ok_or(ActivityError::NotFound)
    }

    pub async fn operation(
        &self,
        principal: &ActivityAccess,
        id: &str,
    ) -> Result<OperationReceipt, ActivityError> {
        if !valid_receipt(id) {
            return Err(ActivityError::NotFound);
        }
        self.store
            .operation(principal, id)
            .await?
            .ok_or(ActivityError::NotFound)
    }

    pub async fn get(
        &self,
        principal: &ActivityAccess,
        id: Uuid,
    ) -> Result<ActivityRecord, ActivityError> {
        self.store
            .get_authorized(principal, id)
            .await?
            .ok_or(ActivityError::NotFound)
    }

    pub async fn recent(
        &self,
        principal: &ActivityAccess,
        event_type: Option<crate::ActivityEventType>,
        limit: i32,
        tags: &[String],
    ) -> Result<Vec<RecentActivity>, ActivityError> {
        if !(1..=10).contains(&limit) {
            return Err(ActivityError::Validation(
                "Limit must be between 1 and 10.".into(),
            ));
        }
        self.store
            .recent_authorized(principal, event_type, limit, tags)
            .await
    }

    pub async fn list(
        &self,
        principal: &ActivityAccess,
        filter: ActivityFilter,
    ) -> Result<PagedActivityRecords, ActivityError> {
        self.store
            .list_authorized(principal, filter.validated()?)
            .await
    }
}
