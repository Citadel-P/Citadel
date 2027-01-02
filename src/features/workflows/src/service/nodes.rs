use super::execution::{Transition, WorkflowService, access};
use crate::bindings::StepContract;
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
        let target = node.target().ok_or(Error::Invalid(
            "Workflow step does not match the saved plan.",
        ))?;
        let plan = run.plan.as_ref().ok_or(Error::NotFound)?;
        let version = *plan.revisions.get(&run.cursor).ok_or(Error::NotFound)?;
        let Some(inputs) = plan.step_inputs(run.cursor as usize) else {
            run.block_evidence(
                "A required upstream result is unavailable or incomplete. The step did not start.",
            );
            return Ok(Transition::Local);
        };
        let key = (run.id, run.cursor);
        match target {
            NodeTarget::DeploymentAction(id, action)
            | NodeTarget::ContainerAction(_, id, action) => {
                use citadel_platforms::{RuntimeErrorKind, containers::WorkflowSelection};

                let platform_id = match target {
                    NodeTarget::ContainerAction(platform, ..) => Some(platform),
                    _ => None,
                };
                let action = crate::container_command(action);
                let step = WorkflowSelection {
                    run: run.id,
                    index: run.cursor,
                    revision: version,
                    platform_id,
                };
                match self.containers.execute_workflow(run.actor,admin,id,action,step).await {
                    Ok(()) => return Ok(Transition::Committed),
                    Err(e) if matches!(e.kind,RuntimeErrorKind::PermissionDenied) => return Ok(Transition::Revoked),
                    Err(e) if matches!(e.kind,RuntimeErrorKind::ResourceExhausted) => return Ok(Transition::Local),
                    Err(e) if matches!(e.kind,RuntimeErrorKind::Conflict) => run.block(
                        "The target changed or is already in use. Review the current workload and any steps targeting its parent.",
                    ),
                    Err(_) => run.block(
                        "Could not start the lifecycle action. Check the target, Platform connection and current state.",
                    ),
                }
            }
            NodeTarget::StackAction(id, action) => {
                match self
                    .stacks
                    .change_state_workflow(run.actor, admin, id, action, version, key)
                    .await
                {
                    Ok(true) => return Ok(Transition::Committed),
                    Ok(false) => return Ok(Transition::Local),
                    Err(citadel_stacks::StackError::Forbidden) => return Ok(Transition::Revoked),
                    Err(citadel_stacks::StackError::Storage(e)) => return Err(Error::Storage(e)),
                    Err(_) => run.block(
                        "Stack state change could not start. Check the Stack version, availability and Platform connection.",
                    ),
                }
            }
            NodeTarget::GitSync(id) => {
                match self.git.queue_workflow(run.actor, id, version, key).await {
                    Ok(()) => return Ok(Transition::Committed),
                    Err(citadel_git::GitRepositoryExecutionError::Storage(e)) => return Err(Error::Storage(e)),
                    Err(citadel_git::GitRepositoryExecutionError::Validation(_)) => run.block("Review repository hooks and sync the default branch manually before retrying."),
                    Err(_) => run.block("Git sync could not start. Check whether the repository changed or is already syncing."),
                }
            }
            NodeTarget::Build(id) => {
                match self.builds.queue_workflow(run.actor, id, version, key).await {
                    Ok(()) => return Ok(Transition::Committed),
                    Err(citadel_builds::BuildError::Storage(e)) => return Err(Error::Storage(e)),
                    Err(citadel_builds::BuildError::LicenseRequired(_)) => run.block("This Build Pool requires Elastic Build Execution."),
                    Err(_) => run.block("Build could not start. Check whether the project changed, is disabled or already has an active run."),
                }
            }
            NodeTarget::Script(script_id) => {
                match self
                    .scripts
                    .queue_workflow(run.actor, script_id, version, key, inputs)
                    .await
                {
                    Ok(()) => return Ok(Transition::Committed),
                    Err(citadel_scripts::ScriptError::Storage(e)) => return Err(Error::Storage(e)),
                    Err(citadel_scripts::ScriptError::LicenseRequired) => run.block(
                        "Automatic Agent selection requires Automated Operations. Choose Core or a specific Agent in the Script.",
                    ),
                    Err(citadel_scripts::ScriptError::Validation(_)) => run.block(
                        "Script settings are invalid. Check the resolved inputs, defaults and execution limits.",
                    ),
                    Err(_) => run.block(
                        "Script could not start. Check its version, availability and executor.",
                    ),
                }
            }
            NodeTarget::Deployment(deployment_id) => {
                match self
                    .deployments
                    .apply_workflow(run.actor, admin, deployment_id, version, key)
                    .await
                {
                    Ok(()) => return Ok(Transition::Committed),
                    Err(citadel_deployments::DeploymentError::Forbidden) => {
                        return Ok(Transition::Revoked);
                    }
                    Err(citadel_deployments::DeploymentError::Storage(e)) => {
                        return Err(Error::Storage(e));
                    }
                    Err(_) => {}
                }
                run.block("Deployment Apply was not admitted. Check its settings and permissions.");
            }
        }
        Ok(Transition::Local)
    }

    pub(super) async fn observe_node(&self, run: &mut Run) -> Result<(), Error> {
        let child = run.children.get(&run.cursor).ok_or(Error::NotFound)?;
        let target = run
            .current_node()
            .and_then(Node::target)
            .ok_or(Error::NotFound)?;
        let result = match target {
            NodeTarget::GitSync(id) => {
                self.store
                    .git_result(run.actor, run.id, run.cursor, id, child)
                    .await?
            }
            NodeTarget::Build(id) => {
                let child = child.parse().map_err(|_| Error::NotFound)?;
                self.store
                    .build_result(run.actor, run.id, id, child)
                    .await?
            }
            NodeTarget::StackAction(..)
            | NodeTarget::DeploymentAction(..)
            | NodeTarget::ContainerAction(..) => {
                use crate::StepOutput;
                let (id, output) = match target {
                    NodeTarget::StackAction(stack_id, action) => {
                        (stack_id, StepOutput::StackAction { stack_id, action })
                    }
                    NodeTarget::DeploymentAction(deployment_id, action) => (
                        deployment_id,
                        StepOutput::DeploymentAction {
                            deployment_id,
                            action,
                        },
                    ),
                    NodeTarget::ContainerAction(platform_id, container_id, action) => (
                        container_id,
                        StepOutput::ContainerAction {
                            platform_id,
                            container_id,
                            action,
                        },
                    ),
                    _ => unreachable!(),
                };
                self.store
                    .state_status(run.actor, run.id, run.cursor, id, child)
                    .await?
                    .map(|outcome| crate::Completion {
                        outcome,
                        output: (outcome == Outcome::Succeeded).then_some(output),
                    })
            }
            NodeTarget::Deployment(deployment_id) => {
                self.store
                    .deployment_result(run.actor, deployment_id, child)
                    .await?
            }
            NodeTarget::Script(script_id) => {
                let id = child.parse().map_err(|_| Error::NotFound)?;
                self.store.script_result(run.actor, script_id, id).await?
            }
        };
        let Some(result) = result else { return Ok(()) };
        if let Some(output) = result.output {
            run.set_output(output);
        }
        match result.outcome {
            Outcome::Succeeded => run.outcome = Outcome::Succeeded,
            Outcome::Unconfirmed => {
                run.block(match target {
                    NodeTarget::GitSync(_) => "Git sync could not be confirmed. Review repository activity and hook side effects before retrying.",
                    _ => "Operation outcome unknown. Review the original operation before running again.",
                });
                run.outcome = Outcome::Unconfirmed;
            }
            _ => run.block(match target {
                NodeTarget::DeploymentAction(..)|NodeTarget::ContainerAction(..)=>"The lifecycle action failed. Check the current container state.",
NodeTarget::StackAction(..) => {
                    "Stack state change failed. Check Stack History and the current container states."
                }
                NodeTarget::GitSync(_) => "Git sync failed. Check the branch and credentials in Git Repository activities.",
                NodeTarget::Build(_) => "Build did not succeed. Review the Build Run logs.",
                NodeTarget::Script(_) => "Script failed. Review the Script run and exit code.",
                NodeTarget::Deployment(_) => "Deployment failed. Review the operation logs.",
            }),
        }
        Ok(())
    }
    pub(super) async fn authorize_node(&self, p: &ActorPrincipal, node: Node) -> Result<(), Error> {
        let Some(target) = node.target() else {
            return Ok(());
        };
        match target {
            NodeTarget::DeploymentAction(id, _) => self
                .identity
                .require_resource::<citadel_deployments::permissions::WriteDeployment>(p, id)
                .await
                .map_err(access)?,
            NodeTarget::ContainerAction(id, ..) => self
                .identity
                .authorize_resource(
                    p,
                    citadel_primitives::ResourceType::Platform,
                    id,
                    citadel_primitives::PermissionLevel::Write,
                    None,
                )
                .await
                .map_err(access)?,
            NodeTarget::StackAction(id, _) => self
                .identity
                .require_resource::<citadel_stacks::permissions::ChangeStackState>(p, id)
                .await
                .map_err(access)?,
            NodeTarget::GitSync(id) => self
                .identity
                .require_resource::<citadel_git::permissions::ExecuteGitRepository>(p, id)
                .await
                .map_err(access)?,
            NodeTarget::Build(id) => self
                .identity
                .require_resource::<citadel_builds::permissions::QueueBuildRun>(p, id)
                .await
                .map_err(access)?,
            NodeTarget::Script(script_id) => self
                .identity
                .require_resource::<citadel_scripts::permissions::ExecuteScript>(p, script_id)
                .await
                .map_err(access)?,
            NodeTarget::Deployment(deployment_id) => self
                .identity
                .require_resource::<citadel_deployments::permissions::ApplyDeployment>(
                    p,
                    deployment_id,
                )
                .await
                .map_err(access)?,
        };
        Ok(())
    }

    pub(super) async fn prepare_plan(
        &self,
        p: &ActorPrincipal,
        definition: Definition,
    ) -> Result<Plan, Error> {
        definition.validate()?;
        let mut script_ids = Vec::new();
        for node in definition.action_targets() {
            self.authorize_node(p, node).await?;
            if let Node::Script { script_id } = node {
                script_ids.push(script_id);
            }
        }
        let scripts = self
            .scripts
            .store()
            .execution_specs(&script_ids)
            .await
            .map_err(|e| Error::Storage(e.to_string()))?;
        let mut contracts = vec![None; definition.nodes.len()];
        let mut revisions = std::collections::BTreeMap::new();
        for (index, node) in definition.nodes.iter().copied().enumerate() {
            // Review a target once per plan, even when several ordered steps mutate it.
            let Some(target) = node.target() else {
                continue;
            };
            if let Some(first) = definition.nodes[..index]
                .iter()
                .position(|n| n.step() == node.step() && n.same_target(node))
            {
                contracts[index] = contracts[first];
                revisions.insert(index as i32, revisions[&(first as i32)]);
                continue;
            }
            let version = match target {
                NodeTarget::ContainerAction(platform, id, _) => {
                    self.store.lifecycle_revision(id, Some(platform)).await?
                }
                NodeTarget::DeploymentAction(id, _) => {
                    self.store.lifecycle_revision(id, None).await?
                }
                NodeTarget::GitSync(id) => self.store.git_revision(id).await?,
                NodeTarget::Build(id) => {
                    self.builds
                        .workflow_project(id)
                        .await
                        .map_err(|error| match error {
                            citadel_builds::BuildError::Storage(e) => Error::Storage(e),
                            citadel_builds::BuildError::LicenseRequired(_) => {
                                Error::Invalid("This Build Pool requires Elastic Build Execution.")
                            }
                            citadel_builds::BuildError::NotFound => Error::NotFound,
                            _ => Error::Invalid(
                                "Choose an enabled Build Project with an available builder.",
                            ),
                        })?
                        .row_version
                }
                NodeTarget::StackAction(id, _) => {
                    let stack = self
                        .stacks
                        .get(p.actor_id, p.is_administrator(), id)
                        .await
                        .map_err(|e| match e {
                            citadel_stacks::StackError::Storage(e) => Error::Storage(e),
                            _ => Error::NotFound,
                        })?
                        .resource;
                    if stack.platform_type != citadel_platforms::PlatformKind::Docker
                        || !stack.has_applied
                    {
                        return Err(Error::Invalid(
                            "Choose an applied Standalone Stack for state changes.",
                        ));
                    }
                    stack.row_version
                }
                NodeTarget::Script(script_id) => {
                    let s = scripts.get(&script_id).ok_or(Error::NotFound)?;
                    if !s.enabled {
                        return Err(Error::Invalid("Choose an enabled Script."));
                    }
                    contracts[index] = Some(StepContract {
                        inputs: &s.contract.inputs,
                        defaults: &s.defaults,
                        outputs: &s.contract.outputs,
                    });
                    s.row_version
                }
                NodeTarget::Deployment(deployment_id) => {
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
            };
            revisions.insert(index as i32, version);
        }
        definition.validate_bindings(&contracts)?;
        Ok(Plan {
            steps: vec![],
            trigger: None,
            definition,
            revisions,
        })
    }
}
