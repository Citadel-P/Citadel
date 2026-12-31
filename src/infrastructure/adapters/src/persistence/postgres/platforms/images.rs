//! Registry credentials and image mutation claims/projections.
use citadel_platforms::{
    RuntimeCapabilityError, RuntimeErrorKind, RuntimeImageSummary, image_mutations::*,
};
use futures_util::future::BoxFuture;

use sqlx::{PgPool, Row};
use uuid::Uuid;
// Call inside the image mutation transaction, after locking the Platform row.
// Aggregate once and avoid a new row version when only image metadata changed.
pub(super) const REFRESH_IMAGE_COUNT_SQL: &str = "
UPDATE platforms p SET imagecount=inventory.count
FROM (SELECT count(*) AS count FROM images WHERE platformid=$1) inventory
WHERE p.id=$1 AND p.imagecount IS DISTINCT FROM inventory.count
";

pub struct PostgresImageMutationStore(
    pub PgPool,
    pub Option<std::sync::Arc<citadel_credentials::CredentialService>>,
);
impl ImageMutationStore for PostgresImageMutationStore {
    fn prepare_pull<'a>(
        &'a self,
        registry: Option<Uuid>,
        reference: &'a str,
    ) -> BoxFuture<'a, Result<PreparedImagePull, RuntimeCapabilityError>> {
        Box::pin(prepare(&self.0, registry, reference, self.1.as_deref()))
    }
    fn begin_pull<'a>(
        &'a self,
        id: Uuid,
        actor: Uuid,
        platform: Uuid,
        reference: &'a str,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move {
            sqlx::query("INSERT INTO operationreceipts(id,actorid,kind,targetid,platformid,name) VALUES($1,$2,'Pull',$3,$3,$4)")
                .bind(format!("pull-{id}")).bind(actor).bind(platform).bind(reference).execute(&self.0).await.map_err(db)?;
            Ok(())
        })
    }
    fn end_failed_pull(
        &self,
        id: Uuid,
        uncertain: bool,
    ) -> BoxFuture<'_, Result<(), RuntimeCapabilityError>> {
        Box::pin(async move {
            // A lost commit acknowledgement must not overwrite registered inventory.
            sqlx::query("UPDATE operationreceipts SET status=$2,finishedat=clock_timestamp() WHERE id=$1 AND status='Running'")
                .bind(format!("pull-{id}")).bind(if uncertain {"Unconfirmed"} else {"Failed"}).execute(&self.0).await.map_err(db)?;
            Ok(())
        })
    }
    fn persist_observed_pull<'a>(
        &'a self,
        operation: Option<Uuid>,
        platform: Uuid,
        registry: Option<Uuid>,
        image: &'a RuntimeImageSummary,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(persist(&self.0, operation, platform, registry, image))
    }
    fn claim_deletion<'a>(
        &'a self,
        platform: Uuid,
        ids: &'a [String],
        force: bool,
        reviews: &'a [citadel_platforms::image_usage::ImageDeletionReview],
    ) -> BoxFuture<'a, Result<ImageDeletionClaim, RuntimeCapabilityError>> {
        Box::pin(claim_deletion(&self.0, platform, ids, force, reviews))
    }
    fn complete_deletion<'a>(
        &'a self,
        platform: Uuid,
        claim: &'a ImageDeletionClaim,
        observed: Option<&'a ImageDeletionObservation>,
    ) -> BoxFuture<'a, Result<(), RuntimeCapabilityError>> {
        Box::pin(complete_deletion(&self.0, platform, claim, observed))
    }
}
async fn claim_deletion(
    pool: &PgPool,
    platform_id: Uuid,
    ids: &[String],
    force: bool,
    reviews: &[citadel_platforms::image_usage::ImageDeletionReview],
) -> Result<ImageDeletionClaim, RuntimeCapabilityError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    let rows = sqlx::query("SELECT id,dockerimageid,controlstate,controlstartedat,rowversion FROM images WHERE platformid=$1 AND dockerimageid=ANY($2) ORDER BY id FOR UPDATE")
        .bind(platform_id).bind(ids).fetch_all(&mut *tx).await.map_err(storage)?;
    if rows.len() != ids.len() {
        return Err(error(
            RuntimeErrorKind::NotFound,
            "One or more images were not found on this Platform.",
        ));
    }
    if !reviews.is_empty()
        && (reviews.len() != ids.len()
            || rows.iter().any(|row| {
                !reviews.iter().any(|review| {
                    review.docker_image_id == row.get::<String, _>("dockerimageid")
                        && review.row_version == row.get::<i64, _>("rowversion")
                })
            }))
    {
        return Err(error(
            RuntimeErrorKind::Conflict,
            "Image inventory changed after review. Review deletion again.",
        ));
    }
    if !force {
        // Local-image configuration writes take a SHARE lock on the same image
        // before saving. The row lock above closes both admission race orderings.
        let dependency: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM deployments d JOIN images i ON i.platformid=d.platformid AND (COALESCE(d.spec->'Image'->>'ImageId',d.spec->'image'->>'imageId')=i.dockerimageid OR translate(replace(lower(COALESCE(d.spec->'Image'->>'ImageId',d.spec->'image'->>'imageId')),'urn:uuid:',''),'{}-','')=replace(i.id::text,'-','')) WHERE i.platformid=$1 AND i.dockerimageid=ANY($2) AND COALESCE(d.spec->'Image'->>'$type',d.spec->'image'->>'$type')='Local')")
            .bind(platform_id).bind(ids).fetch_one(&mut *tx).await.map_err(storage)?;
        if dependency {
            return Err(error(
                RuntimeErrorKind::Conflict,
                "A saved Local image dependency prevents deletion.",
            ));
        }
    }
    let started = chrono::Utc::now().timestamp_millis();
    // A prior process can die mid-operation. Expired claims are released only
    // for an explicit new request, never by replaying a destructive command.
    if rows.iter().any(|row| {
        row.get::<Option<String>, _>("controlstate").as_deref() == Some("Processing")
            && row
                .get::<Option<i64>, _>("controlstartedat")
                .is_none_or(|at| at > started - 300_000)
    }) {
        return Err(error(
            RuntimeErrorKind::Conflict,
            "An Image is already processing another operation.",
        ));
    }
    let claimed: Vec<Uuid> = rows.iter().map(|row| row.get("id")).collect();
    sqlx::query("UPDATE images SET controlstate='Processing',controlstartedat=$2,rowversion=rowversion+1 WHERE id=ANY($1)")
        .bind(&claimed).bind(started).execute(&mut *tx).await.map_err(storage)?;
    tx.commit().await.map_err(storage)?;

    Ok(ImageDeletionClaim {
        ids: claimed,
        started,
        versions: rows
            .iter()
            .map(|row| row.get::<i64, _>("rowversion") + 1)
            .collect(),
    })
}
async fn complete_deletion(
    pool: &PgPool,
    platform_id: Uuid,
    claim: &ImageDeletionClaim,
    observed: Option<&ImageDeletionObservation>,
) -> Result<(), RuntimeCapabilityError> {
    let write = citadel_platforms::jobs::ProjectionWrite::begin(
        platform_id,
        None,
        citadel_platforms::jobs::ProjectionKind::Images,
    )
    .await;
    let mut tx = pool.begin().await.map_err(storage)?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR NO KEY UPDATE")
        .bind(platform_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?;
    if let Some(observed) = observed.filter(|observed| observed.generation.matches(&write)) {
        let remaining: Vec<_> = observed
            .images
            .iter()
            .map(|image| image.id.as_str())
            .collect();
        sqlx::query("DELETE FROM images USING unnest($1::uuid[], $4::bigint[]) AS claimed(id, version) WHERE images.id=claimed.id AND images.rowversion=claimed.version AND controlstartedat=$2 AND NOT (dockerimageid=ANY($3))")
            .bind(&claim.ids).bind(claim.started).bind(&remaining).bind(&claim.versions).execute(&mut *tx).await.map_err(storage)?;
    }
    sqlx::query("UPDATE images SET controlstate='Idle',controlstartedat=NULL,rowversion=rowversion+1 WHERE id=ANY($1) AND controlstartedat=$2")
        .bind(&claim.ids).bind(claim.started).execute(&mut *tx).await.map_err(storage)?;
    sqlx::query(REFRESH_IMAGE_COUNT_SQL)
        .bind(platform_id)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    tx.commit().await.map_err(storage)?;
    write.committed();
    Ok(())
}
pub async fn prepare(
    pool: &PgPool,
    id: Option<Uuid>,
    reference: &str,
    credentials: Option<&citadel_credentials::CredentialService>,
) -> Result<PreparedImagePull, RuntimeCapabilityError> {
    let mut reference = normalize_reference(reference)?;
    let Some(id) = id else {
        return Ok((reference, None));
    };
    let registry = super::super::registries::pull_configuration::load(pool, id)
        .await
        .map_err(db)?
        .ok_or_else(|| error(RuntimeErrorKind::NotFound, "Registry not found."))?;
    if registry.status == "Disabled" {
        return Err(error(RuntimeErrorKind::Conflict, "Registry is disabled."));
    }
    reference = crate::connectors::registries::credentials::qualify(&registry, &reference)
        .map_err(failure)?;
    let auth = crate::connectors::registries::credentials::registry_auth(
        &registry,
        credentials,
        &reference,
    )
    .await
    .map_err(failure)?;
    Ok((reference, auth))
}

fn normalize_reference(reference: &str) -> Result<String, RuntimeCapabilityError> {
    // Tags are case-sensitive. Preserve the requested reference; Docker validates
    // repository syntax instead of silently pulling a different tag.
    let reference = reference.trim().to_owned();
    if reference.is_empty()
        || reference.len() > 2048
        || reference.chars().any(char::is_whitespace)
        || reference.chars().any(char::is_control)
    {
        return Err(error(
            RuntimeErrorKind::InvalidRequest,
            "A valid image reference is required.",
        ));
    }
    Ok(citadel_platforms::image_reference::with_default_tag(
        reference,
    ))
}

pub async fn persist(
    pool: &PgPool,
    operation: Option<Uuid>,
    platform: Uuid,
    registry: Option<Uuid>,
    image: &RuntimeImageSummary,
) -> Result<(), RuntimeCapabilityError> {
    let write = citadel_platforms::jobs::ProjectionWrite::begin(
        platform,
        None,
        citadel_platforms::jobs::ProjectionKind::Images,
    )
    .await;
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    sqlx::query("SELECT id FROM platforms WHERE id=$1 FOR NO KEY UPDATE")
        .bind(platform)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or_else(|| {
            error(
                RuntimeErrorKind::NotFound,
                "Platform was removed during image pull.",
            )
        })?;
    // Docker moves tags on pull, but preserves the former image content. Update
    // both projections atomically so list/detail do not show the tag twice.
    sqlx::query("WITH moved AS (SELECT i.id,(SELECT COALESCE(jsonb_agg(tag), '[]'::jsonb) FROM jsonb_array_elements_text(i.tags::jsonb) tag WHERE NOT (tag=ANY($3))) tags FROM images i WHERE i.platformid=$1 AND i.dockerimageid<>$2 AND i.tags::jsonb ?| $3) UPDATE images i SET tags=moved.tags,name=COALESCE(moved.tags->>0,i.dockerimageid),updatedat=now(),rowversion=rowversion+1 FROM moved WHERE i.id=moved.id")
        .bind(platform).bind(&image.id).bind(&image.repo_tags).execute(&mut *tx).await.map_err(db)?;
    sqlx::query("INSERT INTO images(id,containers,createdat,dockerimageid,name,platformid,registryid,size,tags,controlstate) VALUES($1,$2,to_timestamp($3),$4,$5,$6,$7,$8,$9,'Idle') ON CONFLICT(dockerimageid,platformid) DO UPDATE SET nextupdatecheck='-infinity',checkrevision=images.checkrevision+1,containers=EXCLUDED.containers,name=EXCLUDED.name,registryid=EXCLUDED.registryid,size=EXCLUDED.size,tags=EXCLUDED.tags,updatedat=now(),rowversion=images.rowversion+1")
        .bind(Uuid::now_v7()).bind(i32::try_from(image.containers).unwrap_or(i32::MAX)).bind(image.created as f64).bind(&image.id).bind(image.repo_tags.first().unwrap_or(&image.id)).bind(platform).bind(registry).bind(image.size as f64).bind(serde_json::json!(image.repo_tags)).execute(&mut *tx).await.map_err(db)?;
    sqlx::query(REFRESH_IMAGE_COUNT_SQL)
        .bind(platform)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    // Even a pull that keeps the same image ID supersedes cached comparisons.
    // Retain the attempt fence so a check started before this pull cannot restore
    // the old result. A null lastAttemptAt makes the background check due now.
    sqlx::query("UPDATE imageupdateobservations o SET attemptedat=clock_timestamp(),result=jsonb_build_object('reference',o.reference,'registryId',o.result->'registryId','status','NotChecked','reason','Image was pulled. A fresh update check is pending.','isStale',false) FROM images i WHERE o.imageid=i.id AND i.platformid=$1 AND i.dockerimageid=$2")
        .bind(platform).bind(&image.id).execute(&mut *tx).await.map_err(db)?;
    if let Some(id) = operation {
        let saved=sqlx::query("UPDATE operationreceipts SET status='Succeeded',finishedat=clock_timestamp() WHERE id=$1 AND platformid=$2 AND status='Running'")
            .bind(format!("pull-{id}")).bind(platform).execute(&mut *tx).await.map_err(db)?;
        if saved.rows_affected() != 1 {
            return Err(failure("Image pull receipt is unavailable."));
        }
    }
    tx.commit().await.map_err(db)?;
    write.committed();
    Ok(())
}
fn error(kind: RuntimeErrorKind, message: &str) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(kind, message, false)
}
fn storage(error: sqlx::Error) -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(RuntimeErrorKind::Remote, error.to_string(), false)
}

fn db(error: sqlx::Error) -> RuntimeCapabilityError {
    storage(error)
}
fn failure(message: &str) -> RuntimeCapabilityError {
    error(RuntimeErrorKind::Remote, message)
}
#[cfg(test)]
mod reference_tests {
    use super::*;

    #[tokio::test]
    async fn input_validation_precedes_storage_and_storage_errors_remain_internal() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://unused@localhost/unused")
            .unwrap();
        pool.close().await;
        let (reference, auth) = prepare(&pool, None, "ghcr.io/team/app:ReleaseA", None)
            .await
            .unwrap();
        assert_eq!(reference, "ghcr.io/team/app:ReleaseA");
        assert!(
            auth.is_none(),
            "anonymous pulls must not load stored credentials"
        );
        assert_eq!(
            prepare(&pool, Some(Uuid::now_v7()), "nginx bad", None)
                .await
                .unwrap_err()
                .kind,
            RuntimeErrorKind::InvalidRequest
        );
        assert_eq!(
            prepare(&pool, Some(Uuid::now_v7()), "nginx", None)
                .await
                .unwrap_err()
                .kind,
            RuntimeErrorKind::Remote
        );
    }

    #[test]
    fn pull_reference_preserves_case_sensitive_tags_and_defaults_only_untagged_images() {
        assert_eq!(
            normalize_reference(" nginx:ReleaseA ").unwrap(),
            "nginx:ReleaseA"
        );
        assert_eq!(
            normalize_reference("localhost:5000/nginx").unwrap(),
            "localhost:5000/nginx:latest"
        );
        assert_eq!(
            normalize_reference("nginx@sha256:abcdef").unwrap(),
            "nginx@sha256:abcdef"
        );
        assert_eq!(
            normalize_reference("nginx bad").unwrap_err().kind,
            RuntimeErrorKind::InvalidRequest
        );
    }
}
