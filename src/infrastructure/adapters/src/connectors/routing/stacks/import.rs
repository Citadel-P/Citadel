use super::*;
use crate::connectors::containers::ownership::{Owner, owner};
use std::collections::BTreeMap;

impl StackRuntimeRouter {
    pub(super) async fn orphaned_stack_owner(
        &self,
        owners: &[Option<Owner>],
    ) -> Result<Option<Uuid>, StackError> {
        let Some(Some(Owner::Stack(id))) = owners.iter().find(|owner| owner.is_some()) else {
            if owners.iter().any(Option::is_some) {
                return Err(StackError::Conflict(
                    "The project has unsupported Citadel ownership labels.".into(),
                ));
            }
            return Ok(None);
        };
        if owners.iter().any(|owner| *owner != Some(Owner::Stack(*id))) {
            return Err(StackError::Conflict(
                "The project contains mixed Citadel owners or unmanaged workloads.".into(),
            ));
        }
        if crate::persistence::postgres::stacks::runtime_inventory::stack_exists(&self.pool, *id)
            .await?
        {
            return Err(StackError::Conflict(
                "The project is owned by an existing Citadel Stack.".into(),
            ));
        }
        Ok(Some(*id))
    }

    pub(super) async fn compose_import(
        &self,
        platform_id: Uuid,
        project: &str,
        allowed_owner: Option<Uuid>,
        cancel: &CancellationToken,
    ) -> Result<StackImportClaim, StackError> {
        // A Host review only concerns one project. Asking for an entire
        // Platform can exceed the Agent's response limit on a busy daemon.
        let mut containers = self
            .containers_with_label(
                platform_id,
                &format!("com.docker.compose.project={project}"),
                cancel,
            )
            .await?;
        containers.retain(|c| {
            c.labels
                .get("com.docker.compose.project")
                .is_some_and(|p| p == project)
        });
        containers.sort_by(|a, b| a.id.cmp(&b.id));
        if containers.is_empty() {
            return Err(StackError::NotFound);
        }
        crate::persistence::postgres::stacks::runtime_inventory::validate_import_containers(
            &self.pool,
            platform_id,
            project,
            containers.iter().map(|c| c.id.clone()).collect(),
            allowed_owner,
        )
        .await?;
        let mut owners = Vec::new();
        let mut grouped = BTreeMap::<String, ComposeProjectRuntimeService>::new();
        let mut hash = Sha256::new();
        for container in &containers {
            if container.is_system || container.is_swarm_task {
                return Err(StackError::Conflict(
                    "System or Swarm task containers cannot be imported as a Compose project."
                        .into(),
                ));
            }
            owners.push(
                owner(&container.labels).map_err(|message| StackError::Conflict(message.into()))?,
            );
            hash.update(serde_json::to_vec(&container.labels).map_err(runtime_io)?);
            let name = container
                .labels
                .get("com.docker.compose.service")
                .filter(|name| !name.is_empty())
                .ok_or_else(|| {
                    StackError::Conflict(
                        "Compose service labels are missing. Refresh the Platform and retry."
                            .into(),
                    )
                })?;
            let service =
                grouped
                    .entry(name.clone())
                    .or_insert_with(|| ComposeProjectRuntimeService {
                        name: name.clone(),
                        image: Some(container.image.clone()),
                        container_count: 0,
                        states: Vec::new(),
                    });
            service.container_count += 1;
            service.states.push(container.state.clone());
        }
        let orphaned_owner_id = if let Some(current) = allowed_owner {
            let evidence =
                crate::persistence::postgres::stacks::runtime_inventory::project_evidence(
                    &self.pool,
                    current,
                    platform_id,
                    project,
                )
                .await?;
            // Only unlabelled candidates can be added by this explicit review.
            if !evidence.host
                || containers.iter().zip(&owners).any(|(c, owner)| {
                    owner.is_some() && !verified_member(&evidence, current, &c.id, *owner)
                })
            {
                return Err(StackError::ProjectInUse);
            }
            hash.update(
                serde_json::to_vec(
                    &containers
                        .iter()
                        .map(|c| (&c.id, &c.name, &c.image, &c.state))
                        .collect::<Vec<_>>(),
                )
                .map_err(runtime_io)?,
            );
            evidence.former_owner
        } else {
            self.orphaned_stack_owner(&owners).await?
        };
        Ok(StackImportClaim {
            service_ids: Vec::new(),
            orphaned_owner_id,
            platform_id,
            platform_name: String::new(),
            project_name: project.into(),
            import_kind: StackImportKind::ComposeProject,
            runtime_fingerprint: hash
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            service_names: grouped.keys().cloned().collect(),
            container_ids: containers.iter().map(|c| c.id.clone()).collect(),
            container_names: containers.iter().map(|c| c.name.clone()).collect(),
            services: grouped.into_values().collect(),
        })
    }
}
