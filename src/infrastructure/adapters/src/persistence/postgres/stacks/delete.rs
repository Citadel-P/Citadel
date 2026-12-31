use super::*;
impl PostgresStackRepository {
    pub(super) fn stale_delete_claims_impl(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackDeletionClaim)>, StackError>> {
        Box::pin(async move {
            sqlx::query("SELECT s.id,s.name,s.controltriggeredby,r.platformid,COALESCE(CASE WHEN s.healthappliedplatformid=r.platformid THEN s.healthappliedspec END,r.spec) AS spec,(SELECT namespace FROM stackswarmnamespacereservations WHERE stackid=s.id AND platformid=r.platformid AND applyingreleaseid IS NULL) AS deployedproject,p.platformdescriptor,(p.status='Offline') platform_offline FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid JOIN platforms p ON p.id=r.platformid WHERE s.controlstate='Processing' AND s.containeroperationid IS NULL AND s.controlstartedat <= $1 AND r.status NOT IN ('Applying','Pending') AND s.controltriggeredby IS NOT NULL ORDER BY s.controlstartedat,s.id LIMIT $2")
                .bind(started_before).bind(limit).fetch_all(&self.pool).await.map_err(storage)?.into_iter().map(|row| {
                    let id:Uuid=row.try_get("id").map_err(storage)?;
                    let project = deletion_project(&row, id)?;
                    let descriptor:Value=row.try_get("platformdescriptor").map_err(storage)?;
                    Ok((ActorId::new(row.try_get("controltriggeredby").map_err(storage)?), StackDeletionClaim {
                        stack_id:id,
                        platform_id:row.try_get("platformid").map_err(storage)?,
                        platform_offline:row.try_get("platform_offline").map_err(storage)?,
                        project_name:project,
                        platform_type:crate::persistence::postgres::platforms::classification::platform_kind(descriptor.get("$type").and_then(Value::as_str).unwrap_or("Docker")).map_err(storage)?,
                    }))
                }).collect()
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn claim_delete_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<Vec<StackDeletionClaim>, StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let mut claims = Vec::with_capacity(ids.len());
            let mut ids = ids.to_vec();
            ids.sort_unstable();
            for id in &ids {
                ensure_access(
                    &mut tx,
                    actor,
                    administrator,
                    *id,
                    policy::DeleteStack::REQUIREMENT,
                )
                .await?;
                let row=sqlx::query("SELECT s.name,r.status,s.controlstate,r.platformid,p.status AS platformstatus,COALESCE(CASE WHEN s.healthappliedplatformid=r.platformid THEN s.healthappliedspec END,r.spec) AS spec,(SELECT namespace FROM stackswarmnamespacereservations WHERE stackid=s.id AND platformid=r.platformid AND applyingreleaseid IS NULL) AS deployedproject,p.platformdescriptor,(p.status='Offline') platform_offline FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid JOIN platforms p ON p.id=r.platformid WHERE s.id=$1 FOR NO KEY UPDATE OF s FOR SHARE OF p")
                    .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
                ensure_idle(&row)?;
                if matches!(
                    row.get::<&str, _>("platformstatus"),
                    "Disabled" | "Maintenance"
                ) {
                    return Err(StackError::Conflict(
                        "Resume the Platform before deleting Stacks.".into(),
                    ));
                }
                if matches!(
                    row.try_get::<&str, _>("status").map_err(storage)?,
                    "Pending" | "Applying"
                ) {
                    return Err(StackError::Conflict(
                        "Wait for the current Stack operation to finish.".into(),
                    ));
                }
                let project = deletion_project(&row, *id)?;
                let descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
                claims.push(StackDeletionClaim {
                    stack_id: *id,
                    platform_id: row.try_get("platformid").map_err(storage)?,
                    platform_offline: row.try_get("platform_offline").map_err(storage)?,
                    project_name: project,
                    platform_type:
                        crate::persistence::postgres::platforms::classification::platform_kind(
                            descriptor
                                .get("$type")
                                .and_then(Value::as_str)
                                .unwrap_or("Docker"),
                        )
                        .map_err(storage)?,
                });
            }
            for id in &ids {
                sqlx::query("UPDATE stacks SET controlstate='Processing',controlstartedat=$2,controltriggeredby=$3,rowversion=rowversion+1 WHERE id=$1").bind(id).bind(Utc::now().timestamp()).bind(actor.value()).execute(&mut *tx).await.map_err(storage)?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(claims)
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn complete_delete_impl<'a>(
        &'a self,
        actor: ActorId,
        claims: &'a [StackDeletionClaim],
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            // DELETE changes referenced keys. Exclude observation insertions
            // before locking Stack rows, matching Deployment deletion.
            let ids = claims
                .iter()
                .map(|claim| claim.stack_id)
                .collect::<Vec<_>>();
            sqlx::query("SELECT p.id FROM platforms p WHERE p.id IN (SELECT r.platformid FROM stackreleases r WHERE r.stackid=ANY($1::uuid[])) ORDER BY p.id FOR SHARE OF p")
                .bind(&ids).fetch_all(&mut *tx).await.map_err(storage)?;
            let mut claims = claims.iter().collect::<Vec<_>>();
            claims.sort_unstable_by_key(|claim| claim.stack_id);
            for claim in claims {
                let row=sqlx::query("SELECT s.name,s.description,s.stacksource,s.driftpolicy,r.spec,r.version FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1 AND s.controlstate='Processing' AND s.controltriggeredby=$2 AND s.containeroperationid IS NULL AND r.status NOT IN ('Applying','Pending') FOR UPDATE OF s")
                    .bind(claim.stack_id).bind(actor.value()).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
                remove(&mut tx, actor, claim.stack_id, claim.platform_id, &row).await?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn release_delete_impl<'a>(
        &'a self,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            sqlx::query("UPDATE stacks SET controlstate='Idle',controlstartedat=NULL,controltriggeredby=NULL,rowversion=rowversion+1 WHERE id=ANY($1::uuid[]) AND controlstate='Processing'").bind(ids).execute(&self.pool).await.map_err(storage)?;
            Ok(())
        })
    }
}

fn deletion_project(row: &PgRow, id: Uuid) -> Result<String, StackError> {
    if let Some(project) = row.try_get("deployedproject").map_err(storage)? {
        return Ok(project);
    }
    let deployed = StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
    let name: String = row.try_get("name").map_err(storage)?;
    Ok(deployed
        .common()
        .project_name
        .clone()
        .unwrap_or_else(|| normalize_project_name(&name, id)))
}

async fn remove(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
    platform: Uuid,
    row: &PgRow,
) -> Result<(), StackError> {
    let name: String = row.try_get("name").map_err(storage)?;
    let spec = StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
    let snapshot = stack_snapshot(
        id,
        &name,
        row.try_get("description").map_err(storage)?,
        parse_stack_source(row.try_get("stacksource").map_err(storage)?)?,
        StackDriftPolicy::from_storage_value(row.try_get("driftpolicy").map_err(storage)?)?,
        platform,
        &spec,
        actor,
        row.try_get("version").map_err(storage)?,
    );
    insert_stack_activity(
        tx,
        id,
        &name,
        platform,
        actor,
        ActivityEventInfo::StackDeleted { stack: snapshot },
        ActivityStatus::Success,
    )
    .await?;
    crate::persistence::postgres::bindings::lifecycle::remove_workload(
        tx,
        actor,
        citadel_bindings::ResourceBindingScope::Stack,
        id,
    )
    .await
    .map_err(storage)?;
    if let Some(id) = spec.common().sops.as_ref().and_then(|c| c.credential_id) {
        super::super::credentials::usage_event(tx, actor, Some(id), None)
            .await
            .map_err(storage)?;
    }
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    crate::persistence::postgres::tags::links::remove_for_deleted_resource(
        tx,
        citadel_tags::TaggableResourceType::Stack,
        id,
    )
    .await
    .map_err(storage)?;
    Ok(())
}

pub(super) async fn detach(
    repo: &PostgresStackRepository,
    actor: ActorId,
    admin: bool,
    id: Uuid,
    version: i64,
    confirmation: String,
) -> Result<(), StackError> {
    let mut tx = repo.pool.begin().await.map_err(storage)?;
    ensure_access(&mut tx, actor, admin, id, policy::DeleteStack::REQUIREMENT).await?;
    sqlx::query("SELECT p.id FROM platforms p JOIN stackreleases r ON r.platformid=p.id WHERE r.stackid=$1 ORDER BY p.id FOR SHARE OF p")
        .bind(id).fetch_all(&mut *tx).await.map_err(storage)?;
    let row=sqlx::query("SELECT s.name,s.description,s.stacksource,s.driftpolicy,s.controlstate,r.platformid,r.spec,r.version
        FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid LEFT JOIN stackhostsources h ON h.stackid=s.id
        WHERE s.id=$1 AND s.rowversion=$2 AND (CASE WHEN s.stacksource='Host' THEN h.project ELSE s.name END)=$3 AND s.containeroperationid IS NULL
          AND r.status NOT IN ('Applying','Pending')
          AND NOT EXISTS(SELECT FROM stackswarmnamespacereservations WHERE stackid=$1 AND applyingreleaseid IS NOT NULL)
          AND NOT EXISTS(SELECT FROM containers WHERE stackid=$1 AND controlstate='Processing')
        FOR UPDATE OF s")
        .bind(id).bind(version).bind(&confirmation).fetch_optional(&mut *tx).await.map_err(storage)?
        .ok_or_else(||StackError::Conflict("Check the confirmation name and reload the Stack after any pending operations finish.".into()))?;
    ensure_idle(&row)?;
    let platform = row.try_get("platformid").map_err(storage)?;
    if !admin
        && row.try_get::<&str, _>("stacksource").map_err(storage)? == "Host"
        && !super::authorization::can_read_platform(&mut *tx, actor, platform).await?
    {
        return Err(StackError::Forbidden);
    }
    remove(&mut tx, actor, id, platform, &row).await?;
    tx.commit().await.map_err(storage)
}
