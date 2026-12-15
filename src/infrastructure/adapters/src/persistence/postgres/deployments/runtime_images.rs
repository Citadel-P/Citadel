use citadel_deployments::{DeploymentError, ResolvedDeploymentBuild};
use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub(crate) async fn local_image(
    pool: &PgPool,
    platform_id: Uuid,
    id: Uuid,
) -> Result<String, DeploymentError> {
    sqlx::query_scalar::<_, String>(
        "SELECT dockerimageid FROM images WHERE id=$1 AND platformid=$2",
    )
    .bind(id)
    .bind(platform_id)
    .fetch_optional(pool)
    .await
    .map_err(storage)?
    .ok_or_else(|| {
        DeploymentError::Validation(
            "The selected local image is not available on this platform.".to_owned(),
        )
    })
}

pub(crate) async fn build_image(
    pool: &PgPool,
    build_project_id: Uuid,
    resolved_build_run_id: Option<Uuid>,
) -> Result<(Uuid, ResolvedDeploymentBuild), DeploymentError> {
    let row = sqlx::query(
            r#"SELECT (run.registrysnapshot->>'id')::uuid AS registryid,run.id,run.imagereferences,run.imagedigest
FROM buildprojects project
LEFT JOIN LATERAL (
    SELECT candidate.id,candidate.imagereferences,candidate.imagedigest,candidate.registrysnapshot
    FROM buildruns candidate
    WHERE candidate.buildprojectid=project.id
      AND candidate.status='Succeeded'
      AND candidate.registrysnapshot <> 'null'::jsonb
      AND ($2::uuid IS NULL OR candidate.id=$2)
    ORDER BY candidate.completedat DESC NULLS LAST,candidate.id DESC
    LIMIT 1
) run ON TRUE
WHERE project.id=$1 AND project.enabled AND project.archivedat IS NULL"#,
        )
        .bind(build_project_id)
        .bind(resolved_build_run_id)
        .fetch_optional(pool)
        .await
        .map_err(storage)?
        .ok_or_else(|| {
            DeploymentError::Validation(
                "The selected Build Project was not found or is disabled.".to_owned(),
            )
        })?;
    let build_run_id = row
        .try_get::<Option<Uuid>, _>("id")
        .map_err(storage)?
        .ok_or_else(|| {
            DeploymentError::Validation(match resolved_build_run_id {
                Some(id) => format!(
                    "Build Run {id} has no available published image. Check the saved build or publish a new image from this project."
                ),
                None => "No published image is available for this deployment. Enable Push to registry on the Build Project and run a successful build.".to_owned(),
            })
        })?;
    let references: Value = row.try_get("imagereferences").map_err(storage)?;
    let reference = references
        .as_array()
        .and_then(|values| values.first())
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            DeploymentError::Validation(
                "The selected Build Run has no deployable image reference.".to_owned(),
            )
        })?
        .to_owned();
    let build = ResolvedDeploymentBuild {
        image_reference: reference.clone(),
        digest: row.try_get("imagedigest").map_err(storage)?,
        build_run_id,
    };
    Ok((row.try_get("registryid").map_err(storage)?, build))
}
fn storage(error: sqlx::Error) -> DeploymentError {
    DeploymentError::Storage(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires a disposable CITADEL_WORKLOAD_DATABASE_URL"]
    async fn local_only_success_explains_how_to_publish_an_image() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap())
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TEMP TABLE buildprojects(id uuid, enabled bool, archivedat timestamptz);
            CREATE TEMP TABLE buildruns(id uuid,buildprojectid uuid,status text,registrysnapshot jsonb,completedat timestamptz,imagereferences jsonb,imagedigest text);
            INSERT INTO buildprojects VALUES(gen_random_uuid(),true,NULL);
            INSERT INTO buildruns SELECT gen_random_uuid(),id,'Succeeded','null',now(),jsonb_build_array('app:latest'),NULL FROM buildprojects")
            .execute(&pool).await.unwrap();
        let project = sqlx::query_scalar("SELECT id FROM buildprojects")
            .fetch_one(&pool)
            .await
            .unwrap();
        let error = build_image(&pool, project, None).await.unwrap_err();
        assert!(error.to_string().contains("Push to registry"));
        let pinned = Uuid::now_v7();
        let error = build_image(&pool, project, Some(pinned)).await.unwrap_err();
        assert!(error.to_string().contains(&pinned.to_string()));
        assert!(!error.to_string().contains("Push to registry"));
        sqlx::query("UPDATE buildprojects SET enabled=false")
            .execute(&pool)
            .await
            .unwrap();
        let error = build_image(&pool, project, None).await.unwrap_err();
        assert!(error.to_string().contains("disabled"));
        assert!(!error.to_string().contains("Push to registry"));
    }
}
