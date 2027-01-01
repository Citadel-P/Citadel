use super::*;
use crate::persistence::postgres::protected_fields::seal_webhook;

impl PostgresBuildRepository {
    pub(super) fn project_permissions_impl<'a>(
        &'a self,
        actor: ActorId,
        ids: &'a [Uuid],
    ) -> BoxFuture<
        'a,
        Result<
            std::collections::BTreeMap<Uuid, citadel_primitives::EffectivePermission>,
            BuildError,
        >,
    > {
        Box::pin(async move {
            let grants = crate::persistence::postgres::identity::authorization_cache::AuthorizationCache::attach(&self.pool)
                .resources(&self.pool, actor, ResourceType::Build, ids).await.map_err(storage)?;
            Ok(grants
                .into_iter()
                .filter_map(|(id, grant)| {
                    let grant = grant?;
                    Some((
                        id,
                        citadel_primitives::EffectivePermission::Granted {
                            level: grant.level,
                            specifics: grant.specifics,
                        },
                    ))
                })
                .collect())
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn create_impl<'a>(
        &'a self,
        actor: ActorId,
        input: &'a BuildProjectConfiguration,
    ) -> BoxFuture<'a, Result<BuildProject, BuildError>> {
        Box::pin(async move {
            let id = Uuid::now_v7();
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            for secret in input.build_secrets.as_deref().unwrap_or(&[]) {
                // The create route authorizes Read on duplicate_source_id. Only
                // credentials actually referenced by that source may travel with it.
                if let Some(source) = input.duplicate_source_id {
                    let referenced: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM buildprojects, jsonb_array_elements(buildsecrets) item WHERE id=$1 AND (item->>'secretId')::uuid=$2)")
                        .bind(source).bind(secret.secret_id).fetch_one(&mut *transaction).await.map_err(storage)?;
                    if referenced {
                        crate::persistence::postgres::bindings::access::authorize_use(
                            &mut transaction,
                            secret.secret_id,
                            "Build",
                            source,
                            None,
                        )
                        .await
                        .map_err(|error| BuildError::Validation(error.to_string()))?;
                        crate::persistence::postgres::bindings::access::grant_consumer(
                            &mut transaction,
                            secret.secret_id,
                            "Build",
                            id,
                        )
                        .await
                        .map_err(|error| BuildError::Validation(error.to_string()))?;
                    }
                }
                crate::persistence::postgres::bindings::access::authorize_and_grant(
                    &mut transaction,
                    secret.secret_id,
                    "Build",
                    id,
                    Some(actor),
                )
                .await
                .map_err(|error| BuildError::Validation(error.to_string()))?;
            }
            let source = if let Some(source_id) = input.duplicate_source_id {
                let name: Option<String> = sqlx::query_scalar(
                    "SELECT name FROM buildprojects WHERE id=$1 AND archivedat IS NULL FOR SHARE",
                )
                .bind(source_id)
                .fetch_optional(&mut *transaction)
                .await
                .map_err(storage)?;
                Some(citadel_activities::ActivitySourceResource {
                    resource_id: source_id,
                    resource_name: name.ok_or(BuildError::NotFound)?,
                    resource_type: citadel_activities::ActivityResourceType::Build,
                })
            } else {
                None
            };

            sqlx::query("INSERT INTO buildprojects(id,name,normalizedname,description,enabled,gitrepositoryid,branch,contextpath,dockerfilepath,target,buildargs,buildsecrets,builderkind,platformid,buildagentpoolid,registryid,imagerepository,tagtemplates,webhook,timeoutseconds,retentionruncount,createdbyactorid,pushtoregistry) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23)")
                .bind(id).bind(&input.name).bind(input.name.to_uppercase()).bind(input.description.as_deref()).bind(input.enabled)
                .bind(input.git_repository_id).bind(input.branch.as_deref().unwrap_or("main")).bind(input.context_path.as_deref().unwrap_or("."))
                .bind(input.dockerfile_path.as_deref().unwrap_or("Dockerfile")).bind(input.target.as_deref())
                .bind(serde_json::to_value(input.build_args.as_deref().unwrap_or(&[])).map_err(storage)?)
                .bind(serde_json::to_value(input.build_secrets.as_deref().unwrap_or(&[])).map_err(storage)?)
                .bind(&input.builder_kind).bind(input.platform_id).bind(input.build_agent_pool_id).bind(input.registry_id)
                .bind(&input.image_repository).bind(serde_json::to_value(input.tag_templates.as_deref().unwrap_or(&[])).map_err(storage)?)
                .bind(seal_webhook(self.protector.as_deref(), input.webhook.as_ref()).map_err(storage)?).bind(input.timeout_seconds.unwrap_or(1800)).bind(input.retention_run_count.unwrap_or(20)).bind(actor.value()).bind(input.push_to_registry)
                .execute(&mut *transaction).await.map_err(database)?;
            resource_tags::insert(&mut transaction, "Build", id, &input.tag_ids, actor.value())
                .await
                .map_err(build_tag_error)?;
            let project = sqlx::query("SELECT * FROM buildprojects WHERE id=$1")
                .bind(id)
                .fetch_one(&mut *transaction)
                .await
                .map_err(storage)
                .and_then(|row| map_project(self.protector.as_deref(), row))?;
            record_project_activity(
                &mut transaction,
                &project,
                actor,
                citadel_activities::ActivityEventInfo::BuildCreated {
                    source,
                    build: project.snapshot(),
                },
            )
            .await?;
            transaction.commit().await.map_err(storage)?;
            self.get(id).await
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn list_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        tags: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<BuildProject>, BuildError>> {
        Box::pin(async move {
            let values = crate::persistence::postgres::authorization::tagged_workload_rows(
                &self.pool,
                actor,
                administrator,
                citadel_tags::TaggableResourceType::Build,
                "buildprojects resource WHERE resource.archivedat IS NULL",
                tags,
                None,
            )
            .await
            .map_err(storage)?
            .into_iter()
            .map(|row| map_project(self.protector.as_deref(), row))
            .collect::<Result<Vec<_>, _>>()?;
            if values.is_empty() {
                return Ok(values);
            }
            enrich_projects(&mut *self.pool.acquire().await.map_err(storage)?, values).await
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn get_impl<'a>(
        &'a self,
        id: Uuid,
        tags: &'a [String],
    ) -> BoxFuture<'a, Result<BuildProject, BuildError>> {
        Box::pin(async move {
            let predicate = if tags.is_empty() {
                ""
            } else {
                crate::persistence::postgres::authorization::OWNER_TAG_FILTER
            };
            let sql = format!(
                "SELECT * FROM buildprojects WHERE id=$1 AND archivedat IS NULL{predicate}"
            );
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str())).bind(id);
            if !tags.is_empty() {
                query = query.bind("Build").bind(tags);
            }
            let value = query
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .ok_or(BuildError::NotFound)
                .and_then(|row| map_project(self.protector.as_deref(), row))?;
            enrich_projects(
                &mut *self.pool.acquire().await.map_err(storage)?,
                vec![value],
            )
            .await?
            .pop()
            .ok_or(BuildError::NotFound)
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn update_impl<'a>(
        &'a self,
        current: &'a BuildProject,
        input: &'a BuildProjectConfiguration,
        actor: ActorId,
        metadata_only: bool,
    ) -> BoxFuture<'a, Result<BuildProject, BuildError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            for secret in input.build_secrets.as_deref().unwrap_or(&[]) {
                crate::persistence::postgres::bindings::access::authorize_and_grant(
                    &mut tx,
                    secret.secret_id,
                    "Build",
                    current.id,
                    Some(actor),
                )
                .await
                .map_err(|error| BuildError::Validation(error.to_string()))?;
            }
            let row = sqlx::query("UPDATE buildprojects SET name=$3,normalizedname=$4,description=$5,enabled=$6,gitrepositoryid=$7,branch=$8,contextpath=$9,dockerfilepath=$10,target=$11,buildargs=$12,buildsecrets=$13,builderkind=$14,platformid=$15,buildagentpoolid=$16,registryid=$17,imagerepository=$18,tagtemplates=$19,webhook=$20,timeoutseconds=$21,retentionruncount=$22,pushtoregistry=$23,updatedat=now(),rowversion=rowversion+1 WHERE id=$1 AND rowversion=$2 AND archivedat IS NULL AND controlstate='Idle' RETURNING *")
                .bind(current.id).bind(current.row_version).bind(&input.name).bind(input.name.to_uppercase()).bind(&input.description).bind(input.enabled)
                .bind(input.git_repository_id).bind(&input.branch).bind(&input.context_path).bind(&input.dockerfile_path).bind(&input.target)
                .bind(serde_json::to_value(input.build_args.as_deref().unwrap_or(&[])).map_err(storage)?)
                .bind(serde_json::to_value(input.build_secrets.as_deref().unwrap_or(&[])).map_err(storage)?)
                .bind(&input.builder_kind).bind(input.platform_id).bind(input.build_agent_pool_id).bind(input.registry_id).bind(&input.image_repository)
                .bind(serde_json::to_value(input.tag_templates.as_deref().unwrap_or(&[])).map_err(storage)?)
                .bind(seal_webhook(self.protector.as_deref(), input.webhook.as_ref()).map_err(storage)?).bind(input.timeout_seconds).bind(input.retention_run_count).bind(input.push_to_registry)
                .fetch_optional(&mut *tx).await.map_err(database)?.ok_or_else(|| BuildError::Conflict("Build was changed, archived or is processing. Reload before saving.".into()))?;
            let project = map_project(self.protector.as_deref(), row)?;
            let retained = input
                .build_secrets
                .iter()
                .flatten()
                .map(|s| s.secret_id)
                .collect::<Vec<_>>();
            crate::persistence::postgres::bindings::lifecycle::retain_consumers(
                &mut tx, actor, "Build", current.id, &retained,
            )
            .await
            .map_err(storage)?;
            if !metadata_only {
                let info = if current.name != project.name {
                    citadel_activities::ActivityEventInfo::BuildRenamed {
                        old_name: current.name.clone(),
                        new_name: project.name.clone(),
                    }
                } else {
                    citadel_activities::ActivityEventInfo::BuildUpdated {
                        old_build: current.snapshot(),
                        new_build: project.snapshot(),
                    }
                };
                record_project_activity(&mut tx, &project, actor, info).await?;
            }
            tx.commit().await.map_err(storage)?;
            self.get(project.id).await
        })
    }
}

impl PostgresBuildRepository {
    pub(super) fn archive_impl<'a>(
        &'a self,
        id: Uuid,
        actor: ActorId,
    ) -> BoxFuture<'a, Result<(), BuildError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let current = sqlx::query(
                "SELECT * FROM buildprojects WHERE id=$1 AND archivedat IS NULL FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(BuildError::NotFound)
            .and_then(|row| map_project(self.protector.as_deref(), row))?;
            if current.control_state != citadel_primitives::ResourceControlState::Idle {
                return Err(BuildError::Conflict("Build has an active Run.".into()));
            }
            sqlx::query("UPDATE buildprojects SET enabled=false,archivedat=now(),updatedat=now(),rowversion=rowversion+1 WHERE id=$1").bind(id).execute(&mut *tx).await.map_err(storage)?;
            record_project_activity(
                &mut tx,
                &current,
                actor,
                citadel_activities::ActivityEventInfo::BuildDeleted {
                    build: current.snapshot(),
                },
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
