use crate::persistence::postgres::protected_fields::seal_webhook;
use citadel_primitives::PatchField;
mod queries;

mod rows;

use rows::*;

mod persistence;

mod validation;

use persistence::*;

mod tag_links;

use crate::persistence::postgres::tags::TAG_SUMMARIES;

use tag_links::*;

use validation::*;

use chrono::Utc;

use citadel_activities::{ActivityEventInfo, GitRepositoryActivitySnapshot};

use citadel_primitives::{ActorId, ResourceType};

use citadel_git::{
    CreateGitRepository, GitRepository, GitRepositoryError, GitRepositoryMutationKind,
    GitRepositoryPatch, GitRepositoryPersistence, GitRepositorySyncMode,
};

use citadel_git::repositories::{validate_description, validate_name_identifier};

use citadel_tags::TaggableResourceType;

use futures_util::future::BoxFuture;

use serde_json::Value;

use sqlx::{AssertSqlSafe, PgPool, Postgres, Row, Transaction, postgres::PgRow};

use uuid::Uuid;

impl GitRepositoryPersistence for PostgresGitRepositoryPersistence {
    fn list_git_repositories<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        tag_names: &'a [String],
        owner: Option<Uuid>,
    ) -> BoxFuture<'a, Result<Vec<GitRepository>, GitRepositoryError>> {
        Box::pin(async move {
            let query = queries::authorized_list(tag_names, owner.is_some());
            let mut query = sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(actor_id.value())
                .bind(ResourceType::GitRepository as i32)
                .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
                .bind(administrator)
                .bind(TaggableResourceType::GitRepository.as_database_str());
            if !tag_names.is_empty() {
                query = query.bind(tag_names);
            }
            if let Some(owner) = owner {
                query = query.bind(owner);
            }
            query
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(|row| map_git_repository(self.webhook_protector.as_deref(), row))
                .collect()
        })
    }
    fn get_git_repository<'a>(
        &'a self,
        id: Uuid,
    ) -> BoxFuture<'a, Result<GitRepository, GitRepositoryError>> {
        Box::pin(async move {
            get_git_repository(self.webhook_protector.as_deref(), &self.pool, id).await
        })
    }
    fn create_git_repository<'a>(
        &'a self,
        actor_id: ActorId,
        repository: &'a CreateGitRepository,
    ) -> BoxFuture<'a, Result<GitRepository, GitRepositoryError>> {
        Box::pin(async move {
            let id = Uuid::now_v7();
            let now = Utc::now();
            let _guard=crate::persistence::postgres::identity::authorization_cache::AuthorizationCache::attach(&self.pool).read_fence().await;
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            if repository.credential_id.is_some() {
                crate::persistence::postgres::credentials::authorize_attachment(
                    &mut transaction,
                    actor_id,
                    citadel_primitives::ResourceType::GitRepository,
                    id,
                )
                .await
                .map_err(|_| GitRepositoryError::NotFound)?;
            }
            validate_tag_ids(&mut transaction, &repository.tag_ids).await?;
            validate_credential(
                self.protector.as_deref(),
                &mut transaction,
                actor_id,
                repository.credential_id,
                &repository.url,
            )
            .await?;
            sqlx::query(
                r#"
INSERT INTO gitrepositories (
    id, name, description, url, defaultbranch, credentialid, status,
    createdat, createdbyactorid, rowversion, controlstate, controltriggeredby,
    syncmode, syncintervalminutes, webhook, onclone, onpull)
VALUES ($1,$2,$3,$4,$5,$6,'Pending',$7,$8,0,'Queued',$8,$9,$10,$11,$12,$13)
"#,
            )
            .bind(id)
            .bind(&repository.name)
            .bind(repository.description.as_deref())
            .bind(&repository.url)
            .bind(&repository.default_branch)
            .bind(repository.credential_id)
            .bind(now)
            .bind(actor_id.value())
            .bind(repository.sync_mode.as_database_str())
            .bind(repository.sync_interval_minutes)
            .bind(
                seal_webhook(
                    self.webhook_protector.as_deref(),
                    repository.webhook.as_ref(),
                )
                .map_err(storage)?,
            )
            .bind(serialize_optional(&repository.on_clone)?)
            .bind(serialize_optional(&repository.on_pull)?)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO gitrepositoryrefs(id,gitrepositoryid,branch,resolvedcommitsha,status,lasterror,lastsyncedat) VALUES($1,$2,$3,NULL,'Pending',NULL,$4)",
            )
            .bind(Uuid::now_v7())
            .bind(id)
            .bind(&repository.default_branch)
            .bind(now)
            .execute(&mut *transaction)
            .await
            .map_err(storage)?;
            insert_resource_tags(
                &mut transaction,
                actor_id,
                TaggableResourceType::GitRepository,
                id,
                &repository.tag_ids,
            )
            .await?;
            association_event(&mut transaction, actor_id, None, repository.credential_id).await?;
            let created = get_git_repository_tx(
                self.webhook_protector.as_deref(),
                &mut transaction,
                id,
                false,
            )
            .await?;
            insert_git_activity(
                &mut transaction,
                actor_id,
                id,
                &repository.name,
                ActivityEventInfo::git_repo_created(git_snapshot(&created)?),
            )
            .await?;
            transaction.commit().await.map_err(storage)?;
            get_git_repository(self.webhook_protector.as_deref(), &self.pool, id).await
        })
    }
    fn update_git_repository<'a>(
        &'a self,
        actor_id: ActorId,
        id: Uuid,
        patch: &'a GitRepositoryPatch,
        kind: GitRepositoryMutationKind,
    ) -> BoxFuture<'a, Result<GitRepository, GitRepositoryError>> {
        Box::pin(async move {
            let _guard=crate::persistence::postgres::identity::authorization_cache::AuthorizationCache::attach(&self.pool).read_fence().await;
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            let old = get_git_repository_tx(
                self.webhook_protector.as_deref(),
                &mut transaction,
                id,
                true,
            )
            .await?;
            let mut updated = CreateGitRepository {
                name: patch.name.clone().unwrap_or_else(|| old.name.clone()),
                description: patch.description.merge_optional(old.description.as_ref()),
                url: patch.url.clone().unwrap_or_else(|| old.url.clone()),
                default_branch: patch
                    .default_branch
                    .clone()
                    .unwrap_or_else(|| old.default_branch.clone()),
                credential_id: patch
                    .credential_id
                    .merge_optional(old.credential_id.as_ref()),
                sync_mode: patch.sync_mode.unwrap_or(old.sync_mode),
                sync_interval_minutes: patch
                    .sync_interval_minutes
                    .merge_optional(old.sync_interval_minutes.as_ref()),
                webhook: match &patch.webhook {
                    PatchField::Missing => old.webhook.clone(),
                    PatchField::Null => None,
                    PatchField::Value(patch) => {
                        Some(patch.clone().apply(old.webhook.clone().unwrap_or_default()))
                    }
                },
                on_clone: patch.on_clone.merge_optional(old.on_clone.as_ref()),
                on_pull: patch.on_pull.merge_optional(old.on_pull.as_ref()),
                tag_ids: patch
                    .tag_ids
                    .clone()
                    .unwrap_or_else(|| old.tags.iter().map(|tag| tag.id).collect()),
            };
            match kind {
                GitRepositoryMutationKind::Update => updated.validate()?,
                GitRepositoryMutationKind::Metadata => {
                    validate_description(updated.description.as_deref())?;
                }
                GitRepositoryMutationKind::Rename => {
                    validate_name_identifier(&updated.name, "Git repository")?;
                    updated.name = updated.name.trim().to_owned();
                }
            }
            if patch.row_version.is_some_and(|v| v != old.row_version)
                || (old.url != updated.url || !matches!(patch.credential_id, PatchField::Missing))
                    && patch.row_version.is_none()
            {
                return Err(GitRepositoryError::Conflict(
                    "Repository changed. Reload and retry.".into(),
                ));
            }
            if matches!(patch.credential_id, PatchField::Missing)
                && old.credential_id.is_some()
                && old.url != updated.url
            {
                return Err(GitRepositoryError::Validation(
                    "Select authentication for the changed URL.".into(),
                ));
            }
            if old.url != updated.url || !matches!(patch.credential_id, PatchField::Missing) {
                crate::persistence::postgres::credentials::authorize_attachment(
                    &mut transaction,
                    actor_id,
                    citadel_primitives::ResourceType::GitRepository,
                    id,
                )
                .await
                .map_err(|_| GitRepositoryError::NotFound)?;
                validate_credential(
                    self.protector.as_deref(),
                    &mut transaction,
                    actor_id,
                    updated.credential_id,
                    &updated.url,
                )
                .await?;
            }
            association_event(
                &mut transaction,
                actor_id,
                old.credential_id,
                updated.credential_id,
            )
            .await?;
            if patch.tag_ids.is_some() {
                validate_tag_ids(&mut transaction, &updated.tag_ids).await?;
            }
            let association_changed =
                old.url != updated.url || old.credential_id != updated.credential_id;
            let source_changed =
                association_changed || old.default_branch != updated.default_branch;
            if source_changed || old.on_clone != updated.on_clone || old.on_pull != updated.on_pull
            {
                ensure_not_syncing(&mut transaction, &[id]).await?;
            }
            let affected = sqlx::query(
                "UPDATE gitrepositories SET name=$2, description=$3, url=$4, defaultbranch=$5, credentialid=$6, syncmode=$7, syncintervalminutes=$8, webhook=$9, onclone=$10, onpull=$11, status=CASE WHEN $12 THEN 'Pending' ELSE status END, controlstate=CASE WHEN $12 AND controlstate<>'Processing' THEN 'Queued' ELSE controlstate END, controltriggeredby=CASE WHEN $12 THEN $13 ELSE controltriggeredby END, controlstartedat=CASE WHEN $12 AND controlstate<>'Processing' THEN NULL ELSE controlstartedat END, rowversion=rowversion+1 WHERE id=$1",
            )
            .bind(id).bind(&updated.name).bind(updated.description.as_deref()).bind(&updated.url).bind(&updated.default_branch).bind(updated.credential_id)
            .bind(updated.sync_mode.as_database_str()).bind(updated.sync_interval_minutes)
            .bind(seal_webhook(self.webhook_protector.as_deref(), updated.webhook.as_ref()).map_err(storage)?).bind(serialize_optional(&updated.on_clone)?).bind(serialize_optional(&updated.on_pull)?).bind(source_changed).bind(actor_id.value())
            .execute(&mut *transaction).await.map_err(database_error)?.rows_affected();
            exactly_one(affected)?;
            if source_changed {
                refresh_source(&mut transaction, id, &updated, association_changed).await?;
            }
            if patch.tag_ids.is_some() {
                replace_resource_tags_tx(
                    &mut transaction,
                    actor_id,
                    TaggableResourceType::GitRepository,
                    id,
                    &updated.tag_ids,
                )
                .await?;
            }
            if kind != GitRepositoryMutationKind::Metadata {
                let updated_view = get_git_repository_tx(
                    self.webhook_protector.as_deref(),
                    &mut transaction,
                    id,
                    false,
                )
                .await?;
                let info = if kind == GitRepositoryMutationKind::Rename {
                    ActivityEventInfo::git_repo_renamed(old.name.clone(), updated.name.clone())
                } else {
                    ActivityEventInfo::git_repo_updated(
                        git_snapshot(&old)?,
                        git_snapshot(&updated_view)?,
                    )
                };
                insert_git_activity(&mut transaction, actor_id, id, &updated.name, info).await?;
            }
            transaction.commit().await.map_err(storage)?;
            get_git_repository(self.webhook_protector.as_deref(), &self.pool, id).await
        })
    }
    fn delete_git_repositories<'a>(
        &'a self,
        actor_id: ActorId,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<(), GitRepositoryError>> {
        Box::pin(async move {
            let ids = unique_ids(ids);
            if ids.is_empty() {
                return Err(GitRepositoryError::Validation(
                    "Ids must not be empty.".into(),
                ));
            }
            let _guard=crate::persistence::postgres::identity::authorization_cache::AuthorizationCache::attach(&self.pool).read_fence().await;
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            let rows =
                load_git_repositories_tx(self.webhook_protector.as_deref(), &mut transaction, &ids)
                    .await?;
            if rows.len() != ids.len() {
                return Err(GitRepositoryError::NotFound);
            }
            ensure_not_syncing(&mut transaction, &ids).await?;
            sqlx::query("DELETE FROM gitrepositories WHERE id = ANY($1::uuid[])")
                .bind(&ids)
                .execute(&mut *transaction)
                .await
                .map_err(database_error)?;
            for repository in rows {
                association_event(&mut transaction, actor_id, repository.credential_id, None)
                    .await?;
                insert_git_activity(
                    &mut transaction,
                    actor_id,
                    repository.id,
                    &repository.name,
                    ActivityEventInfo::git_repo_deleted(git_snapshot(&repository)?),
                )
                .await?;
            }
            transaction.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}

const LATEST_GIT_ACTIVITY: &str = r#"
(
    SELECT jsonb_build_object(
        'id', event.id,
        'resourceType', event.resourcetype,
        'eventType', event.eventtype,
        'status', event.status,
        'info', event.info::jsonb,
        'createdAt', event.createdat)
    FROM activityevents event
    WHERE event.resourceid = resource.id
      AND event.resourcetype = 'GitRepository'
      AND event.eventtype NOT IN ('GitRepoUpdated', 'GitRepoRenamed')
    ORDER BY event.createdat DESC, event.id DESC
    LIMIT 1
) AS latest_activity
"#;

#[derive(Clone)]
pub struct PostgresGitRepositoryPersistence {
    webhook_protector: Option<std::sync::Arc<dyn citadel_identity::SecretProtector>>,
    protector: Option<std::sync::Arc<dyn citadel_credentials::CredentialProtector>>,
    pool: PgPool,
}

impl PostgresGitRepositoryPersistence {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            webhook_protector: None,
            protector: None,
        }
    }
    pub fn with_protector<P>(mut self, protector: std::sync::Arc<P>) -> Self
    where
        P: citadel_credentials::CredentialProtector + citadel_identity::SecretProtector + 'static,
    {
        self.webhook_protector = Some(protector.clone());
        self.protector = Some(protector);
        self
    }
}

// The unique (gitrepositoryid, branch) index bounds this lookup to one ref.
const SYNC_STATUS: &str = r#"
(SELECT jsonb_build_object('status', reference.status, 'lastSyncedAt', reference.lastsyncedat)
 FROM gitrepositoryrefs reference
 WHERE reference.gitrepositoryid=resource.id AND reference.branch=resource.defaultbranch) AS sync_status
"#;

// Hold the repository row lock before calling this, as the sync worker does.
async fn ensure_not_syncing(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ids: &[Uuid],
) -> Result<(), GitRepositoryError> {
    let syncing: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM gitrepositoryrefs WHERE gitrepositoryid=ANY($1::uuid[]) AND status='Syncing')
        OR EXISTS(SELECT FROM workflowstepclaims WHERE kind='GitSync' AND outcome IS NULL AND targetid=ANY($1::uuid[]))")
        .bind(ids).fetch_one(&mut **transaction).await.map_err(database_error)?;
    if syncing {
        return Err(GitRepositoryError::Conflict("Wait for repository synchronization to finish before changing its source or hooks, or deleting it.".into()));
    }
    Ok(())
}
