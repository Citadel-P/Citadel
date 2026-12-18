use super::*;
use crate::persistence::postgres::activities::store::insert_activity as insert_typed_activity;
use citadel_activities::ActivityEvent;
use serde::Serialize;

pub(crate) fn unique_ids(ids: &[Uuid]) -> Vec<Uuid> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    ids
}
pub(crate) fn exactly_one(value: u64) -> Result<(), GitRepositoryError> {
    match value {
        1 => Ok(()),
        0 => Err(GitRepositoryError::NotFound),
        _ => Err(GitRepositoryError::Storage(
            "Mutation affected an unexpected number of rows.".into(),
        )),
    }
}
pub(crate) fn database_error(error: sqlx::Error) -> GitRepositoryError {
    if let sqlx::Error::Database(db) = &error {
        if db.code().as_deref() == Some("23505") {
            return GitRepositoryError::Conflict(
                "A resource with the same unique value already exists.".into(),
            );
        }
        if db.code().as_deref() == Some("23503") {
            return GitRepositoryError::Conflict("The resource is still in use.".into());
        }
    }
    storage(error)
}
pub(crate) fn storage(error: impl std::fmt::Display) -> GitRepositoryError {
    GitRepositoryError::Storage(error.to_string())
}
pub(crate) fn serialize_optional<T: Serialize>(
    value: &Option<T>,
) -> Result<Option<String>, GitRepositoryError> {
    value
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(storage)
}
pub(crate) fn deserialize_optional<T: serde::de::DeserializeOwned>(
    value: Option<String>,
) -> Result<Option<T>, GitRepositoryError> {
    value
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(storage)
}
pub(crate) async fn insert_git_activity(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
    name: &str,
    info: ActivityEventInfo,
) -> Result<(), GitRepositoryError> {
    let event =
        ActivityEvent::new_git_repository_event(id, name.to_owned(), actor, info, Utc::now())
            .map_err(|error| GitRepositoryError::Storage(error.to_string()))?;
    insert_typed_activity(tx, &event)
        .await
        .map_err(|error| GitRepositoryError::Storage(error.to_string()))
}
pub(crate) fn serialize_activity_value<T: Serialize>(
    value: Option<&T>,
) -> Result<Option<Value>, GitRepositoryError> {
    value.map(serde_json::to_value).transpose().map_err(storage)
}

pub(super) async fn refresh_source(
    transaction: &mut Transaction<'_, Postgres>,
    id: Uuid,
    updated: &CreateGitRepository,
    association_changed: bool,
) -> Result<(), GitRepositoryError> {
    if association_changed {
        // Ref rows are observations, not release history. Missing tracked
        // branches are due on the next poll. Keep independent requests
        // and hook failures that still need operator review.
        sqlx::query("DELETE FROM gitrepositoryrefs WHERE gitrepositoryid=$1
                    AND (status='Healthy' OR (status='Pending' AND buildassociationversion IS NOT NULL))")
                    .bind(id).execute(&mut **transaction).await.map_err(storage)?;
        sqlx::query(
            "UPDATE gitrepositoryrefs SET resolvedcommitsha=NULL,gitcheckrevision=gen_random_uuid()
                    WHERE gitrepositoryid=$1",
        )
        .bind(id)
        .execute(&mut **transaction)
        .await
        .map_err(storage)?;
    }

    let hooks = [&updated.on_clone, &updated.on_pull]
        .into_iter()
        .flatten()
        .any(|hook| !hook.commands.is_empty());
    let queued = sqlx::query(
                    r#"INSERT INTO gitrepositoryrefs(id,gitrepositoryid,branch,resolvedcommitsha,status,lasterror,lastsyncedat)
VALUES($1,$2,$3,NULL,'Pending',NULL,CURRENT_TIMESTAMP)
ON CONFLICT(gitrepositoryid,branch) DO UPDATE SET status='Pending',lasterror=NULL,synctrigger='Manual',buildassociationversion=NULL
WHERE NOT ($4 AND gitrepositoryrefs.status='Degraded')"#,
                )
                .bind(Uuid::now_v7())
                .bind(id)
                .bind(&updated.default_branch)
                .bind(hooks)
                .execute(&mut **transaction)
                .await
                .map_err(storage)?;
    if queued.rows_affected() == 0 {
        sqlx::query("UPDATE gitrepositories SET controlstate='Idle',status='Degraded',controltriggeredby=NULL
                        WHERE id=$1 AND NOT EXISTS(SELECT 1 FROM gitrepositoryrefs WHERE gitrepositoryid=$1 AND status='Pending')")
                        .bind(id).execute(&mut **transaction).await.map_err(storage)?;
    }
    sqlx::query("SELECT pg_notify('citadel_git_work','')")
        .execute(&mut **transaction)
        .await
        .map_err(storage)?;
    Ok(())
}
