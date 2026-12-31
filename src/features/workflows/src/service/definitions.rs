use super::execution::{WorkflowService, access};
use crate::{Definition, Node, Plan, WorkflowError as Error};
use citadel_identity::ActorPrincipal;
use citadel_primitives::ActorId;
use uuid::Uuid;

impl WorkflowService {
    pub async fn definitions(&self, actor: ActorId) -> Result<Vec<Definition>, Error> {
        let p = self
            .identity
            .execution_principal(actor)
            .await
            .map_err(access)?;
        self.store
            .definitions(actor, p.is_administrator(), None)
            .await
    }

    pub async fn save_definition(
        &self,
        actor: ActorId,
        mut d: Definition,
    ) -> Result<Definition, Error> {
        d.name = d.name.trim().to_owned();
        d.validate()?;
        let t = d.targets;
        let p = self.authorize(actor, t).await?;
        self.validate_rules(&p, t).await?;
        if let Some((stack_id, policy_id)) = t.stack_pair()? {
            let policy = self
                .backups
                .store()
                .get_policy(policy_id)
                .await
                .map_err(|_| Error::NotFound)?;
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
                .map_err(|_| Error::NotFound)?;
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
        (self.definitions_changed)(actor);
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
        (self.definitions_changed)(actor);
        Ok(())
    }

    pub(super) async fn authorize_node(&self, p: &ActorPrincipal, node: Node) -> Result<(), Error> {
        match node {
            Node::Script { script_id } => self
                .identity
                .require_resource::<citadel_scripts::permissions::ExecuteScript>(p, script_id)
                .await
                .map_err(access)?,
            Node::Deployment { deployment_id } => self
                .identity
                .require_resource::<citadel_deployments::permissions::ApplyDeployment>(
                    p,
                    deployment_id,
                )
                .await
                .map_err(access)?,
            _ => return Ok(()),
        };
        Ok(())
    }

    pub(super) async fn prepare_plan(
        &self,
        p: &ActorPrincipal,
        definition: Definition,
    ) -> Result<Plan, Error> {
        definition.validate()?;
        let mut revisions = std::collections::BTreeMap::new();
        for (index, node) in definition.nodes.iter().copied().enumerate() {
            self.authorize_node(p, node).await?;
            let version = match node {
                Node::Script { script_id } => {
                    // Pin the same original revision for every occurrence, even
                    // if the Script changes while the plan is being prepared.
                    if let Some(first) = definition.nodes[..index].iter().position(|n| *n == node) {
                        revisions.insert(index as i32, revisions[&(first as i32)]);
                        continue;
                    }
                    let s = self
                        .scripts
                        .store()
                        .get(script_id)
                        .await
                        .map_err(|_| Error::NotFound)?;
                    if !s.enabled {
                        return Err(Error::Invalid("Choose an enabled Script."));
                    }
                    s.row_version
                }
                Node::Deployment { deployment_id } => {
                    let deployment = self
                        .deployments
                        .get(p.actor_id, p.is_administrator(), deployment_id)
                        .await
                        .map_err(|_| Error::NotFound)?
                        .resource;
                    if deployment.adopted_container_id.is_some() {
                        return Err(Error::Invalid(
                            "Apply the adopted Deployment manually before using it in a workflow.",
                        ));
                    }
                    deployment.row_version
                }
                _ => continue,
            };
            revisions.insert(index as i32, version);
        }
        Ok(Plan {
            definition,
            revisions,
        })
    }
}
