use super::*;
use crate::persistence::postgres::platforms::security::admission_policy;
use citadel_contracts::citadel::edge::v1::EdgeCommandKind;
use citadel_platforms::security::WorkloadAdmission;

impl ContainerRuntimeRouter {
    pub(super) async fn check_admission(
        &self,
        actor: citadel_primitives::ActorId,
        operation_id: Option<uuid::Uuid>,
        targets: &[ContainerTarget],
        action: ContainerAction,
        cancel: &CancellationToken,
    ) -> Result<Vec<ContainerPolicyFindings>, ContainerBatchError> {
        let before_dispatch = |reason| ContainerBatchError::BeforeDispatch {
            target_id: None,
            reason,
        };
        let mut revisions = std::collections::BTreeMap::new();
        let mut report = Vec::new();
        for ((platform, _), members) in groups(targets) {
            let evaluated_at = chrono::Utc::now();
            let (stored, support) = admission_policy(&self.pool, platform)
                .await
                .map_err(|_| {
                    RuntimeCapabilityError::new(
                        RuntimeErrorKind::Unavailable,
                        "Could not load Platform protections.",
                        false,
                    )
                })
                .map_err(before_dispatch)?;
            // Each node is inspected separately. Fence against the first revision seen for its Platform.
            revisions.entry(platform).or_insert(stored.revision);
            let enabled = stored.policy.mode != citadel_platforms::security::PolicyMode::Disabled;
            let ids = members.iter().map(|member| member.id).collect::<Vec<_>>();
            let mut contexts =
                crate::persistence::postgres::platforms::security::container_policy_contexts(
                    &self.pool, platform, &ids,
                )
                .await
                .map_err(|_| {
                    before_dispatch(RuntimeCapabilityError::new(
                        RuntimeErrorKind::Unavailable,
                        "Could not load container protections.",
                        false,
                    ))
                })?;
            let admission = WorkloadAdmission {
                workload_kind: None,
                stack_storage: None,
                worker_volumes: Vec::new(),
                policy: stored.policy.clone(),
                storage:
                    crate::persistence::postgres::platforms::security::workload_storage_access(
                        &self.pool,
                        platform,
                        actor.value(),
                    )
                    .await
                    .map_err(|_| {
                        RuntimeCapabilityError::new(
                            RuntimeErrorKind::Unavailable,
                            "Could not verify access to existing volumes.",
                            false,
                        )
                    })
                    .map_err(before_dispatch)?,
                support,
            };
            let runtime = self
                .resolve(members[0], cancel)
                .await
                .map_err(before_dispatch)?;
            let policies = members
                .iter()
                .map(|target| {
                    let unavailable = || {
                        before_dispatch(RuntimeCapabilityError::new(
                            RuntimeErrorKind::Unavailable,
                            "Could not resolve container policy.",
                            false,
                        ))
                    };
                    let context = contexts.remove(&target.id).ok_or_else(unavailable)?;
                    Ok((
                        target.docker_id.clone(),
                        WorkloadAdmission {
                            workload_kind: context.owner,
                            policy: context
                                .settings
                                .resolve(&stored.policy)
                                .map_err(|_| unavailable())?,
                            ..admission.clone()
                        },
                    ))
                })
                .collect::<Result<Vec<_>, ContainerBatchError>>()?;
            let decisions = runtime
                .check_container_batch(&policies, cancel)
                .await
                .map_err(before_dispatch)?;
            for (target, decision) in members.into_iter().zip(decisions) {
                let findings = decision.findings;
                for finding in &findings {
                    tracing::warn!(platform_id=%platform,container_id=%target.id,policy_revision=stored.revision,%finding,"Platform protection finding");
                }
                let mut check = ContainerPolicyFindings {
                    workload_id: None,
                    workload_name: None,
                    docker_id: target.docker_id.clone(),
                    container_id: target.id,
                    platform_id: platform,
                    policy_revision: stored.revision,
                    evaluated_at,
                    service: None,
                    violations: findings,
                };
                if let Some(message) = decision.denial {
                    // Storage errors are logged by record(). Keep the known denial and target
                    // for Activity, unless the assessment lost its claim or revision fence.
                    if enabled
                        && !decision.authorization_denied
                        && !check.violations.is_empty()
                        && let Some(operation) = operation_id
                        && let Err(error) =
                            crate::persistence::postgres::platforms::containers::admission::record(
                                &self.pool,
                                operation,
                                action,
                                std::slice::from_mut(&mut check),
                            )
                            .await
                        && error.kind != RuntimeErrorKind::Unavailable
                    {
                        return Err(before_dispatch(error));
                    }
                    return Err(ContainerBatchError::BeforeDispatch {
                        target_id: Some(target.id),
                        reason: RuntimeCapabilityError::new(
                            if decision.authorization_denied {
                                RuntimeErrorKind::PermissionDenied
                            } else {
                                RuntimeErrorKind::Conflict
                            },
                            message,
                            false,
                        ),
                    });
                }
                if enabled {
                    report.push(check);
                }
            }
        }
        if let Some(operation_id) = operation_id
            && !report.is_empty()
        {
            crate::persistence::postgres::platforms::containers::admission::record(
                &self.pool,
                operation_id,
                action,
                &mut report,
            )
            .await
            .map_err(before_dispatch)?;
        }
        crate::persistence::postgres::platforms::containers::admission::verify_revisions(
            &self.pool, revisions,
        )
        .await
        .map_err(before_dispatch)?;
        report.retain(|entry| !entry.violations.is_empty());
        Ok(report)
    }
}
impl Runtime<'_> {
    pub(crate) async fn check_container_batch(
        &self,
        targets: &[(String, WorkloadAdmission)],
        cancel: &CancellationToken,
    ) -> Result<
        Vec<citadel_contracts::citadel::containers::v1::ContainerAdmissionDecision>,
        RuntimeCapabilityError,
    > {
        use citadel_contracts::citadel::containers::v1::{
            CheckAdmissionRequest, CheckAdmissionResponse, ContainerAdmissionTarget,
        };
        let work = async {
            if let Runtime::Local(docker) = self {
                return docker.check_container_admission_batch(targets).await;
            }
            let request = CheckAdmissionRequest {
                targets: targets
                    .iter()
                    .map(|(id, policy)| {
                        serde_json::to_string(policy).map(|policy_json| ContainerAdmissionTarget {
                            id: id.clone(),
                            policy_json,
                        })
                    })
                    .collect::<Result<_, _>>()
                    .map_err(|_| identity_changed())?,
            };
            let response: CheckAdmissionResponse = match self {
                Runtime::Agent(agent) => agent.check_container_batch(&request, cancel).await?,
                Runtime::Edge(edge) => {
                    crate::connectors::agent::execution::unary(
                        &edge.session,
                        EdgeCommandKind::ContainerCheckAdmission,
                        request,
                        cancel,
                    )
                    .await?
                }
                Runtime::Local(_) => unreachable!(),
            };
            if response.decisions.len() != targets.len()
                || response
                    .decisions
                    .iter()
                    .zip(targets)
                    .any(|(decision, (id, _))| &decision.id != id)
            {
                return Err(identity_changed());
            }
            Ok(response.decisions)
        };
        tokio::select! { biased; ()=cancel.cancelled()=>Err(cancelled()), result=work=>result }
    }
}
fn identity_changed() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Conflict,
        "Could not verify Platform protections for this container on its owning daemon.",
        false,
    )
}
