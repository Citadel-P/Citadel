//! Transactional update-resolution handoff to the existing durable alert queue.
use super::*;
use citadel_alerts::update_resolution::{
    AppliedImage, AppliedStackImage, UpdateResolution, VerifiedUpdate, is_update_available,
};

/// Called under the rule/resource lock, after cooldown and target deduplication.
/// Retain the matching event (and its acknowledgment), also repairing older open
/// targets left by previous evaluations. Creation, closure and delivery enqueue
/// share the caller's transaction; a failure leaves the previous incident open.
pub(super) async fn supersede_pending(
    tx: &mut Transaction<'_, Postgres>,
    rule: Uuid,
    observation: &AlertObservation,
    key: &str,
) -> Result<bool, AlertError> {
    let changed = sqlx::query(
        r#"WITH current AS (
    SELECT id FROM alertevents WHERE openincidentkey=$1 AND resolvedat IS NULL FOR UPDATE
)
UPDATE alertevents previous
SET resolvedat=CURRENT_TIMESTAMP,
    resolvedbyactorid='00000000-0000-0000-0000-000000000001',
    resolutionnote='Superseded by a newer available update (alert ' || current.id::text || ').',
    updatedat=CURRENT_TIMESTAMP,openincidentkey=NULL
FROM current
WHERE previous.alertruleid=$2 AND previous.resourceid=$3
  AND previous.type=$4 AND previous.resourcetype=$5
  AND previous.resolvedat IS NULL AND previous.id<>current.id"#,
    )
    .bind(key)
    .bind(rule)
    .bind(observation.resource_id)
    .bind(&observation.alert_type)
    .bind(&observation.resource_type)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    Ok(changed.rows_affected() > 0)
}

fn stack_git(state: &citadel_stacks::StackUpdateState) -> Option<VerifiedUpdate> {
    let citadel_stacks::StackUpdateState::Git {
        recreate_stack_on_new_commit_state: commit,
        ..
    } = state
    else {
        return None;
    };
    Some(VerifiedUpdate::StackGit {
        current: commit.current_commit_sha.clone(),
        remote: commit.remote_commit_sha.clone(),
        checked_at: commit.last_checked_at,
    })
}

pub(crate) async fn enqueue_stack_git(
    tx: &mut Transaction<'_, Postgres>,
    resource: Uuid,
    state: &citadel_stacks::StackUpdateState,
) -> Result<(), sqlx::Error> {
    if let Some(verified) = stack_git(state) {
        enqueue(tx, resource, &verified).await?;
    }
    Ok(())
}

pub(crate) fn stack_images(state: &citadel_stacks::StackUpdateState) -> VerifiedUpdate {
    let (citadel_stacks::StackUpdateState::Git {
        recreate_stack_on_new_image_state,
        ..
    }
    | citadel_stacks::StackUpdateState::WebEditor {
        recreate_stack_on_new_image_state,
    }) = state
    else {
        return VerifiedUpdate::StackImages(Vec::new());
    };
    VerifiedUpdate::StackImages(
        recreate_stack_on_new_image_state
            .auto_update_states
            .iter()
            .map(|image| AppliedStackImage {
                service: image.service_name.clone(),
                image: image.image_name.clone(),
                applied: AppliedImage {
                    digest: image.current_digest.clone(),
                    remote_digest: image.remote_digest.clone(),
                    update_available: image.update_available,
                },
                checked_at: image.last_checked_at,
            })
            .collect(),
    )
}

pub(crate) async fn enqueue(
    tx: &mut Transaction<'_, Postgres>,
    resource: Uuid,
    verified: &VerifiedUpdate,
) -> Result<(), sqlx::Error> {
    let rows = sqlx::query("SELECT id,alertruleid,info,createdat,deduplicationkey,resourcename,resourcetype FROM alertevents WHERE resourceid=$1 AND type=$2 AND resolvedat IS NULL AND openincidentkey IS NOT NULL")
        .bind(resource).bind(verified.alert_type()).fetch_all(&mut **tx).await?;
    for row in rows {
        let info: Value = row.try_get("info")?;
        let Some(resolution) = verified.resolution(&info, row.try_get("createdat")?) else {
            continue;
        };
        let rule: Uuid = row.try_get("alertruleid")?;
        let key: String = row.try_get("deduplicationkey")?;
        let Some(component) = key.strip_prefix(&format!("{rule}:{resource}:")) else {
            continue;
        };
        super::observations::enqueue(
            tx,
            &AlertObservation {
                alert_type: verified.alert_type().into(),
                // Fence resolution to this occurrence, even if the target recurs.
                info: serde_json::json!({
                    "ResolvedEventId": row.try_get::<Uuid, _>("id")?,
                    "StackTargetChanged": resolution == UpdateResolution::StackTargetChanged,
                    "GitSourceRecovered": resolution == UpdateResolution::GitSourceRecovered,
                }),
                resource_id: resource,
                resource_name: row.try_get("resourcename")?,
                resource_type: row.try_get("resourcetype")?,
                deduplication_component: component.into(),
                observed_at: Utc::now(),
                value: None,
                matched: false,
            },
        )
        .await?;
    }
    Ok(())
}

/// Serialize late update notifications with workload commits. A notification
/// queued before Apply must not reopen an update that is already installed.
pub(super) async fn already_applied(
    tx: &mut Transaction<'_, Postgres>,
    observation: &AlertObservation,
) -> Result<bool, AlertError> {
    if !observation.matched || !is_update_available(&observation.alert_type) {
        return Ok(false);
    }
    Ok(locked_update(tx, observation).await?.is_some_and(|state| {
        state
            .resolution(&observation.info, observation.observed_at)
            .is_some()
    }))
}

async fn locked_update(
    tx: &mut Transaction<'_, Postgres>,
    observation: &AlertObservation,
) -> Result<Option<VerifiedUpdate>, AlertError> {
    let verified = if observation.alert_type == "DeploymentImageUpdateAvailable" {
        // Lock even a null baseline so a concurrent first Apply cannot be missed.
        let image: Option<(Option<String>, Option<String>, bool)> = sqlx::query_as(
            "SELECT autoupdatestate_currentdigest,
                    CASE WHEN autoupdatestate_status IN ('UpToDate','UpdateAvailable') THEN autoupdatestate_remotedigest END,
                    autoupdatestate_status IS NOT DISTINCT FROM 'UpdateAvailable'
             FROM deployments WHERE id=$1 FOR SHARE",
        )
        .bind(observation.resource_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?;
        image.and_then(|(digest, remote_digest, update_available)| {
            Some(VerifiedUpdate::DeploymentImage(AppliedImage {
                digest: digest?,
                remote_digest,
                update_available,
            }))
        })
    } else {
        let state: Option<Value> =
            sqlx::query_scalar("SELECT stackupdatestate FROM stacks WHERE id=$1 FOR SHARE")
                .bind(observation.resource_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(storage)?;
        let state = state
            .map(citadel_stacks::StackUpdateState::from_storage_value)
            .transpose()
            .map_err(|error| AlertError::Storage(error.to_string()))?;
        match state {
            Some(state) if observation.alert_type == "StackImageUpdateAvailable" => {
                Some(stack_images(&state))
            }
            Some(state) => stack_git(&state),
            _ => None,
        }
    };
    Ok(verified)
}

impl PostgresAlertRepository {
    pub(super) async fn resolve_applied_update(
        &self,
        observation: &AlertObservation,
    ) -> Result<(), AlertError> {
        // Resolution is housekeeping for an existing event: disabling its rule,
        // quiet hours or licensing changes must not leave an installed update open.
        let event_id: Uuid = serde_json::from_value(
            observation
                .info
                .get("ResolvedEventId")
                .cloned()
                .unwrap_or(Value::Null),
        )
        .map_err(|error| {
            AlertError::Storage(format!("Invalid update resolution event: {error}"))
        })?;
        let mut tx = self.pool.begin().await.map_err(storage)?;
        let event: Option<(Uuid, Value)> = sqlx::query_as("SELECT alertruleid,info FROM alertevents WHERE id=$1 AND resourceid=$2 AND type=$3 AND resolvedat IS NULL")
            .bind(event_id).bind(observation.resource_id).bind(&observation.alert_type).fetch_optional(&mut *tx).await.map_err(storage)?;
        let Some((rule, info)) = event else {
            return Ok(());
        };
        // Match evaluation locks the workload before the rule/resource pair.
        // A rollback may have made this target pending on the same open event.
        if locked_update(&mut tx, observation)
            .await?
            .is_some_and(|state| state.pending_again(&info))
        {
            return Ok(());
        }
        // Match evaluation locks rule/resource before counters and event rows.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
            .bind(format!("{rule}:{}", observation.resource_id))
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        let note = if observation.info["GitSourceRecovered"] == true {
            "The unavailable Git revision is no longer pending."
        } else if observation.info["StackTargetChanged"] == true {
            "Stack images updated after an image tag changed again."
        } else {
            "Update applied successfully."
        };
        let changed = sqlx::query("UPDATE alertevents SET resolvedat=$4,resolvedbyactorid='00000000-0000-0000-0000-000000000001',resolutionnote=$6,updatedat=$4,openincidentkey=NULL WHERE id=$5 AND resourceid=$1 AND type=$2 AND deduplicationkey=alertruleid::text || ':' || resourceid::text || ':' || $3 AND resolvedat IS NULL")
            .bind(observation.resource_id).bind(&observation.alert_type).bind(&observation.deduplication_component)
            .bind(observation.observed_at).bind(event_id).bind(note).execute(&mut *tx).await.map_err(storage)?.rows_affected() > 0;
        if changed {
            sqlx::query("UPDATE alertrulestates s SET consecutivematches=0 WHERE s.resourceid=$1 AND s.alertruleid=$2 AND NOT EXISTS(SELECT 1 FROM alertevents e WHERE e.alertruleid=s.alertruleid AND e.resourceid=s.resourceid AND e.resolvedat IS NULL)")
                .bind(observation.resource_id).bind(rule).execute(&mut *tx).await.map_err(storage)?;
        }
        tx.commit().await.map_err(storage)?;
        if changed {
            self.changed();
        }
        Ok(())
    }
}
