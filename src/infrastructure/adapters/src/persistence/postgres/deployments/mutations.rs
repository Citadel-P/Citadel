use super::*;
use citadel_primitives::AuthorizedResource;
impl PostgresDeploymentRepository {
    async fn save_import(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        spec: &DeploymentSpec,
    ) -> Result<(), DeploymentError> {
        if spec.environment_import.is_empty() {
            return Ok(());
        }
        ensure_access(
            tx,
            actor,
            administrator,
            id,
            citadel_deployments::permissions::WriteDeploymentBindings::REQUIREMENT,
        )
        .await?;
        super::super::bindings::import::save(
            tx,
            citadel_bindings::ResourceBindingScope::Deployment,
            id,
            &spec.environment_import,
            spec.config_files.as_deref().unwrap_or_default(),
            spec.environment_variables.as_deref().unwrap_or_default(),
            self.protector.as_deref(),
        )
        .await
        .map_err(|error| match error {
            citadel_bindings::BindingError::Conflict(message) => DeploymentError::Conflict(message),
            citadel_bindings::BindingError::Validation(message) => {
                DeploymentError::Validation(message)
            }
            _ => DeploymentError::Storage("Could not save imported bindings.".into()),
        })
    }
    pub(super) fn create_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        input: &'a CreateDeployment,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_deployments::Deployment>, DeploymentError>>
    {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let id = Uuid::now_v7();
            let mut input = input.clone();
            save_configs(&mut tx, id, &mut input.spec).await?;
            create_in_transaction(&mut tx, actor_id, administrator, id, &input).await?;
            self.save_import(&mut tx, actor_id, administrator, id, &input.spec)
                .await?;
            tx.commit().await.map_err(storage)?;
            get_authorized(&self.pool, actor_id, administrator, id).await
        })
    }

    pub(super) fn update_config_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        expected_row_version: i64,
        spec: &'a DeploymentSpec,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_deployments::Deployment>, DeploymentError>>
    {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor_id,
                administrator,
                id,
                WriteDeployment::REQUIREMENT,
            )
            .await?;
            let row = sqlx::query(
                "SELECT name,description,platformid,spec,controlstate,rowversion,adoptedcontainerid FROM deployments WHERE id=$1 FOR NO KEY UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(DeploymentError::NotFound)?;
            ensure_idle(&row)?;
            let platform_id: Uuid = row.try_get("platformid").map_err(storage)?;
            ensure_platform(&mut tx, actor_id, administrator, platform_id).await?;
            let adopted = row
                .try_get::<Option<String>, _>("adoptedcontainerid")
                .map_err(storage)?
                .is_some();
            let old_spec: Value = row.try_get("spec").map_err(storage)?;
            if row.try_get::<i64, _>("rowversion").map_err(storage)? != expected_row_version {
                return Err(DeploymentError::Conflict(
                    "The Deployment configuration changed while it was being updated.".to_owned(),
                ));
            }
            let previous = DeploymentSpec::from_storage_value(old_spec.clone())?;
            super::super::bindings::sops::associate_upload(
                &mut tx,
                actor_id,
                administrator,
                citadel_bindings::sops::SopsSource::Deployment(platform_id),
                Some((id, previous.sops.as_ref())),
                spec.sops.as_ref(),
            )
            .await
            .map_err(DeploymentError::from_sops)?;
            let image_changed = previous.image != spec.image;
            let reset_tracking = adopted && image_changed;
            if adopted
                && let DeploymentImageInfo::External { registry_id, .. } = &spec.image
                && (reset_tracking
                    || (previous.update_behavior != spec.update_behavior
                        && spec.update_behavior != citadel_deployments::UpdateBehavior::Disabled))
            {
                ensure_registry_read(&mut tx, actor_id, administrator, *registry_id).await?;
            }
            validate_image_references(&mut tx, platform_id, &spec.image).await?;
            let mut spec = spec.clone();
            if spec.config_files.is_none() {
                spec.config_files = previous.config_files;
            }
            save_configs(&mut tx, id, &mut spec).await?;
            let next_spec = spec.to_storage_value()?;
            sqlx::query("UPDATE deployments SET spec=$2,rowversion=rowversion+1,
                autoupdatestate_lastcheckedat=CASE WHEN $3 THEN '-infinity' ELSE autoupdatestate_lastcheckedat END,
                autoupdatestate_status=CASE WHEN $3 THEN 'Unknown' ELSE autoupdatestate_status END,
                autoupdatestate_currentdigest=CASE WHEN $3 THEN NULL ELSE autoupdatestate_currentdigest END,
                autoupdatestate_remotedigest=CASE WHEN $3 THEN NULL ELSE autoupdatestate_remotedigest END,
                autoupdatestate_imagedetails=CASE WHEN $4 THEN NULL ELSE autoupdatestate_imagedetails END,
                autoupdatestate_lasterror=CASE WHEN $3 THEN NULL ELSE autoupdatestate_lasterror END WHERE id=$1")
                .bind(id)
                .bind(&next_spec)
                .bind(reset_tracking)
                .bind(image_changed)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            let name: String = row.try_get("name").map_err(storage)?;
            let description: Option<String> = row.try_get("description").map_err(storage)?;
            insert_deployment_activity(
                &mut tx,
                id,
                &name,
                platform_id,
                actor_id,
                ActivityEventInfo::deployment_updated(
                    snapshot(id, &name, platform_id, description.clone(), old_spec),
                    snapshot(id, &name, platform_id, description, next_spec),
                ),
                Utc::now(),
            )
            .await?;
            self.save_import(&mut tx, actor_id, administrator, id, &spec)
                .await?;
            tx.commit().await.map_err(storage)?;
            get_authorized(&self.pool, actor_id, administrator, id).await
        })
    }

    pub(super) fn update_metadata_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        input: &'a UpdateDeploymentMetadata,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_deployments::Deployment>, DeploymentError>>
    {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor_id,
                administrator,
                id,
                WriteDeployment::REQUIREMENT,
            )
            .await?;
            let row = sqlx::query(
                "SELECT name,description,platformid,spec,controlstate FROM deployments WHERE id=$1 FOR NO KEY UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(DeploymentError::NotFound)?;
            ensure_idle(&row)?;
            let old_description: Option<String> = row.try_get("description").map_err(storage)?;
            let next_description = match &input.description {
                PatchField::Missing => old_description.clone(),
                PatchField::Value(value) => Some(value.clone()),
                PatchField::Null => None,
            };
            sqlx::query(
                "UPDATE deployments SET description=$2,rowversion=rowversion+1 WHERE id=$1",
            )
            .bind(id)
            .bind(&next_description)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            let name: String = row.try_get("name").map_err(storage)?;
            let platform_id: Uuid = row.try_get("platformid").map_err(storage)?;
            let spec: Value = row.try_get("spec").map_err(storage)?;
            insert_deployment_activity(
                &mut tx,
                id,
                &name,
                platform_id,
                actor_id,
                ActivityEventInfo::deployment_updated(
                    snapshot(id, &name, platform_id, old_description, spec.clone()),
                    snapshot(id, &name, platform_id, next_description, spec),
                ),
                Utc::now(),
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            get_authorized(&self.pool, actor_id, administrator, id).await
        })
    }

    pub(super) fn rename_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        name: &'a str,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_deployments::Deployment>, DeploymentError>>
    {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor_id,
                administrator,
                id,
                WriteDeployment::REQUIREMENT,
            )
            .await?;
            let row = sqlx::query(
                "SELECT name,platformid,controlstate FROM deployments WHERE id=$1 FOR NO KEY UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(DeploymentError::NotFound)?;
            ensure_idle(&row)?;
            let old_name: String = row.try_get("name").map_err(storage)?;
            let platform_id: Uuid = row.try_get("platformid").map_err(storage)?;
            if old_name == name {
                tx.commit().await.map_err(storage)?;
                return get_authorized(&self.pool, actor_id, administrator, id).await;
            }
            sqlx::query("UPDATE deployments SET name=$2,rowversion=rowversion+1 WHERE id=$1")
                .bind(id)
                .bind(name)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            insert_deployment_activity(
                &mut tx,
                id,
                name,
                platform_id,
                actor_id,
                ActivityEventInfo::deployment_renamed(old_name, name.to_owned()),
                Utc::now(),
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            get_authorized(&self.pool, actor_id, administrator, id).await
        })
    }
}
// Deletion removes referenced rows, so it must exclude inventory insertions.
// Ordinary Apply/configuration writes retain keys and do not take this lock.
pub(super) async fn lock_delete_platforms(
    tx: &mut Transaction<'_, Postgres>,
    ids: &[Uuid],
) -> Result<(), DeploymentError> {
    sqlx::query("SELECT p.id FROM platforms p WHERE p.id IN (SELECT platformid FROM deployments WHERE id=ANY($1::uuid[])) ORDER BY p.id FOR SHARE OF p")
        .bind(ids).fetch_all(&mut **tx).await.map_err(storage)?;
    Ok(())
}

pub(super) async fn ensure_platform(
    tx: &mut Transaction<'_, Postgres>,
    actor_id: ActorId,
    administrator: bool,
    platform_id: Uuid,
) -> Result<(), DeploymentError> {
    let descriptor = sqlx::query_scalar::<_, Value>(
        "SELECT platformdescriptor FROM platforms WHERE id=$1 FOR KEY SHARE",
    )
    .bind(platform_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(storage)?
    .ok_or(DeploymentError::NotFound)?;
    if !administrator
        && !has_resource_access(
            tx,
            actor_id,
            PLATFORM_RESOURCE_TYPE,
            platform_id,
            PermissionLevel::Read,
        )
        .await?
    {
        return Err(DeploymentError::NotFound);
    }
    let kind = platform_kind(&descriptor);
    if kind == "DockerSwarm" {
        return Err(DeploymentError::NotFound);
    }
    if kind != "Docker" {
        return Err(DeploymentError::Validation(
            "Deployments require a Docker Standalone platform.".to_owned(),
        ));
    }
    Ok(())
}

pub(super) async fn validate_image_references(
    tx: &mut Transaction<'_, Postgres>,
    platform_id: Uuid,
    image: &DeploymentImageInfo,
) -> Result<(), DeploymentError> {
    let (table, id) = match image {
        DeploymentImageInfo::External { registry_id, .. } => ("registries", *registry_id),
        DeploymentImageInfo::Build {
            build_project_id, ..
        } => ("buildprojects", *build_project_id),
        DeploymentImageInfo::Local { image_id } => {
            let state = sqlx::query_scalar::<_, Option<String>>(
                "SELECT controlstate FROM images WHERE platformid=$1 AND (id=$3 OR dockerimageid=$2) FOR SHARE",
            ).bind(platform_id).bind(image_id).bind(Uuid::parse_str(image_id).ok()).fetch_optional(&mut **tx).await.map_err(storage)?;
            // Preserve existing unresolved-reference handling. When the image is
            // present, its lock participates in deletion admission until commit.
            if state.flatten().as_deref() == Some("Processing") {
                return Err(DeploymentError::Conflict("The selected Local image is processing an operation. Refresh inventory before saving.".into()));
            }
            return Ok(());
        }
    };
    let query = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=$1)");
    let exists = sqlx::query_scalar::<_, bool>(AssertSqlSafe(query.as_str()))
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
    if exists {
        Ok(())
    } else {
        Err(DeploymentError::Validation(format!(
            "The selected {} does not exist.",
            if table == "registries" {
                "Registry"
            } else {
                "Build Project"
            }
        )))
    }
}

pub(super) async fn validate_tags(
    tx: &mut Transaction<'_, Postgres>,
    ids: &[Uuid],
) -> Result<(), DeploymentError> {
    crate::persistence::postgres::tags::validate_tag_ids(tx, ids)
        .await
        .map_err(|error| match error {
            citadel_tags::TagError::Validation(message) => DeploymentError::Validation(message),
            other => storage(other),
        })
}

pub(super) async fn insert_tags(
    tx: &mut Transaction<'_, Postgres>,
    deployment_id: Uuid,
    actor_id: ActorId,
    ids: &[Uuid],
) -> Result<(), DeploymentError> {
    crate::persistence::postgres::tags::insert_resource_tags(
        tx,
        actor_id,
        citadel_tags::TaggableResourceType::Deployment,
        deployment_id,
        ids,
    )
    .await
    .map_err(|error| match error {
        citadel_tags::TagError::Conflict(message) => DeploymentError::Conflict(message),
        other => storage(other),
    })
}

pub(super) async fn copy_bindings(
    tx: &mut Transaction<'_, Postgres>,
    source_id: Uuid,
    destination_id: Uuid,
) -> Result<(), DeploymentError> {
    crate::persistence::postgres::bindings::access::copy_bindings(
        tx,
        "Deployment",
        source_id,
        destination_id,
    )
    .await
    .map_err(|error| DeploymentError::Validation(error.to_string()))?;
    Ok(())
}

/// Shared atomic creation used by ordinary creates and copy finalization.
pub(crate) async fn create_in_transaction(
    tx: &mut Transaction<'_, Postgres>,
    actor_id: ActorId,
    administrator: bool,
    id: Uuid,
    input: &CreateDeployment,
) -> Result<(), DeploymentError> {
    ensure_platform(tx, actor_id, administrator, input.platform_id).await?;
    validate_image_references(tx, input.platform_id, &input.spec.image).await?;
    validate_tags(tx, &input.tag_ids).await?;
    super::super::bindings::sops::associate_upload(
        tx,
        actor_id,
        administrator,
        citadel_bindings::sops::SopsSource::Deployment(input.platform_id),
        None,
        input.spec.sops.as_ref(),
    )
    .await
    .map_err(DeploymentError::from_sops)?;

    let duplicate = if let Some(source) = &input.duplicate_source {
        ensure_access(
            tx,
            actor_id,
            administrator,
            source.resource_id,
            ReadDeployment::REQUIREMENT,
        )
        .await?;
        let row = sqlx::query(
            "SELECT d.name, p.platformdescriptor FROM deployments d JOIN platforms p ON p.id=d.platformid WHERE d.id=$1",
        )
        .bind(source.resource_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?
        .ok_or(DeploymentError::NotFound)?;
        let source_descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
        if platform_kind(&source_descriptor) != "Docker" {
            return Err(DeploymentError::Validation(
                "A Deployment duplicate must use a Docker Standalone source.".to_owned(),
            ));
        }
        require_duplicate_binding_access(tx, actor_id, administrator, source.resource_id).await?;
        Some((
            source.resource_id,
            row.try_get::<String, _>("name").map_err(storage)?,
        ))
    } else {
        None
    };

    let now = Utc::now();
    let spec = input.spec.to_storage_value()?;
    sqlx::query(
        r#"INSERT INTO deployments (
            id,name,description,platformid,status,createdat,createdbyactorid,spec,
            autoupdatestate_lastcheckedat,autoupdatestate_status,controlstate,rowversion)
           VALUES ($1,$2,$3,$4,'Created',$5,$6,$7,'-infinity','Unknown','Idle',0)"#,
    )
    .bind(id)
    .bind(&input.name)
    .bind(&input.description)
    .bind(input.platform_id)
    .bind(now)
    .bind(actor_id.value())
    .bind(spec.clone())
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    insert_tags(tx, id, actor_id, &input.tag_ids).await?;
    if let Some((source_id, _)) = duplicate.as_ref() {
        copy_bindings(tx, *source_id, id).await?;
    }
    let snapshot = snapshot(
        id,
        &input.name,
        input.platform_id,
        input.description.clone(),
        spec,
    );
    let info = match duplicate {
        Some((source_id, source_name)) => ActivityEventInfo::deployment_duplicated(
            snapshot,
            ActivitySourceResource {
                resource_type: ActivityResourceType::Deployment,
                resource_id: source_id,
                resource_name: source_name,
            },
        ),
        None => ActivityEventInfo::deployment_created(snapshot),
    };
    insert_deployment_activity(tx, id, &input.name, input.platform_id, actor_id, info, now).await?;
    Ok(())
}

async fn save_configs(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    spec: &mut DeploymentSpec,
) -> Result<(), DeploymentError> {
    let targets = spec.volume_targets()?;
    super::super::config_files::Owner::Deployment(id)
        .save(tx, &mut spec.config_files, targets)
        .await
        .map_err(DeploymentError::Validation)
}
