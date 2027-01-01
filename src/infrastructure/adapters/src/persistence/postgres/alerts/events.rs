use super::*;

// Keep list, detail, notification and count authorization identical. Tagged
// reads also require a matching readable owner for explicit Alert grants.
fn event_scope(admin: &'static str, tags: Option<&'static str>) -> String {
    let viewer = include_str!("viewer.sql");
    let owners = crate::persistence::postgres::authorization::readable_event_owners(tags, admin);
    // A personal workflow does not confer access to every viewer of its
    // first target. Match the exact historical run and all its references.
    let workflow_tags = if tags.is_some() {
        crate::persistence::postgres::authorization::all_requested_tags!(
            "event.resourceid",
            "'Workflow'",
            "$9"
        )
    } else {
        "TRUE"
    };
    let workflow_access = include_str!("../workflows/accessible.sql");
    let owner = format!(
        "((event.resourcetype='Workflow' AND {workflow_tags} AND EXISTS (
        SELECT FROM workflowruns w WHERE w.id::text=event.info->>'WorkflowRunId'
        AND w.plan->'definition'->>'id'=event.resourceid::text AND w.alerteventid=event.id
        AND w.actorid=$1 AND NOT EXISTS(SELECT FROM workflowrunreferences target
            WHERE target.runid=w.id {workflow_access})))
        OR (CASE WHEN event.resourcetype='Webhook' AND event.type='WebhookGitRepoSyncFailed'
                     THEN 'GitRepository' ELSE event.resourcetype END, event.resourceid)
                 IN (SELECT kind,id FROM readable_event_owners))"
    );
    let filter = if tags.is_some() {
        owner.as_str()
    } else {
        "TRUE"
    };
    format!(
        r#"{AUTHORIZED_CTE}{viewer}{owners}, visible_events AS NOT MATERIALIZED (
        SELECT event.* FROM alertevents event
        WHERE ({admin} OR event.resourcetype <> 'Updates')
          AND ({admin} OR (SELECT allowed FROM global_access) OR EXISTS (
              SELECT FROM actor_scope scope JOIN resourceaccesses access ON access.actorid=scope.actorid
              WHERE access.resourcetype=$2 AND access.resourceid=event.id AND access.permissionlevel=ANY($3)
          ) OR (EXISTS (SELECT FROM alert_viewer) AND {owner}))
          AND {filter}
    )"#
    )
}

impl PostgresAlertRepository {
    pub(super) fn list_events_impl<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        filter: &'a AlertEventFilter,
    ) -> BoxFuture<'a, Result<AlertEventPage, AlertError>> {
        Box::pin(async move {
            let page = filter.page.max(1);
            let page_size = filter.page_size.clamp(1, 1000);
            let offset = i64::from(page - 1) * i64::from(page_size);
            let predicate = r#"
($4::uuid IS NULL OR event.resourceid=$4)
AND ($5::text IS NULL OR event.type=$5)
AND ($6::text IS NULL OR event.resourcetype=$6)
AND (NOT $7 OR event.resolvedat IS NULL)
"#;
            let tags = (!filter.tags.is_empty()).then_some("$9");
            let scope = event_scope("$8", tags);
            let paging = if tags.is_some() {
                "LIMIT $10 OFFSET $11"
            } else {
                "LIMIT $9 OFFSET $10"
            };
            let count_query =
                format!("{scope} SELECT COUNT(*) FROM visible_events event WHERE {predicate}");
            let mut count = sqlx::query_scalar(AssertSqlSafe(count_query.as_str()))
                .bind(actor.value())
                .bind(ResourceType::Alert as i32)
                .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
                .bind(filter.resource_id)
                .bind(&filter.alert_type)
                .bind(&filter.resource_type)
                .bind(filter.unresolved_only)
                .bind(administrator);
            if !filter.tags.is_empty() {
                count = count.bind(&filter.tags);
            }
            let total_count = count.fetch_one(&self.pool).await.map_err(storage)?;
            let select_query = format!(
                "{scope} {} WHERE {predicate} ORDER BY event.createdat DESC,event.id DESC {paging}",
                super::queries::VISIBLE_EVENT_SELECT
            );
            let mut read = sqlx::query(AssertSqlSafe(select_query.as_str()))
                .bind(actor.value())
                .bind(ResourceType::Alert as i32)
                .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
                .bind(filter.resource_id)
                .bind(&filter.alert_type)
                .bind(&filter.resource_type)
                .bind(filter.unresolved_only)
                .bind(administrator);
            if !filter.tags.is_empty() {
                read = read.bind(&filter.tags);
            }
            let rows = read
                .bind(i64::from(page_size))
                .bind(offset)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?;
            Ok(AlertEventPage {
                items: rows.into_iter().map(map_event).collect::<Result<_, _>>()?,
                total_count,
                page,
                page_size,
            })
        })
    }
}

impl PostgresAlertRepository {
    pub(super) fn events_require_administrator_impl<'a>(
        &'a self,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<bool, AlertError>> {
        Box::pin(async move {
            let ids = normalized_ids(ids, "Alert Event")?;
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM alertevents WHERE id=ANY($1) AND resourcetype='Updates')")
                .bind(ids).fetch_one(&self.pool).await.map_err(storage)
        })
    }

    pub(super) fn visible_event_impl(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Option<AlertEvent>, AlertError>> {
        Box::pin(async move {
            let scope = event_scope("$4", None);
            let query = format!(
                "{scope} {} WHERE event.id=$5",
                super::queries::VISIBLE_EVENT_SELECT
            );
            sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(actor.value())
                .bind(ResourceType::Alert as i32)
                .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
                .bind(administrator)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .map(map_event)
                .transpose()
        })
    }

    pub(super) fn get_event_impl(&self, id: Uuid) -> BoxFuture<'_, Result<AlertEvent, AlertError>> {
        Box::pin(async move {
            let query = format!("{} WHERE event.id=$1", super::queries::EVENT_SELECT);
            let row = sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .ok_or(AlertError::NotFound)?;
            map_event(row)
        })
    }
}

impl PostgresAlertRepository {
    pub(super) fn unresolved_count_impl(
        &self,
        actor: ActorId,
        administrator: bool,
    ) -> BoxFuture<'_, Result<i64, AlertError>> {
        Box::pin(async move {
            let scope = event_scope("$4", None);
            let query =
                format!("{scope} SELECT COUNT(*) FROM visible_events WHERE resolvedat IS NULL");
            sqlx::query_scalar(AssertSqlSafe(query.as_str()))
                .bind(actor.value())
                .bind(ResourceType::Alert as i32)
                .bind(citadel_primitives::PermissionLevel::Read.accepted_database_levels())
                .bind(administrator)
                .fetch_one(&self.pool)
                .await
                .map_err(storage)
        })
    }
}

impl PostgresAlertRepository {
    pub(super) fn acknowledge_impl<'a>(
        &'a self,
        actor: ActorId,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<(), AlertError>> {
        Box::pin(async move {
            let ids = normalized_ids(ids, "Alert Event")?;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            require_complete_set(&mut tx, "alertevents", &ids).await?;
            let changed = sqlx::query("UPDATE alertevents SET acknowledgedbyactorid=$1,acknowledgedat=COALESCE(acknowledgedat,CURRENT_TIMESTAMP),updatedat=CURRENT_TIMESTAMP WHERE id=ANY($2) AND resolvedat IS NULL")
                .bind(actor.value()).bind(&ids).execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if usize::try_from(changed).ok() != Some(ids.len()) {
                return Err(AlertError::Conflict(
                    "One or more Alert Events are already resolved.".into(),
                ));
            }
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}

impl PostgresAlertRepository {
    pub(super) fn resolve_impl<'a>(
        &'a self,
        actor: ActorId,
        ids: &'a [Uuid],
        note: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), AlertError>> {
        Box::pin(async move {
            let ids = normalized_ids(ids, "Alert Event")?;
            if note.is_some_and(|value| value.chars().count() > 1000) {
                return Err(AlertError::Validation(
                    "Alert resolution note cannot exceed 1000 characters.".into(),
                ));
            }
            let mut tx = self.pool.begin().await.map_err(storage)?;
            require_complete_set(&mut tx, "alertevents", &ids).await?;
            let changed = sqlx::query("UPDATE alertevents SET acknowledgedbyactorid=COALESCE(acknowledgedbyactorid,$1),acknowledgedat=COALESCE(acknowledgedat,CURRENT_TIMESTAMP),resolvedbyactorid=$1,resolvedat=CURRENT_TIMESTAMP,resolutionnote=$3,openincidentkey=NULL,updatedat=CURRENT_TIMESTAMP WHERE id=ANY($2) AND resolvedat IS NULL")
                .bind(actor.value()).bind(&ids).bind(note).execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if usize::try_from(changed).ok() != Some(ids.len()) {
                return Err(AlertError::Conflict(
                    "One or more Alert Events are already resolved.".into(),
                ));
            }
            tx.commit().await.map_err(storage)?;
            Ok(())
        })
    }
}

impl PostgresAlertRepository {
    pub(super) fn raise_impl<'a>(
        &'a self,
        event: &'a NewAlertEvent,
    ) -> BoxFuture<'a, Result<Option<AlertEvent>, AlertError>> {
        Box::pin(async move {
            let id = Uuid::now_v7();
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            let inserted = sqlx::query("INSERT INTO alertevents(id,alertruleid,type,severity,info,resourceid,resourcename,resourcetype,deduplicationkey,openincidentkey) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$9) ON CONFLICT (openincidentkey) WHERE openincidentkey IS NOT NULL DO NOTHING RETURNING id")
                .bind(id).bind(event.alert_rule_id).bind(&event.alert_type).bind(event.severity.as_str()).bind(&event.info).bind(event.resource_id).bind(&event.resource_name).bind(&event.resource_type).bind(&event.deduplication_key)
                .fetch_optional(&mut *transaction).await.map_err(storage)?;
            match inserted {
                Some(_) => {
                    enqueue_deliveries(&mut transaction, id, event.alert_rule_id).await?;
                    transaction.commit().await.map_err(storage)?;
                    self.changed();
                    self.get_event(id).await.map(Some)
                }
                None => {
                    transaction.rollback().await.map_err(storage)?;
                    Ok(None)
                }
            }
        })
    }
}

impl PostgresAlertRepository {
    pub(super) fn process_event_impl<'a>(
        &'a self,
        observation: &'a AlertObservation,
    ) -> BoxFuture<'a, Result<Option<AlertEvent>, AlertError>> {
        self.process_observation(observation, None)
    }

    pub(super) fn process_observation<'a>(
        &'a self,
        observation: &'a AlertObservation,
        receipt: Option<Uuid>,
    ) -> BoxFuture<'a, Result<Option<AlertEvent>, AlertError>> {
        Box::pin(async move {
            if !observation.matched
                && super::instance_updates::is_instance_update(&observation.alert_type)
            {
                self.resolve_instance_update(observation).await?;
                return Ok(None);
            }
            if !observation.matched
                && citadel_alerts::update_resolution::is_update_available(&observation.alert_type)
            {
                self.resolve_applied_update(observation).await?;
                return Ok(None);
            }
            let rules = self.configured_rules(&observation.alert_type).await?;
            let advanced_alerting = !rules
                .iter()
                .any(|rule| rule.audit.created_by_actor_id.value() != Uuid::from_u128(1))
                || self.entitlements.advanced_alerting().await?;
            let (resets, winner) = citadel_alerts::rules::evaluation::select_observation_rules(
                &rules,
                observation,
                advanced_alerting,
            );
            for rule in resets {
                self.process_rule(rule, observation, receipt).await?;
            }
            match winner {
                Some(rule) => self.process_rule(rule, observation, receipt).await,
                None => Ok(None),
            }
        })
    }
}
