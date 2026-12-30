use super::*;
use citadel_primitives::AuthorizedResource;
impl PostgresStackRepository {
    pub(super) fn update_check_candidates_impl(
        &self,
        after: Uuid,
        images: bool,
        limit: i64,
        reference: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<StackCheckCandidate>, StackError>> {
        Box::pin(update_checks::candidates(
            &self.pool, after, images, limit, reference,
        ))
    }
}
impl PostgresStackRepository {
    pub(super) fn save_update_check_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        expected: &'a citadel_stacks::Stack,
        check: &'a citadel_stacks::StackUpdateCheck,
        git_inputs: Option<GitCheckInputs>,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(update_checks::save(
            self,
            actor,
            administrator,
            expected,
            check,
            git_inputs,
        ))
    }
}
impl PostgresStackRepository {
    pub(super) fn enqueue_webhook_impl<'a>(
        &'a self,
        expected: &'a citadel_stacks::Stack,
        commit: Option<&'a str>,
        compare_paths: bool,
    ) -> BoxFuture<'a, Result<citadel_stacks::StackWebhookOutcome, StackError>> {
        Box::pin(self.enqueue_stack_webhook(expected, commit, compare_paths))
    }
}
impl PostgresStackRepository {
    pub(super) fn ready_webhooks_impl(
        &self,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<citadel_stacks::StackWebhookJob>, StackError>> {
        webhooks::ready(&self.pool, limit)
    }
}
impl PostgresStackRepository {
    pub(super) fn discard_webhook_impl(&self, id: Uuid) -> BoxFuture<'_, Result<(), StackError>> {
        Box::pin(async move {
            sqlx::query("DELETE FROM stackwebhookdeployqueue WHERE id=$1 AND status IN ('Queued','Checking')")
                .bind(id)
                .execute(&self.pool)
                .await
                .map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn record_drift_impl<'a>(
        &'a self,
        expected: &'a citadel_stacks::StackDriftContext,
        status: StackReleaseStatus,
        info: ActivityEventInfo,
    ) -> BoxFuture<'a, Result<bool, StackError>> {
        Box::pin(drift::record(&self.pool, expected, status, info))
    }
}
impl PostgresStackRepository {
    pub(super) fn drift_monitor_candidates_impl(
        &self,
        after: Option<Uuid>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<citadel_stacks::StackDriftContext>, StackError>> {
        Box::pin(async move {
            sqlx::query(include_str!("drift_candidates.sql"))
                .bind(after)
                .bind(limit)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(drift::context)
                .collect()
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn create_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        input: &'a CreateStack,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let id = Uuid::now_v7();
            let mut input = input.clone();
            self.save_files(&mut tx, actor, administrator, id, None, &mut input.spec)
                .await?;
            create_in_transaction(
                self.protector.as_deref(),
                &mut tx,
                actor,
                administrator,
                id,
                &input,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            self.get_authorized_impl(actor, administrator, id).await
        })
    }
}
impl PostgresStackRepository {
    async fn snapshot_exists(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        stack: Uuid,
        release: Uuid,
        applied: &Value,
        current_applied: bool,
    ) -> Result<bool, StackError> {
        use futures_util::TryStreamExt;
        // A failed or scoped apply can leave an older snapshot as the last
        // successful deployment. Its ciphertext changes independently on rotation.
        let mut candidates = sqlx::query_as::<_, (bool, Value)>(
            "SELECT s.version=r.version, s.spec FROM stackreleases s
             JOIN stackreleases r ON r.id=$2 AND r.stackid=s.stackid
             WHERE s.stackid=$1 AND s.id<>r.id AND s.status='Healthy'
               AND (s.version=r.version OR (NOT $4 AND s.platformid=r.platformid
                    AND (s.spec #- '{Webhook,Secret}') = ($3::jsonb #- '{Webhook,Secret}')))",
        )
        .bind(stack)
        .bind(release)
        .bind(applied)
        .bind(current_applied)
        .fetch(&mut **tx);
        let key = self.protector.as_deref();
        let mut opened = None;
        while let Some((same_version, spec)) = candidates.try_next().await.map_err(storage)? {
            if same_version || spec == *applied {
                return Ok(true);
            }
            if opened.is_none() {
                opened = Some(read_spec(key, applied.clone())?);
            }
            if Some(&read_spec(key, spec)?) == opened.as_ref() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn update_impl<'a>(
        &'a self,
        caller: citadel_stacks::StackCaller,
        administrator: bool,
        id: Uuid,
        expected_row_version: i64,
        input: &'a UpdateStack,
        spec: &'a StackSpec,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        Box::pin(async move {
            let update = self
                .stage_update(caller, administrator, id, expected_row_version, input, spec)
                .await?;
            update
                .commit(self, caller.actor(), ActivityStatus::Success)
                .await?;
            self.get_authorized_impl(caller.actor(), administrator, id)
                .await
        })
    }

    pub(super) fn stage_update<'a>(
        &'a self,
        caller: citadel_stacks::StackCaller,
        administrator: bool,
        id: Uuid,
        expected_row_version: i64,
        input: &'a UpdateStack,
        spec: &'a StackSpec,
    ) -> BoxFuture<'a, Result<PendingStackUpdate, StackError>> {
        Box::pin(async move {
            let actor = caller.actor();
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor,
                administrator,
                id,
                policy::WriteStack::REQUIREMENT,
            )
            .await?;
            if let Some(destination) = input.platform_id {
                sqlx::query("SELECT id FROM platforms WHERE id=$2 OR id=(SELECT r.platformid FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1) ORDER BY id FOR NO KEY UPDATE")
                    .bind(id).bind(destination).fetch_all(&mut *tx).await.map_err(storage)?;
            }
            let row=sqlx::query(
                "SELECT s.*,r.platformid,r.status release_status,r.version,r.spec release_spec,
                        (r.resourcebindings IS NOT NULL AND
                         lower(COALESCE(r.source->>'ResolvedCommitSha',r.source->>'resolvedCommitSha'))
                         = lower(s.lastappliedgitcommitsha)) IS TRUE AS applied_git_release
                 FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
                 WHERE s.id=$1 FOR NO KEY UPDATE OF s,r",
            )
                .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
            ensure_idle(&row)?;
            if row.try_get::<i64, _>("rowversion").map_err(storage)? != expected_row_version {
                return Err(StackError::Conflict(
                    "The Stack configuration changed while it was being updated.".to_owned(),
                ));
            }
            let old_platform: Uuid = row.try_get("platformid").map_err(storage)?;
            let new_platform = input.platform_id.unwrap_or(old_platform);
            if new_platform != old_platform {
                let has_copied_storage: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM resourcecopies WHERE destinationid=$1 AND status='Succeeded')",
                )
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                if has_copied_storage {
                    return Err(StackError::Validation(
                        "This Stack's copied volumes are tied to its destination Platform. Create another copy to use a different Platform.".to_owned(),
                    ));
                }
            }
            let old_status = row
                .try_get::<&str, _>("release_status")
                .map_err(storage)?
                .parse::<StackReleaseStatus>()
                .map_err(storage)?;
            if new_platform != old_platform
                && !matches!(
                    old_status,
                    StackReleaseStatus::Created | StackReleaseStatus::Failed
                )
            {
                return Err(StackError::Validation(
                    "A deployed Stack cannot be moved to another Platform.".to_owned(),
                ));
            }
            let platform_kind = ensure_same_platform_type(
                &mut tx,
                actor,
                administrator,
                old_platform,
                new_platform,
            )
            .await?;
            authorize_host_commands(&mut tx, actor, administrator, spec).await?;
            spec.validate_update_behavior(platform_kind)?;
            validate_references(&mut tx, spec).await?;
            let old_name: String = row.try_get("name").map_err(storage)?;
            let next_name = input.name.as_deref().unwrap_or(&old_name);
            let project = spec
                .common()
                .project_name
                .clone()
                .unwrap_or_else(|| normalize_project_name(next_name, id));
            ensure_project_identity(&mut tx, id, new_platform, &project).await?;
            if !next_name.eq_ignore_ascii_case(&old_name) {
                lock_name(&mut tx, next_name).await?;
                ensure_name_available(&mut tx, next_name, Some(id)).await?;
            }
            let old_description: Option<String> = row.try_get("description").map_err(storage)?;
            let next_description = input
                .description
                .clone()
                .unwrap_or_else(|| old_description.clone());
            let old_spec_value: Value = row.try_get("release_spec").map_err(storage)?;
            let old_spec = read_spec(self.protector.as_deref(), old_spec_value.clone())?;
            let mut next = spec.clone();
            host::preserve_source(
                &old_spec,
                &mut next,
                administrator,
                old_platform == new_platform,
            )?;
            sops::associate(
                &mut tx,
                actor,
                administrator,
                Some((id, old_platform, &old_spec)),
                new_platform,
                &next,
                false,
            )
            .await?;
            self.save_files(
                &mut tx,
                actor,
                administrator,
                id,
                old_spec.common().file_set_id,
                &mut next,
            )
            .await?;
            let spec = &next;
            if spec.common().file_set_id.is_some()
                && (old_platform != new_platform || spec.has_host_commands())
            {
                return Err(StackError::Validation(
                    "Remove attachments before moving the Stack or adding deploy hooks.".into(),
                ));
            }
            let old_drift =
                StackDriftPolicy::from_storage_value(row.try_get("driftpolicy").map_err(storage)?)?;
            let new_drift = input
                .drift_policy
                .clone()
                .unwrap_or_else(|| old_drift.clone())
                .normalized();
            let release_id: Uuid = row.try_get("currentstackreleaseid").map_err(storage)?;
            let version: String = row.try_get("version").map_err(storage)?;
            let changed_definition = old_platform != new_platform || old_spec != *spec;
            // Start/Stop can change the release status without deploying the draft.
            // A failed or scoped Apply clears the health evidence but retains
            // lastappliedspec, which may already belong to a previous release.
            // After a failed Git rollout the previous full release is already
            // in history. Never pair its spec with the failed draft's source.
            let git = matches!(old_spec, StackSpec::Git { .. });
            if changed_definition
                && (!git
                    || row
                        .try_get::<bool, _>("applied_git_release")
                        .map_err(storage)?)
                && let Some(applied) = row
                    .try_get::<Option<Value>, _>("lastappliedspec")
                    .map_err(storage)?
            {
                let mut snapshot = StackSpec::from_storage_value(applied)?;
                snapshot.common_mut().project_name.get_or_insert_with(|| {
                    old_spec
                        .common()
                        .project_name
                        .clone()
                        .unwrap_or_else(|| normalize_project_name(&old_name, id))
                });
                // Identical Git specs can represent different deployed commits.
                // Once the source matches, only a snapshot of this version counts.
                let current_applied = git
                    || row
                        .try_get::<Option<Uuid>, _>("healthappliedplatformid")
                        .map_err(storage)?
                        == Some(old_platform);
                let stored = snapshot.to_storage_value()?;
                if !self
                    .snapshot_exists(&mut tx, id, release_id, &stored, current_applied)
                    .await?
                {
                    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,source,resourcebindings,createdat,createdbyactorid)
                        SELECT $1,stackid,platformid,'Healthy',version,$3,source,resourcebindings,createdat,createdbyactorid
                        FROM stackreleases WHERE id=$2")
                        .bind(Uuid::now_v7()).bind(release_id).bind(stored)
                        .execute(&mut *tx).await.map_err(storage)?;
                }
            }
            if old_platform != new_platform {
                sqlx::query("UPDATE stacks SET lastappliedcontainers='{}',appliedservicemounts='[]',lastappliedgitcommitsha=NULL,lastappliedfilesetid=NULL,lastappliedspec=NULL,importreference=NULL,lastappliedbindings=NULL,mixedfiles=false WHERE id=$1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                crate::persistence::postgres::platforms::security::reset_moved_stack(
                    &mut tx,
                    id,
                    old_name.clone(),
                    old_platform,
                    new_platform,
                    caller,
                    administrator,
                )
                .await?;
                sqlx::query("DELETE FROM workloadassessments WHERE stackid=$1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
            }
            let next_spec = store_spec(self.protector.as_deref(), spec, &old_spec_value)?;
            sqlx::query("UPDATE stackreleases SET platformid=$2,spec=$3 WHERE id=$1")
                .bind(release_id)
                .bind(new_platform)
                .bind(&next_spec)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            let changes = self
                .compare_inputs(
                    &mut tx,
                    id,
                    Some((&old_spec).into()),
                    spec.into(),
                    files::InputComparison::Save,
                )
                .await?;
            if let Some(old) = old_spec.common().file_set_id
                && Some(old) != spec.common().file_set_id
            {
                super::files::discard_draft(&mut tx, id, old).await?;
            }
            let update_state = if changed_definition {
                update_checks::invalidate_observation(
                    &row,
                    old_spec.git_tracking_changed(spec),
                    &[],
                )?
            } else {
                None
            };
            sqlx::query("UPDATE stacks SET name=$2,description=$3,driftpolicy=$4,stackupdatestate=COALESCE($5::json,stackupdatestate),rowversion=rowversion+1 WHERE id=$1")
                .bind(id).bind(next_name).bind(&next_description).bind(new_drift.to_storage_value()?)
                .bind(update_state)
                .execute(&mut *tx).await.map_err(database_error)?;
            let source = parse_stack_source(row.try_get("stacksource").map_err(storage)?)?;
            let old_snapshot = stack_snapshot(
                id,
                &old_name,
                old_description,
                source,
                old_drift,
                old_platform,
                &old_spec,
                ActorId::new(row.try_get("createdbyactorid").map_err(storage)?),
                &version,
            );
            let mut new_snapshot = stack_snapshot(
                id,
                next_name,
                next_description,
                source,
                new_drift,
                new_platform,
                spec,
                actor,
                &version,
            );
            let release = new_snapshot
                .stack_release
                .as_mut()
                .ok_or(StackError::NotFound)?;
            if !changes.is_empty() {
                release["HasFileChanges"] = json!(true);
            }
            // Interpolation, bindings or ordering can change without a text diff.
            // Keep private names, binding details and revision IDs out of the feed.
            if old_spec.common().file_set_id != spec.common().file_set_id
                && changes.iter().all(|file| file.role == "compose")
            {
                release["AttachmentSettingsChanged"] = json!(true);
            }
            Ok(PendingStackUpdate {
                tx,
                platform: new_platform,
                old_stack: old_snapshot,
                new_stack: new_snapshot,
                changes,
            })
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn update_metadata_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        description: Option<&'a str>,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor,
                administrator,
                id,
                policy::WriteStack::REQUIREMENT,
            )
            .await?;
            let row=sqlx::query("SELECT s.name,s.description,s.stacksource,s.driftpolicy,s.createdbyactorid,s.controlstate,r.platformid,r.spec,r.version FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 FOR NO KEY UPDATE OF s")
                .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
            ensure_idle(&row)?;
            let name: String = row.try_get("name").map_err(storage)?;
            let old_description: Option<String> = row.try_get("description").map_err(storage)?;
            let platform_id: Uuid = row.try_get("platformid").map_err(storage)?;
            let source = parse_stack_source(row.try_get("stacksource").map_err(storage)?)?;
            let drift =
                StackDriftPolicy::from_storage_value(row.try_get("driftpolicy").map_err(storage)?)?;
            let spec = StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
            let version: String = row.try_get("version").map_err(storage)?;
            let created_by = ActorId::new(row.try_get("createdbyactorid").map_err(storage)?);
            sqlx::query("UPDATE stacks SET description=$2,rowversion=rowversion+1 WHERE id=$1")
                .bind(id)
                .bind(description)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            insert_stack_activity(
                &mut tx,
                id,
                &name,
                platform_id,
                actor,
                ActivityEventInfo::StackUpdated {
                    old_stack: stack_snapshot(
                        id,
                        &name,
                        old_description,
                        source,
                        drift.clone(),
                        platform_id,
                        &spec,
                        created_by,
                        &version,
                    ),
                    new_stack: stack_snapshot(
                        id,
                        &name,
                        description.map(str::to_owned),
                        source,
                        drift,
                        platform_id,
                        &spec,
                        actor,
                        &version,
                    ),
                },
                ActivityStatus::Success,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            self.get_authorized_impl(actor, administrator, id).await
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn rename_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        name: &'a str,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_access(
                &mut tx,
                actor,
                administrator,
                id,
                policy::WriteStack::REQUIREMENT,
            )
            .await?;
            let row=sqlx::query("SELECT s.name,s.controlstate,r.platformid,r.spec FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 FOR NO KEY UPDATE OF s,r")
                .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
            ensure_idle(&row)?;
            let old_name: String = row.try_get("name").map_err(storage)?;
            lock_name(&mut tx, name).await?;
            ensure_name_available(&mut tx, name, Some(id)).await?;
            let mut spec = StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
            if spec.common().project_name.is_none() {
                spec.common_mut().project_name = Some(normalize_project_name(&old_name, id));
                sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
                    .bind(id).bind(spec.to_storage_value()?).execute(&mut *tx).await.map_err(storage)?;
            }
            sqlx::query("UPDATE stacks SET name=$2,rowversion=rowversion+1 WHERE id=$1")
                .bind(id)
                .bind(name)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            let platform_id: Uuid = row.try_get("platformid").map_err(storage)?;
            insert_stack_activity(
                &mut tx,
                id,
                name,
                platform_id,
                actor,
                ActivityEventInfo::StackRenamed {
                    old_name,
                    new_name: name.to_owned(),
                },
                ActivityStatus::Success,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            self.get_authorized_impl(actor, administrator, id).await
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn import_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        input: &'a ImportComposeProject,
        claim: &'a StackImportClaim,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let offline = sqlx::query_scalar::<_, bool>(
                "SELECT status='Offline' FROM platforms WHERE id=$1 FOR SHARE",
            )
            .bind(input.platform_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(StackError::NotFound)?;
            let platform_kind =
                ensure_platform(&mut tx, actor, administrator, input.platform_id).await?;
            authorize_host_commands(&mut tx, actor, administrator, &input.spec).await?;
            input.spec.validate_update_behavior(platform_kind)?;
            if claim.platform_id != input.platform_id
                || claim.project_name != input.project_name
                || claim.import_kind != input.import_kind
            {
                return Err(StackError::Conflict(
                    "The Stack import source changed.".into(),
                ));
            }
            if let Some(owner) = claim.orphaned_owner_id
                && sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM stacks WHERE id=$1)")
                    .bind(owner)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(storage)?
            {
                return Err(StackError::Conflict(
                    "The project is owned by an existing Citadel Stack.".into(),
                ));
            }
            let status = if claim.import_kind == citadel_stacks::StackImportKind::ComposeProject {
                // Use the same locked inventory rows for identity and initial runtime status.
                let members = sqlx::query_as::<_, (String, String)>("SELECT dockercontainerid,CASE WHEN projectionstalesince IS NULL THEN lower(state) ELSE 'unknown' END FROM containers WHERE platformid=$1 AND stack=$2 FOR UPDATE")
                    .bind(input.platform_id).bind(&claim.project_name).fetch_all(&mut *tx).await.map_err(storage)?;
                if members
                    .iter()
                    .map(|(id, _)| id)
                    .collect::<std::collections::BTreeSet<_>>()
                    != claim.container_ids.iter().collect()
                {
                    return Err(StackError::Conflict(
                        "The Compose project changed while it was being imported.".into(),
                    ));
                }
                if offline {
                    StackReleaseStatus::Degraded
                } else {
                    let states: Vec<_> = members.iter().map(|(_, state)| state.as_str()).collect();
                    super::super::platforms::status::stack_status(&states, true)
                }
            } else {
                use crate::connectors::containers::ownership::{Owner, owner};
                let rows = sqlx::query("SELECT dockerserviceid,labels,desiredtaskcount,runningtaskcount,updatestate,isstale FROM swarmserviceprojections WHERE platformid=$1 AND dockerstacknamespace=$2 ORDER BY dockerserviceid FOR UPDATE")
                    .bind(input.platform_id).bind(&claim.project_name).fetch_all(&mut *tx).await.map_err(storage)?;
                let ids = rows
                    .iter()
                    .map(|row| row.try_get::<String, _>("dockerserviceid"))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(storage)?;
                if ids != claim.service_ids || ids.len() != claim.service_names.len() {
                    return Err(StackError::Conflict(
                        "The Docker Stack changed while it was being imported.".into(),
                    ));
                }
                let mut services = Vec::with_capacity(rows.len());
                let mut stale = offline;
                for row in rows {
                    stale |= row.try_get::<bool, _>("isstale").map_err(storage)?;
                    services.push(citadel_platforms::RuntimeSwarmService {
                        desired_task_count: row.try_get("desiredtaskcount").map_err(storage)?,
                        running_task_count: row.try_get("runningtaskcount").map_err(storage)?,
                        update_state: row.try_get("updatestate").map_err(storage)?,
                        ..Default::default()
                    });
                    let labels =
                        serde_json::from_value(row.try_get::<Value, _>("labels").map_err(storage)?)
                            .map_err(storage)?;
                    let current =
                        owner(&labels).map_err(|message| StackError::Conflict(message.into()))?;
                    if current != claim.orphaned_owner_id.map(Owner::Stack) {
                        return Err(StackError::Conflict(
                            "The Docker Stack ownership changed while it was being imported."
                                .into(),
                        ));
                    }
                }
                if stale || services.is_empty() {
                    StackReleaseStatus::Degraded
                } else {
                    citadel_platforms::jobs::imported_stack_status(
                        &services.iter().collect::<Vec<_>>(),
                        &[],
                    )
                    .parse()
                    .map_err(storage)?
                }
            };
            validate_references(&mut tx, &input.spec).await?;
            lock_name(&mut tx, &input.name).await?;
            ensure_name_available(&mut tx, &input.name, None).await?;
            validate_tags(&mut tx, &input.tag_ids).await?;
            let id = Uuid::now_v7();
            let release_id = Uuid::now_v7();
            let now = Utc::now();
            let drift_policy = StackDriftPolicy::default();
            let selected = &input.spec;
            sops::associate(
                &mut tx,
                actor,
                administrator,
                None,
                input.platform_id,
                selected,
                false,
            )
            .await?;
            if matches!(selected, StackSpec::Host { .. }) {
                if !administrator {
                    ensure_host_files(&mut tx, actor, input.platform_id, None).await?;
                }
                if platform_kind != citadel_platforms::PlatformKind::Docker
                    || selected.common().project_name.as_ref() != Some(&claim.project_name)
                {
                    return Err(StackError::Forbidden);
                }
                host::save(&mut tx, self.protector.as_deref(), id, actor, selected).await?;
            }
            let reference = citadel_stacks::StackImportReference {
                project: claim.project_name.clone(),
                services: claim.service_names.clone(),
                swarm: claim.import_kind == citadel_stacks::StackImportKind::SwarmStack,
                git: claim.git_source.clone(),
            };
            let stored = seal_spec(self.protector.as_deref(), selected.to_storage_value()?)
                .map_err(storage)?;
            sqlx::query("INSERT INTO stacks(id,currentstackreleaseid,name,description,stacksource,stackupdatestate,driftpolicy,createdat,createdbyactorid,controlstate,rowversion,importreference)
                VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,'Idle',0,$10::jsonb || jsonb_build_object('definition',stack_import_definition($11)))")
                .bind(id).bind(release_id).bind(&input.name).bind(&input.description)
                .bind(input.spec.source().as_str()).bind(StackUpdateState::new(&input.spec).to_storage_value()?)
                .bind(drift_policy.to_storage_value()?).bind(now).bind(actor.value())
                .bind(sqlx::types::Json(reference)).bind(&stored)
                .execute(&mut *tx).await.map_err(database_error)?;
            sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid) VALUES($1,$2,$3,$7,'1',$4,$5,$6)")
                .bind(release_id).bind(id).bind(input.platform_id).bind(&stored)
                .bind(now).bind(actor.value()).bind(status.as_str()).execute(&mut *tx).await.map_err(database_error)?;
            if matches!(selected, StackSpec::Host { .. }) {
                host::link(&mut tx, id, input.platform_id, selected, false).await?;
            } else if claim.import_kind == citadel_stacks::StackImportKind::ComposeProject {
                host::guard_project(&mut tx, id, input.platform_id, &claim.project_name, None)
                    .await?;
            }
            insert_tags(&mut tx, id, actor, &input.tag_ids).await?;
            if claim.import_kind == citadel_stacks::StackImportKind::SwarmStack {
                let changed=sqlx::query("UPDATE swarmserviceprojections SET stackid=$1,ownership='CitadelStack',ownershipdiagnostic=NULL WHERE platformid=$2 AND dockerstacknamespace=$3 AND stackid IS NULL AND swarmserviceid IS NULL AND ownership IN ('DockerStackExternal','Unmanaged') AND NOT isstale")
                    .bind(id).bind(input.platform_id).bind(&claim.project_name).execute(&mut *tx).await.map_err(storage)?.rows_affected();
                if changed as usize != claim.service_names.len() {
                    return Err(StackError::Conflict(
                        "The Docker Stack changed while it was being imported.".to_owned(),
                    ));
                }
            } else {
                let changed=sqlx::query("UPDATE containers SET stackid=$1 WHERE platformid=$2 AND stackid IS NULL AND deploymentid IS NULL AND stack=$3 AND NOT isswarmtask AND NOT issystem AND COALESCE(controlstate,'Idle') <> 'Processing'")
                    .bind(id).bind(input.platform_id).bind(&claim.project_name).execute(&mut *tx).await.map_err(storage)?.rows_affected();
                if changed as usize != claim.container_ids.len() {
                    return Err(StackError::Conflict(
                        "The Compose project changed while it was being imported.".to_owned(),
                    ));
                }
            }
            sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,createdat,importedownerid,importedcontainers,importedservices) VALUES($1,$2,$3,$4,$5,$6,$7)")
                .bind(id).bind(input.platform_id).bind(&claim.project_name).bind(now)
                .bind(claim.orphaned_owner_id).bind(&claim.container_ids).bind(&claim.service_ids).execute(&mut *tx).await.map_err(database_error)?;
            let snapshot = stack_snapshot(
                id,
                &input.name,
                input.description.clone(),
                input.spec.source(),
                drift_policy,
                input.platform_id,
                &input.spec,
                actor,
                "1",
            );
            insert_snapshot_activity(
                &mut tx,
                self.protector.as_deref(),
                input.platform_id,
                actor,
                snapshot,
                &input.spec,
                None,
                &[],
                ActivityStatus::Information,
                |stack| ActivityEventInfo::StackImported {
                    stack,
                    project_name: claim.project_name.clone(),
                    service_names: claim.service_names.clone(),
                },
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            self.get_authorized_impl(actor, administrator, id).await
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn find_import_owner_impl(
        &self,
        platform_id: Uuid,
        project_name: &str,
    ) -> BoxFuture<'_, Result<Option<Uuid>, StackError>> {
        let project_name = project_name.to_owned();
        Box::pin(async move {
            sqlx::query_scalar("WITH target AS (
                SELECT NULLIF(COALESCE(platformdescriptor->>'daemonId',platformdescriptor->>'DaemonId'),'') AS daemon
                FROM platforms WHERE id=$1
            )
            SELECT stackid FROM stackswarmnamespacereservations WHERE platformid=$1 AND namespace=$2
            UNION SELECT h.stackid FROM stackhostsources h JOIN target t ON t.daemon=h.daemonid WHERE h.project=$2
            UNION SELECT n.stackid FROM stackswarmnamespacereservations n JOIN platforms p ON p.id=n.platformid
                JOIN target t ON t.daemon=COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')
                WHERE n.namespace=$2
            UNION SELECT stackid FROM swarmserviceprojections WHERE platformid=$1 AND dockerstacknamespace=$2 AND stackid IS NOT NULL
            UNION SELECT stackid FROM containers WHERE platformid=$1 AND stack=$2 AND NOT isswarmtask AND stackid IS NOT NULL LIMIT 1")
                .bind(platform_id).bind(project_name).fetch_optional(&self.pool).await.map_err(storage)
        })
    }
}

pub(super) async fn ensure_same_platform_type(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    old: Uuid,
    new: Uuid,
) -> Result<citadel_platforms::PlatformKind, StackError> {
    let kind = ensure_platform(tx, actor, administrator, new).await?;
    let rows = sqlx::query("SELECT id,platformdescriptor FROM platforms WHERE id=ANY($1::uuid[])")
        .bind(vec![old, new])
        .fetch_all(&mut **tx)
        .await
        .map_err(storage)?;
    let kinds = rows
        .into_iter()
        .filter_map(|r| r.try_get::<Value, _>("platformdescriptor").ok())
        .filter_map(|v| v.get("$type").and_then(Value::as_str).map(str::to_owned))
        .collect::<std::collections::BTreeSet<_>>();
    if kinds.len() != 1 {
        return Err(StackError::Validation(
            "A Stack cannot move between Docker Standalone and Docker Swarm Platforms.".to_owned(),
        ));
    }
    Ok(kind)
}
pub(super) async fn validate_references(
    tx: &mut Transaction<'_, Postgres>,
    spec: &StackSpec,
) -> Result<(), StackError> {
    if let Some(id) = spec.common().registry_id {
        let exists =
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM registries WHERE id=$1)")
                .bind(id)
                .fetch_one(&mut **tx)
                .await
                .map_err(storage)?;
        if !exists {
            return Err(StackError::Validation(
                "The selected Registry does not exist.".to_owned(),
            ));
        }
    }
    if let StackSpec::Git { git_repo_id, .. } = spec {
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM gitrepositories WHERE id=$1)",
        )
        .bind(git_repo_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
        if !exists {
            return Err(StackError::Validation(
                "The selected Git repository does not exist.".to_owned(),
            ));
        }
    }
    let projects: std::collections::BTreeSet<_> = spec
        .common()
        .build_image_bindings
        .iter()
        .map(|b| b.build_project_id)
        .collect();
    if !projects.is_empty() {
        let ids: Vec<_> = projects.into_iter().collect();
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM buildprojects WHERE id=ANY($1) AND archivedat IS NULL",
        )
        .bind(&ids)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
        if count != ids.len() as i64 {
            return Err(StackError::Validation(
                "A selected build project does not exist.".to_owned(),
            ));
        }
    }
    Ok(())
}
pub(super) async fn validate_tags(
    tx: &mut Transaction<'_, Postgres>,
    ids: &[Uuid],
) -> Result<(), StackError> {
    crate::persistence::postgres::tags::validate_tag_ids(tx, ids)
        .await
        .map_err(|error| match error {
            citadel_tags::TagError::Validation(message) => StackError::Validation(message),
            other => storage(other),
        })
}
pub(super) async fn insert_tags(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    actor: ActorId,
    tags: &[Uuid],
) -> Result<(), StackError> {
    crate::persistence::postgres::tags::insert_resource_tags(
        tx,
        actor,
        citadel_tags::TaggableResourceType::Stack,
        id,
        tags,
    )
    .await
    .map_err(|error| match error {
        citadel_tags::TagError::Conflict(message) => StackError::Conflict(message),
        other => storage(other),
    })
}
pub(super) async fn lock_name(
    tx: &mut Transaction<'_, Postgres>,
    name: &str,
) -> Result<(), StackError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended(lower($1),2))")
        .bind(name)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    Ok(())
}
pub(super) fn next_version(value: &str) -> String {
    value
        .parse::<u64>()
        .map_or_else(|_| format!("{value}.1"), |v| (v + 1).to_string())
}
#[allow(clippy::too_many_arguments)]
pub(super) fn stack_snapshot(
    id: Uuid,
    name: &str,
    description: Option<String>,
    source: StackSource,
    drift: citadel_stacks::StackDriftPolicy,
    platform_id: Uuid,
    spec: &StackSpec,
    actor: ActorId,
    version: &str,
) -> StackActivitySnapshot {
    let saved = activity_spec(spec);
    StackActivitySnapshot {
        id,
        name: name.to_owned(),
        description,
        stack_source: source.as_str().to_owned(),
        drift_policy: drift.to_storage_value().unwrap_or_else(|_| json!({})),
        stack_release: Some(
            json!({"PlatformId":platform_id,"Spec":saved,"CreatedByActorId":actor.value(),"Version":version,"Source":null,"ResourceBindings":null}),
        ),
    }
}
pub(super) async fn copy_duplicate(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    target: Uuid,
    source: &citadel_stacks::DuplicateStackSource,
) -> Result<(), StackError> {
    let id = source.id;
    ensure_access(
        tx,
        actor,
        administrator,
        id,
        policy::ReadStackBindings::REQUIREMENT,
    )
    .await?;
    if !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM stacks WHERE id=$1)")
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?
    {
        return Err(StackError::NotFound);
    }
    crate::persistence::postgres::bindings::access::copy_bindings(tx, "Stack", id, target)
        .await
        .map_err(|error| StackError::Validation(error.to_string()))?;
    Ok(())
}

// Check the same constraints before publishing host files and inside the
// transaction that creates the Stack. No transaction spans executor I/O.
pub(super) async fn validate_creation(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    input: &CreateStack,
) -> Result<(), StackError> {
    let platform_kind = ensure_platform(tx, actor, administrator, input.platform_id).await?;
    authorize_host_commands(tx, actor, administrator, &input.spec).await?;
    input.spec.validate_update_behavior(platform_kind)?;
    validate_references(tx, &input.spec).await?;
    lock_name(tx, &input.name).await?;
    ensure_name_available(tx, &input.name, None).await?;
    validate_tags(tx, &input.tag_ids).await?;
    let selected = &input.spec;
    if matches!(selected, StackSpec::Host { .. }) {
        if !administrator {
            ensure_host_files(tx, actor, input.platform_id, None).await?;
        }
        if platform_kind != citadel_platforms::PlatformKind::Docker
            || input.duplicate_source.is_some()
        {
            return Err(StackError::Forbidden);
        }
    }
    Ok(())
}

/// Shared atomic creation used by ordinary creates and copy finalization.
pub(crate) async fn create_in_transaction(
    key: Protector<'_>,
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    id: Uuid,
    input: &CreateStack,
) -> Result<(), StackError> {
    validate_creation(tx, actor, administrator, input).await?;
    sops::associate(
        tx,
        actor,
        administrator,
        None,
        input.platform_id,
        &input.spec,
        false,
    )
    .await?;
    let release_id = Uuid::now_v7();
    let now = Utc::now();
    let selected = &input.spec;
    if matches!(selected, StackSpec::Host { .. }) {
        host::save(tx, key, id, actor, selected).await?;
    }
    let spec = seal_spec(key, selected.to_storage_value()?).map_err(storage)?;
    let drift = input
        .drift_policy
        .clone()
        .unwrap_or_default()
        .to_storage_value()?;
    let update = StackUpdateState::new(&input.spec).to_storage_value()?;
    sqlx::query("INSERT INTO stacks(id,currentstackreleaseid,name,description,stacksource,stackupdatestate,driftpolicy,createdat,createdbyactorid,controlstate,rowversion) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,'Idle',0)")
        .bind(id).bind(release_id).bind(&input.name).bind(&input.description)
        .bind(input.stack_source.as_str()).bind(update).bind(drift).bind(now).bind(actor.value())
        .execute(&mut **tx).await.map_err(database_error)?;
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid) VALUES($1,$2,$3,'Created','1',$4,$5,$6)")
        .bind(release_id).bind(id).bind(input.platform_id).bind(&spec).bind(now).bind(actor.value())
        .execute(&mut **tx).await.map_err(database_error)?;
    host::link(tx, id, input.platform_id, selected, true).await?;
    insert_tags(tx, id, actor, &input.tag_ids).await?;
    if let Some(source) = input.duplicate_source.as_ref() {
        copy_duplicate(tx, actor, administrator, id, source).await?;
    }
    let snapshot = stack_snapshot(
        id,
        &input.name,
        input.description.clone(),
        input.stack_source,
        input.drift_policy.clone().unwrap_or_default(),
        input.platform_id,
        &input.spec,
        actor,
        "1",
    );
    insert_snapshot_activity(
        tx,
        key,
        input.platform_id,
        actor,
        snapshot,
        &input.spec,
        None,
        &[],
        ActivityStatus::Information,
        |stack| duplicate_activity_info(input, stack),
    )
    .await?;
    Ok(())
}

pub(super) async fn ensure_project_identity(
    tx: &mut Transaction<'_, Postgres>,
    stack: Uuid,
    platform: Uuid,
    project: &str,
) -> Result<(), StackError> {
    let changed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM stackswarmnamespacereservations
        WHERE stackid=$1 AND applyingreleaseid IS NULL AND (platformid,namespace)<>($2,$3))",
    )
    .bind(stack)
    .bind(platform)
    .bind(project)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?;
    if changed {
        return Err(StackError::ProjectIdentityChanged);
    }
    Ok(())
}

pub(super) fn activity_spec(spec: &StackSpec) -> Value {
    let mut saved = if let StackSpec::Host {
        common,
        update_behavior,
        ..
    } = spec
    {
        // Activity readers may not have access to Host files. Keep paths, file
        // contents, deployment commands and live observations out of the audit log.
        let bindings: Vec<_> = common
            .build_image_bindings
            .iter()
            .map(|binding| {
                json!({
                    "ServiceName": binding.service_name,
                    "BuildProjectId": binding.build_project_id,
                    "RedeployOnBuild": binding.redeploy_on_build,
                })
            })
            .collect();
        json!({
            "$type": "Host",
            "RegistryId": common.registry_id,
            "UpdateBehavior": update_behavior,
            "DestroyBeforeDeploy": common.destroy_before_deploy,
            "BuildImageBindings": bindings,
        })
    } else {
        spec.to_storage_value().unwrap_or_else(|_| json!({}))
    };
    if let Some(fields) = saved.as_object_mut() {
        fields.remove("ComposeFile");
        fields.remove("FileSetId");
        if let Some(webhook) = fields.get_mut("Webhook").and_then(Value::as_object_mut) {
            webhook.remove("Secret");
        }
    }
    saved
}
