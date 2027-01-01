use citadel_activities::ActivityQueryStore;
use citadel_activities::ActivityRecord;
use citadel_activities::PagedActivityRecords;
use citadel_activities::ValidatedActivityFilter;
use citadel_activities::{ActivityAccess, ActivityError};
use citadel_activities::{
    ActivityEvent, ActivityEventType, ActivityInvariantError, ActivityResourceType, ActivityStatus,
};
use citadel_identity::ActorType;
use citadel_identity::IdentityError;
use futures_util::future::BoxFuture;
use serde_json::Value;
use sqlx::{AssertSqlSafe, PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

const MAXIMUM_ACTIVITY_INFO_BYTES: usize = 256 * 1024;

mod history;
mod operations;
mod volumes;
mod webhooks;

const AUTHORIZED_ACTIVITY_CTES: &str = concat!(
    include_str!("../../enabled_actor_scope.sql"),
    ", dashboard_viewer AS (SELECT $5::boolean AS administrator)",
    include_str!("../../dashboards/visibility.sql"),
    r#", authorized_resources AS (
    SELECT DISTINCT permission.resourcetype, NULL::uuid AS resourceid
    FROM actorroles actor_role
    JOIN permissions permission ON permission.roleid = actor_role.roleid
    JOIN actor_scope scope ON scope.actorid = actor_role.actorid
    WHERE (permission.permissionlevel & 7) <> 0
    UNION
    SELECT DISTINCT access.resourcetype, access.resourceid
    FROM resourceaccesses access
    JOIN actor_scope scope ON scope.actorid = access.actorid
    WHERE (access.permissionlevel & 7) <> 0
), filtered_activities AS (
    SELECT activity.*
    FROM activityevents activity
    CROSS JOIN LATERAL (VALUES (CASE activity.resourcetype
        WHEN 'Platform' THEN 0
        WHEN 'Deployment' THEN 1
        WHEN 'Stack' THEN 2
        WHEN 'Binding' THEN 11
        WHEN 'Credential' THEN 5
        WHEN 'Registry' THEN 3
        WHEN 'GitRepository' THEN 4
        WHEN 'AlertRule' THEN 6
        WHEN 'Script' THEN 13
        WHEN 'BackupPolicy' THEN 16
        WHEN 'Volume' THEN 0
        WHEN 'Build' THEN 18
        WHEN 'BuildAgentPool' THEN 19
        WHEN 'SwarmService' THEN 20
        WHEN 'ServiceAccount' THEN 21
    END)) AS permission(resourcetype)
    WHERE ((($2::uuid IS NULL OR activity.resourceid = $2)
             AND ($3::text IS NULL OR activity.resourcetype = $3))
        OR ($3='Platform' AND ($2 IS NULL OR activity.platformid=$2) AND activity.eventtype IN
            ('DeploymentSecurityOverridesChanged','StackSecurityOverridesChanged','SwarmServiceSecurityOverridesChanged')))
      AND ($4::text IS NULL OR activity.eventtype = $4)
      AND ($6::text IS NULL OR activity.status = $6)
      AND CASE WHEN activity.resourcetype='Workflow' THEN
          activity.createdbyactorid IN (SELECT id FROM enabled_actor)
      WHEN activity.resourcetype='Dashboard' THEN
          EXISTS(SELECT FROM actors WHERE id=$1 AND type='User' AND isenabled) AND (
              activity.resourceid IN (SELECT id FROM dashboard_access WHERE can_read)
              OR EXISTS (SELECT FROM activityevents deletion
                  WHERE deletion.resourceid=activity.resourceid AND deletion.eventtype='DashboardDeleted'
                    AND CASE WHEN deletion.info::jsonb->>'Visibility'='Private'
                        THEN deletion.createdbyactorid=$1 ELSE $5 END)
          )
      ELSE (
          $5::boolean
          OR permission.resourcetype IN (
              SELECT resourcetype FROM authorized_resources WHERE resourceid IS NULL
          )
          OR (permission.resourcetype, activity.resourceid) IN (
              SELECT resourcetype, resourceid FROM authorized_resources WHERE resourceid IS NOT NULL
          )
      ) END
)
"#
);

fn activity_projection(info: &str) -> String {
    format!(
        r#"
SELECT activity.id,
       activity.platformid,
       activity.resourceid,
       activity.resourcename,
       activity.resourcetype,
       activity.eventtype,
       activity.status,
       {info} AS info,
       activity.createdbyactorid,
       activity.createdat,
       COALESCE(platform.name, 'Unknown') AS platform_name,
       COALESCE(platform.status, 'Offline') AS platform_status,
       COALESCE(actor_user.name, service_account.name,
                CASE WHEN actor.type = 'System' THEN 'System' END,
                'Unknown') AS actor_name,
       actor.type AS actor_type
FROM filtered_activities activity
LEFT JOIN platforms platform ON platform.id = activity.platformid
JOIN actors actor ON actor.id = activity.createdbyactorid
LEFT JOIN users actor_user ON actor_user.actorid = actor.id
LEFT JOIN serviceaccounts service_account ON service_account.actorid = actor.id
"#
    )
}

#[derive(Clone)]
pub struct PostgresActivityStore {
    pool: PgPool,
}

impl PostgresActivityStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl ActivityQueryStore for PostgresActivityStore {
    fn operations<'a>(
        &'a self,
        principal: &'a ActivityAccess,
        filter: citadel_activities::OperationFilter,
    ) -> BoxFuture<'a, Result<citadel_activities::OperationPage, ActivityError>> {
        Box::pin(history::list(&self.pool, principal, filter))
    }
    fn operation_logs<'a>(
        &'a self,
        principal: &'a ActivityAccess,
        id: &'a str,
        before: Option<i32>,
        all: bool,
    ) -> BoxFuture<'a, Result<Option<citadel_activities::operation_logs::Page>, ActivityError>>
    {
        Box::pin(operations::logs(&self.pool, principal, id, before, all))
    }

    fn operation<'a>(
        &'a self,
        principal: &'a ActivityAccess,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<citadel_activities::OperationReceipt>, ActivityError>> {
        Box::pin(operations::get(&self.pool, principal, id))
    }

    fn get_authorized<'a>(
        &'a self,
        principal: &'a ActivityAccess,
        id: Uuid,
    ) -> BoxFuture<'a, Result<Option<ActivityRecord>, ActivityError>> {
        Box::pin(async move {
            // Workflow history is personal. A historical definition may have
            // different targets from the current one. Withhold the whole pair
            // if either revision references a target no longer readable.
            let projection = activity_projection(
                "CASE WHEN activity.resourcetype='Workflow' AND NOT $5 THEN
                    CASE WHEN EXISTS (
                        SELECT FROM jsonb_array_elements(activity.info::jsonb->'Snapshot'->'references') ref
                        WHERE ref->>'kind' IS DISTINCT FROM 'Tag' AND NOT EXISTS (
                            SELECT FROM authorized_resources a
                            WHERE a.resourcetype=CASE ref->>'kind'
                                WHEN 'Platform' THEN 0 WHEN 'Deployment' THEN 1 WHEN 'Stack' THEN 2 WHEN 'AlertRule' THEN 6
                                WHEN 'GitRepository' THEN 4 WHEN 'Build' THEN 18
                                WHEN 'Script' THEN 13 WHEN 'BackupPolicy' THEN 16 END
                            AND (a.resourceid IS NULL OR a.resourceid=(ref->>'id')::uuid)
                        )
                    ) THEN (activity.info::jsonb - 'Snapshot')::text ELSE activity.info END
                 ELSE activity.info END",
            );
            let query =
                format!("{AUTHORIZED_ACTIVITY_CTES}{projection} WHERE activity.id = $7 LIMIT 1");
            sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(principal.actor_id.value())
                .bind(Option::<Uuid>::None)
                .bind(Option::<String>::None)
                .bind(Option::<String>::None)
                .bind(principal.administrator)
                .bind(Option::<String>::None)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(activity_storage)?
                .map(|row| map_activity(row).map_err(activity_storage))
                .transpose()
        })
    }

    fn recent_authorized<'a>(
        &'a self,
        principal: &'a ActivityAccess,
        event_type: Option<ActivityEventType>,
        limit: i32,
        tags: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<citadel_activities::RecentActivity>, ActivityError>> {
        Box::pin(async move {
            let (owners, predicate) = if tags.is_empty() {
                (String::new(), "")
            } else {
                (crate::persistence::postgres::authorization::readable_event_owners(Some("$8"), "$5"),
                 "WHERE (CASE WHEN resourcetype='Volume' THEN 'Platform' ELSE resourcetype END, resourceid)
                     IN (SELECT kind,id FROM readable_event_owners)")
            };
            let query = format!(
                "{AUTHORIZED_ACTIVITY_CTES}{owners} SELECT id, resourcename, resourcetype, eventtype, status, createdat
                FROM filtered_activities {predicate} ORDER BY createdat DESC, id DESC LIMIT $7"
            );
            let mut read = sqlx::query(AssertSqlSafe(query.as_str()))
                .bind(principal.actor_id.value())
                .bind(Option::<Uuid>::None)
                .bind(event_type.map(|event| event.resource_type().as_database_str()))
                .bind(event_type.map(|event| event.as_database_str()))
                .bind(principal.administrator)
                .bind(Option::<String>::None)
                .bind(limit);
            if !tags.is_empty() {
                read = read.bind(tags);
            }
            let rows = read.fetch_all(&self.pool).await.map_err(activity_storage)?;
            rows.into_iter()
                .map(|row| {
                    Ok(citadel_activities::RecentActivity {
                        resource_type: ActivityResourceType::from_database_str(
                            row.try_get("resourcetype").map_err(activity_storage)?,
                        )
                        .ok_or_else(|| {
                            ActivityError::Storage("Unknown activity resource type.".into())
                        })?,
                        id: row.try_get("id").map_err(activity_storage)?,
                        resource_name: row.try_get("resourcename").map_err(activity_storage)?,
                        event_type: ActivityEventType::from_database_str(
                            row.try_get("eventtype").map_err(activity_storage)?,
                        )
                        .ok_or_else(|| {
                            ActivityError::Storage("Unknown activity event type.".into())
                        })?,
                        status: ActivityStatus::from_database_str(
                            row.try_get("status").map_err(activity_storage)?,
                        )
                        .ok_or_else(|| ActivityError::Storage("Unknown activity status.".into()))?,
                        created_at: row.try_get("createdat").map_err(activity_storage)?,
                    })
                })
                .collect()
        })
    }

    fn list_authorized<'a>(
        &'a self,
        principal: &'a ActivityAccess,
        filter: ValidatedActivityFilter,
    ) -> BoxFuture<'a, Result<PagedActivityRecords, ActivityError>> {
        Box::pin(async move {
            let mut transaction = self.pool.begin().await.map_err(activity_storage)?;
            let resource_type = filter
                .resource_type
                .map(|value| value.as_database_str().to_owned());
            let event_type = filter
                .event_type
                .map(|value| value.as_database_str().to_owned());
            let status = filter.status.map(|value| value.as_database_str());
            let is_administrator = principal.administrator;
            let total_query =
                format!("{AUTHORIZED_ACTIVITY_CTES} SELECT COUNT(*) FROM filtered_activities");
            let total_count = sqlx::query_scalar::<_, i64>(AssertSqlSafe(total_query.as_str()))
                .bind(principal.actor_id.value())
                .bind(filter.resource_id)
                .bind(resource_type.as_deref())
                .bind(event_type.as_deref())
                .bind(is_administrator)
                .bind(status)
                .fetch_one(&mut *transaction)
                .await
                .map_err(activity_storage)?;

            let projection = activity_projection(
                "CASE WHEN activity.eventtype IN ('DashboardCreated', 'DashboardUpdated', 'DashboardDeleted') THEN
                    (activity.info::jsonb - ARRAY['PreviousConfiguration', 'Configuration'])::text
                 WHEN activity.eventtype IN ('WorkflowCreated','WorkflowUpdated','WorkflowDeleted') THEN
                    (activity.info::jsonb - 'Snapshot')::text
                 ELSE activity.info END",
            );
            let page_query = format!(
                "{AUTHORIZED_ACTIVITY_CTES}{projection} ORDER BY activity.createdat DESC, activity.id DESC LIMIT $7 OFFSET $8"
            );
            let offset = i64::from(filter.page - 1) * i64::from(filter.page_size);
            let rows = sqlx::query(AssertSqlSafe(page_query.as_str()))
                .bind(principal.actor_id.value())
                .bind(filter.resource_id)
                .bind(resource_type.as_deref())
                .bind(event_type.as_deref())
                .bind(is_administrator)
                .bind(status)
                .bind(filter.page_size)
                .bind(offset)
                .fetch_all(&mut *transaction)
                .await
                .map_err(activity_storage)?;
            transaction.commit().await.map_err(activity_storage)?;
            let items = rows
                .into_iter()
                .map(|row| map_activity(row).map_err(activity_storage))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(PagedActivityRecords {
                items,
                total_count,
                page: filter.page,
                page_size: filter.page_size,
            })
        })
    }
}

// A comparison is optional. A large pair of specs must never prevent an
// already executed operation from recording its outcome and releasing its claim.
fn encode_info(mut info: Value, kind: ActivityEventType) -> Result<String, IdentityError> {
    let mut encoded = serde_json::to_string(&info).map_err(storage)?;
    let optional: &[&str] = match kind {
        ActivityEventType::WorkflowCreated
        | ActivityEventType::WorkflowUpdated
        | ActivityEventType::WorkflowDeleted => &["/Snapshot"],
        ActivityEventType::DeploymentApplied => &["/Result/PreviousSpec"],
        ActivityEventType::SwarmServiceApplied => &["/PreviousSpec", "/Spec"],
        ActivityEventType::SwarmServiceOperationFailed => &["/Spec"],
        ActivityEventType::StackApplied => &[
            "/Stack/StackRelease/PreviousSpec",
            "/Stack/StackRelease/Source",
        ],
        ActivityEventType::StackRollback => &[
            "/NewStack/StackRelease/PreviousSpec",
            "/NewStack/StackRelease/Source",
        ],
        _ => &[],
    };
    for path in optional {
        if encoded.len() <= MAXIMUM_ACTIVITY_INFO_BYTES {
            break;
        }
        if let Some(value) = info.pointer_mut(path) {
            *value = Value::Null;
            encoded = serde_json::to_string(&info).map_err(storage)?;
        }
    }
    if encoded.len() > MAXIMUM_ACTIVITY_INFO_BYTES {
        return Err(IdentityError::Storage(
            "Activity info exceeded the persisted size limit.".to_owned(),
        ));
    }
    Ok(encoded)
}

pub(crate) async fn insert_activity(
    transaction: &mut Transaction<'_, Postgres>,
    activity: &ActivityEvent,
) -> Result<(), IdentityError> {
    let mut info = serde_json::to_value(activity.info()).map_err(storage)?;
    redact_webhook_credentials(&mut info);
    let info_json = encode_info(info, activity.event_type())?;
    let affected = sqlx::query(
        r#"
INSERT INTO activityevents (
    id, platformid, resourceid, resourcename, resourcetype,
    eventtype, info, createdbyactorid, status, createdat
)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
ON CONFLICT (resourceid,eventtype,((info::jsonb)->>'operation_id'))
WHERE eventtype IN ('DeploymentPolicyEvaluated','StackPolicyEvaluated') DO NOTHING
"#,
    )
    .bind(activity.id())
    .bind(activity.platform_id())
    .bind(activity.resource_id())
    .bind(activity.resource_name())
    .bind(activity.resource_type().as_database_str())
    .bind(activity.event_type().as_database_str())
    .bind(info_json)
    .bind(activity.created_by_actor_id().value())
    .bind(activity.status().as_database_str())
    .bind(activity.created_at())
    .execute(&mut **transaction)
    .await
    .map_err(storage)?
    .rows_affected();
    if affected == 0
        && matches!(
            activity.event_type(),
            ActivityEventType::DeploymentPolicyEvaluated | ActivityEventType::StackPolicyEvaluated
        )
    {
        return Ok(());
    }
    if affected != 1 {
        return Err(IdentityError::Storage(
            "Activity insert did not affect exactly one row.".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) async fn record_policy_outcome(
    tx: &mut Transaction<'_, Postgres>,
    owners: &[Uuid],
    operation: Uuid,
    outcome: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE activityevents SET info=(info::jsonb || jsonb_build_object('outcome',$3::text))::text
        WHERE resourceid=ANY($1) AND eventtype IN ('DeploymentPolicyEvaluated','StackPolicyEvaluated')
          AND info::jsonb->>'operation_id'=$2")
        .bind(owners).bind(operation.to_string()).bind(outcome).execute(&mut **tx).await?;
    Ok(())
}

pub(crate) fn invalid_activity(error: ActivityInvariantError) -> IdentityError {
    IdentityError::Storage(format!("Invalid Activity event: {error}"))
}

// Configuration snapshots are audit data, not a second credential store. Apply
// this once at the persistence boundary for old/new Stack, Service, Build and
// Script snapshots; leave the actual resource configuration untouched.
fn redact_webhook_credentials(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                if name.eq_ignore_ascii_case("webhook")
                    && let Value::Object(webhook) = value
                {
                    for (key, value) in webhook {
                        if key.eq_ignore_ascii_case("secret")
                            && value.as_str().is_some_and(|s| !s.is_empty())
                        {
                            *value = Value::String("********".into());
                        }
                    }
                } else {
                    redact_webhook_credentials(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_webhook_credentials),
        _ => {}
    }
}

#[cfg(test)]
mod credential_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn audit_snapshots_mask_webhook_credentials_without_losing_configuration_metadata() {
        let mut snapshot = json!({"Old":{"StackRelease":{"Spec":{"Webhook":{"Enabled":true,"Provider":"Generic","Secret":"old-secret"}}}},
            "New":{"spec":{"webhook":{"enabled":true,"secret":"new-secret"}}},"references":[{"Webhook":{"Secret":null}}]});
        redact_webhook_credentials(&mut snapshot);
        assert!(!snapshot.to_string().contains("old-secret"));
        assert!(!snapshot.to_string().contains("new-secret"));
        assert_eq!(
            snapshot["Old"]["StackRelease"]["Spec"]["Webhook"]["Provider"],
            "Generic"
        );
        assert_eq!(snapshot["New"]["spec"]["webhook"]["enabled"], true);
        assert!(snapshot["references"][0]["Webhook"]["Secret"].is_null());
    }
}

fn map_activity(row: sqlx::postgres::PgRow) -> Result<ActivityRecord, IdentityError> {
    let resource_type = row.try_get::<String, _>("resourcetype").map_err(storage)?;
    let event_type = row.try_get::<String, _>("eventtype").map_err(storage)?;
    let status = row.try_get::<String, _>("status").map_err(storage)?;
    let actor_type = row.try_get::<String, _>("actor_type").map_err(storage)?;
    let event_type = ActivityEventType::from_database_str(&event_type).ok_or_else(|| {
        IdentityError::Storage(format!(
            "Unknown persisted ActivityEventType '{event_type}'."
        ))
    })?;
    let resource_type =
        ActivityResourceType::from_database_str(&resource_type).ok_or_else(|| {
            IdentityError::Storage(format!(
                "Unknown persisted ActivityResourceType '{resource_type}'."
            ))
        })?;
    if event_type.resource_type() != resource_type {
        return Err(IdentityError::Storage(format!(
            "Activity event '{}' does not match resource type '{}'.",
            event_type.as_database_str(),
            resource_type.as_database_str()
        )));
    }
    let info_json = row.try_get::<String, _>("info").map_err(storage)?;
    validate_persisted_info(&info_json, event_type)?;
    Ok(ActivityRecord {
        id: row.try_get("id").map_err(storage)?,
        platform_id: row.try_get("platformid").map_err(storage)?,
        resource_id: row.try_get("resourceid").map_err(storage)?,
        platform_name: row.try_get("platform_name").map_err(storage)?,
        resource_name: row.try_get("resourcename").map_err(storage)?,
        platform_status: row
            .try_get::<String, _>("platform_status")
            .map_err(storage)?
            .parse()
            .map_err(storage)?,
        resource_type,
        event_type,
        status: ActivityStatus::from_database_str(&status).ok_or_else(|| {
            IdentityError::Storage(format!("Unknown persisted ActivityStatus '{status}'."))
        })?,
        created_at: row.try_get("createdat").map_err(storage)?,
        info_json,
        actor_id: row.try_get("createdbyactorid").map_err(storage)?,
        actor_name: row.try_get("actor_name").map_err(storage)?,
        actor_type: ActorType::from_database_str(&actor_type)
            .ok_or_else(|| {
                IdentityError::Storage(format!("Unknown persisted ActorType '{actor_type}'."))
            })?
            .as_database_str()
            .to_owned(),
    })
}

fn validate_persisted_info(
    info_json: &str,
    event_type: ActivityEventType,
) -> Result<(), IdentityError> {
    if info_json.len() > MAXIMUM_ACTIVITY_INFO_BYTES {
        return Err(IdentityError::Storage(
            "Persisted Activity info exceeded the read size limit.".to_owned(),
        ));
    }
    let value = serde_json::from_str::<Value>(info_json).map_err(storage)?;
    let discriminator = value
        .as_object()
        .and_then(|object| object.get("$type"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            IdentityError::Storage("Persisted Activity info has no discriminator.".to_owned())
        })?;
    if discriminator != event_type.as_database_str() {
        return Err(IdentityError::Storage(format!(
            "Activity info discriminator '{discriminator}' does not match event type '{}'.",
            event_type.as_database_str()
        )));
    }
    Ok(())
}

fn storage(error: impl std::fmt::Display) -> IdentityError {
    IdentityError::Storage(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use citadel_activities::ActivityEventInfo;
    use citadel_primitives::ActorId;
    use serde_json::json;

    #[test]
    fn rust_profile_info_matches_the_dotnet_persistence_contract() {
        let info =
            ActivityEventInfo::user_profile_updated("Old owner".to_owned(), "New owner".to_owned());

        assert_eq!(
            serde_json::to_value(info).unwrap(),
            json!({
                "$type": "UserProfileUpdated",
                "Changes": [{
                    "Name": "DisplayName",
                    "OldValue": "Old owner",
                    "NewValue": "New owner"
                }]
            })
        );
    }

    #[test]
    fn oversized_comparisons_keep_the_operation_outcome_and_enforce_the_limit() {
        let large = "x".repeat(MAXIMUM_ACTIVITY_INFO_BYTES);
        let info = json!({"PreviousSpec": large, "Spec":{"Image":"app"}, "Warnings":["notice"]});
        let encoded = encode_info(info, ActivityEventType::SwarmServiceApplied).unwrap();
        let data: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(data["Spec"]["Image"], "app");
        assert_eq!(data["Warnings"][0], "notice");
        assert!(data["PreviousSpec"].is_null());
        let info =
            json!({"Stack":{"StackRelease":{"PreviousSpec":large, "Spec":{"$type":"Host"}}}});
        let encoded = encode_info(info, ActivityEventType::StackApplied).unwrap();
        assert!(encoded.contains("Host"));
        assert!(
            encode_info(
                json!({"Result":{"Message":large}}),
                ActivityEventType::DeploymentApplied
            )
            .is_err()
        );
    }

    #[test]
    fn password_activity_contains_no_sensitive_payload() {
        let event = ActivityEvent::new_user_event(
            Uuid::now_v7(),
            "Owner".to_owned(),
            ActorId::new(Uuid::now_v7()),
            ActivityEventInfo::user_password_changed(),
            Utc::now(),
        )
        .unwrap();
        let json = serde_json::to_string(event.info()).unwrap();

        assert_eq!(json, r#"{"$type":"UserPasswordChanged"}"#);
    }

    #[test]
    fn legacy_info_discriminator_must_match_the_row() {
        let error = validate_persisted_info(
            r#"{"$type":"UserPasswordChanged"}"#,
            ActivityEventType::UserSessionRevoked,
        )
        .unwrap_err();

        assert!(error.to_string().contains("does not match"));
    }
}

fn activity_storage(error: impl std::fmt::Display) -> ActivityError {
    ActivityError::Storage(error.to_string())
}
