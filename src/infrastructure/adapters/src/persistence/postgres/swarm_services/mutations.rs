use super::super::bindings::sops::{activity_spec, associate_upload};
use super::*;
use citadel_bindings::sops::SopsSource;
use citadel_primitives::AuthorizedResource;
impl PostgresSwarmServiceRepository {
    pub(super) fn update_check_candidates_impl(
        &self,
        after: Option<Uuid>,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, SwarmServiceError>> {
        Box::pin(async move {
            sqlx::query_scalar("SELECT s.id FROM swarmservices s JOIN platforms p ON p.id=s.platformid WHERE ($1::uuid IS NULL OR s.id>$1) AND s.controlstate='Idle' AND s.spec->>'UpdateBehavior' IN ('Notify','AutoDeploy') AND s.spec->'Image'->>'$type'='External' AND s.spec->'Image'->>'ImageTag' NOT LIKE '%@%' AND COALESCE(service_monitor_digest(s),'')<>'' AND p.status='Online' AND p.platformdescriptor->>'$type'='DockerSwarm' ORDER BY s.id LIMIT $2")
                .bind(after).bind(i64::try_from(limit.clamp(1,100)).unwrap_or(100)).fetch_all(&self.pool).await.map_err(storage)
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn begin_update_check_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        expected: &'a citadel_swarm_services::SwarmService,
    ) -> BoxFuture<'a, Result<citadel_swarm_services::ServiceUpdateCheck, SwarmServiceError>> {
        Box::pin(self.claim_image_check(actor, administrator, expected))
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn complete_update_check_impl<'a>(
        &'a self,
        claim: &'a citadel_swarm_services::ServiceUpdateCheck,
        state: Option<&'a AutoUpdateState>,
    ) -> BoxFuture<'a, Result<i64, SwarmServiceError>> {
        Box::pin(self.finish_image_check(claim, state))
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn recover_update_checks_impl(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, SwarmServiceError>> {
        Box::pin(self.recover_image_checks(started_before, limit))
    }
}
impl PostgresSwarmServiceRepository {
    async fn save_import(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        spec: &citadel_swarm_services::SwarmServiceSpec,
    ) -> Result<(), SwarmServiceError> {
        if spec.environment_import.is_empty() {
            return Ok(());
        }
        ensure_access(
            tx,
            actor,
            administrator,
            id,
            policy::WriteSwarmServiceBindings::REQUIREMENT,
        )
        .await?;
        super::super::bindings::import::save(
            tx,
            citadel_bindings::ResourceBindingScope::SwarmService,
            id,
            &spec.environment_import,
            spec.config_files.as_deref().unwrap_or_default(),
            spec.environment.as_slice(),
            self.protector.as_deref(),
        )
        .await
        .map_err(|error| match error {
            citadel_bindings::BindingError::Conflict(message) => {
                SwarmServiceError::Conflict(message)
            }
            citadel_bindings::BindingError::Validation(message) => {
                SwarmServiceError::Validation(message)
            }
            _ => SwarmServiceError::Storage("Could not save imported bindings.".into()),
        })
    }
    pub(super) fn create_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        input: &'a CreateSwarmService,
    ) -> BoxFuture<
        'a,
        Result<AuthorizedResource<citadel_swarm_services::SwarmService>, SwarmServiceError>,
    > {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let id = Uuid::now_v7();
            let mut input = input.clone();
            save_configs(&mut tx, id, &mut input.spec).await?;
            create_in_transaction(
                self.protector.as_deref(),
                &mut tx,
                actor_id,
                administrator,
                id,
                &input,
            )
            .await?;
            self.save_import(&mut tx, actor_id, administrator, id, &input.spec)
                .await?;
            tx.commit().await.map_err(storage)?;
            self.get_authorized_impl(actor_id, administrator, id).await
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn update_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        input: &'a UpdateSwarmService,
    ) -> BoxFuture<
        'a,
        Result<AuthorizedResource<citadel_swarm_services::SwarmService>, SwarmServiceError>,
    > {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor_id,
                administrator,
                id,
                policy::WriteSwarmService::REQUIREMENT,
            )
            .await?;
            let old_row = sqlx::query("SELECT * FROM swarmservices WHERE id=$1 FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?
                .ok_or(SwarmServiceError::NotFound)?;
            let platform_id = old_row.try_get("platformid").map_err(storage)?;
            ensure_idle(&old_row)?;
            if old_row.try_get::<i64, _>("rowversion").map_err(storage)? != input.row_version {
                return Err(SwarmServiceError::Conflict(
                    "The Service was changed by another operation.".into(),
                ));
            }
            let previous =
                SwarmServiceSpec::from_storage_value(old_row.try_get("spec").map_err(storage)?)?;
            associate_upload(
                &mut tx,
                actor_id,
                administrator,
                SopsSource::SwarmService(platform_id),
                Some((id, previous.sops.as_ref())),
                input.spec.sops.as_ref(),
            )
            .await
            .map_err(SwarmServiceError::from_sops)?;
            let old_snapshot = activity_snapshot(&old_row)?;
            let mut input = input.clone();
            if input.spec.config_files.is_none() {
                input.spec.config_files = previous.config_files;
            }
            save_configs(&mut tx, id, &mut input.spec).await?;
            let synthetic = CreateSwarmService {
                name: String::new(),
                platform_id,
                description: None,
                spec: input.spec.clone(),
                tag_ids: Vec::new(),
                duplicate_source: None,
            };
            validate_references(&mut tx, actor_id, administrator, &synthetic).await?;
            let spec = seal_spec(self.protector.as_deref(), input.spec.to_storage_value()?)
                .map_err(storage)?;
            let desired = input.spec.desired_hash();
            let image_changed = old_snapshot.spec["Image"] != spec["Image"];
            let reset_tracking = adoption::is_adopted(&old_row)? && image_changed;
            let changed=sqlx::query("UPDATE swarmservices SET spec=$3,desiredspechash=$4,synchronizationstate=CASE WHEN lastapplieddesiredspechash=$4 THEN 'InSync' ELSE 'DesiredChangesPending' END,rowversion=rowversion+1,updatedat=$5,
                autoupdatestate_lastcheckedat=CASE WHEN $6 THEN '-infinity' ELSE autoupdatestate_lastcheckedat END,
                autoupdatestate_status=CASE WHEN $6 THEN 'Unknown' ELSE autoupdatestate_status END,
                autoupdatestate_currentdigest=CASE WHEN $6 THEN NULL ELSE autoupdatestate_currentdigest END,
                autoupdatestate_remotedigest=CASE WHEN $6 THEN NULL ELSE autoupdatestate_remotedigest END,
                autoupdatestate_imagedetails=CASE WHEN $7 THEN NULL ELSE autoupdatestate_imagedetails END,
                autoupdatestate_lasterror=CASE WHEN $6 THEN NULL ELSE autoupdatestate_lasterror END
                WHERE id=$1 AND rowversion=$2 AND controlstate='Idle'")
                .bind(id).bind(input.row_version).bind(spec).bind(desired).bind(Utc::now()).bind(reset_tracking).bind(image_changed).execute(&mut *tx).await.map_err(database_error)?.rows_affected();
            if changed != 1 {
                return Err(SwarmServiceError::Conflict(
                    "The Service was changed by another operation.".to_owned(),
                ));
            }
            let new_snapshot = SwarmServiceActivitySnapshot {
                spec: activity_spec(input.spec.to_storage_value()?),
                ..old_snapshot.clone()
            };
            let activity_name = old_snapshot.name.clone();
            insert_swarm_activity(
                &mut tx,
                id,
                &activity_name,
                platform_id,
                actor_id,
                ActivityEventInfo::swarm_service_updated(old_snapshot, new_snapshot),
                ActivityStatus::Success,
            )
            .await?;
            self.save_import(&mut tx, actor_id, administrator, id, &input.spec)
                .await?;
            tx.commit().await.map_err(storage)?;
            self.get_authorized_impl(actor_id, administrator, id).await
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn update_description_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        id: Uuid,
        description: Option<&'a str>,
    ) -> BoxFuture<
        'a,
        Result<AuthorizedResource<citadel_swarm_services::SwarmService>, SwarmServiceError>,
    > {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor_id,
                administrator,
                id,
                policy::WriteSwarmService::REQUIREMENT,
            )
            .await?;
            let row = sqlx::query("SELECT * FROM swarmservices WHERE id=$1 FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?
                .ok_or(SwarmServiceError::NotFound)?;
            ensure_idle(&row)?;
            let old = activity_snapshot(&row)?;
            let new = SwarmServiceActivitySnapshot {
                description: description.map(str::to_owned),
                ..old.clone()
            };
            sqlx::query("UPDATE swarmservices SET description=$2,rowversion=rowversion+1,updatedat=$3 WHERE id=$1")
                .bind(id).bind(description).bind(Utc::now()).execute(&mut *tx).await.map_err(storage)?;
            let name = old.name.clone();
            let platform = old.platform_id;
            insert_swarm_activity(
                &mut tx,
                id,
                &name,
                platform,
                actor_id,
                ActivityEventInfo::swarm_service_updated(old, new),
                ActivityStatus::Information,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            self.get_authorized_impl(actor_id, administrator, id).await
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn rename_impl<'a>(
        &'a self,
        actor_id: ActorId,
        administrator: bool,
        input: &'a RenameSwarmService,
    ) -> BoxFuture<
        'a,
        Result<AuthorizedResource<citadel_swarm_services::SwarmService>, SwarmServiceError>,
    > {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor_id,
                administrator,
                input.id,
                policy::WriteSwarmService::REQUIREMENT,
            )
            .await?;
            let previous =
                sqlx::query("SELECT name,platformid FROM swarmservices WHERE id=$1 FOR UPDATE")
                    .bind(input.id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?
                    .ok_or(SwarmServiceError::NotFound)?;
            let old_name: String = previous.try_get("name").map_err(storage)?;
            let platform_id: Uuid = previous.try_get("platformid").map_err(storage)?;
            let changed=sqlx::query("UPDATE swarmservices SET name=$2,rowversion=rowversion+1,updatedat=$3 WHERE id=$1 AND controlstate='Idle'")
                .bind(input.id).bind(&input.name).bind(Utc::now()).execute(&mut *tx).await.map_err(database_error)?.rows_affected();
            if changed != 1 {
                return Err(SwarmServiceError::Conflict(
                    "The Service has an operation in progress.".to_owned(),
                ));
            }
            insert_swarm_activity(
                &mut tx,
                input.id,
                &input.name,
                platform_id,
                actor_id,
                ActivityEventInfo::swarm_service_renamed(old_name, input.name.clone()),
                ActivityStatus::Success,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            self.get_authorized_impl(actor_id, administrator, input.id)
                .await
        })
    }
}

pub(super) async fn validate_references(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    input: &CreateSwarmService,
) -> Result<(), SwarmServiceError> {
    ensure_platform(tx, actor, administrator, input.platform_id, false).await?;
    match &input.spec.image {
        citadel_swarm_services::SwarmServiceImageInfo::External { registry_id, .. } => {
            ensure_exists(tx, "registries", *registry_id, "Registry").await?;
            if !administrator
                && !has_access(
                    tx,
                    actor,
                    *registry_id,
                    PermissionRequirement {
                        resource_type: ResourceType::Registry,
                        level: PermissionLevel::Read,
                        specific: None,
                    },
                )
                .await?
            {
                return Err(SwarmServiceError::NotFound);
            }
        }
        citadel_swarm_services::SwarmServiceImageInfo::Build {
            build_project_id, ..
        } => {
            ensure_exists(tx, "buildprojects", *build_project_id, "Build Project").await?;
            if !administrator
                && !has_access(
                    tx,
                    actor,
                    *build_project_id,
                    PermissionRequirement {
                        resource_type: ResourceType::Build,
                        level: PermissionLevel::Read,
                        specific: None,
                    },
                )
                .await?
            {
                return Err(SwarmServiceError::NotFound);
            }
        }
    }
    for id in &input.spec.network_ids {
        let row=sqlx::query("SELECT isingress AS ingress,scope FROM swarmnetworkprojections WHERE platformid=$1 AND dockernetworkid=$2").bind(input.platform_id).bind(id).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or_else(||SwarmServiceError::Validation("One or more selected overlay Networks do not exist on this Swarm.".to_owned()))?;
        if row.try_get::<bool, _>("ingress").map_err(storage)?
            || row.try_get::<String, _>("scope").map_err(storage)? != "swarm"
        {
            return Err(SwarmServiceError::Validation("The Swarm ingress network is managed by Docker and cannot be attached to a Service explicitly.".to_owned()));
        }
    }
    for reference in &input.spec.secrets {
        let name = sqlx::query_scalar::<_, String>(
            "SELECT name FROM swarmsecretprojections WHERE platformid=$1 AND dockersecretid=$2",
        )
        .bind(input.platform_id)
        .bind(&reference.secret_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?;
        if name.as_deref() != Some(&reference.secret_name) {
            return Err(SwarmServiceError::Validation("One or more selected Docker Swarm Secrets do not exist or no longer match this Swarm.".to_owned()));
        }
    }
    for reference in &input.spec.configs {
        let name = sqlx::query_scalar::<_, String>(
            "SELECT name FROM swarmconfigprojections WHERE platformid=$1 AND dockerconfigid=$2",
        )
        .bind(input.platform_id)
        .bind(&reference.config_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?;
        if name.as_deref() != Some(&reference.config_name) {
            return Err(SwarmServiceError::Validation("One or more selected Docker Swarm Configs do not exist or no longer match this Swarm.".to_owned()));
        }
    }
    Ok(())
}
pub(super) async fn ensure_exists(
    tx: &mut Transaction<'_, Postgres>,
    table: &str,
    id: Uuid,
    label: &str,
) -> Result<(), SwarmServiceError> {
    let query = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=$1)");
    if sqlx::query_scalar::<_, bool>(AssertSqlSafe(query.as_str()))
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?
    {
        Ok(())
    } else {
        Err(SwarmServiceError::Validation(format!(
            "The selected {label} does not exist."
        )))
    }
}
pub(super) async fn validate_tags(
    tx: &mut Transaction<'_, Postgres>,
    ids: &[Uuid],
) -> Result<(), SwarmServiceError> {
    crate::persistence::postgres::tags::validate_tag_ids(tx, ids)
        .await
        .map_err(|error| match error {
            citadel_tags::TagError::Validation(message) => SwarmServiceError::Validation(message),
            other => storage(other),
        })
}
pub(super) async fn insert_tags(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    actor: ActorId,
    tags: &[Uuid],
) -> Result<(), SwarmServiceError> {
    crate::persistence::postgres::tags::insert_resource_tags(
        tx,
        actor,
        citadel_tags::TaggableResourceType::SwarmService,
        id,
        tags,
    )
    .await
    .map_err(|error| match error {
        citadel_tags::TagError::Conflict(message) => SwarmServiceError::Conflict(message),
        other => storage(other),
    })
}

/// Shared atomic creation used by ordinary creates and copy finalization.
pub(crate) async fn create_in_transaction(
    key: Protector<'_>,
    tx: &mut Transaction<'_, Postgres>,
    actor_id: ActorId,
    administrator: bool,
    id: Uuid,
    input: &CreateSwarmService,
) -> Result<(), SwarmServiceError> {
    ensure_platform(tx, actor_id, administrator, input.platform_id, false).await?;
    validate_references(tx, actor_id, administrator, input).await?;
    validate_tags(tx, &input.tag_ids).await?;
    associate_upload(
        tx,
        actor_id,
        administrator,
        SopsSource::SwarmService(input.platform_id),
        None,
        input.spec.sops.as_ref(),
    )
    .await
    .map_err(SwarmServiceError::from_sops)?;
    let duplicate = if let Some(source) = &input.duplicate_source {
        ensure_access(
            tx,
            actor_id,
            administrator,
            source.resource_id,
            policy::ReadSwarmService::REQUIREMENT,
        )
        .await?;
        let name: String =
            sqlx::query_scalar("SELECT name FROM swarmservices WHERE id=$1 FOR SHARE")
                .bind(source.resource_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(storage)?
                .ok_or(SwarmServiceError::NotFound)?;
        let has_bindings: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM resourcebindings WHERE scope='SwarmService' AND resourceid=$1)")
            .bind(source.resource_id).fetch_one(&mut **tx).await.map_err(storage)?;
        if has_bindings && !administrator {
            ensure_access(
                tx,
                actor_id,
                false,
                source.resource_id,
                policy::ReadSwarmServiceBindings::REQUIREMENT,
            )
            .await?;
            if !has_access(
                tx,
                actor_id,
                Uuid::nil(),
                policy::WriteSwarmServiceBindings::REQUIREMENT,
            )
            .await?
            {
                return Err(SwarmServiceError::Forbidden);
            }
        }
        Some(citadel_activities::ActivitySourceResource {
            resource_type: citadel_activities::ActivityResourceType::SwarmService,
            resource_id: source.resource_id,
            resource_name: name,
        })
    } else {
        None
    };
    let now = Utc::now();
    let docker_name = docker_name(&input.name, id);
    let spec = seal_spec(key, input.spec.to_storage_value()?).map_err(storage)?;
    let desired = input.spec.desired_hash();
    sqlx::query(r#"INSERT INTO swarmservices(
        id,platformid,name,description,dockername,spec,desiredspechash,health,synchronizationstate,
        controlstate,rowversion,createdbyactorid,createdat,updatedat,
        autoupdatestate_lastcheckedat,autoupdatestate_status)
        VALUES($1,$2,$3,$4,$5,$6,$7,'Created','NeverApplied','Idle',0,$8,$9,$9,'-infinity','Unknown')"#)
        .bind(id).bind(input.platform_id).bind(&input.name).bind(&input.description).bind(&docker_name)
        .bind(spec).bind(desired).bind(actor_id.value()).bind(now).execute(&mut **tx).await.map_err(database_error)?;
    insert_tags(tx, id, actor_id, &input.tag_ids).await?;
    if let Some(source) = &duplicate {
        crate::persistence::postgres::bindings::access::copy_bindings(
            tx,
            "SwarmService",
            source.resource_id,
            id,
        )
        .await
        .map_err(|error| SwarmServiceError::Validation(error.to_string()))?;
    }
    insert_swarm_activity(
        tx,
        id,
        &input.name,
        input.platform_id,
        actor_id,
        service_creation_activity(
            SwarmServiceActivitySnapshot {
                id,
                platform_id: input.platform_id,
                name: input.name.clone(),
                description: input.description.clone(),
                docker_name: docker_name.clone(),
                docker_service_id: None,
                spec: activity_spec(input.spec.to_storage_value()?),
            },
            duplicate,
        ),
        ActivityStatus::Information,
    )
    .await?;
    Ok(())
}

async fn save_configs(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    spec: &mut citadel_swarm_services::SwarmServiceSpec,
) -> Result<(), SwarmServiceError> {
    if spec.configs.len() + spec.config_files.as_ref().map_or(0, Vec::len) > 100 {
        return Err(SwarmServiceError::Validation(
            "Use at most 100 Configs.".into(),
        ));
    }
    let targets = spec
        .mounts
        .iter()
        .map(|m| m.target.clone())
        .chain(
            spec.configs
                .iter()
                .map(|c| format!("/{}", c.target_name.trim_start_matches('/'))),
        )
        .chain(spec.secrets.iter().map(|c| {
            if c.target_name.starts_with('/') {
                c.target_name.clone()
            } else {
                format!("/run/secrets/{}", c.target_name)
            }
        }))
        .collect();
    super::super::config_files::Owner::Service(id)
        .save(tx, &mut spec.config_files, targets)
        .await
        .map_err(SwarmServiceError::Validation)
}
