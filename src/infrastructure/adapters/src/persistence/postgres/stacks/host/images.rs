//! Permission and provenance only. No registry login or provider lookup
//! before a durable, admitted Stack deployment.
use super::*;
use citadel_platforms::image_reference::{
    canonical_reference, pin_to_digest, qualify_reference, reference_host, registry_host,
};
use citadel_primitives::PermissionLevel;

async fn readable(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    kind: ResourceType,
    id: Uuid,
) -> Result<(), StackError> {
    if !caller.administrator {
        let (level, _) = sqlx::query_as::<_, (i32, i32)>(EFFECTIVE_RESOURCE_PERMISSION)
            .bind(caller.actor.value())
            .bind(kind as i32)
            .bind(id)
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?;
        if !PermissionLevel::Read
            .accepted_database_levels()
            .contains(&level)
        {
            return Err(StackError::Forbidden);
        }
    }
    Ok(())
}

pub(super) async fn guard(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    source: &Capture,
) -> Result<Option<(Uuid, i64, bool)>, StackError> {
    let Some(selection) = &source.selection.images else {
        return Ok(None);
    };
    if !HOST_INTEGRATION {
        return Err(StackError::Forbidden);
    }
    let registry = selection.registry_id;
    readable(tx, caller, ResourceType::Registry, registry).await?;
    let (host, namespace, revision): (String, Option<String>, i64) = sqlx::query_as(
        "SELECT registryhost,configuration->>'nameSpace',associationversion
         FROM registries WHERE id=$1 AND status<>'Disabled' FOR SHARE",
    )
    .bind(registry)
    .fetch_optional(&mut **tx)
    .await
    .map_err(storage)?
    .ok_or(StackError::Forbidden)?;
    let model = source
        .model
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let mut matched = false;
    let mut authenticate = false;
    for service in model.services.values() {
        if reference_host(&service.image) != registry_host(&host) {
            continue;
        }
        let canonical = canonical_reference(&service.image);
        if qualify_reference(&host, namespace.as_deref(), &canonical).as_ref() != Ok(&canonical) {
            return Err(StackError::Forbidden);
        }
        if service.pull_policy != "never" {
            if !pinned(&service.image) {
                return Err(StackError::Conflict(
                    "Pin the exact digest before allowing a registry credential for a pull.".into(),
                ));
            }
            authenticate = true;
        }
        matched = true;
    }
    if !matched {
        return Err(StackError::Conflict(
            "The selected registry does not serve the reviewed images.".into(),
        ));
    }
    for b in &selection.prebuilt {
        readable(tx, caller, ResourceType::Build, b.project_id).await?;
        let (refs,digest):(Value,String)=sqlx::query_as("SELECT r.imagereferences,r.imagedigest
            FROM buildruns r JOIN buildprojects p ON p.id=r.buildprojectid
            WHERE r.id=$1 AND p.id=$2 AND p.enabled AND p.archivedat IS NULL AND r.status='Succeeded'
              AND r.registrysnapshot->>'id'=$3 AND r.imagedigest IS NOT NULL FOR SHARE OF p,r")
            .bind(b.run_id).bind(b.project_id).bind(registry.to_string())
            .fetch_optional(&mut **tx).await.map_err(storage)?.ok_or(StackError::Forbidden)?;
        let expected = canonical_reference(&b.reference);
        if !pinned(&b.reference)
            || reference_host(&b.reference) != registry_host(&host)
            || model
                .services
                .get(&b.service)
                .is_none_or(|s| s.image != b.reference)
            || !refs.as_array().is_some_and(|values| {
                values.iter().filter_map(Value::as_str).any(|image| {
                    canonical_reference(&pin_to_digest(image, Some(&digest))) == expected
                })
            })
        {
            return Err(StackError::Conflict(
                "Select the exact published repository and digest for this build run.".into(),
            ));
        }
    }
    Ok(Some((registry, revision, authenticate)))
}
