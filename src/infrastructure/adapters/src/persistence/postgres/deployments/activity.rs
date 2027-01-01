use super::super::bindings::sops::activity_spec;
use super::*;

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
        .map_err(|error| DeploymentError::Storage(error.to_string()))?;
    // Wake the exact workflow step and advance only pins for this confirmed mutation.
    super::super::workflows::settle_state(
        tx,
        citadel_workflows::Step::Deployment,
        claim.id,
        actor_id.value(),
        &format!("deployment-{}-{}", claim.id, claim.row_version),
        match status {
            ActivityStatus::Failure => citadel_workflows::Outcome::Failed,
            ActivityStatus::Warning => citadel_workflows::Outcome::Unconfirmed,
            _ => citadel_workflows::Outcome::Succeeded,
        },
    )
    .await
    .map_err(storage)?;
    // Pre-upgrade claims may have no receipt.
    sqlx::query("UPDATE operationreceipts SET status=$2,activityid=$3,finishedat=clock_timestamp() WHERE id=$1")
        .bind(format!("deployment-{}-{}",claim.id,claim.row_version))
        .bind(match status {ActivityStatus::Failure=>"Failed",ActivityStatus::Warning=>"Warning",_=>"Succeeded"})
        .bind(activity.id()).execute(&mut **tx).await.map_err(storage)?;
    Ok(())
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
