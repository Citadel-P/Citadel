use super::execution::{WorkflowService, access};
use crate::{Definition, UpdateWorkflowMetadata, WorkflowError as Error};
use citadel_primitives::ActorId;
use uuid::Uuid;

impl WorkflowService {
    pub async fn definitions(
        &self,
        actor: ActorId,
        tags: &[String],
        stack: Option<Uuid>,
        deployment: Option<Uuid>,
        script: Option<Uuid>,
        backup_policy: Option<Uuid>,
    ) -> Result<Vec<crate::WorkflowSummary>, Error> {
        use crate::WorkflowTarget;
        let target = match (stack, deployment, script, backup_policy) {
            (Some(id), None, None, None) => Some(WorkflowTarget::Stack(id)),
            (None, Some(id), None, None) => Some(WorkflowTarget::Deployment(id)),
            (None, None, Some(id), None) => Some(WorkflowTarget::Script(id)),
            (None, None, None, Some(id)) => Some(WorkflowTarget::BackupPolicy(id)),
            (None, None, None, None) => None,
            _ => return Err(Error::Invalid("Filter by one workflow resource at a time.")),
        };
        let p = self
            .identity
            .execution_principal(actor)
            .await
            .map_err(access)?;
        self.store
            .catalog(actor, p.is_administrator(), target, tags)
            .await
    }

    pub async fn save_definition(
        &self,
        actor: ActorId,
        mut d: Definition,
    ) -> Result<Definition, Error> {
        d.name = d.name.trim().to_owned();
        d.validate()?;
        if let Err(error) = d.validate_name()
            && (d.version == 0 || self.definition(actor, d.id).await?.name != d.name)
        {
            return Err(error);
        }
        let t = d.targets;
        let p = self.authorize(actor, t).await?;
        self.validate_rules(&p, t).await?;
        self.authorize_trigger(&p, &d).await?;
        if let Some((stack_id, policy_id)) = t.stack_pair()? {
            let policy = self
                .backups
                .store()
                .get_policy(policy_id)
                .await
                .map_err(|e| match e {
                    citadel_backups::BackupError::Storage(detail) => Error::Storage(detail),
                    _ => Error::NotFound,
                })?;
            if !policy.enabled
                || policy.archived_at.is_some()
                || !matches!(policy.source,citadel_backups::spec::BackupSourceSpec::Stack{stack_id:id} if id==stack_id)
            {
                return Err(Error::Invalid(
                    "Choose an enabled backup policy for this Stack.",
                ));
            }
            let stack = self
                .stacks
                .get(actor, p.is_administrator(), stack_id)
                .await
                .map_err(|e| match e {
                    citadel_stacks::StackError::Storage(detail) => Error::Storage(detail),
                    _ => Error::NotFound,
                })?;
            if stack.stack_source != citadel_stacks::StackSource::WebEditor
                || stack.platform_type != citadel_platforms::PlatformKind::Docker
                || stack.import_reference.is_some()
                || !stack.has_applied
                || stack.spec.as_ref().is_none_or(|s| s.has_host_commands())
            {
                return Err(Error::Invalid(
                    "Choose a deployed Standalone Web Editor Stack without host commands.",
                ));
            }
        }
        let plan = self.prepare_plan(&p, d).await?;
        let saved = self.store.put(actor, plan.definition).await?;
        self.notifier.definition_changed(actor, saved.id);
        Ok(saved)
    }

    pub async fn delete_definition(
        &self,
        actor: ActorId,
        id: Uuid,
        version: i64,
    ) -> Result<(), Error> {
        self.identity
            .execution_principal(actor)
            .await
            .map_err(access)?;
        self.store.remove(actor, id, version).await?;
        self.notifier.definition_changed(actor, id);
        Ok(())
    }

    pub async fn definition(&self, actor: ActorId, id: Uuid) -> Result<Definition, Error> {
        let p = self
            .identity
            .execution_principal(actor)
            .await
            .map_err(access)?;
        self.store
            .definition(actor, p.is_administrator(), id)
            .await?
            .ok_or(Error::NotFound)
    }

    pub async fn update_metadata(
        &self,
        actor: ActorId,
        id: Uuid,
        patch: UpdateWorkflowMetadata,
    ) -> Result<Definition, Error> {
        let current = self.definition(actor, id).await?;
        let Some(next) = patch.apply_to(&current)? else {
            return Ok(current);
        };
        let saved = self.store.put(actor, next).await?;
        self.notifier.definition_changed(actor, id);
        Ok(saved)
    }
}
