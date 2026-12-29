use super::*;
use citadel_alerts::update_resolution::{AppliedImage, VerifiedUpdate};
use citadel_deployments::{DeploymentUpdateCheck, checkable_deployment_image};
use citadel_primitives::AutoUpdateStatus;

pub(super) async fn begin(
    store: &PostgresDeploymentRepository,
    actor: ActorId,
    administrator: bool,
    expected: &citadel_deployments::Deployment,
) -> Result<DeploymentUpdateCheck, DeploymentError> {
    let (registry, _, _) = checkable_deployment_image(expected)?;
    let mut tx = store.pool.begin().await.map_err(storage)?;
    ensure_access(
        &mut tx,
        actor,
        administrator,
        expected.id,
        WriteDeployment::REQUIREMENT,
    )
    .await?;
    if expected.adopted_container_id.is_some() {
        ensure_registry_read(&mut tx, actor, administrator, registry).await?;
    }
    let lease_id = Uuid::now_v7();
    let changed = sqlx::query("UPDATE deployments SET updatecheckid=$3,controlstate='Processing',controlstartedat=$4,controltriggeredby=$5,rowversion=rowversion+1 WHERE id=$1 AND rowversion=$2 AND controlstate='Idle' AND updatecheckid IS NULL")
        .bind(expected.id).bind(expected.row_version).bind(lease_id).bind(Utc::now().timestamp()).bind(actor.value())
        .execute(&mut *tx).await.map_err(storage)?.rows_affected();
    if changed != 1 {
        return Err(DeploymentError::Conflict(
            "The Deployment changed before the update check.".into(),
        ));
    }
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(citadel_runtime::RuntimeSignal::DeploymentRecovery.channel())
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    tx.commit().await.map_err(storage)?;
    Ok(DeploymentUpdateCheck {
        lease_id,
        observation: None,
        deployment: expected.clone(),
    })
}

pub(super) async fn finish(
    store: &PostgresDeploymentRepository,
    claim: &DeploymentUpdateCheck,
    update: Option<&AutoUpdateState>,
) -> Result<i64, DeploymentError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let linked = if let (Some(_), Some(id)) = (update, &claim.deployment.adopted_container_id) {
        sqlx::query_scalar::<_, bool>("SELECT COALESCE((SELECT dockercontainerid=$3 AND dockerimageid=$4 AND projectionstalesince IS NULL
            FROM containers WHERE deploymentid=$1 AND platformid=$2 ORDER BY updated DESC,id DESC LIMIT 1 FOR SHARE),false)")
            .bind(claim.deployment.id)
            .bind(claim.deployment.platform_id)
            .bind(id)
            .bind(claim.deployment.docker_image_id.as_deref())
            .fetch_one(&mut *tx).await.map_err(storage)?
    } else {
        true
    };
    let stale = !linked
        || if let (Some(_), Some(observed)) = (update, &claim.observation) {
            use super::super::registries::pull_configuration::lock_observation;
            let registry = checkable_deployment_image(&claim.deployment)?.0;
            claim
                .deployment
                .auto_update_state
                .as_ref()
                .is_some_and(|state| state.last_checked_at > observed.checked_at)
                || lock_observation(&mut tx, Some(registry), observed)
                    .await
                    .map_err(storage)?
                    .is_none()
        } else {
            false
        };
    // A stale check still owns the lease. Release it without changing evidence.
    let update = update.filter(|_| !stale);
    let details = update
        .filter(|s| s.status == AutoUpdateStatus::UpdateAvailable && !s.image_details.is_empty())
        .map(|s| sqlx::types::Json(&s.image_details));
    let version = sqlx::query_scalar::<_, i64>(
        "UPDATE deployments SET updatecheckid=NULL,controlstate='Idle',controlstartedat=NULL,controltriggeredby=NULL,
            rowversion=rowversion+1,autoupdatestate_lastcheckedat=COALESCE($3,autoupdatestate_lastcheckedat),
            autoupdatestate_status=COALESCE($4,autoupdatestate_status),
            autoupdatestate_currentdigest=CASE WHEN $4::text IS NULL THEN autoupdatestate_currentdigest ELSE $5 END,
            autoupdatestate_remotedigest=CASE WHEN $4::text IS NULL THEN autoupdatestate_remotedigest ELSE $6 END,
            autoupdatestate_lasterror=CASE WHEN $4::text IS NULL THEN autoupdatestate_lasterror ELSE $7 END,
            autoupdatestate_imagedetails=CASE WHEN $4::text IS NULL THEN autoupdatestate_imagedetails ELSE $8 END
         WHERE id=$1 AND updatecheckid=$2 AND controlstate='Processing' RETURNING rowversion",
    )
    .bind(claim.deployment.id)
    .bind(claim.lease_id)
    .bind(update.map(|v| v.last_checked_at))
    .bind(update.map(|v| v.status.as_str()))
    .bind(update.and_then(|v| v.current_digest.as_deref()))
    .bind(update.and_then(|v| v.remote_digest.as_deref()))
    .bind(update.and_then(|v| v.last_error.as_deref()))
    .bind(details)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?;
    let Some(version) = version else {
        return Err(DeploymentError::Conflict(
            "The Deployment update check lease changed.".into(),
        ));
    };
    if let Some(state) = update.filter(|state| {
        matches!(
            state.status,
            AutoUpdateStatus::UpToDate | AutoUpdateStatus::UpdateAvailable
        )
    }) && let Some(digest) = &state.current_digest
    {
        crate::persistence::postgres::alerts::update_resolution::enqueue(
            &mut tx,
            claim.deployment.id,
            &VerifiedUpdate::DeploymentImage(AppliedImage {
                digest: digest.clone(),
                remote_digest: state.remote_digest.clone(),
                update_available: state.status == AutoUpdateStatus::UpdateAvailable,
            }),
        )
        .await
        .map_err(storage)?;
    }
    tx.commit().await.map_err(storage)?;
    if stale {
        return Err(DeploymentError::Conflict(
            "The registry or container observation is stale. Check again.".into(),
        ));
    }
    Ok(version)
}

pub(super) async fn recover(
    store: &PostgresDeploymentRepository,
    started_before: i64,
    limit: i64,
) -> Result<Vec<Uuid>, DeploymentError> {
    sqlx::query_scalar("WITH expired AS (SELECT id FROM deployments WHERE updatecheckid IS NOT NULL AND controlstate='Processing' AND controlstartedat<$1 ORDER BY controlstartedat,id LIMIT $2 FOR UPDATE SKIP LOCKED) UPDATE deployments d SET updatecheckid=NULL,controlstate='Idle',controlstartedat=NULL,controltriggeredby=NULL,rowversion=rowversion+1 FROM expired WHERE d.id=expired.id RETURNING d.id")
        .bind(started_before).bind(limit.clamp(1,100)).fetch_all(&store.pool).await.map_err(storage)
}

pub(super) async fn candidates(
    store: &PostgresDeploymentRepository,
    after: Uuid,
    limit: i64,
) -> Result<Vec<Uuid>, DeploymentError> {
    sqlx::query_scalar("SELECT d.id FROM deployments d JOIN platforms p ON p.id=d.platformid
        WHERE d.id>$1 AND d.controlstate='Idle' AND p.status='Online' AND p.platformdescriptor->>'$type'='Docker'
          AND d.spec->>'UpdateBehavior' IN ('Notify','AutoDeploy') AND d.spec->'Image'->>'$type'='External'
          AND CASE WHEN d.adoptedcontainerid IS NULL THEN COALESCE(d.spec->'Image'->>'ResolvedDigest','')<>''
                ELSE adopted_container_linked(d) END
          AND position('@' in COALESCE(d.spec->'Image'->>'ImageTag',''))=0 ORDER BY d.id LIMIT $2")
        .bind(after).bind(limit.clamp(1,100)).fetch_all(&store.pool).await.map_err(storage)
}

impl PostgresDeploymentRepository {
    pub(super) fn begin_update_check_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        expected: &'a citadel_deployments::Deployment,
    ) -> BoxFuture<'a, Result<citadel_deployments::DeploymentUpdateCheck, DeploymentError>> {
        Box::pin(updates::begin(self, actor, administrator, expected))
    }
    pub(super) fn complete_update_check_impl<'a>(
        &'a self,
        claim: &'a citadel_deployments::DeploymentUpdateCheck,
        state: Option<&'a AutoUpdateState>,
    ) -> BoxFuture<'a, Result<i64, DeploymentError>> {
        Box::pin(updates::finish(self, claim, state))
    }
    pub(super) fn recover_update_checks_impl(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, DeploymentError>> {
        Box::pin(updates::recover(self, started_before, limit))
    }
    pub(super) fn scheduled_update_candidates_impl(
        &self,
        after: Uuid,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, DeploymentError>> {
        Box::pin(updates::candidates(self, after, limit))
    }
}
