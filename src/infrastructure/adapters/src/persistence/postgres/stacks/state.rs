use super::*;
impl PostgresStackRepository {
    pub(super) fn claim_state_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        ids: &'a [Uuid],
        action: citadel_stacks::StackAction,
        workflow: Option<(i64, (Uuid, i32))>,
    ) -> BoxFuture<'a, Result<Vec<StackStateClaim>, StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let mut claims = Vec::with_capacity(ids.len());
            let operation_id = Uuid::now_v7();
            let mut ids = ids.to_vec();
            ids.sort_unstable();
            for id in &ids {
                ensure_access(
                    &mut tx,
                    actor,
                    administrator,
                    *id,
                    policy::ChangeStackState::REQUIREMENT,
                )
                .await?;
            }
            // Moves and rollbacks lock Platforms in ID order before locking Stacks.
            let platforms: Vec<Uuid> = sqlx::query_scalar(
                "SELECT p.id FROM platforms p WHERE p.id IN (
                    SELECT r.platformid FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
                    WHERE s.id=ANY($1::uuid[])
                ) ORDER BY p.id FOR SHARE OF p",
            )
            .bind(&ids)
            .fetch_all(&mut *tx)
            .await
            .map_err(storage)?;
            for id in &ids {
                let row = sqlx::query("SELECT s.rowversion,s.name,s.controlstate,s.currentstackreleaseid,r.platformid,r.status,r.spec,p.status platform_status,p.platformdescriptor FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid JOIN platforms p ON p.id=r.platformid WHERE s.id=$1 FOR NO KEY UPDATE OF s,r")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?
                    .ok_or(StackError::NotFound)?;
                let platform_id = row.try_get("platformid").map_err(storage)?;
                if !platforms.contains(&platform_id) {
                    return Err(StackError::Conflict(
                        "The Stack Platform changed before the state operation. Retry the operation.".into(),
                    ));
                }
                ensure_idle(&row)?;
                if let Some((version, node)) = workflow
                    && (row.try_get::<i64, _>("rowversion").map_err(storage)? != version
                        || !super::super::workflows::link_child::<policy::ChangeStackState>(
                            &mut tx,
                            actor,
                            node,
                            *id,
                            version,
                            &operation_id.to_string(),
                            Some(action),
                        )
                        .await
                        .map_err(storage)?)
                {
                    return Err(StackError::Conflict(
                        "Workflow or Stack changed before admission.".into(),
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
                let descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
                let platform_type =
                    crate::persistence::postgres::platforms::classification::platform_kind(
                        descriptor
                            .get("$type")
                            .or_else(|| descriptor.get("type"))
                            .and_then(Value::as_str)
                            .unwrap_or("Docker"),
                    )
                    .map_err(storage)?;
                if platform_type == citadel_platforms::PlatformKind::DockerSwarm {
                    return Err(StackError::Validation(
                        "Container state actions are not available for Docker Swarm stacks."
                            .to_owned(),
                    ));
                }
                let name: String = row.try_get("name").map_err(storage)?;
                let spec = StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
                claims.push(StackStateClaim {
                    operation_id: Some(operation_id),
                    stack_id: *id,
                    release_id: row.try_get("currentstackreleaseid").map_err(storage)?,
                    platform_id,
                    name: name.clone(),
                    project_name: spec
                        .common()
                        .project_name
                        .clone()
                        .unwrap_or_else(|| normalize_project_name(&name, *id)),
                    platform_type,
                    previous_status: row
                        .try_get::<&str, _>("status")
                        .map_err(storage)?
                        .parse::<StackReleaseStatus>()
                        .map_err(storage)?,
                    actor_id: actor.value(),
                    action: Some(action),
                });
            }
            let now = Utc::now().timestamp();
            for claim in &claims {
                sqlx::query("UPDATE stackreleases SET status='Pending' WHERE id=$1 AND stackid=$2")
                    .bind(claim.release_id)
                    .bind(claim.stack_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                sqlx::query("UPDATE stacks SET controlstate='Processing',stateoperationid=$4,stateaction=$5,controlstartedat=$2,controltriggeredby=$3,rowversion=rowversion+1 WHERE id=$1")
                    .bind(claim.stack_id)
                    .bind(now)
                    .bind(actor.value())
                    .bind(operation_id)
                    .bind(action.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
            }
            for claim in &claims {
                sqlx::query("UPDATE containers SET healthstoprequestedat=$3 WHERE stackid=$1 AND platformid=$2 AND NOT isswarmtask")
                    .bind(claim.stack_id).bind(claim.platform_id)
                    .bind((action == citadel_stacks::StackAction::Stop).then(|| Utc::now().timestamp_millis()))
                    .execute(&mut *tx).await.map_err(storage)?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(claims)
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn complete_state_impl<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackStateClaim,
        status: StackReleaseStatus,
        container_ids: &'a [String],
        outcome: citadel_stacks::StackStateOutcome<'a>,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            use citadel_stacks::StackStateOutcome;
            let action = claim
                .action
                .map_or("State change", citadel_stacks::StackAction::as_str);
            let completion = match &outcome {
                StackStateOutcome::Completed => citadel_workflows::Outcome::Succeeded,
                StackStateOutcome::Failed(_) => citadel_workflows::Outcome::Failed,
                StackStateOutcome::Unconfirmed(_) => citadel_workflows::Outcome::Unconfirmed,
            };
            let (info, activity_status, message) = match outcome {
                StackStateOutcome::Completed => {
                    let info = match status {
                        StackReleaseStatus::Healthy => ActivityEventInfo::StackStarted {
                            container_ids: container_ids.to_vec(),
                        },
                        StackReleaseStatus::Stopped => ActivityEventInfo::StackStopped {
                            container_ids: container_ids.to_vec(),
                        },
                        StackReleaseStatus::Paused => ActivityEventInfo::StackPaused {
                            container_ids: container_ids.to_vec(),
                        },
                        _ => {
                            return Err(StackError::Validation(
                                "A Stack state operation did not reach a stable state.".to_owned(),
                            ));
                        }
                    };
                    (info, ActivityStatus::Success, "Command completed")
                }
                StackStateOutcome::Failed(reason) => (
                    ActivityEventInfo::StackOperationRejected {
                        action: action.to_owned(),
                        reason: reason.to_owned(),
                    },
                    ActivityStatus::Failure,
                    reason,
                ),
                StackStateOutcome::Unconfirmed(reason) => (
                    ActivityEventInfo::StackOperationUnconfirmed {
                        action: action.to_owned(),
                        reason: reason.to_owned(),
                    },
                    ActivityStatus::Warning,
                    reason,
                ),
            };
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let locked = sqlx::query_scalar::<_, String>("SELECT name FROM stacks WHERE id=$1 AND currentstackreleaseid=$2 AND controlstate='Processing' AND controltriggeredby=$3 AND stateoperationid IS NOT DISTINCT FROM $4 FOR NO KEY UPDATE")
                .bind(claim.stack_id)
                .bind(claim.release_id)
                .bind(claim.actor_id)
                .bind(claim.operation_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?
                .ok_or_else(|| StackError::Conflict("The Stack state operation was superseded.".to_owned()))?;
            let release_changed = sqlx::query("UPDATE stackreleases SET status=$3 WHERE id=$1 AND stackid=$2 AND status='Pending'")
                .bind(claim.release_id)
                .bind(claim.stack_id)
                .bind(status.as_str())
                .execute(&mut *tx)
                .await
                .map_err(storage)?
                .rows_affected();
            let stack_changed = sqlx::query("UPDATE stacks SET controlstate='Idle',stateoperationid=NULL,stateaction=NULL,controlstartedat=NULL,controltriggeredby=NULL,rowversion=rowversion+1 WHERE id=$1 AND currentstackreleaseid=$2 AND controlstate='Processing' AND controltriggeredby=$3")
                .bind(claim.stack_id)
                .bind(claim.release_id)
                .bind(claim.actor_id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?
                .rows_affected();
            if release_changed != 1 || stack_changed != 1 {
                return Err(StackError::Conflict(
                    "The Stack state operation was superseded.".to_owned(),
                ));
            }
            if let Some(operation) = claim.operation_id {
                super::super::workflows::settle_state(
                    &mut tx,
                    citadel_workflows::Step::StackAction,
                    claim.stack_id,
                    claim.actor_id,
                    &operation.to_string(),
                    completion,
                )
                .await
                .map_err(storage)?;
                crate::persistence::postgres::activities::store::record_policy_outcome(
                    &mut tx,
                    &[claim.stack_id],
                    operation,
                    message,
                )
                .await
                .map_err(storage)?;
            }
            insert_stack_activity(
                &mut tx,
                claim.stack_id,
                &locked,
                claim.platform_id,
                actor,
                info,
                activity_status,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn release_state_impl<'a>(
        &'a self,
        claims: &'a [StackStateClaim],
        rejection: Option<citadel_stacks::StackStateRejection<'a>>,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            for claim in claims {
                let locked = sqlx::query_scalar::<_, Uuid>("SELECT currentstackreleaseid FROM stacks WHERE id=$1 AND currentstackreleaseid=$2 AND controlstate='Processing' AND controltriggeredby=$3 AND stateoperationid IS NOT DISTINCT FROM $4 FOR NO KEY UPDATE")
                    .bind(claim.stack_id)
                    .bind(claim.release_id)
                    .bind(claim.actor_id)
                    .bind(claim.operation_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?;
                if locked.is_none() {
                    continue;
                }
                sqlx::query("UPDATE stackreleases SET status=$3 WHERE id=$1 AND stackid=$2 AND status='Pending'")
                    .bind(claim.release_id)
                    .bind(claim.stack_id)
                    .bind(claim.previous_status.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                sqlx::query("UPDATE stacks SET controlstate='Idle',stateoperationid=NULL,stateaction=NULL,controlstartedat=NULL,controltriggeredby=NULL,rowversion=rowversion+1 WHERE id=$1 AND currentstackreleaseid=$2 AND controlstate='Processing' AND controltriggeredby=$3")
                    .bind(claim.stack_id)
                    .bind(claim.release_id)
                    .bind(claim.actor_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                if let Some(operation) = claim.operation_id {
                    super::super::workflows::settle_state(
                        &mut tx,
                        citadel_workflows::Step::StackAction,
                        claim.stack_id,
                        claim.actor_id,
                        &operation.to_string(),
                        citadel_workflows::Outcome::Failed,
                    )
                    .await
                    .map_err(storage)?;
                    let outcome = if rejection
                        .as_ref()
                        .is_some_and(|r| r.stack_id == claim.stack_id)
                    {
                        "Command rejected"
                    } else {
                        "Command not dispatched"
                    };
                    crate::persistence::postgres::activities::store::record_policy_outcome(
                        &mut tx,
                        &[claim.stack_id],
                        operation,
                        outcome,
                    )
                    .await
                    .map_err(storage)?;
                }
                if let Some(rejected) = rejection.as_ref().filter(|r| r.stack_id == claim.stack_id)
                {
                    insert_stack_activity(
                        &mut tx,
                        claim.stack_id,
                        &claim.name,
                        claim.platform_id,
                        ActorId::new(claim.actor_id),
                        ActivityEventInfo::StackOperationRejected {
                            action: rejected.action.as_str().to_owned(),
                            reason: rejected.reason.to_owned(),
                        },
                        ActivityStatus::Failure,
                    )
                    .await?;
                }
            }
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresStackRepository {
    pub(super) fn stale_state_claims_impl(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackStateClaim)>, StackError>> {
        Box::pin(async move {
            sqlx::query("SELECT s.id,s.name,s.stateoperationid,s.stateaction,s.controltriggeredby,s.currentstackreleaseid,r.platformid,r.spec,p.platformdescriptor FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid JOIN platforms p ON p.id=r.platformid WHERE s.controlstate='Processing' AND s.containeroperationid IS NULL AND s.controlstartedat <= $1 AND r.status='Pending' AND s.controltriggeredby IS NOT NULL ORDER BY s.controlstartedat,s.id LIMIT $2")
                .bind(started_before)
                .bind(limit)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(|row| {
                    let id: Uuid = row.try_get("id").map_err(storage)?;
                    let actor = ActorId::new(row.try_get("controltriggeredby").map_err(storage)?);
                    let name: String = row.try_get("name").map_err(storage)?;
                    let spec = StackSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
                    let descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
                    Ok((actor, StackStateClaim {
                        operation_id: row.try_get("stateoperationid").map_err(storage)?,
                        stack_id: id,
                        release_id: row.try_get("currentstackreleaseid").map_err(storage)?,
                        platform_id: row.try_get("platformid").map_err(storage)?,
                        project_name: spec.common().project_name.clone().unwrap_or_else(|| normalize_project_name(&name, id)),
                        platform_type: crate::persistence::postgres::platforms::classification::platform_kind(descriptor.get("$type").or_else(|| descriptor.get("type")).and_then(Value::as_str).unwrap_or("Docker")).map_err(storage)?,
                        previous_status: StackReleaseStatus::Unknown,
                        actor_id: actor.value(),
                        action: row
                            .try_get::<Option<&str>, _>("stateaction")
                            .map_err(storage)?
                            .map(str::parse)
                            .transpose()
                            .map_err(storage)?,
                        name,
                    }))
                })
                .collect()
        })
    }
}
