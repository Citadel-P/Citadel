use super::*;
use crate::persistence::postgres::authorization::EFFECTIVE_RESOURCE_PERMISSION;

pub(super) async fn ensure_access(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    id: Uuid,
    requirement: PermissionRequirement,
) -> Result<(), StackError> {
    if administrator {
        return Ok(());
    }
    if !stack_permission(tx, actor, id).await?.allows(requirement) {
        return Err(StackError::Forbidden);
    }
    Ok(())
}

pub(super) async fn stack_permission(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
) -> Result<EffectivePermission, StackError> {
    let (actual, specs) = sqlx::query_as::<_, (i32, i32)>(EFFECTIVE_RESOURCE_PERMISSION)
        .bind(actor.value())
        .bind(citadel_primitives::ResourceType::Stack as i32)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
    decode_permission(false, actual, specs)
}

/// Check the actual principal because background workers can claim Apply with elevated access.
pub(super) async fn authorize_host_commands(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    spec: &StackSpec,
) -> Result<(), StackError> {
    if matches!(spec, StackSpec::Host(_)) {
        return Err(StackError::Validation(
            "Host sources require a separate review.".into(),
        ));
    }
    if !spec.has_host_commands() {
        return Ok(());
    }
    if !administrator {
        return Err(StackError::Forbidden);
    }
    crate::persistence::postgres::identity::users::repository::lock_identity_mutations(tx)
        .await
        .map_err(storage)?;
    let allowed: bool = sqlx::query_scalar(
        crate::persistence::postgres::authorization::ENABLED_HUMAN_ADMINISTRATOR,
    )
    .bind(actor.value())
    .bind(citadel_identity::ADMIN_ROLE_ID)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?;
    if !allowed {
        return Err(StackError::Forbidden);
    }
    Ok(())
}

pub(super) async fn ensure_platform(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    id: Uuid,
) -> Result<citadel_platforms::PlatformKind, StackError> {
    let row = sqlx::query("SELECT platformdescriptor FROM platforms WHERE id=$1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?
        .ok_or(StackError::NotFound)?;
    if !administrator && !can_read_platform(&mut **tx, actor, id).await? {
        return Err(StackError::NotFound);
    }
    let descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
    let kind = descriptor
        .get("$type")
        .and_then(Value::as_str)
        .unwrap_or("Docker");
    crate::persistence::postgres::platforms::classification::platform_kind(kind).map_err(|_| {
        StackError::Validation("Stacks require a Docker or Docker Swarm Platform.".to_owned())
    })
}

pub(super) async fn can_read_platform(
    executor: impl sqlx::PgExecutor<'_>,
    actor: ActorId,
    platform: Uuid,
) -> Result<bool, StackError> {
    let (level, _) = sqlx::query_as::<_, (i32, i32)>(EFFECTIVE_RESOURCE_PERMISSION)
        .bind(actor.value())
        .bind(citadel_primitives::ResourceType::Platform as i32)
        .bind(platform)
        .fetch_one(executor)
        .await
        .map_err(storage)?;
    Ok(level >= READ)
}
