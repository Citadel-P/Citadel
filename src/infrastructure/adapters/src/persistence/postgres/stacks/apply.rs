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
            if let Some(inputs) = options.git_inputs {
                update_checks::lock_git_inputs(&mut tx, current_release, inputs).await?;
            }
            let mut release_id = current_release;
            let mut spec = read_spec(
                self.protector.as_deref(),
                row.try_get("spec").map_err(storage)?,
            )?;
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
            let mut rollback_update_state = None;
            let operation = if let Some(selected) = rollback_release_id {
                let rollback=sqlx::query("SELECT platformid,spec FROM stackreleases WHERE id=$1 AND stackid=$2 AND status='Healthy'")
                    .bind(selected).bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or_else(|| StackError::Validation("Only a previous healthy Stack release can be rolled back.".to_owned()))?;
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
                rollback_update_state = update_checks::after_spec_change(&row, &spec, &restored)?;
                spec = restored;
                "Rollback"
            } else {
                "Apply"
            };
            options
                .caller
                .filter(|caller| caller.actor() == actor)
                .unwrap_or_else(|| actor.into())
                .authorize_commands(&spec)?;
            authorize_host_commands(&mut tx, actor, administrator, &spec).await?;
            if rollback_release_id.is_some() || has_snapshot {
                // The preserved snapshot is the deployed definition. The edited
                // row must never become a healthy historical release itself.
                if has_snapshot {
                    sqlx::query("UPDATE stackreleases SET status='Created' WHERE id=$1")
                        .bind(current_release)
                        .execute(&mut *tx)
                        .await
                        .map_err(storage)?;
                }
                let next = next_version(row.try_get("version").map_err(storage)?);
                release_id = Uuid::now_v7();
                sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid) VALUES($1,$2,$3,'Applying',$4,$5,$6,$7)")
                    .bind(release_id).bind(id).bind(platform_id).bind(next).bind(seal_spec(self.protector.as_deref(),spec.to_storage_value()?).map_err(storage)?).bind(Utc::now()).bind(actor.value())
                    .execute(&mut *tx).await.map_err(storage)?;
                sqlx::query("UPDATE stacks SET currentstackreleaseid=$2,stackupdatestate=COALESCE($3::json,stackupdatestate) WHERE id=$1")
                    .bind(id)
                    .bind(release_id)
                    .bind(rollback_update_state)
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
            sqlx::query("UPDATE stacks SET applyingbindings=NULL,applyfindings='{}',healthappliedspec=NULL,healthappliedplatformid=NULL,controlstate='Processing',controlstartedat=$2,controltriggeredby=$3,applyservices=$4,rowversion=rowversion+1 WHERE id=$1")
                .bind(id).bind(now).bind(actor.value()).bind(&options.service_names).execute(&mut *tx).await.map_err(storage)?;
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
    pub(super) fn record_apply_source_impl<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        source: &'a StackReleaseSource,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let changed=sqlx::query("UPDATE stackreleases r SET source=$4 FROM stacks s WHERE s.id=$1 AND s.currentstackreleaseid=$2 AND s.rowversion=$3 AND s.controlstate='Processing' AND r.id=$2 AND r.stackid=s.id AND r.status='Applying'")
                .bind(claim.stack_id).bind(claim.release_id).bind(claim.row_version).bind(source.to_storage_value()?).execute(&self.pool).await.map_err(storage)?.rows_affected();
            if changed != 1 {
                return Err(StackError::Conflict(
                    "The Stack changed before its source could be recorded.".into(),
                ));
            }
            Ok(())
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
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let row=sqlx::query("SELECT s.name,s.description,s.stacksource,s.driftpolicy,s.stackupdatestate,s.applyfindings,r.spec,r.version FROM stacks s JOIN stackreleases r ON r.id=$2 AND r.stackid=s.id WHERE s.id=$1 AND s.currentstackreleaseid=$2 AND s.controlstate='Processing' AND s.rowversion=$3 FOR NO KEY UPDATE OF s,r")
                .bind(claim.stack_id).bind(claim.release_id).bind(claim.row_version).fetch_optional(&mut *tx).await.map_err(storage)?;
            let Some(row) = row else {
                // A committed completion can be retried after its acknowledgement
                // is lost. Accept only the same version and persisted outcome.
                let stored: Option<Value> = sqlx::query_scalar("SELECT r.spec FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 AND r.id=$2 AND s.rowversion=$3 AND s.controlstate='Idle' AND r.status=$4 AND r.resourcebindings::jsonb=$5::jsonb AND ($6::jsonb IS NULL OR r.source::jsonb=$6::jsonb)")
                    .bind(claim.stack_id).bind(claim.release_id).bind(claim.row_version + 1)
                    .bind(result.status.as_str())
                    .bind(ResourceBindingSnapshot::list_to_storage_value(bindings)?)
                    .bind(source.map(StackReleaseSource::to_storage_value).transpose()?)
                    .fetch_optional(&mut *tx).await.map_err(storage)?;
                let completed = match stored {
                    Some(value) => {
                        open_spec(self.protector.as_deref(), value).map_err(storage)?
                            == claim.spec.to_storage_value()?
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
            let update_state = if let Some(source) =
                source.filter(|source| source.source_type == StackSource::Git)
            {
                let mut state = StackUpdateState::from_storage_value(
                    row.try_get("stackupdatestate").map_err(storage)?,
                )?;
                let changed = state.record_applied_commit(
                    &source.resolved_commit_sha,
                    source.requested_commit_sha.as_deref(),
                    Utc::now(),
                );
                if result.status == StackReleaseStatus::Healthy {
                    crate::persistence::postgres::alerts::update_resolution::enqueue_stack_git(
                        &mut tx,
                        claim.stack_id,
                        &state,
                    )
                    .await
                    .map_err(storage)?;
                }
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
            let stored_spec = store_spec(
                self.protector.as_deref(),
                &claim.spec,
                &row.try_get("spec").map_err(storage)?,
            )?;
            let changed=sqlx::query("UPDATE stackreleases SET status=$3,resourcebindings=$4,source=COALESCE($5::json,source),spec=$6 WHERE id=$1 AND stackid=$2 AND status='Applying'")
                .bind(claim.release_id).bind(claim.stack_id).bind(result.status.as_str()).bind(ResourceBindingSnapshot::list_to_storage_value(bindings)?).bind(source).bind(&stored_spec)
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
            if claim.service_names.is_empty() && result.status == StackReleaseStatus::Healthy {
                sqlx::query(
                    "UPDATE stacks SET healthappliedspec=$2,lastappliedspec=$2,lastappliedbindings=applyingbindings,applyingbindings=NULL,healthappliedplatformid=$3,lastappliedcontainers=COALESCE($4,lastappliedcontainers),appliedservicemounts=COALESCE($5,appliedservicemounts),lastappliedgitcommitsha=$6,lastappliedfilesetid=$7,mixedfiles=false WHERE id=$1",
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
            let snapshot = stack_snapshot(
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
            let result = StackResultActivitySnapshot::new(
                container_ids.map(|ids| ids.observed.clone()),
                Some(format!("Stack {action} completed.")),
                serde_json::to_value(bindings).ok(),
                AdmissionMessages {
                    warnings: findings.into_iter().collect(),
                    notices,
                },
            );
            let info = if claim.operation == "Rollback" {
                ActivityEventInfo::StackRollback {
                    old_stack: None,
                    new_stack: Some(snapshot),
                    result,
                }
            } else {
                ActivityEventInfo::StackApplied {
                    stack: Some(snapshot),
                    result,
                }
            };
            insert_stack_activity(
                &mut tx,
                claim.stack_id,
                &claim.name,
                claim.platform_id,
                actor,
                info,
                if has_findings {
                    ActivityStatus::Warning
                } else {
                    ActivityStatus::Success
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
            if !keep_claim {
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
                let info = if claim.operation == "Rollback" {
                    ActivityEventInfo::StackRollback {
                        old_stack: None,
                        new_stack: Some(snapshot),
                        result,
                    }
                } else {
                    ActivityEventInfo::StackApplied {
                        stack: Some(snapshot),
                        result,
                    }
                };
                insert_stack_activity(
                    &mut tx,
                    claim.stack_id,
                    &claim.name,
                    claim.platform_id,
                    actor,
                    info,
                    ActivityStatus::Failure,
                )
                .await?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn stale_apply_claims_impl(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackOperationClaim)>, StackError>> {
        Box::pin(async move {
            sqlx::query("SELECT s.id,s.name,s.rowversion,s.applyservices,s.controltriggeredby,s.currentstackreleaseid,r.platformid,r.spec,p.platformdescriptor FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid JOIN platforms p ON p.id=r.platformid WHERE s.controlstate='Processing' AND s.containeroperationid IS NULL AND s.controlstartedat <= $1 AND r.status='Applying' AND s.controltriggeredby IS NOT NULL ORDER BY s.controlstartedat,s.id LIMIT $2")
                .bind(started_before).bind(limit).fetch_all(&self.pool).await.map_err(storage)?.into_iter().map(|row| {
                    let id:Uuid=row.try_get("id").map_err(storage)?;
                    let spec=read_spec(self.protector.as_deref(), row.try_get("spec").map_err(storage)?)?;
                    let descriptor:Value=row.try_get("platformdescriptor").map_err(storage)?;
                    let platform_type=crate::persistence::postgres::platforms::classification::platform_kind(descriptor.get("$type").and_then(Value::as_str).unwrap_or("Docker")).map_err(storage)?;
                    let name:String=row.try_get("name").map_err(storage)?;
                    let actor=ActorId::new(row.try_get("controltriggeredby").map_err(storage)?);
                    Ok((actor,StackOperationClaim {registry_association:None, stack_id:id,release_id:row.try_get("currentstackreleaseid").map_err(storage)?,platform_id:row.try_get("platformid").map_err(storage)?,project_name:spec.common().project_name.clone().unwrap_or_else(|| normalize_project_name(&name,id)),platform_type,spec,row_version:row.try_get("rowversion").map_err(storage)?,actor_id:actor.value(),name,operation:"Apply".to_owned(),service_names:row.try_get("applyservices").map_err(storage)? }))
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
