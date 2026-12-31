use super::execution::{Transition, WorkflowService};
use crate::{Node, Outcome, Run, WorkflowError as Error};
use chrono::{Duration, Utc};
use citadel_scripts::{ScriptError, ScriptRunStatus};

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
        match node {
            Node::Script { script_id } => {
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
            Node::Deployment { deployment_id } => {
                if self
                    .deployments
                    .apply_workflow(run.actor, admin, deployment_id, version, key)
                    .await
                    .is_ok()
                {
                    return Ok(Transition::Committed);
                }
                run.block("Deployment Apply was not admitted. Check its settings and permissions.");
            }
            _ => {
                return Err(Error::Invalid(
                    "Workflow step does not match the saved plan.",
                ));
            }
        }
        Ok(Transition::Local)
    }

    pub(super) async fn observe_node(&self, run: &mut Run) -> Result<(), Error> {
        let child = run.children.get(&run.cursor).ok_or(Error::NotFound)?;
        let result = match run.current_node() {
            Some(Node::Deployment { deployment_id }) => {
                self.store
                    .deployment_status(run.actor, deployment_id, child)
                    .await?
            }
            Some(Node::Script { script_id }) => {
                let id = child.parse().map_err(|_| Error::NotFound)?;
                match self.scripts.store().run_status(script_id, id).await {
                    Ok(ScriptRunStatus::Running | ScriptRunStatus::Queued) => None,
                    Ok(ScriptRunStatus::Succeeded) => Some(Outcome::Succeeded),
                    Ok(_) => Some(Outcome::Failed),
                    Err(ScriptError::NotFound) => Some(Outcome::Unconfirmed),
                    Err(e) => return Err(Error::Storage(e.to_string())),
                }
            }
            _ => return Err(Error::NotFound),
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
}
