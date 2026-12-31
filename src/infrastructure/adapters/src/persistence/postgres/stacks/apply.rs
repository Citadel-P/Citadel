use super::*;
impl PostgresStackRepository {
    pub(super) fn claim_apply_impl(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        rollback_release_id: Option<Uuid>,
        webhook_job_id: Option<Uuid>,
    ) -> BoxFuture<'_, Result<StackOperationClaim, StackError>> {
        self.claim_apply_versioned(
            actor,
            administrator,
            id,
            rollback_release_id,
            webhook_job_id,
            Default::default(),
        )
    }
}
impl PostgresStackRepository {
    pub(super) fn claim_apply_versioned_impl(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        rollback_release_id: Option<Uuid>,
        webhook_job_id: Option<Uuid>,
        mut options: citadel_stacks::StackApplyOptions,
    ) -> BoxFuture<'_, Result<StackOperationClaim, StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor,
                administrator,
                id,
                if rollback_release_id.is_some() {
                    policy::RollbackStack::REQUIREMENT
                } else {
                    policy::ApplyStack::REQUIREMENT
                },
            )
            .await?;
            let platforms: Vec<Uuid> = if let Some(release) = rollback_release_id {
                // A rollback can move the Stack and clear its overrides. Lock both
                // platforms in order before claiming the Stack.
                sqlx::query_scalar(
                    "SELECT p.id FROM platforms p WHERE p.id IN (
                    SELECT r.platformid FROM stacks s JOIN stackreleases r ON r.stackid=s.id
                    WHERE s.id=$1 AND (r.id=s.currentstackreleaseid OR r.id=$2))
                    ORDER BY p.id FOR NO KEY UPDATE",
                )
                .bind(id)
                .bind(release)
                .fetch_all(&mut *tx)
                .await
            } else {
                sqlx::query_scalar(
                    "SELECT p.id FROM platforms p JOIN stackreleases r ON r.platformid=p.id
                    JOIN stacks s ON s.currentstackreleaseid=r.id WHERE s.id=$1 FOR SHARE OF p",
                )
                .bind(id)
                .fetch_all(&mut *tx)
                .await
            }
            .map_err(storage)?;
            let row=sqlx::query("SELECT s.*,r.platformid,r.version,r.spec,p.status platform_status,p.platformdescriptor FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid JOIN platforms p ON p.id=r.platformid WHERE s.id=$1 FOR NO KEY UPDATE OF s,r")
                .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
            if !platforms.contains(&row.try_get::<Uuid, _>("platformid").map_err(storage)?) {
                return Err(StackError::Conflict(
                    "The Stack Platform changed before Apply. Retry the operation.".into(),
                ));
            }
            ensure_idle(&row)?;
            if options
                .expected_version
                .is_some_and(|expected| row.try_get::<i64, _>("rowversion").ok() != Some(expected))
            {
                return Err(StackError::Conflict(
                    "The Stack changed before automatic Apply.".into(),
                ));
            }
            if row
                .try_get::<String, _>("platform_status")
                .map_err(storage)?
                != "Online"
            {
                return Err(StackError::Conflict(
                    "The Stack Platform is offline.".to_owned(),
                ));
            }
            let current_release: Uuid = row.try_get("currentstackreleaseid").map_err(storage)?;
            // All automated paths, including builds, webhook deliveries and retries,
            // must leave imported resources untouched until a manual full Apply.
            if row
                .try_get::<Option<Value>, _>("importreference")
                .map_err(storage)?
                .is_some()
                && (webhook_job_id.is_some()
                    || (actor.value() == citadel_identity::SYSTEM_ACTOR_ID
                        && options.expected_version.is_some()
                        && options.caller.is_none()))
            {
                return Err(StackError::Conflict(
                    "Deploy this imported Stack before enabling automatic deployment.".into(),
                ));
            }
            if let Some(inputs) = options.git_inputs {
                update_checks::lock_git_inputs(&mut tx, current_release, inputs).await?;
            }
            let mut release_id = current_release;
            let mut spec = read_spec(
                self.protector.as_deref(),
                row.try_get("spec").map_err(storage)?,
            )?;
            if matches!(spec, StackSpec::Host { .. }) && rollback_release_id.is_none() {
                let scheduled = actor.value() == citadel_identity::SYSTEM_ACTOR_ID
                    && options.expected_version.is_some()
                    && options.caller.is_none()
                    && options.host_revision.is_none();
                if !scheduled
                    && options
                        .host_revision
                        .as_deref()
                        .is_none_or(|revision| revision.trim().is_empty())
                {
                    return Err(StackError::Validation(
                        "Review the current host files before deploying.".into(),
                    ));
                }
            }
            if let Some(job_id) = webhook_job_id {
                if rollback_release_id.is_some() {
                    return Err(StackError::NotFound);
                }
                let applied_commit: Option<String> =
                    row.try_get("lastappliedgitcommitsha").map_err(storage)?;
                let applied_matches = webhooks::matches_applied(
                    self.protector.as_deref(),
                    &row,
                    &citadel_stacks::stack_webhook_fingerprint(&spec)?,
                )?;
                webhooks::claim(
                    &mut tx,
                    job_id,
                    id,
                    current_release,
                    &spec,
                    applied_commit.as_deref().filter(|_| applied_matches),
                    options.source_commit.as_deref(),
                )
                .await?;
            }
            let current_platform: Uuid = row.try_get("platformid").map_err(storage)?;
            let mut platform_id = current_platform;
            let has_snapshot: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM stackreleases snapshot JOIN stackreleases current ON current.id=$1 WHERE snapshot.stackid=current.stackid AND snapshot.id<>current.id AND snapshot.version=current.version AND snapshot.status='Healthy')")
                .bind(current_release).fetch_one(&mut *tx).await.map_err(storage)?;
            let preserve_host = matches!(&spec, StackSpec::Host { applied: true, .. });
            let mut invalidate_git = false;
            let operation = if let Some(selected) = rollback_release_id {
                if selected == current_release {
                    return Err(StackError::Validation(
                        "Choose a previous successful Stack deployment.".into(),
                    ));
                }
                let rollback=sqlx::query("SELECT platformid,spec,source FROM stackreleases WHERE id=$1 AND stackid=$2 AND status='Healthy' AND version<>$3")
                    .bind(selected).bind(id).bind(row.try_get::<String, _>("version").map_err(storage)?).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or_else(|| StackError::Validation("Only a previous healthy Stack release can be rolled back.".to_owned()))?;
                platform_id = rollback.try_get("platformid").map_err(storage)?;
                if !platforms.contains(&platform_id) {
                    return Err(StackError::Conflict(
                        "The rollback Platform changed before Apply. Retry the operation.".into(),
                    ));
                }
                let mut restored = read_spec(
                    self.protector.as_deref(),
                    rollback.try_get("spec").map_err(storage)?,
                )?;
                if matches!(restored, StackSpec::Git { .. }) {
                    let source = rollback
                        .try_get::<Option<Value>, _>("source")
                        .map_err(storage)?
                        .map(StackReleaseSource::from_storage_value)
                        .transpose()?;
                    restored.pin_rollback_source(source.as_ref())?;
                }
                if restored.common().project_name.is_none() {
                    // Implicit historical releases belong to the deployed project, even after Rename.
                    restored.common_mut().project_name = sqlx::query_scalar(
                        "SELECT namespace FROM stackswarmnamespacereservations
                         WHERE stackid=$1 AND platformid=$2 AND applyingreleaseid IS NULL",
                    )
                    .bind(id)
                    .bind(platform_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?;
                }
                if let StackSpec::Host { host, common, .. } = &spec
                    && (platform_id != current_platform
                        || !matches!(&restored,StackSpec::Host{host:old,common:prior,..}
                    if old.directory==host.directory && old.target==host.target && prior.project_name==common.project_name))
                {
                    return Err(StackError::ProjectIdentityChanged);
                }
                sops::associate(
                    &mut tx,
                    actor,
                    administrator,
                    Some((id, current_platform, &spec)),
                    platform_id,
                    &restored,
                    true,
                )
                .await?;
                invalidate_git = spec.git_tracking_changed(&restored);
                spec = restored;
                "Rollback"
            } else {
                "Apply"
            };
            if spec.needs_sops_credential() {
                return Err(StackError::Validation(
                    "Connect a SOPS credential in Bindings before deploying.".into(),
                ));
            }
            options
                .caller
                .filter(|caller| caller.actor() == actor)
                .unwrap_or_else(|| actor.into())
                .authorize_commands(&spec)?;
            authorize_host_commands(&mut tx, actor, administrator, &spec).await?;
            host::prepare(
                &mut tx,
                self.protector.as_deref(),
                &row,
                &mut spec,
                rollback_release_id.is_some(),
                rollback_release_id.is_none() && options.host_revision.is_none(),
            )
            .await?;
            if rollback_release_id.is_some() || has_snapshot || preserve_host {
                // The preserved snapshot is the deployed definition. The edited
                // row must never become a healthy historical release itself.
                if has_snapshot {
                    sqlx::query("UPDATE stackreleases SET status='Created' WHERE id=$1")
                        .bind(current_release)
                        .execute(&mut *tx)
                        .await
                        .map_err(storage)?;
                }
                if preserve_host && !has_snapshot {
                    // Runtime health can change after the full deployment succeeded.
                    sqlx::query("UPDATE stackreleases r SET status='Healthy',spec=s.lastappliedspec
                        FROM stacks s WHERE r.id=$1 AND s.id=r.stackid AND s.lastappliedspec IS NOT NULL")
                        .bind(current_release)
                        .execute(&mut *tx)
                        .await
                        .map_err(storage)?;
                }
                let next = next_version(row.try_get("version").map_err(storage)?);
                release_id = Uuid::now_v7();
                let mut draft = spec.to_storage_value()?;
                if rollback_release_id.is_some() && matches!(spec, StackSpec::Host { .. }) {
                    // A rollback deploys the frozen inputs without changing which host files we monitor.
                    draft = row.try_get("spec").map_err(storage)?;
                    draft["Applied"] = json!(false);
                }
                sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid) VALUES($1,$2,$3,'Applying',$4,$5,$6,$7)")
                    .bind(release_id).bind(id).bind(platform_id).bind(next).bind(seal_spec(self.protector.as_deref(),draft).map_err(storage)?).bind(Utc::now()).bind(actor.value())
                    .execute(&mut *tx).await.map_err(storage)?;
                sqlx::query("UPDATE stacks SET currentstackreleaseid=$2 WHERE id=$1")
                    .bind(id)
                    .bind(release_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
            } else {
                sqlx::query("UPDATE stackreleases SET status='Applying' WHERE id=$1")
                    .bind(current_release)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
            }
            if release_id != current_release && rollback_release_id.is_none() {
                sqlx::query(
                    "UPDATE stackwebhookdeployqueue SET expectedstackreleaseid=$3
                     WHERE stackid=$1 AND expectedstackreleaseid=$2 AND expectedspecfingerprint=$4
                       AND (status IN ('Queued','Checking') OR id=$5)",
                )
                .bind(id)
                .bind(current_release)
                .bind(release_id)
                .bind(citadel_stacks::stack_webhook_fingerprint(&spec)?)
                .bind(webhook_job_id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            }
            let platform = sqlx::query("SELECT platformdescriptor FROM platforms WHERE id=$1")
                .bind(platform_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
            let descriptor: Value = platform.try_get("platformdescriptor").map_err(storage)?;
            let platform_type =
                crate::persistence::postgres::platforms::classification::platform_kind(
                    descriptor
                        .get("$type")
                        .or_else(|| descriptor.get("type"))
                        .and_then(Value::as_str)
                        .unwrap_or("Docker"),
                )
                .map_err(storage)?;
            let project_name = spec.common().project_name.clone().unwrap_or_else(|| {
                normalize_project_name(
                    row.try_get::<String, _>("name")
                        .unwrap_or_default()
                        .as_str(),
                    id,
                )
            });
            ensure_project_identity(&mut tx, id, platform_id, &project_name).await?;
            if platform_type == citadel_platforms::PlatformKind::Docker {
                host::guard_project(
                    &mut tx,
                    id,
                    platform_id,
                    &project_name,
                    host::daemon(&spec)?,
                )
                .await?;
            }
            // Imported projects can predate namespace reservations. Their inventory
            // still owns the project. The unique key serializes new claims and imports.
            let foreign_owner: bool = sqlx::query_scalar("SELECT EXISTS(
                SELECT 1 FROM containers WHERE platformid=$1 AND stack=$2 AND stackid<>$3 AND NOT isswarmtask
                UNION ALL SELECT 1 FROM swarmserviceprojections WHERE platformid=$1 AND dockerstacknamespace=$2 AND stackid<>$3)")
                .bind(platform_id).bind(&project_name).bind(id).fetch_one(&mut *tx).await.map_err(storage)?;
            if foreign_owner {
                return Err(StackError::ProjectInUse);
            }
            let reserved = sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,createdat,applyingreleaseid)
                VALUES($1,$2,$3,now(),$4) ON CONFLICT(platformid,namespace) DO UPDATE SET stackid=EXCLUDED.stackid
                WHERE stackswarmnamespacereservations.stackid=EXCLUDED.stackid")
                .bind(id).bind(platform_id).bind(&project_name).bind(release_id)
                .execute(&mut *tx).await.map_err(database_error)?;
            if reserved.rows_affected() != 1 {
                return Err(StackError::ProjectInUse);
            }
            if !options.service_names.is_empty() {
                if platform_type != citadel_platforms::PlatformKind::Docker
                    || rollback_release_id.is_some()
                    || webhook_job_id.is_some()
                    || options.service_names.len() > 256
                {
                    return Err(StackError::Validation("Service-scoped Apply requires a Standalone Stack and at most 256 Services.".into()));
                }
                if let StackSpec::WebEditor { compose_file, .. } = &spec {
                    let model = citadel_stacks::parse_compose(std::slice::from_ref(compose_file))?;
                    if options
                        .service_names
                        .iter()
                        .any(|name| !model.services.iter().any(|service| service.name == *name))
                    {
                        return Err(StackError::Validation(
                            "A selected Service does not exist in the Stack configuration.".into(),
                        ));
                    }
                }
                options.service_names.sort_unstable();
                options.service_names.dedup();
            }
            // Rollback can change the platform without passing through the Stack edit path.
            if platform_id != current_platform {
                crate::persistence::postgres::platforms::security::reset_moved_stack(
                    &mut tx,
                    id,
                    row.try_get("name").map_err(storage)?,
                    current_platform,
                    platform_id,
                    options
                        .caller
                        .filter(|caller| caller.actor() == actor)
                        .unwrap_or_else(|| actor.into()),
                    administrator,
                )
                .await?;
                sqlx::query("UPDATE stacks SET lastappliedcontainers='{}',appliedservicemounts='[]',lastappliedgitcommitsha=NULL,lastappliedfilesetid=NULL,lastappliedspec=NULL,lastappliedbindings=NULL,mixedfiles=false WHERE id=$1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
            }
            let now = Utc::now().timestamp();
            let update_state = update_checks::invalidate_observation(
                &row,
                invalidate_git,
                &options.service_names,
            )?;
            sqlx::query("UPDATE stacks SET applyingbindings=NULL,applyfindings='{}',healthappliedspec=NULL,healthappliedplatformid=NULL,controlstate='Processing',controlstartedat=$2,controltriggeredby=$3,applyservices=$4,stackupdatestate=COALESCE($5::json,stackupdatestate),rowversion=rowversion+1 WHERE id=$1")
                .bind(id).bind(now).bind(actor.value()).bind(&options.service_names).bind(update_state).execute(&mut *tx).await.map_err(storage)?;
            if let Some(set) = spec.common().file_set_id {
                sqlx::query("UPDATE stackfilesets SET claimed=true WHERE stackid=$1 AND id=$2 AND NOT claimed")
                    .bind(id).bind(set).execute(&mut *tx).await.map_err(storage)?;
            }
            self.hydrate_files(&mut tx, id, &mut spec).await?;
            let registry_association = if let Some(observed) = &options.image_observation {
                Some(
                    update_checks::lock_registry(&mut tx, spec.common().registry_id, observed)
                        .await?,
                )
            } else {
                crate::persistence::postgres::registries::pull_configuration::claim_association(
                    &mut tx,
                    spec.common().registry_id,
                    None,
                )
                .await
                .map_err(storage)?
            };
            let claim = StackOperationClaim {
                registry_association,
                stack_id: id,
                release_id,
                platform_id,
                name: row.try_get("name").map_err(storage)?,
                project_name,
                platform_type,
                spec,
                row_version: row.try_get::<i64, _>("rowversion").map_err(storage)? + 1,
                actor_id: actor.value(),
                operation: operation.to_owned(),
                service_names: options.service_names,
            };
            sqlx::query("INSERT INTO operationreceipts(id,actorid,kind,targetid,platformid,name,claimversion,releaseid)
                VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind(format!("stack-{id}-{}",claim.row_version)).bind(actor.value())
                .bind(if claim.operation=="Rollback" {"Rollback"} else {"Stack"})
                .bind(id).bind(platform_id).bind(&claim.name).bind(claim.row_version).bind(release_id)
                .execute(&mut *tx).await.map_err(storage)?;
            if let Some(citadel_stacks::StackCaller::Workflow { actor: owner, run }) =
                options.caller
            {
                if owner != actor
                    || rollback_release_id.is_some()
                    || !matches!(claim.spec, StackSpec::WebEditor { .. })
                {
                    return Err(StackError::Forbidden);
                }
                // As with Restore, fence retention before the final snapshot check.
                sqlx::query("SELECT r.id FROM backuprepositories r JOIN backupruns b ON b.backuprepositoryid=r.id
                    JOIN workflowruns w ON w.backuprunid=b.id WHERE w.id=$1 AND r.archivedat IS NULL FOR UPDATE OF r,b")
                    .bind(run).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
                let attached = sqlx::query(include_str!("../workflows/attach_stack.sql"))
                    .bind(run)
                    .bind(actor.value())
                    .bind(id)
                    .bind(options.expected_version)
                    .bind(format!("stack-{id}-{}", claim.row_version))
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                if attached.rows_affected() != 1 {
                    return Err(StackError::Conflict(
                        "Workflow or snapshot changed before Apply.".into(),
                    ));
                }
            }
            sqlx::query("SELECT pg_notify($1, '')")
                .bind(citadel_runtime::RuntimeSignal::StackRecovery.channel())
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            Ok(claim)
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn complete_apply_impl<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        result: &'a StackRuntimeResult,
        bindings: &'a [ResourceBindingSnapshot],
        source: Option<&'a StackReleaseSource>,
        container_ids: Option<&'a citadel_stacks::AppliedStackContainers>,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let source = source.filter(|_| claim.service_names.is_empty());
            let successful =
                claim.service_names.is_empty() && result.status == StackReleaseStatus::Healthy;
            let host_release = matches!(claim.spec, StackSpec::Host { .. });
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let row=sqlx::query("SELECT s.name,s.description,s.stacksource,s.driftpolicy,s.stackupdatestate,s.applyfindings,r.spec,r.version,s.lastappliedspec FROM stacks s JOIN stackreleases r ON r.id=$2 AND r.stackid=s.id WHERE s.id=$1 AND s.currentstackreleaseid=$2 AND s.controlstate='Processing' AND s.rowversion=$3 FOR NO KEY UPDATE OF s,r")
                .bind(claim.stack_id).bind(claim.release_id).bind(claim.row_version).fetch_optional(&mut *tx).await.map_err(storage)?;
            let Some(row) = row else {
                // A committed completion can be retried after its acknowledgement
                // is lost. Accept only the same version and persisted outcome.
                let stored: Option<Value> = sqlx::query_scalar("SELECT CASE WHEN s.stacksource='Host' AND r.spec->>'Applied'='true' THEN s.lastappliedspec ELSE r.spec END FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 AND r.id=$2 AND s.rowversion=$3 AND s.controlstate='Idle' AND r.status=$4 AND r.resourcebindings::jsonb=$5::jsonb AND ($6::jsonb IS NULL OR r.source::jsonb=$6::jsonb)")
                    .bind(claim.stack_id).bind(claim.release_id).bind(claim.row_version + 1)
                    .bind(result.status.as_str())
                    .bind(ResourceBindingSnapshot::list_to_storage_value(bindings)?)
                    .bind(source.map(StackReleaseSource::to_storage_value).transpose()?)
                    .fetch_optional(&mut *tx).await.map_err(storage)?;
                let completed = match stored {
                    Some(value) => {
                        let mut expected = claim.spec.to_storage_value()?;
                        if host_release {
                            expected["Applied"] = json!(successful);
                        }
                        open_spec(self.protector.as_deref(), value).map_err(storage)? == expected
                    }
                    None => false,
                };
                return if completed {
                    Ok(())
                } else {
                    Err(StackError::Conflict(
                        "The Stack operation was superseded.".into(),
                    ))
                };
            };
            let last: Option<Value> = row.try_get("lastappliedspec").map_err(storage)?;
            let update_state = if successful
                && let Some(source) = source.filter(|source| source.source_type == StackSource::Git)
            {
                let mut state = StackUpdateState::from_storage_value(
                    row.try_get("stackupdatestate").map_err(storage)?,
                )?;
                let changed = state.record_applied_commit(
                    &source.resolved_commit_sha,
                    source.requested_commit_sha.as_deref(),
                    Utc::now(),
                );
                crate::persistence::postgres::alerts::update_resolution::enqueue_stack_git(
                    &mut tx,
                    claim.stack_id,
                    &state,
                )
                .await
                .map_err(storage)?;
                changed.then(|| state.to_storage_value()).transpose()?
            } else {
                None
            };
            let applied_git_commit = source
                .filter(|source| source.source_type == StackSource::Git)
                .map(|source| source.resolved_commit_sha.as_str());
            let source = source
                .map(StackReleaseSource::to_storage_value)
                .transpose()?;
            let previous: Value = row.try_get("spec").map_err(storage)?;
            let mut rollback_draft = None;
            let stored_spec = if host_release && !successful {
                previous
            } else {
                let mut value = store_spec(self.protector.as_deref(), &claim.spec, &previous)?;
                if host_release {
                    host::save(
                        &mut tx,
                        self.protector.as_deref(),
                        claim.stack_id,
                        actor,
                        &claim.spec,
                    )
                    .await?;
                    if last.is_none()
                        && let StackSpec::Host { revision, .. } = &claim.spec
                    {
                        host::advance_initial(&mut tx, claim.stack_id, revision).await?;
                    }
                    value["Applied"] = json!(true);
                    if claim.operation == "Rollback" {
                        rollback_draft = Some(host::rollback_draft(&previous, &value)?);
                    }
                }
                value
            };
            let changed=sqlx::query("UPDATE stackreleases SET status=$3,resourcebindings=$4,source=COALESCE($5::json,source),spec=$6 WHERE id=$1 AND stackid=$2 AND status='Applying'")
                .bind(claim.release_id).bind(claim.stack_id).bind(result.status.as_str()).bind(ResourceBindingSnapshot::list_to_storage_value(bindings)?).bind(&source).bind(rollback_draft.as_ref().unwrap_or(&stored_spec))
                .execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if changed != 1 {
                return Err(StackError::Conflict(
                    "The Stack operation was superseded.".to_owned(),
                ));
            }
            sqlx::query("UPDATE stacks SET controlstate='Idle',controlstartedat=NULL,controltriggeredby=NULL,applyservices='{}',stackupdatestate=COALESCE($3::json,stackupdatestate),rowversion=rowversion+1 WHERE id=$1 AND currentstackreleaseid=$2 AND controlstate='Processing'")
                .bind(claim.stack_id).bind(claim.release_id).bind(update_state).execute(&mut *tx).await.map_err(storage)?;
            if result.status == StackReleaseStatus::Healthy {
                sqlx::query("DELETE FROM stackswarmnamespacereservations WHERE stackid=$1 AND (platformid,namespace)<>($2,$3)")
                    .bind(claim.stack_id).bind(claim.platform_id).bind(&claim.project_name)
                    .execute(&mut *tx).await.map_err(storage)?;
                sqlx::query("UPDATE stackswarmnamespacereservations SET applyingreleaseid=NULL WHERE stackid=$1 AND applyingreleaseid=$2")
                    .bind(claim.stack_id).bind(claim.release_id).execute(&mut *tx).await.map_err(storage)?;
            } else {
                release_pending_namespace(&mut tx, claim).await?;
            }
            // Only an acknowledged full Apply establishes effective membership. A
            // failed, interrupted or service-scoped Apply can leave mixed topology.
            if host_release && result.status == StackReleaseStatus::Healthy {
                if let Some(ids) = container_ids {
                    sqlx::query("UPDATE containers SET stackid=$1 WHERE platformid=$2 AND stack=$3 AND dockercontainerid=ANY($4)
                        AND stackid IS NULL AND deploymentid IS NULL AND NOT issystem AND NOT isswarmtask")
                        .bind(claim.stack_id).bind(claim.platform_id).bind(&claim.project_name).bind(&ids.applied)
                        .execute(&mut *tx).await.map_err(storage)?;
                }
                if successful {
                    sqlx::query(
                        "UPDATE stackhostsources SET changedfiles='{}',problem=$2 WHERE stackid=$1",
                    )
                    .bind(claim.stack_id)
                    .bind(
                        (claim.operation == "Rollback")
                            .then_some("Check the host files against the restored revision."),
                    )
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                }
            }
            if successful {
                sqlx::query(
                    "UPDATE stacks SET healthappliedspec=$2,lastappliedspec=$2,importreference=NULL,lastappliedbindings=applyingbindings,applyingbindings=NULL,healthappliedplatformid=$3,lastappliedcontainers=COALESCE($4,lastappliedcontainers),appliedservicemounts=COALESCE($5,appliedservicemounts),lastappliedgitcommitsha=$6,lastappliedfilesetid=$7,mixedfiles=false WHERE id=$1",
                )
                .bind(claim.stack_id)
                .bind(&stored_spec)
                .bind(claim.platform_id)
                .bind(container_ids.map(|c| c.applied.as_slice()))
                .bind(container_ids.map(|c| sqlx::types::Json(&c.service_mounts)))
                .bind(applied_git_commit)
                .bind(claim.spec.common().file_set_id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
                // Record only evidence captured for this Apply. The Stack inventory
                // can retain older IDs when a post-Apply inspection fails.
                if let Some(ids) = container_ids {
                    sqlx::query("UPDATE workflowruns SET deployedcontainers=$2 WHERE operationid=$1 AND finishedat IS NULL")
                        .bind(format!("stack-{}-{}",claim.stack_id,claim.row_version))
                        .bind(&ids.applied).execute(&mut *tx).await.map_err(storage)?;
                }
                if let Some(commit) = applied_git_commit {
                    sqlx::query("DELETE FROM stackwebhookdeployqueue WHERE stackid=$1 AND expectedstackreleaseid=$2 AND expectedspecfingerprint=$3 AND lower(COALESCE(resolvedcommitsha,CASE WHEN NOT comparepaths THEN dispatchedcommitsha END))=lower($4) AND status='Queued' AND attempts>0")
                        .bind(claim.stack_id).bind(claim.release_id)
                        .bind(citadel_stacks::stack_webhook_fingerprint(&claim.spec)?).bind(commit)
                        .execute(&mut *tx).await.map_err(storage)?;
                }
            } else {
                mark_mixed_files(&mut tx, claim).await?;
            }
            if !claim.service_names.is_empty()
                && result.status == StackReleaseStatus::Healthy
                && let Some(ids) = container_ids
            {
                // A scoped apply can renew evidence for its own services only.
                sqlx::query(
                    "UPDATE stacks SET lastappliedcontainers=ARRAY(
                    SELECT id FROM unnest(lastappliedcontainers) id WHERE id=ANY($2)
                    UNION SELECT unnest($3::text[]) ORDER BY 1) WHERE id=$1",
                )
                .bind(claim.stack_id)
                .bind(&ids.observed)
                .bind(&ids.applied)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            }
            let mut snapshot = stack_snapshot(
                claim.stack_id,
                row.try_get("name").map_err(storage)?,
                row.try_get("description").map_err(storage)?,
                parse_stack_source(row.try_get("stacksource").map_err(storage)?)?,
                StackDriftPolicy::from_storage_value(row.try_get("driftpolicy").map_err(storage)?)?,
                claim.platform_id,
                &claim.spec,
                actor,
                row.try_get("version").map_err(storage)?,
            );
            let action = if claim.operation == "Rollback" {
                "rollback"
            } else {
                "deployment"
            };
            let mut findings: std::collections::BTreeSet<_> = row
                .try_get::<Vec<String>, _>("applyfindings")
                .map_err(storage)?
                .into_iter()
                .collect();
            findings.extend(result.policy_findings());
            let mut notices = Vec::new();
            for notice in result.messages.iter().filter_map(|m| {
                (m.event_type == citadel_stacks::StackApplyEventType::SystemMessage)
                    .then_some(m.message.as_deref())
                    .flatten()
                    .filter(|text| citadel_platforms::security::is_admission_notice(text))
            }) {
                if !notices.iter().any(|known| known == notice) {
                    notices.push(notice.to_owned());
                }
            }
            let has_findings = !findings.is_empty();
            let failed = result.status != StackReleaseStatus::Healthy;
            let result = StackResultActivitySnapshot::new(
                container_ids.map(|ids| ids.observed.clone()),
                Some(if failed {
                    format!("Stack {action} failed.")
                } else {
                    format!("Stack {action} completed.")
                }),
                serde_json::to_value(bindings).ok(),
                AdmissionMessages {
                    warnings: findings.into_iter().collect(),
                    notices,
                },
            );
            let previous = last
                .filter(|_| successful)
                .map(StackSpec::from_storage_value)
                .transpose()?;
            if let Some(mut git) = source.filter(|_| applied_git_commit.is_some())
                && let Some(release) = snapshot.stack_release.as_mut()
            {
                if let Some(fields) = git.as_object_mut() {
                    fields.remove("GitRepositoryUrl");
                }
                release["Source"] = git;
            }
            let activity_id = insert_snapshot_activity(
                &mut tx,
                self.protector.as_deref(),
                claim.platform_id,
                actor,
                snapshot,
                &claim.spec,
                previous.as_ref(),
                &claim.service_names,
                if failed {
                    ActivityStatus::Failure
                } else if has_findings {
                    ActivityStatus::Warning
                } else {
                    ActivityStatus::Success
                },
                |stack| apply_info(claim, stack, result),
            )
            .await?;
            finish_receipt(
                &mut tx,
                claim,
                activity_id,
                if failed {
                    "Failed"
                } else if has_findings {
                    "Warning"
                } else {
                    "Succeeded"
                },
            )
            .await?;
            webhooks::settle(&mut tx, claim, None).await?;
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn fail_apply_impl<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        message: &'a str,
        status: StackReleaseStatus,
        webhook_failure: Option<&'static str>,
        may_have_applied: bool,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let keep_claim = status == StackReleaseStatus::Applying;
            let status = status.as_str();
            let control = if keep_claim { "Processing" } else { "Idle" };
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let row = sqlx::query("SELECT s.description,s.stacksource,s.driftpolicy,s.applyfindings,r.version FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 AND r.id=$2 AND s.rowversion=$3 AND s.controlstate='Processing' FOR NO KEY UPDATE OF s")
                .bind(claim.stack_id).bind(claim.release_id).bind(claim.row_version).fetch_optional(&mut *tx).await.map_err(storage)?
                .ok_or_else(|| StackError::Conflict("The Stack operation was superseded.".into()))?;
            let release_changed=sqlx::query("UPDATE stackreleases SET status=$3 WHERE id=$1 AND stackid=$2 AND status='Applying'").bind(claim.release_id).bind(claim.stack_id).bind(status).execute(&mut *tx).await.map_err(storage)?.rows_affected();
            let stack_changed=sqlx::query("UPDATE stacks SET controlstate=$3,controlstartedat=CASE WHEN $4 THEN controlstartedat ELSE NULL END,controltriggeredby=CASE WHEN $4 THEN controltriggeredby ELSE NULL END,applyservices=CASE WHEN $4 THEN applyservices ELSE '{}'::text[] END,rowversion=rowversion+1 WHERE id=$1 AND currentstackreleaseid=$2 AND controlstate='Processing'")
                .bind(claim.stack_id).bind(claim.release_id).bind(control).bind(keep_claim).execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if release_changed != 1 || stack_changed != 1 {
                return Err(StackError::Conflict(
                    "The Stack operation was superseded.".to_owned(),
                ));
            }
            if may_have_applied {
                mark_mixed_files(&mut tx, claim).await?;
            }
            if keep_claim {
                // Recovery takes the next version of this claim. The public attempt ID
                // stays at the admission version even across multiple timeouts.
                sqlx::query(
                    "UPDATE operationreceipts SET claimversion=claimversion+1,status='Unconfirmed'
                    WHERE targetid=$1 AND claimversion=$2 AND actorid=$3
                    AND kind IN ('Stack','Rollback') AND finishedat IS NULL",
                )
                .bind(claim.stack_id)
                .bind(claim.row_version)
                .bind(claim.actor_id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            } else {
                release_pending_namespace(&mut tx, claim).await?;
                webhooks::settle(&mut tx, claim, webhook_failure).await?;
                let snapshot = stack_snapshot(
                    claim.stack_id,
                    &claim.name,
                    row.try_get("description").map_err(storage)?,
                    parse_stack_source(row.try_get("stacksource").map_err(storage)?)?,
                    StackDriftPolicy::from_storage_value(
                        row.try_get("driftpolicy").map_err(storage)?,
                    )?,
                    claim.platform_id,
                    &claim.spec,
                    actor,
                    row.try_get("version").map_err(storage)?,
                );
                let recorded = row
                    .try_get::<Vec<String>, _>("applyfindings")
                    .map_err(storage)?;
                let warnings = recorded
                    .into_iter()
                    .filter(|finding| !message.lines().any(|line| line == finding))
                    .collect();
                let result = StackResultActivitySnapshot::new(
                    None,
                    Some(message.to_owned()),
                    None,
                    AdmissionMessages {
                        warnings,
                        notices: Vec::new(),
                    },
                );
                let activity_id = insert_snapshot_activity(
                    &mut tx,
                    self.protector.as_deref(),
                    claim.platform_id,
                    actor,
                    snapshot,
                    &claim.spec,
                    None,
                    &claim.service_names,
                    ActivityStatus::Failure,
                    |stack| apply_info(claim, stack, result),
                )
                .await?;
                finish_receipt(&mut tx, claim, activity_id, "Failed").await?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}

// Git resolution may have advanced the release after admission.
async fn finish_receipt(
    tx: &mut Transaction<'_, Postgres>,
    claim: &StackOperationClaim,
    activity: Uuid,
    status: &str,
) -> Result<(), StackError> {
    sqlx::query("UPDATE operationreceipts SET status=$4,releaseid=$5,activityid=$6,finishedat=clock_timestamp()
        WHERE targetid=$1 AND claimversion=$2 AND actorid=$3
        AND kind IN ('Stack','Rollback') AND finishedat IS NULL")
        .bind(claim.stack_id).bind(claim.row_version).bind(claim.actor_id).bind(status)
        .bind(claim.release_id).bind(activity).execute(&mut **tx).await.map_err(storage)?;
    Ok(())
}
impl PostgresStackRepository {
    pub(super) fn stale_apply_claims_impl(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackOperationClaim)>, StackError>> {
        Box::pin(async move {
            sqlx::query("SELECT s.id,s.name,s.rowversion,s.applyservices,s.controltriggeredby,s.currentstackreleaseid,r.platformid,r.spec,p.platformdescriptor,
                CASE WHEN o.kind='Rollback' THEN 'Rollback' ELSE 'Apply' END AS operation
                FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid JOIN platforms p ON p.id=r.platformid
                LEFT JOIN operationreceipts o ON o.targetid=s.id AND o.claimversion=s.rowversion AND o.actorid=s.controltriggeredby
                    AND o.kind IN ('Stack','Rollback') AND o.finishedat IS NULL
                WHERE s.controlstate='Processing' AND s.containeroperationid IS NULL AND s.controlstartedat <= $1 AND r.status='Applying' AND s.controltriggeredby IS NOT NULL ORDER BY s.controlstartedat,s.id LIMIT $2")
                .bind(started_before).bind(limit).fetch_all(&self.pool).await.map_err(storage)?.into_iter().map(|row| {
                    let id:Uuid=row.try_get("id").map_err(storage)?;
                    let spec=read_spec(self.protector.as_deref(), row.try_get("spec").map_err(storage)?)?;
                    let descriptor:Value=row.try_get("platformdescriptor").map_err(storage)?;
                    let platform_type=crate::persistence::postgres::platforms::classification::platform_kind(descriptor.get("$type").and_then(Value::as_str).unwrap_or("Docker")).map_err(storage)?;
                    let name:String=row.try_get("name").map_err(storage)?;
                    let actor=ActorId::new(row.try_get("controltriggeredby").map_err(storage)?);
                    Ok((actor,StackOperationClaim {registry_association:None, stack_id:id,release_id:row.try_get("currentstackreleaseid").map_err(storage)?,platform_id:row.try_get("platformid").map_err(storage)?,project_name:spec.common().project_name.clone().unwrap_or_else(|| normalize_project_name(&name,id)),platform_type,spec,row_version:row.try_get("rowversion").map_err(storage)?,actor_id:actor.value(),name,operation:row.try_get("operation").map_err(storage)?,service_names:row.try_get("applyservices").map_err(storage)? }))
                }).collect()
        })
    }
}

async fn release_pending_namespace(
    tx: &mut Transaction<'_, Postgres>,
    claim: &StackOperationClaim,
) -> Result<(), StackError> {
    sqlx::query(
        "DELETE FROM stackswarmnamespacereservations WHERE stackid=$1 AND applyingreleaseid=$2",
    )
    .bind(claim.stack_id)
    .bind(claim.release_id)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    Ok(())
}

// Any rollout can replace one service before another fails. Only a
// successful full Apply can prove all services use the same file set again.
async fn mark_mixed_files(
    tx: &mut Transaction<'_, Postgres>,
    claim: &StackOperationClaim,
) -> Result<(), StackError> {
    sqlx::query("UPDATE stacks SET mixedfiles=true WHERE id=$1 AND lastappliedfilesetid IS DISTINCT FROM $2")
        .bind(claim.stack_id).bind(claim.spec.common().file_set_id).execute(&mut **tx).await.map_err(storage)?;
    Ok(())
}

fn apply_info(
    claim: &StackOperationClaim,
    stack: StackActivitySnapshot,
    result: StackResultActivitySnapshot,
) -> ActivityEventInfo {
    if claim.operation == "Rollback" {
        ActivityEventInfo::StackRollback {
            old_stack: None,
            new_stack: Some(stack),
            result,
        }
    } else {
        ActivityEventInfo::StackApplied {
            stack: Some(stack),
            result,
        }
    }
}
