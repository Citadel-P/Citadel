use super::*;
use crate::persistence::postgres::platforms::security::admission_policy;
use citadel_contracts::citadel::{
    containers::v1::InspectContainerRequest, edge::v1::EdgeCommandKind,
};
use citadel_platforms::security::WorkloadAdmission;

impl ContainerRuntimeRouter {
    pub(super) async fn check_admission(
        &self,
        actor: citadel_primitives::ActorId,
        targets: &[ContainerTarget],
        cancel: &CancellationToken,
    ) -> Result<(), ContainerBatchError> {
        let before_dispatch = |reason| ContainerBatchError::BeforeDispatch {
            target_id: None,
            reason,
        };
        for ((platform, _), members) in groups(targets) {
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
            let admission = WorkloadAdmission {
                policy: stored.policy,
                allowances: Vec::new(),
                review_key: None,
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
            for target in members {
                let findings = runtime
                    .check_workload_container(&target.docker_id, &admission, cancel)
                    .await
                    .map_err(|reason| ContainerBatchError::BeforeDispatch {
                        target_id: matches!(
                            reason.kind,
                            RuntimeErrorKind::Conflict | RuntimeErrorKind::InvalidRequest
                        )
                        .then_some(target.id),
                        reason,
                    })?;
                for finding in findings {
                    tracing::warn!(platform_id=%platform,container_id=%target.id,policy_revision=stored.revision,%finding,"Platform protection finding");
                }
            }
        }
        Ok(())
    }
}
impl Runtime<'_> {
    pub(crate) async fn check_workload_container(
        &self,
        id: &str,
        admission: &WorkloadAdmission,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, RuntimeCapabilityError> {
        let wire = serde_json::to_string(admission).map_err(|_| {
            RuntimeCapabilityError::new(
                RuntimeErrorKind::InvalidRequest,
                "Invalid Platform protections.",
                false,
            )
        })?;
        let work = async {
            let response = match self {
                Runtime::Local(docker) => {
                    return docker.check_existing_container(id, admission).await;
                }
                Runtime::Agent(agent) => {
                    agent
                        .inspect_container_with_policy(id, Some(&wire), cancel)
                        .await?
                }
                Runtime::Edge(edge) => {
                    crate::connectors::agent::execution::unary(
                        &edge.session,
                        EdgeCommandKind::ContainerInspect,
                        InspectContainerRequest {
                            container_id: id.to_owned(),
                            workload_admission_json: Some(wire.clone()),
                        },
                        cancel,
                    )
                    .await?
                }
            };
            if response.id != id || !response.admission_evaluated {
                return Err(identity_changed());
            }
            Ok(response.admission_findings)
        };
        tokio::select! {biased; ()=cancel.cancelled()=>return Err(cancelled()), result=work=>result}
    }
}
fn identity_changed() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Conflict,
        "Could not verify Platform protections for this container on its owning daemon.",
        false,
    )
}
