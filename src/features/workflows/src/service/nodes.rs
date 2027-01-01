use super::execution::{Transition, WorkflowService, access};
use crate::{Definition, Node, NodeTarget, Outcome, Plan, Run, WorkflowError as Error};
use chrono::{Duration, Utc};
use citadel_identity::ActorPrincipal;

impl WorkflowService {
    pub(super) async fn execute_node(
        &self,
        run: &mut Run,
        admin: bool,
    ) -> Result<Transition, Error> {
        let node = run.current_node().ok_or(Error::NotFound)?;
        if let Node::Delay { seconds } = node {
            let now = Utc::now();
            let at = run
                .resume_at
                .get_or_insert(now + Duration::seconds(i64::from(seconds)));
            if now >= *at {
                run.outcome = Outcome::Succeeded;
            }
            return Ok(Transition::Local);
        }
        if run.awaiting_child() {
            self.observe_node(run).await?;
            return Ok(Transition::Local);
        }
        let version = *run
            .plan
            .as_ref()
            .and_then(|p| p.revisions.get(&run.cursor))
            .ok_or(Error::NotFound)?;
        let key = (run.id, run.cursor);
        match node.target() {
            Some(NodeTarget::Script(script_id)) => {
                if self
                    .scripts
                    .queue_workflow(run.actor, script_id, version, key)
                    .await
                    .is_ok()
                {
                    return Ok(Transition::Committed);
                }
                run.block("Script could not start. Check its version, availability and executor.");
            }
            Some(NodeTarget::Deployment(deployment_id)) => {
                match self
                    .deployments
                    .apply_workflow(run.actor, admin, deployment_id, version, key)
                    .await
                {
                    Ok(()) => return Ok(Transition::Committed),
                    Err(citadel_deployments::DeploymentError::Forbidden) => {
                        return Ok(Transition::Revoked);
                    }
                    Err(_) => {}
                }
                run.block("Deployment Apply was not admitted. Check its settings and permissions.");
            }
            None => {
                return Err(Error::Invalid(
                    "Workflow step does not match the saved plan.",
                ));
            }
        }
        Ok(Transition::Local)
    }

    pub(super) async fn observe_node(&self, run: &mut Run) -> Result<(), Error> {
        let child = run.children.get(&run.cursor).ok_or(Error::NotFound)?;
        let result = match run.current_node().and_then(Node::target) {
            Some(NodeTarget::Deployment(deployment_id)) => {
                self.store
                    .deployment_status(run.actor, deployment_id, child)
                    .await?
            }
            Some(NodeTarget::Script(script_id)) => {
                let id = child.parse().map_err(|_| Error::NotFound)?;
                self.store.script_status(run.actor, script_id, id).await?
            }
            None => return Err(Error::NotFound),
        };
        match result {
            None => {}
            Some(Outcome::Succeeded) => run.outcome = Outcome::Succeeded,
            Some(Outcome::Unconfirmed) => {
                run.block("Operation outcome unknown. Review the original operation before running again.");
                run.outcome = Outcome::Unconfirmed;
            }
            Some(_) => run.block("Operation did not succeed. Review its logs."),
        }
        Ok(())
    }
    pub(super) async fn authorize_node(&self, p: &ActorPrincipal, node: Node) -> Result<(), Error> {
        match node.target() {
            Some(NodeTarget::Script(script_id)) => self
                .identity
                .require_resource::<citadel_scripts::permissions::ExecuteScript>(p, script_id)
                .await
                .map_err(access)?,
            Some(NodeTarget::Deployment(deployment_id)) => self
                .identity
                .require_resource::<citadel_deployments::permissions::ApplyDeployment>(
                    p,
                    deployment_id,
                )
                .await
                .map_err(access)?,
            None => return Ok(()),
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
            let version = match node.target() {
                Some(NodeTarget::Script(script_id)) => {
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
                        .map_err(|e| match e {
                            citadel_scripts::ScriptError::Storage(detail) => Error::Storage(detail),
                            _ => Error::NotFound,
                        })?;
                    if !s.enabled {
                        return Err(Error::Invalid("Choose an enabled Script."));
                    }
                    s.row_version
                }
                Some(NodeTarget::Deployment(deployment_id)) => {
                    let deployment = self
                        .deployments
                        .get(p.actor_id, p.is_administrator(), deployment_id)
                        .await
                        .map_err(|e| match e {
                            citadel_deployments::DeploymentError::Storage(detail) => {
                                Error::Storage(detail)
                            }
                            _ => Error::NotFound,
                        })?
                        .resource;
                    if deployment.adopted_container_id.is_some() {
                        return Err(Error::Invalid(
                            "Apply the adopted Deployment manually before using it in a workflow.",
                        ));
                    }
                    deployment.row_version
                }
                None => continue,
            };
            revisions.insert(index as i32, version);
        }
        Ok(Plan {
            steps: vec![],
            trigger: None,
            definition,
            revisions,
        })
    }
}
