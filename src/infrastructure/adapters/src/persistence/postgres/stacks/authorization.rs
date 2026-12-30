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
    let (actual, specs) = sqlx::query_as::<_, (i32, i32)>(EFFECTIVE_RESOURCE_PERMISSION)
        .bind(actor.value())
        .bind(citadel_primitives::ResourceType::Stack as i32)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
    if !decode_permission(false, actual, specs)?.allows(requirement) {
        return Err(StackError::Forbidden);
    }
    Ok(())
}

/// Use role grants only for a new Stack. A linked Stack may also have an override.
pub(super) async fn ensure_host_files(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    platform: Uuid,
    stack: Option<Uuid>,
) -> Result<(), StackError> {
    ensure_private_stack_files(tx, actor, stack, Some(platform)).await
}

pub(super) async fn ensure_private_stack_files(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    stack: Option<Uuid>,
    host_platform: Option<Uuid>,
) -> Result<(), StackError> {
    use citadel_primitives::ResourceType;
    for (resource, id, requirements) in [
        (
            ResourceType::Platform,
            host_platform,
            &[citadel_identity::permissions::MANAGE_HOST_STACK_FILES][..],
        ),
        (
            ResourceType::Stack,
            stack,
            &[
                policy::WriteStack::REQUIREMENT,
                policy::ReadStackBindings::REQUIREMENT,
                policy::RevealPrivateEnvFiles::REQUIREMENT,
            ][..],
        ),
    ] {
        if resource == ResourceType::Platform && id.is_none() {
            continue;
        }
        let (level, specifics) = sqlx::query_as::<_, (i32, i32)>(EFFECTIVE_RESOURCE_PERMISSION)
            .bind(actor.value())
            .bind(resource as i32)
            .bind(id)
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?;
        let grant = decode_permission(false, level, specifics)?;
        if !requirements.iter().all(|required| grant.allows(*required)) {
            return Err(StackError::Forbidden);
        }
    }
    Ok(())
}

/// Check the actual principal because background workers can claim Apply with elevated access.
pub(super) async fn authorize_host_commands(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    spec: &StackSpec,
) -> Result<(), StackError> {
    if !spec.has_host_commands() {
        return Ok(());
    }
    if !administrator {
        return Err(StackError::Forbidden);
    }
    crate::persistence::postgres::identity::users::repository::lock_identity_mutations(tx)
        .await
        .map_err(storage)?;
    ensure_host_administrator(tx, actor).await
}

pub(super) async fn ensure_host_administrator(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
) -> Result<(), StackError> {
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
