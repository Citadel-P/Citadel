use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub const USAGE_CHANGED_CHANNEL: &str = "citadel_tag_usage";

/// PostgreSQL delivers the hint at commit and coalesces identical hints within the transaction.
pub(crate) async fn remove_for_deleted_resource(
    tx: &mut Transaction<'_, Postgres>,
    kind: citadel_tags::TaggableResourceType,
    id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("WITH removed AS (DELETE FROM resourcetags WHERE resourcetype=$1 AND resourceid=$2 RETURNING 1)
                 SELECT pg_notify($3, '') WHERE EXISTS (SELECT FROM removed)")
        .bind(kind.as_database_str()).bind(id).bind(USAGE_CHANGED_CHANNEL)
        .execute(&mut **tx).await?;
    Ok(())
}

pub(crate) async fn insert(
    transaction: &mut Transaction<'_, Postgres>,
    resource_type: &str,
    resource_id: Uuid,
    tag_ids: &[Uuid],
    actor_id: Uuid,
) -> Result<(), ResourceTagError> {
    validate(transaction, tag_ids).await?;
    insert_validated(transaction, resource_type, resource_id, tag_ids, actor_id)
        .await
        .map_err(ResourceTagError::Database)
}

/// Keep attribution for unchanged links. Callers hold the resource row lock.
pub(crate) async fn replace(
    tx: &mut Transaction<'_, Postgres>,
    kind: &str,
    id: Uuid,
    tags: &[Uuid],
    actor: Uuid,
) -> Result<bool, ResourceTagError> {
    let removed = sqlx::query(
        "DELETE FROM resourcetags WHERE resourcetype=$1 AND resourceid=$2 AND NOT(tagid=ANY($3))",
    )
    .bind(kind)
    .bind(id)
    .bind(tags)
    .execute(&mut **tx)
    .await
    .map_err(ResourceTagError::Database)?;
    if tags.is_empty() {
        return Ok(removed.rows_affected() != 0);
    }
    let inserted = sqlx::query(
        "INSERT INTO resourcetags(resourcetype, resourceid, tagid, createdbyactorid)
        SELECT $1,$2,tag,$4 FROM unnest($3::uuid[]) tag
        ON CONFLICT (resourcetype,resourceid,tagid) DO NOTHING",
    )
    .bind(kind)
    .bind(id)
    .bind(super::unique_ids(tags))
    .bind(actor)
    .execute(&mut **tx)
    .await
    .map_err(|error| {
        if error.as_database_error().and_then(|db| db.constraint())
            == Some("fk_resourcetags_tags_tagid")
        {
            ResourceTagError::Missing
        } else {
            ResourceTagError::Database(error)
        }
    })?;
    Ok(removed.rows_affected() != 0 || inserted.rows_affected() != 0)
}

pub(super) async fn validate(
    transaction: &mut Transaction<'_, Postgres>,
    tag_ids: &[Uuid],
) -> Result<(), ResourceTagError> {
    if tag_ids.is_empty() {
        return Ok(());
    }
    let ids = super::unique_ids(tag_ids);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tags WHERE id=ANY($1::uuid[])")
        .bind(&ids)
        .fetch_one(&mut **transaction)
        .await
        .map_err(ResourceTagError::Database)?;
    if usize::try_from(count).ok() == Some(ids.len()) {
        Ok(())
    } else {
        Err(ResourceTagError::Missing)
    }
}

pub(super) async fn insert_validated(
    transaction: &mut Transaction<'_, Postgres>,
    resource_type: &str,
    resource_id: Uuid,
    tag_ids: &[Uuid],
    actor_id: Uuid,
) -> Result<(), sqlx::Error> {
    if tag_ids.is_empty() {
        return Ok(());
    }
    sqlx::query("INSERT INTO resourcetags(resourcetype,resourceid,tagid,createdbyactorid) SELECT $1,$2,id,$4 FROM unnest($3::uuid[]) id")
        .bind(resource_type).bind(resource_id).bind(super::unique_ids(tag_ids)).bind(actor_id)
        .execute(&mut **transaction).await?;
    Ok(())
}

pub(crate) enum ResourceTagError {
    Missing,
    Database(sqlx::Error),
}

pub(crate) async fn load(
    connection: &mut sqlx::PgConnection,
    kind: &str,
    ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, Vec<citadel_tags::TagSummary>>, sqlx::Error> {
    use sqlx::Row;
    let mut tags = std::collections::HashMap::<Uuid, Vec<_>>::new();
    if ids.is_empty() {
        return Ok(tags);
    }
    let rows = sqlx::query("SELECT link.resourceid,tag.id,tag.name,tag.color FROM resourcetags link JOIN tags tag ON tag.id=link.tagid WHERE link.resourcetype=$1 AND link.resourceid=ANY($2) ORDER BY tag.name,tag.id").bind(kind).bind(ids).fetch_all(connection).await?;
    for row in rows {
        tags.entry(row.try_get("resourceid")?)
            .or_default()
            .push(citadel_tags::TagSummary {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
                color: row.try_get("color")?,
            });
    }
    Ok(tags)
}
