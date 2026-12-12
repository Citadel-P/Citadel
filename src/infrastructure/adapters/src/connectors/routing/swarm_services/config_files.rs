use super::*;
use citadel_platforms::{
    ConnectorKind, SwarmInventoryPort,
    swarm_mutations::{CreateSwarmMaterialInput, SwarmControlPort},
};

const OWNER: &str = "com.citadel.service-file";
const WRITER: &str = "com.citadel.writer";

fn owned_by(config: &citadel_platforms::RuntimeSwarmConfig, owner: &str) -> bool {
    config.labels.get(OWNER).is_some_and(|id| id == owner)
        && config
            .labels
            .keys()
            .all(|key| matches!(key.as_str(), OWNER | WRITER))
        && config.templating_driver.is_none()
}

fn created_here(
    config: &citadel_platforms::RuntimeSwarmConfig,
    owner: &str,
    writer: &str,
    attempted: &[String],
) -> bool {
    attempted.contains(&config.name)
        && owned_by(config, owner)
        && config.labels.get(WRITER).is_some_and(|id| id == writer)
}

impl SwarmServiceRuntimeRouter {
    pub(super) async fn apply_with_configs(
        &self,
        claim: &ServiceOperationClaim,
        cancellation: &CancellationToken,
    ) -> Result<RuntimeServiceResult, SwarmServiceError> {
        let connector = self.connector(claim.platform_id).await?;
        let mut submitted = false;
        let mut resolved = claim.clone();
        let files = resolved.spec.config_files.take().unwrap_or_default();
        let runtime = if files.is_empty() {
            None
        } else {
            Some(
                self.runtime
                    .swarm(claim.platform_id, cancellation)
                    .await
                    .map_err(agent_runtime)?,
            )
        };
        let owner = claim.id.to_string();
        let writer = Uuid::now_v7().to_string();
        let mut attempted = Vec::new();
        let result = async {
            if let Some(runtime) = &runtime {
                let mut configs = runtime.list_swarm_configs(cancellation).await.map_err(agent_runtime)?;
                for file in files {
                    let error = || SwarmServiceError::Validation("Could not verify the managed Docker Config. Check the Platform and retry.".into());
                    let revision = file.revision.ok_or_else(error)?;
                    let name = format!("citadel-{}", revision.simple());
                    let data = file.content.ok_or_else(error)?;
                    if !configs.iter().any(|c| c.name == name) {
                        attempted.push(name.clone());
                        runtime.create_material(false, &CreateSwarmMaterialInput {
                            name: name.clone(),
                            data: data.clone(),
                            labels: [(OWNER.into(), owner.clone()), (WRITER.into(), writer.clone())].into(),
                        }, cancellation).await.map_err(agent_runtime)?;
                        configs = runtime.list_swarm_configs(cancellation).await.map_err(agent_runtime)?;
                    }
                    let config = configs.iter().find(|c| {
                        c.name == name && owned_by(c, &owner)
                    }).ok_or_else(error)?;
                    if runtime.config_data(&config.id, cancellation).await.map_err(agent_runtime)? != data {
                        return Err(error());
                    }
                    resolved.spec.configs.push(citadel_swarm_services::SwarmServiceConfigReference {
                        config_name: name,
                        config_id: config.id.clone(),
                        target_name: file.target,
                    });
                }
            }
            if cancellation.is_cancelled() { return Err(SwarmServiceError::Cancelled); }
            match connector {
                ConnectorKind::Local => self.mutate_local(&mut submitted, &resolved, ServiceOperationKind::Apply, 0, cancellation).await,
                ConnectorKind::Agent | ConnectorKind::EdgeAgent => self.mutate_agent(&mut submitted, &resolved, ServiceOperationKind::Apply, cancellation).await,
            }
        }.await;

        // After submission the manager may still commit. Before submission,
        // re-read the same manager and delete only IDs from this attempt.
        if !submitted
            && !attempted.is_empty()
            && let Some(runtime) = runtime
        {
            let cleanup = async {
                let cancel = CancellationToken::new();
                let mut status = Ok(());
                for config in runtime.list_swarm_configs(&cancel).await? {
                    if created_here(&config, &owner, &writer, &attempted) {
                        status =
                            status.and(runtime.delete_material(false, &config.id, &cancel).await);
                    }
                }
                status
            };
            if !matches!(
                tokio::time::timeout(std::time::Duration::from_secs(10), cleanup).await,
                Ok(Ok(()))
            ) {
                tracing::warn!(service_id=%claim.id, "Could not clean up prepared Docker Configs");
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_requires_the_attempt_owner_and_exact_name() {
        let mut config = citadel_platforms::RuntimeSwarmConfig {
            name: "citadel-revision".into(),
            labels: [
                (OWNER.into(), "service".into()),
                (WRITER.into(), "attempt".into()),
            ]
            .into(),
            ..Default::default()
        };
        let names = [config.name.clone()];
        assert!(created_here(&config, "service", "attempt", &names));
        assert!(!created_here(&config, "service", "attempt", &[]));
        assert!(!created_here(&config, "service", "retry", &names));
        assert!(!created_here(&config, "other", "attempt", &names));
        config.labels.remove(WRITER);
        assert!(owned_by(&config, "service"));
        assert!(!created_here(&config, "service", "attempt", &names));
    }
}
