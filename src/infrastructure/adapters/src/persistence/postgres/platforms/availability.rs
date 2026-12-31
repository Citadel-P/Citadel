use super::management::PostgresPlatformManagementRepository;
use citadel_activities::{ActivityEvent, ActivityEventInfo};
use citadel_platforms::{
    PlatformRegistrationError as Error,
    availability::Availability,
    jobs::{ProjectionKind, ProjectionWrite},
};
use citadel_primitives::{ActorId, PlatformStatus};
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use uuid::Uuid;

fn storage(e: impl std::fmt::Display) -> Error {
    Error::Storage(e.to_string())
}

/// Caller holds the Platform row lock. Configuration, effective state, wakeups
/// and audit must become visible together.
pub(super) async fn persist(
    tx: &mut Transaction<'_, Postgres>,
    row: &PgRow,
    id: Uuid,
    mut settings: Availability,
    actor: ActorId,
) -> Result<(), Error> {
    let now = chrono::Utc::now();
    let previous: PlatformStatus = row.get::<&str, _>("status").parse().map_err(storage)?;
    let before = row
        .get::<sqlx::types::Json<Availability>, _>("availability")
        .0;
    let (status, next) = settings.evaluate(previous, now);
    sqlx::query("UPDATE platforms SET availability=$2,status=$3,nexttransition=$4 WHERE id=$1")
        .bind(id)
        .bind(sqlx::types::Json(&settings))
        .bind(status.as_str())
        .bind(next)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    if before != settings || previous != status {
        let event = ActivityEvent::new_platform_event(
            id,
            row.get("name"),
            actor,
            ActivityEventInfo::PlatformAvailabilityChanged {
                previous: serde_json::json!({"availability":before,"status":previous}),
                current: serde_json::json!({"availability":settings,"status":status}),
            },
            now,
        )
        .map_err(storage)?;
        crate::persistence::postgres::activities::store::insert_activity(tx, &event)
            .await
            .map_err(storage)?;
    }
    Ok(())
}

pub(super) async fn notify(tx: &mut Transaction<'_, Postgres>) -> Result<(), Error> {
    sqlx::query("SELECT pg_notify('citadel_platform_targets',''), pg_notify('citadel_schedules','PlatformAvailability'), pg_notify('citadel_schedules','Catalog')")
        .execute(&mut **tx).await.map_err(storage)?;
    Ok(())
}

impl citadel_platforms::management::PlatformAvailabilityStore
    for PostgresPlatformManagementRepository
{
    fn transition_due(&self) -> futures_util::future::BoxFuture<'_, Result<Vec<Uuid>, Error>> {
        Box::pin(async move {
            let mut ids = sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM platforms WHERE nexttransition<=now() ORDER BY nexttransition,id LIMIT 32"
            ).fetch_all(&self.0).await.map_err(storage)?;
            if ids.is_empty() {
                return Ok(ids);
            }
            // Publish one committed batch. A failure on a later row must not
            // leave earlier transitions committed without their invalidations.
            ids.sort_unstable();
            let writes = ProjectionWrite::begin_many(
                ids.iter().map(|id| (*id, None, ProjectionKind::Platform)),
            )
            .await;
            let mut tx = self.0.begin().await.map_err(storage)?;
            let rows = sqlx::query(
                "SELECT id,name,status,availability FROM platforms WHERE id=ANY($1) AND nexttransition<=now() ORDER BY id FOR UPDATE SKIP LOCKED"
            ).bind(&ids).fetch_all(&mut *tx).await.map_err(storage)?;
            let mut changed = Vec::with_capacity(rows.len());
            for row in rows {
                let id = row.get("id");
                let settings = row
                    .try_get::<sqlx::types::Json<Availability>, _>("availability")
                    .map_err(storage)?
                    .0;
                persist(
                    &mut tx,
                    &row,
                    id,
                    settings,
                    ActorId::new(citadel_identity::SYSTEM_ACTOR_ID),
                )
                .await?;
                changed.push(id);
            }
            if !changed.is_empty() {
                notify(&mut tx).await?;
            }
            tx.commit().await.map_err(storage)?;
            for (id, write) in ids.into_iter().zip(writes) {
                if changed.binary_search(&id).is_ok() {
                    write.committed();
                }
            }
            Ok(changed)
        })
    }
}
