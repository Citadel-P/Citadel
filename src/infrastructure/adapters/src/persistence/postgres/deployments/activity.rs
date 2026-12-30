use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
pub(super) async fn insert_deployment_activity(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    name: &str,
    platform_id: Uuid,
    actor_id: ActorId,
    info: ActivityEventInfo,
    now: DateTime<Utc>,
) -> Result<(), DeploymentError> {
    let activity =
        ActivityEvent::new_deployment_event(id, name.to_owned(), platform_id, actor_id, info, now)
            .map_err(|error| {
                DeploymentError::Storage(format!("invalid Deployment activity: {error}"))
            })?;
    insert_activity(tx, &activity)
        .await
        .map_err(|error| DeploymentError::Storage(error.to_string()))
}

pub(super) async fn insert_apply_activity(
    tx: &mut Transaction<'_, Postgres>,
    actor_id: ActorId,
    claim: &ApplyClaim,
    status: ActivityStatus,
    result: DeploymentResultActivitySnapshot,
    applied_spec: Option<&DeploymentSpec>,
) -> Result<(), DeploymentError> {
    let info = ActivityEventInfo::deployment_applied(
        Some(snapshot(
            claim.id,
            &claim.name,
            claim.platform_id,
            claim.description.clone(),
            applied_spec.unwrap_or(&claim.spec).to_storage_value()?,
        )),
        result,
    );
    let activity = ActivityEvent::new_deployment_result_event(
        claim.id,
        claim.name.clone(),
        claim.platform_id,
        actor_id,
        info,
        status,
        Utc::now(),
    )
    .map_err(|error| DeploymentError::Storage(format!("invalid Deployment activity: {error}")))?;
    insert_activity(tx, &activity)
        .await
        .map_err(|error| DeploymentError::Storage(error.to_string()))
}

pub(super) fn apply_result(
    previous_spec: Option<Value>,
    container_ids: Option<Vec<String>>,
    message: Option<String>,
    bindings: &[DeploymentBindingSnapshot],
) -> Result<DeploymentResultActivitySnapshot, DeploymentError> {
    Ok(DeploymentResultActivitySnapshot {
        previous_spec: previous_spec.map(activity_spec),
        container_ids,
        message,
        resource_bindings: if bindings.is_empty() {
            None
        } else {
            Some(serde_json::to_value(bindings).map_err(storage)?)
        },
    })
}

pub(super) fn snapshot(
    id: Uuid,
    name: &str,
    platform_id: Uuid,
    description: Option<String>,
    spec: Value,
) -> DeploymentActivitySnapshot {
    DeploymentActivitySnapshot {
        id,
        name: name.to_owned(),
        platform_id,
        description,
        spec: activity_spec(spec),
    }
}

fn activity_spec(mut spec: Value) -> Value {
    // Activity readers may lack Resource Bindings. Show changes without
    // publishing the file name or linking a credential across deployments.
    if let Some(file) = spec.get_mut("Sops") {
        let revision = file["Revision"].as_str().unwrap_or_default();
        let binding = file["CredentialId"].as_str().map(|id| {
            let material = file["MaterialRevision"].as_i64().unwrap_or_default();
            URL_SAFE_NO_PAD.encode(Sha256::digest(format!("{revision}:{id}:{material}")))
        });
        *file = serde_json::json!({
            "Revision": revision,
            "Connected": binding.is_some(),
            "BindingRevision": binding,
        });
    }
    spec
}
