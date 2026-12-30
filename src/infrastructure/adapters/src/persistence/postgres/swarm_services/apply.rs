use super::*;
use crate::persistence::postgres::bindings::sops::activity_spec;
impl PostgresSwarmServiceRepository {
    pub(super) fn claim_operation_impl(
        &self,
        actor_id: ActorId,
        administrator: bool,
        request: citadel_swarm_services::ServiceOperationRequest,
    ) -> BoxFuture<'_, Result<ServiceOperationClaim, SwarmServiceError>> {
        Box::pin(async move {
            let citadel_swarm_services::ServiceOperationRequest {
                id,
                kind,
                replicas,
                expected_version,
            } = request;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let requirement = match kind {
                ServiceOperationKind::Scale => policy::ScaleSwarmService::REQUIREMENT,
                ServiceOperationKind::ForceUpdate => policy::ForceUpdateSwarmService::REQUIREMENT,
                ServiceOperationKind::Apply => policy::ApplySwarmService::REQUIREMENT,
            };
            ensure_access(&mut tx, actor_id, administrator, id, requirement).await?;
            // Match the platform-first order of policy and exception edits.
            sqlx::query("SELECT p.id FROM platforms p JOIN swarmservices s ON s.platformid=p.id WHERE s.id=$1 FOR SHARE OF p")
                .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(SwarmServiceError::NotFound)?;
            let row=sqlx::query("SELECT s.*,p.status platform_status,p.platformdescriptor FROM swarmservices s JOIN platforms p ON p.id=s.platformid WHERE s.id=$1 FOR UPDATE OF s")
                .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(SwarmServiceError::NotFound)?;
            ensure_idle(&row)?;
            let adopted = adoption::is_adopted(&row)?;
            if expected_version.is_some() && adopted {
                return Err(SwarmServiceError::Conflict(
                    "Apply this adopted Service manually before automatic deployment.".into(),
                ));
            }
            if expected_version
                .as_ref()
                .is_some_and(|version| row.get::<i64, _>("rowversion") != version.row_version)
            {
                return Err(SwarmServiceError::Conflict(
                    "The Service configuration changed before automatic Apply.".into(),
                ));
            }
            ensure_swarm_manager(&row)?;
            let mut spec =
                SwarmServiceSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
            if kind == ServiceOperationKind::Apply && spec.needs_sops_credential() {
                return Err(SwarmServiceError::Validation(
                    "Connect an age credential in Bindings before deploying this encrypted file."
                        .into(),
                ));
            }
            let clean_adoption = kind == ServiceOperationKind::Scale
                && adopted
                && adoption::matches_baseline(&row, &spec)?;
            if kind == ServiceOperationKind::Scale {
                if spec.scheduling_mode != citadel_swarm_services::SchedulingMode::Replicated {
                    return Err(SwarmServiceError::Validation(
                        "Global Services cannot be scaled by replica count.".to_owned(),
                    ));
                }
                spec.replicas = replicas;
            }
            let operation_id = Uuid::now_v7();
            let desired = spec.desired_hash();
            // Scale changes only replicas. Hash that change against the last
            // acknowledged spec, even when the editor has other pending edits.
            let applied: Option<String> =
                row.try_get("lastapplieddesiredspechash").map_err(storage)?;
            let target = match kind {
                ServiceOperationKind::Apply => desired.clone(),
                ServiceOperationKind::ForceUpdate => applied.unwrap_or_default(),
                ServiceOperationKind::Scale if clean_adoption => adoption::comparison_hash(&spec),
                ServiceOperationKind::Scale => {
                    if let Some(value) = row
                        .try_get::<Option<Value>, _>("lastappliedspec")
                        .map_err(storage)?
                    {
                        let mut baseline = SwarmServiceSpec::from_storage_value(value)?;
                        baseline.replicas = replicas;
                        baseline.desired_hash()
                    } else {
                        String::new()
                    }
                }
            };
            let now = Utc::now();
            let new_version = row.try_get::<i64, _>("rowversion").map_err(storage)? + 1;
            let descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
            let cluster_id = descriptor
                .get("clusterId")
                .or_else(|| descriptor.get("ClusterId"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if cluster_id.trim().is_empty() {
                return Err(SwarmServiceError::Conflict(
                    "The Docker Swarm cluster identity is unavailable.".to_owned(),
                ));
            }
            sqlx::query("UPDATE swarmservices SET applyingbindings=NULL,spec=$2,desiredspechash=$3,operationid=$4,operationkind=$5,operationstate='Prepared',targetdesiredspechash=$11,targetruntimehash=NULL,expectedforceupdate=NULL,attemptedat=NULL,completedat=NULL,observeddockerversion=NULL,resultcode=NULL,resultmessage=NULL,warnings=NULL,targetrowversion=$6,preparedat=$7,operationactorid=$8,operationclusterid=$10,basedockerversion=dockerversionindex,controlstate='Processing',controlstartedat=$9,controltriggeredby=$8,rowversion=rowversion+1,updatedat=$7 WHERE id=$1")
                .bind(id).bind(spec.to_storage_value()?).bind(&desired).bind(operation_id).bind(kind.as_str()).bind(new_version).bind(now).bind(actor_id.value()).bind(now.timestamp()).bind(cluster_id).bind(target)
                .execute(&mut *tx).await.map_err(database_error)?;
            if kind == ServiceOperationKind::Apply && spec.config_files.is_some() {
                ensure_access(
                    &mut tx,
                    actor_id,
                    administrator,
                    row.try_get("platformid").map_err(storage)?,
                    PermissionRequirement {
                        resource_type: ResourceType::Platform,
                        level: PermissionLevel::Write,
                        specific: None,
                    },
                )
                .await?;
                super::super::config_files::Owner::Service(id)
                    .claim(&mut tx, &mut spec.config_files)
                    .await
                    .map_err(SwarmServiceError::Storage)?;
            }
            let (registry, build) = match &spec.image {
                citadel_swarm_services::SwarmServiceImageInfo::External { registry_id, .. } => {
                    (Some(*registry_id), None)
                }
                citadel_swarm_services::SwarmServiceImageInfo::Build {
                    build_project_id,
                    resolved_build_run_id,
                    ..
                } => (None, Some((*build_project_id, *resolved_build_run_id))),
            };
            use crate::persistence::postgres::registries::pull_configuration;
            let registry_association = if let Some(observed) = expected_version
                .as_ref()
                .and_then(|v| v.observation.as_ref())
            {
                Some(
                    pull_configuration::lock_observation(&mut tx, registry, observed)
                        .await
                        .map_err(storage)?
                        .ok_or_else(|| {
                            SwarmServiceError::Conflict(
                                "Registry observation changed before automatic Apply.".into(),
                            )
                        })?,
                )
            } else {
                pull_configuration::claim_association(&mut tx, registry, build)
                    .await
                    .map_err(storage)?
            };
            let claim = ServiceOperationClaim {
                registry_association,
                actor_id: actor_id.value(),
                operation_id,
                id,
                platform_id: row.try_get("platformid").map_err(storage)?,
                docker_name: row.try_get("dockername").map_err(storage)?,
                docker_service_id: row.try_get("dockerserviceid").map_err(storage)?,
                docker_version_index: row.try_get("dockerversionindex").map_err(storage)?,
                row_version: new_version,
                desired_hash: desired,
                spec,
            };
            sqlx::query("SELECT pg_notify($1, '')")
                .bind(citadel_runtime::RuntimeSignal::SwarmServiceRecovery.channel())
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            Ok(claim)
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn mark_attempted_impl<'a>(
        &'a self,
        claim: &'a ServiceOperationClaim,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>> {
        Box::pin(async move {
            let changed=sqlx::query("UPDATE swarmservices SET operationstate='PendingAcceptance',attemptedat=$3,rowversion=rowversion+1 WHERE id=$1 AND operationid=$2 AND operationstate='Prepared'")
            .bind(claim.id).bind(claim.operation_id).bind(Utc::now()).execute(&self.pool).await.map_err(storage)?.rows_affected();
            if changed != 1 {
                return Err(SwarmServiceError::Conflict(
                    "The Service operation claim changed before dispatch.".to_owned(),
                ));
            }
            Ok(())
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn mark_accepted_impl<'a>(
        &'a self,
        claim: &'a ServiceOperationClaim,
        result: &'a RuntimeServiceResult,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let changed = sqlx::query(
                "UPDATE swarmservices SET dockerserviceid=$3,dockerversionindex=$4,operationstate='Accepted',observeddockerversion=$4,
                 warnings=(SELECT COALESCE(jsonb_agg(message ORDER BY first_seen),'[]'::jsonb) FROM (
                     SELECT message,min(pos) AS first_seen FROM jsonb_array_elements_text(COALESCE(warnings,'[]'::jsonb) || $5::jsonb)
                     WITH ORDINALITY AS items(message,pos) GROUP BY message
                 ) merged),rowversion=rowversion+1,updatedat=$6 WHERE id=$1 AND operationid=$2 AND operationstate='PendingAcceptance'",
            )
            .bind(claim.id)
            .bind(claim.operation_id)
            .bind(&result.docker_service_id)
            .bind(result.version_index)
            .bind(serde_json::to_value(&result.warnings).map_err(storage)?)
            .bind(Utc::now())
            .execute(&mut *tx)
            .await
            .map_err(storage)?
            .rows_affected();
            if changed != 1 {
                let settled: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM swarmservices WHERE id=$1 AND operationid=$2 AND operationstate IN ('Accepted','Completed'))")
                    .bind(claim.id).bind(claim.operation_id).fetch_one(&mut *tx).await.map_err(storage)?;
                if settled {
                    return Ok(());
                }
                return Err(SwarmServiceError::Conflict(
                    "The Service operation changed before Docker acceptance was recorded."
                        .to_owned(),
                ));
            }
            sqlx::query("SELECT pg_notify($1, '')")
                .bind(citadel_runtime::RuntimeSignal::SwarmServiceOperations.channel())
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn complete_operation_impl<'a>(
        &'a self,
        actor_id: ActorId,
        claim: &'a ServiceOperationClaim,
        result: &'a RuntimeServiceResult,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let row = sqlx::query("SELECT name,platformid,operationkind,operationstate,spec,lastappliedspec,warnings FROM swarmservices WHERE id=$1 AND operationid=$2 FOR UPDATE")
                .bind(claim.id).bind(claim.operation_id).fetch_optional(&mut *tx).await.map_err(storage)?
                .ok_or(SwarmServiceError::NotFound)?;
            if row
                .try_get::<String, _>("operationstate")
                .map_err(storage)?
                == "Completed"
            {
                tx.commit().await.map_err(storage)?;
                return Ok(());
            }
            let mut warnings = operation_warnings(&row)?;
            for warning in &result.warnings {
                if !warnings.contains(warning) {
                    warnings.push(warning.clone());
                }
            }
            let changed=sqlx::query(concat!("UPDATE swarmservices SET dockerserviceid=$3,dockerversionindex=$4,operationstate='Completed',observeddockerversion=$4,completedat=$5,warnings=$6,lastapplieddesiredspechash=targetdesiredspechash,",
                include_str!("apply_monitoring.sql"), "
                lastappliedbindings=CASE WHEN operationkind='Apply' THEN applyingbindings ELSE lastappliedbindings END,applyingbindings=NULL,
                lastappliedspec=CASE operationkind WHEN 'Apply' THEN spec WHEN 'Scale' THEN jsonb_set(lastappliedspec,'{Replicas}',spec->'Replicas') ELSE lastappliedspec END,lastappliedruntimehash=$7,appliedimagedigest=CASE WHEN operationkind='Apply' THEN $8 ELSE COALESCE($8,appliedimagedigest) END,health='Healthy',synchronizationstate=CASE WHEN targetdesiredspechash=desiredspechash THEN 'InSync' ELSE 'DesiredChangesPending' END,controlstate='Idle',controlstartedat=NULL,controltriggeredby=NULL,rowversion=rowversion+1,updatedat=$5 WHERE id=$1 AND operationid=$2 AND operationstate IN ('PendingAcceptance','Accepted')"))
            .bind(claim.id).bind(claim.operation_id).bind(&result.docker_service_id).bind(result.version_index).bind(Utc::now()).bind(serde_json::to_value(&warnings).map_err(storage)?).bind(&result.runtime_hash).bind(&result.applied_digest)
            .execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if changed != 1 {
                return Err(SwarmServiceError::Conflict(
                    "The Service operation changed before completion.".to_owned(),
                ));
            }
            let operation_kind: String = row.try_get("operationkind").map_err(storage)?;
            let operation_spec =
                SwarmServiceSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?;
            insert_swarm_activity(
                &mut tx,
                claim.id,
                &row.try_get::<String, _>("name").map_err(storage)?,
                row.try_get("platformid").map_err(storage)?,
                actor_id,
                ActivityEventInfo::swarm_service_completed(
                    &operation_kind,
                    claim.operation_id,
                    operation_spec.replicas,
                    activity_spec(row.try_get("spec").map_err(storage)?),
                    row.try_get::<Option<_>, _>("lastappliedspec")
                        .map_err(storage)?
                        .map(activity_spec),
                    split_admission_messages(warnings),
                ),
                ActivityStatus::Success,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn fail_operation_impl<'a>(
        &'a self,
        actor_id: ActorId,
        claim: &'a ServiceOperationClaim,
        message: &'a str,
        failure: ServiceOperationFailure<'a>,
    ) -> BoxFuture<'a, Result<(), SwarmServiceError>> {
        Box::pin(async move {
            let outcome_unknown = matches!(failure, ServiceOperationFailure::OutcomeUnknown);
            let accepted = match failure {
                ServiceOperationFailure::Rollout(result)
                    if result.accepted && !result.docker_service_id.is_empty() =>
                {
                    Some(result)
                }
                _ => None,
            };
            let state = if outcome_unknown {
                citadel_swarm_services::SwarmServiceOperationState::OutcomeUnknown
            } else {
                citadel_swarm_services::SwarmServiceOperationState::Rejected
            };
            let sync = if outcome_unknown {
                citadel_swarm_services::SwarmServiceSynchronizationState::OutcomeUnknown
            } else {
                citadel_swarm_services::SwarmServiceSynchronizationState::DesiredChangesPending
            };
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let row = sqlx::query("SELECT name,platformid,operationkind,spec,warnings FROM swarmservices WHERE id=$1 AND operationid=$2 FOR UPDATE")
                .bind(claim.id).bind(claim.operation_id).fetch_optional(&mut *tx).await.map_err(storage)?
                .ok_or(SwarmServiceError::NotFound)?;
            let changed = sqlx::query("UPDATE swarmservices SET operationstate=$3,completedat=$4,resultcode=$5,resultmessage=$6,
                health=CASE WHEN $7 THEN health ELSE 'Failed' END,synchronizationstate=$8,controlstate='Idle',
                controlstartedat=NULL,controltriggeredby=NULL,rowversion=rowversion+1,updatedat=$4,
                dockerserviceid=COALESCE(dockerserviceid,$9),dockerversionindex=GREATEST(dockerversionindex,$10),
                observeddockerversion=GREATEST(observeddockerversion,$10)
                WHERE id=$1 AND operationid=$2 AND operationstate IN ('Prepared','PendingAcceptance','Accepted')
                AND ($9 IS NULL OR dockerserviceid IS NULL OR dockerserviceid=$9)")
                .bind(claim.id).bind(claim.operation_id).bind(state.as_str()).bind(Utc::now()).bind(if outcome_unknown{"OutcomeUnknown"}else{"RolloutFailed"}).bind(message).bind(outcome_unknown).bind(sync.as_str())
                .bind(accepted.map(|result| &result.docker_service_id))
                .bind(accepted.map(|result| result.version_index))
                .execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if changed != 1 {
                return Err(SwarmServiceError::Conflict(
                    "The Service operation changed before failure was recorded.".to_owned(),
                ));
            }
            if !outcome_unknown {
                insert_swarm_activity(
                    &mut tx,
                    claim.id,
                    &row.try_get::<String, _>("name").map_err(storage)?,
                    row.try_get("platformid").map_err(storage)?,
                    actor_id,
                    ActivityEventInfo::swarm_service_operation_failed(
                        claim.operation_id,
                        row.try_get("operationkind").map_err(storage)?,
                        message.to_owned(),
                        activity_spec(row.try_get("spec").map_err(storage)?),
                        admission_messages(&row)?,
                    ),
                    ActivityStatus::Failure,
                )
                .await?;
            }
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}
impl PostgresSwarmServiceRepository {
    pub(super) fn active_operation_claims_impl(
        &self,
        after: Option<Uuid>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, ServiceOperationClaim)>, SwarmServiceError>> {
        Box::pin(async move {
            sqlx::query("SELECT id,platformid,dockername,dockerserviceid,dockerversionindex,rowversion,desiredspechash,jsonb_set(spec,'{Sops,Sealed}', '\"\"'::jsonb,false) AS spec,operationid,operationactorid FROM swarmservices WHERE controlstate='Processing' AND updatecheckid IS NULL AND operationstate='Accepted' AND ($1::uuid IS NULL OR id > $1) AND operationid IS NOT NULL AND operationkind<>'Delete' ORDER BY id LIMIT $2")
            .bind(after).bind(limit.clamp(1, 100)).fetch_all(&self.pool).await.map_err(storage)?.into_iter().map(|row| Ok((ActorId::new(row.try_get("operationactorid").map_err(storage)?),ServiceOperationClaim{registry_association:None,actor_id:row.try_get("operationactorid").map_err(storage)?,operation_id:row.try_get("operationid").map_err(storage)?,id:row.try_get("id").map_err(storage)?,platform_id:row.try_get("platformid").map_err(storage)?,docker_name:row.try_get("dockername").map_err(storage)?,docker_service_id:row.try_get("dockerserviceid").map_err(storage)?,docker_version_index:row.try_get("dockerversionindex").map_err(storage)?,row_version:row.try_get("rowversion").map_err(storage)?,desired_hash:row.try_get("desiredspechash").map_err(storage)?,spec:SwarmServiceSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?}))).collect()
        })
    }
    pub(super) fn stale_operation_claims_impl(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, ServiceOperationClaim)>, SwarmServiceError>> {
        Box::pin(async move {
            sqlx::query("SELECT id,platformid,dockername,dockerserviceid,dockerversionindex,rowversion,desiredspechash,jsonb_set(spec,'{Sops,Sealed}', '\"\"'::jsonb,false) AS spec,operationid,operationactorid FROM swarmservices WHERE controlstate='Processing' AND updatecheckid IS NULL AND controlstartedat <= $1 AND operationid IS NOT NULL AND operationkind<>'Delete' ORDER BY controlstartedat,id LIMIT $2")
            .bind(started_before).bind(limit).fetch_all(&self.pool).await.map_err(storage)?.into_iter().map(|row| Ok((ActorId::new(row.try_get("operationactorid").map_err(storage)?),ServiceOperationClaim{registry_association:None,actor_id:row.try_get("operationactorid").map_err(storage)?,operation_id:row.try_get("operationid").map_err(storage)?,id:row.try_get("id").map_err(storage)?,platform_id:row.try_get("platformid").map_err(storage)?,docker_name:row.try_get("dockername").map_err(storage)?,docker_service_id:row.try_get("dockerserviceid").map_err(storage)?,docker_version_index:row.try_get("dockerversionindex").map_err(storage)?,row_version:row.try_get("rowversion").map_err(storage)?,desired_hash:row.try_get("desiredspechash").map_err(storage)?,spec:SwarmServiceSpec::from_storage_value(row.try_get("spec").map_err(storage)?)?}))).collect()
        })
    }
}
