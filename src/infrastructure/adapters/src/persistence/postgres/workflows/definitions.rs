use super::runs::{PostgresWorkflows, storage};
use citadel_primitives::{ActorId, ResourceType};
use citadel_workflows::{Definition, ResultOf, WorkflowDefinitions, WorkflowError};
use sqlx::types::Json;
use uuid::Uuid;

impl WorkflowDefinitions for PostgresWorkflows {
    fn definitions(
        &self,
        actor: ActorId,
        admin: bool,
        id: Option<Uuid>,
    ) -> ResultOf<'_, Vec<Definition>> {
        Box::pin(async move {
            let rows=sqlx::query_scalar::<_,Json<Definition>>(concat!(
                include_str!("../enabled_actor_scope.sql"),
                " SELECT d.definition FROM workflowdefinitions d JOIN enabled_actor e ON d.actorid=e.id
                CROSS JOIN LATERAL (SELECT (definition->'targets'->>'stack')::uuid AS stackid,
                (definition->'targets'->>'policy')::uuid AS policyid, definition->'nodes' AS nodes) t
                WHERE NOT (d.definition ? 'deleted') AND ($5::uuid IS NULL OR d.id=$5) ",
                include_str!("accessible.sql"),
                " ORDER BY lower(definition->>'name'),d.id"))
                .bind(actor.value()).bind(admin).bind(ResourceType::Stack as i32)
                .bind(ResourceType::BackupPolicy as i32).bind(id)
                .bind(ResourceType::Script as i32).bind(ResourceType::Deployment as i32)
                .fetch_all(&self.0).await.map_err(storage)?;
            Ok(rows.into_iter().map(|Json(d)| d).collect())
        })
    }

    fn put(&self, actor: ActorId, mut d: Definition) -> ResultOf<'_, Definition> {
        Box::pin(async move {
            let version = d.version;
            d.version = version.checked_add(1).ok_or(WorkflowError::Changed)?;
            // Separate creation and update so a stale editor cannot resurrect a deleted workflow.
            let query = if version == 0 {
                sqlx::query(
                    "INSERT INTO workflowdefinitions(id,actorid,rowversion,definition)
                    VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
                )
            } else {
                sqlx::query(
                    "UPDATE workflowdefinitions SET rowversion=$3,definition=$4
                    WHERE id=$1 AND actorid=$2 AND rowversion=$3-1 AND NOT (definition ? 'deleted')",
                )
            };
            let result = query
                .bind(d.id)
                .bind(actor.value())
                .bind(d.version)
                .bind(Json(&d))
                .execute(&self.0)
                .await
                .map_err(storage)?;
            // Accept a lost-response retry only when the exact revision and
            // contents are still current for this owner.
            if result.rows_affected() != 1 && !sqlx::query_scalar::<_,bool>(
                "SELECT EXISTS(SELECT FROM workflowdefinitions WHERE id=$1 AND actorid=$2 AND definition=$3)"
            ).bind(d.id).bind(actor.value()).bind(Json(&d)).fetch_one(&self.0).await.map_err(storage)? {
                return Err(WorkflowError::Changed);
            }
            Ok(d)
        })
    }

    fn remove(&self, actor: ActorId, id: Uuid, version: i64) -> ResultOf<'_, ()> {
        Box::pin(async move {
            // A delayed version-zero retry must never recreate an ID. A stale
            // start could otherwise run different nodes under the same revision.
            // Retain only the owner and revision key, never the saved contents.
            let deleted = sqlx::query(
                "UPDATE workflowdefinitions
                 SET definition=jsonb_build_object('id',id,'version',rowversion,'deleted',true)
                 WHERE actorid=$1 AND id=$2 AND rowversion=$3 AND NOT (definition ? 'deleted')",
            )
            .bind(actor.value())
            .bind(id)
            .bind(version)
            .execute(&self.0)
            .await
            .map_err(storage)?;
            if deleted.rows_affected() != 1 {
                return Err(WorkflowError::Changed);
            }
            Ok(())
        })
    }
}
