use super::*;
use citadel_activities::{OperationFilter, OperationPage, OperationRecord};

pub(super) async fn list(
    pool: &PgPool,
    principal: &ActivityAccess,
    filter: OperationFilter,
) -> Result<OperationPage, ActivityError> {
    // Share receipt ownership, target access and claim recovery with the detail read.
    let rows = sqlx::query(concat!(
        include_str!("../../enabled_actor_scope.sql"),
        ", receipts AS (SELECT o.*, ",
        include_str!("operation_status.sql"),
        " AS outcome ",
        include_str!("operation_scope.sql"),
        ") ",
        include_str!("history.sql")
    ))
    .bind(principal.actor_id.value())
    .bind(principal.administrator)
    .bind(filter.id)
    .bind(filter.resource_type)
    .bind(filter.resource_id)
    .bind(filter.platform_id)
    .bind(filter.kind)
    .bind(filter.status)
    .bind(filter.since)
    .bind(filter.until)
    .bind(filter.activity_id)
    .bind(filter.page_size)
    .bind(i64::from(filter.page - 1) * i64::from(filter.page_size))
    .fetch_all(pool)
    .await
    .map_err(activity_storage)?;
    let mut page = OperationPage {
        items: Vec::new(),
        total_count: 0,
    };
    for row in rows {
        page.total_count = row.try_get("total").map_err(activity_storage)?;
        if let Some(id) = row
            .try_get::<Option<String>, _>("id")
            .map_err(activity_storage)?
        {
            page.items.push(record(id, row).map_err(activity_storage)?);
        }
    }
    Ok(page)
}
fn record(id: String, r: sqlx::postgres::PgRow) -> Result<OperationRecord, sqlx::Error> {
    Ok(OperationRecord {
        id,
        kind: r.try_get("kind")?,
        resource_type: ActivityResourceType::from_database_str(r.try_get("resourcetype")?)
            .ok_or_else(|| sqlx::Error::Decode("Unknown operation resource type".into()))?,
        resource_name: r.try_get("resource_name")?,
        actor_type: r.try_get("actor_type")?,
        actor_name: r.try_get("actor_name")?,
        resource_id: r.try_get("resourceid")?,
        name: r.try_get("name")?,
        platform_name: r.try_get("platformname")?,
        status: r.try_get("status")?,
        trigger: r.try_get("origin")?,
        started_at: r.try_get("startedat")?,
        finished_at: r.try_get("finishedat")?,
        activity_id: r.try_get("activityid")?,
    })
}
