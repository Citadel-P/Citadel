use super::*;
use citadel_activities::OperationReceipt;

// A receipt belongs to the initiating actor. Revoked target access hides even its name.
// A superseded or interrupted claim is never evidence of success.
pub(super) async fn get(
    pool: &PgPool,
    principal: &ActivityAccess,
    id: &str,
) -> Result<Option<OperationReceipt>, ActivityError> {
    let row = sqlx::query(concat!(include_str!("../../enabled_actor_scope.sql"), r#"
    SELECT o.*, CASE WHEN $2 OR o.kind='Pull' OR EXISTS (
        SELECT FROM resourceaccesses r JOIN actor_scope s ON r.actorid=s.actorid
        WHERE r.resourcetype=0 AND r.resourceid=p.id AND r.permissionlevel & 7 <> 0
    ) OR EXISTS (
        SELECT FROM actorroles ar JOIN actor_scope s ON ar.actorid=s.actorid
        JOIN permissions r ON ar.roleid=r.roleid WHERE r.resourcetype=0 AND r.permissionlevel & 7 <> 0
    ) THEN p.name END AS platformname,
    "#, include_str!("operation_status.sql"),r#" AS outcome
"#, include_str!("operation_scope.sql"))).bind(principal.actor_id.value()).bind(principal.administrator).bind(id)
        .fetch_optional(pool).await.map_err(activity_storage)?;
    row.map(|r| -> Result<_, sqlx::Error> {
        Ok(OperationReceipt {
            id: r.try_get("id")?,
            kind: r.try_get("kind")?,
            name: r.try_get("name")?,
            target_id: r.try_get("targetid")?,
            platform_id: r.try_get("platformid")?,
            platform_name: r.try_get("platformname")?,
            started_at: r.try_get("startedat")?,
            finished_at: r.try_get("finishedat")?,
            activity_id: r.try_get("activityid")?,
            release_id: r.try_get("releaseid")?,
            status: r.try_get("outcome")?,
        })
    })
    .transpose()
    .map_err(activity_storage)
}

use citadel_activities::operation_logs::{Entry, MAX_ENTRIES, OperationLogStore, Page};

impl OperationLogStore for PostgresActivityStore {
    fn append<'a>(
        &'a self,
        id: &'a str,
        rows: &'a [Entry],
    ) -> BoxFuture<'a, Result<(), ActivityError>> {
        Box::pin(async move {
            sqlx::query("INSERT INTO operationlogs(operationid,sequence,createdat,stage,severity,message,kind,truncated)
                SELECT $1, * FROM UNNEST($2::integer[], $3::timestamptz[], $4::text[], $5::text[], $6::text[], $7::text[], $8::boolean[])")
                .bind(id)
                .bind(rows.iter().map(|r| r.sequence).collect::<Vec<_>>())
                .bind(rows.iter().map(|r| r.created_at).collect::<Vec<_>>())
                .bind(rows.iter().map(|r| r.stage.as_deref()).collect::<Vec<_>>())
                .bind(rows.iter().map(|r| r.severity.as_str()).collect::<Vec<_>>())
                .bind(rows.iter().map(|r| r.message.as_str()).collect::<Vec<_>>())
                .bind(rows.iter().map(|r| r.kind.as_str()).collect::<Vec<_>>())
                .bind(rows.iter().map(|r| r.truncated).collect::<Vec<_>>())
                .execute(&self.pool).await.map_err(activity_storage)?;
            Ok(())
        })
    }
}

pub(super) async fn logs(
    pool: &PgPool,
    principal: &ActivityAccess,
    id: &str,
    before: Option<i32>,
    all: bool,
) -> Result<Option<Page>, ActivityError> {
    let limit = if all { MAX_ENTRIES } else { 64 };
    // Resolve ownership, current access and output in the same statement.
    // The left join distinguishes an empty log from a denied attempt.
    let rows = sqlx::query(concat!(
        include_str!("../../enabled_actor_scope.sql"),
        ", authorized AS (SELECT o.id, coalesce(o.finishedat,o.startedat) < now()-interval '30 days' AS expired ",
        include_str!("operation_scope.sql"),
        r#")
        SELECT authorized.expired,page.* FROM authorized LEFT JOIN LATERAL (
          SELECT sequence,createdat,stage,severity,message,kind,truncated FROM operationlogs
          WHERE operationid=authorized.id AND ($4::integer IS NULL OR sequence<$4)
          AND createdat >= now()-interval '30 days'
          ORDER BY sequence DESC LIMIT $5
        ) page ON true ORDER BY page.sequence"#
    ))
    .bind(principal.actor_id.value())
    .bind(principal.administrator)
    .bind(id)
    .bind(before)
    .bind(limit+1)
    .fetch_all(pool)
    .await
    .map_err(activity_storage)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let expired = rows[0].try_get("expired").map_err(activity_storage)?;
    let has_more = rows.len() > limit as usize;
    let mut entries = Vec::with_capacity(rows.len());
    for r in rows.into_iter().skip(usize::from(has_more)) {
        if let Some(sequence) = r
            .try_get::<Option<i32>, _>("sequence")
            .map_err(activity_storage)?
        {
            entries.push(Entry {
                sequence,
                created_at: r.try_get("createdat").map_err(activity_storage)?,
                stage: r.try_get("stage").map_err(activity_storage)?,
                severity: r.try_get("severity").map_err(activity_storage)?,
                message: r.try_get("message").map_err(activity_storage)?,
                kind: r.try_get("kind").map_err(activity_storage)?,
                truncated: r.try_get("truncated").map_err(activity_storage)?,
            });
        }
    }
    Ok(Some(Page {
        expired: expired && entries.is_empty(),
        entries,
        has_more,
    }))
}
