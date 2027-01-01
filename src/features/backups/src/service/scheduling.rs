use super::*;

impl BackupService {
    pub async fn queue_workflow_backup(
        &self,
        actor: ActorId,
        policy: Uuid,
        version: i64,
        workflow: Uuid,
    ) -> Result<(), BackupError> {
        if !self.scheduling_available() {
            return Err(BackupError::Conflict("Backup workers are disabled.".into()));
        }
        let run = self
            .store
            .enqueue_workflow_backup(actor, policy, version, workflow)
            .await?;
        self.changed(BackupChange::Run {
            policy,
            run: run.id,
            retention: false,
        });
        Ok(())
    }

    pub async fn queue_webhook(
        &self,
        id: Uuid,
        expected_webhook: &citadel_primitives::WebhookConfig,
    ) -> Result<(), BackupError> {
        self.ensure_automated_operations().await?;
        self.store.enqueue_webhook(id, expected_webhook).await?;
        self.changed(BackupChange::Policy(id));
        Ok(())
    }

    pub async fn accept_occurrence(
        &self,
        id: Uuid,
        minute: DateTime<Utc>,
    ) -> Result<bool, BackupError> {
        if !self.scheduling_available() {
            return Ok(false);
        }
        let accepted = self.store.enqueue_scheduled_backup(id, minute).await?;
        if accepted {
            self.changed(BackupChange::Policy(id));
        }
        Ok(accepted)
    }
}
