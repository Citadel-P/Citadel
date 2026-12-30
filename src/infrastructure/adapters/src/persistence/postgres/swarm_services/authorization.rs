use super::*;
use crate::persistence::postgres::authorization::effective_workload_permission;

pub(super) async fn ensure_platform(
    tx: &mut Transaction<'_, Postgres>,
    actor_id: ActorId,
    administrator: bool,
    platform_id: Uuid,
    online: bool,
) -> Result<(), SwarmServiceError> {
    let row = sqlx::query("SELECT status,platformdescriptor FROM platforms WHERE id=$1")
        .bind(platform_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?
        .ok_or(SwarmServiceError::NotFound)?;
    if !administrator
        && !has_access(
            tx,
            actor_id,
            platform_id,
            PermissionRequirement {
                resource_type: ResourceType::Platform,
                level: PermissionLevel::Read,
                specific: None,
            },
        )
        .await?
    {
        return Err(SwarmServiceError::NotFound);
    }
    let descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
    if descriptor.get("$type").and_then(Value::as_str) != Some("DockerSwarm") {
        return Err(SwarmServiceError::Validation(
            "Managed Swarm Services require a Docker Swarm platform.".to_owned(),
        ));
    }
    if online
        && (row.try_get::<String, _>("status").map_err(storage)? != "Online"
            || descriptor.get("controlAvailable").and_then(Value::as_bool) == Some(false))
    {
        return Err(SwarmServiceError::Conflict(
            "The Docker Swarm manager is not available.".to_owned(),
        ));
    }
    Ok(())
}
pub(super) async fn ensure_access(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    id: Uuid,
    requirement: PermissionRequirement,
) -> Result<(), SwarmServiceError> {
    if administrator || has_access(tx, actor, id, requirement).await? {
        Ok(())
    } else {
        Err(SwarmServiceError::NotFound)
    }
}
pub(super) async fn has_access(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
    requirement: PermissionRequirement,
) -> Result<bool, SwarmServiceError> {
    let permission =
        effective_workload_permission(tx, actor, requirement.resource_type as i32, Some(id))
            .await
            .map_err(SwarmServiceError::Storage)?;
    Ok(permission.allows(requirement))
}
