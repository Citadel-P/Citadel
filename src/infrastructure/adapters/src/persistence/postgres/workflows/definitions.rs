use super::super::{activities::store::insert_activity, tags::links};
use super::activity::snapshot;
use super::runs::{PostgresWorkflows, storage, visible_runs};
use citadel_activities::{ActivityEvent, ActivityEventInfo, operation_logs::redact_sensitive_text};
use citadel_primitives::{ActorId, ResourceType};
use citadel_workflows::{
    Definition, ResultOf, WorkflowDefinitions, WorkflowError, WorkflowSummary, WorkflowTarget,
};
use sqlx::types::Json;
use uuid::Uuid;

macro_rules! visible_definitions {
    () => {
        concat!(
            " FROM workflowdefinitions d JOIN enabled_actor e ON d.actorid=e.id
            WHERE NOT (d.definition ? 'deleted')
              AND ($2 OR NOT EXISTS (SELECT FROM workflowdefinitionreferences target
                WHERE target.definitionid=d.id ",
            include_str!("accessible.sql"),
            ")) "
        )
    };
}

macro_rules! definition_tags {
    () => {"ARRAY(SELECT tagid FROM resourcetags WHERE resourcetype='Workflow' AND resourceid=d.id ORDER BY tagid)"};
}

// Capture the exact row replaced by the versioned write. Tags are stored
// separately, and the links still describe the old revision at RETURNING.
macro_rules! previous_definition {
    () => {
        concat!(
            " RETURNING OLD.definition || jsonb_build_object('tagIds',",
            definition_tags!(),
            ")"
        )
    };
}

impl WorkflowDefinitions for PostgresWorkflows {
    fn definition(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
    ) -> ResultOf<'_, Option<Definition>> {
        Box::pin(async move {
            let row = sqlx::query_scalar::<_, Json<Definition>>(concat!(
                include_str!("../enabled_actor_scope.sql"),
                " SELECT d.definition || jsonb_build_object('tagIds',",
                definition_tags!(),
                ")",
                visible_definitions!(),
                " AND d.id=$3"
            ))
            .bind(actor.value())
            .bind(admin)
            .bind(id)
            .fetch_optional(&self.0)
            .await
            .map_err(storage)?;
            Ok(row.map(|Json(d)| d))
        })
    }

    fn catalog<'a>(
        &'a self,
        actor: ActorId,
        admin: bool,
        target: Option<WorkflowTarget>,
        tags: &'a [String],
    ) -> ResultOf<'a, Vec<WorkflowSummary>> {
        Box::pin(async move {
            // Keep the reverse lookup indexable even on a generic prepared plan.
            macro_rules! summaries {
                ($filter:literal) => {
                    concat!(
                        include_str!("../enabled_actor_scope.sql"),
                        " SELECT jsonb_build_object(
                            'id',d.id,'version',d.rowversion,'name',d.definition->'name','description',d.definition->'description',
                            'stack_id',d.definition->'targets'->'stack','enabled',d.definition->'enabled','schedule',d.definition->'schedule',
                            'event',d.definition->'event','step_count',jsonb_array_length(d.definition->'nodes'),
                            'tag_ids',",definition_tags!(),",
                            'last_trigger_rejection',CASE WHEN d.triggerrejectedat IS NOT NULL THEN
                                jsonb_build_object('rejected_at',d.triggerrejectedat,'reason',d.triggerrejection) END,
                            'last_run',(SELECT jsonb_build_object('id',r.id,'status',r.status,'started_at',r.startedat) FROM (",
                                visible_runs!("w.plan IS NOT NULL AND w.plan->'definition'->>'id'=d.id::text"),
                                " ORDER BY w.startedat DESC, w.id DESC LIMIT 1) r)) ",
                        visible_definitions!(),
                        " AND (cardinality($3::text[])=0 OR (",
                        super::super::authorization::all_requested_tags!("d.id","'Workflow'","$3"),
                        ")) ", $filter, " ORDER BY lower(d.definition->>'name'),d.id"
                    )
                };
            }
            let sql = if target.is_some() {
                summaries!(
                    "AND EXISTS (SELECT FROM workflowdefinitionreferences ref
                    WHERE ref.resourcetype=$4 AND ref.resourceid=$5 AND ref.definitionid=d.id)"
                )
            } else {
                summaries!("")
            };
            let mut query = sqlx::query_scalar::<_, Json<WorkflowSummary>>(sql)
                .bind(actor.value())
                .bind(admin)
                .bind(tags);
            if let Some(target) = target {
                let (kind, id) = match target {
                    WorkflowTarget::Stack(id) => (ResourceType::Stack, id),
                    WorkflowTarget::GitRepository(id) => (ResourceType::GitRepository, id),
                    WorkflowTarget::Build(id) => (ResourceType::Build, id),
                    WorkflowTarget::Deployment(id) => (ResourceType::Deployment, id),
                    WorkflowTarget::Script(id) => (ResourceType::Script, id),
                    WorkflowTarget::BackupPolicy(id) => (ResourceType::BackupPolicy, id),
                };
                query = query.bind(kind as i32).bind(id);
            }
            let rows = query.fetch_all(&self.0).await.map_err(storage)?;
            Ok(rows.into_iter().map(|Json(row)| row).collect())
        })
    }

    fn put(&self, actor: ActorId, mut d: Definition) -> ResultOf<'_, Definition> {
        Box::pin(async move {
            let mut tx = self.0.begin().await.map_err(storage)?;
            d.tag_ids.sort_unstable();
            d.tag_ids.dedup();
            let version = d.version;
            d.version = version.checked_add(1).ok_or(WorkflowError::Changed)?;
            // Separate creation and update so a stale editor cannot resurrect a deleted workflow.
            let query = if version == 0 {
                sqlx::query_scalar::<_, Option<Json<Definition>>>(
                    "INSERT INTO workflowdefinitions(id,actorid,rowversion,definition)
                    VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING RETURNING NULL::jsonb",
                )
            } else {
                sqlx::query_scalar::<_, Option<Json<Definition>>>(concat!(
                    "UPDATE workflowdefinitions AS d SET rowversion=$3,definition=$4
                    WHERE id=$1 AND actorid=$2 AND rowversion=$3-1 AND NOT (definition ? 'deleted')",
                    previous_definition!()
                ))
            };
            let written = query
                .bind(d.id)
                .bind(actor.value())
                .bind(d.version)
                .bind(Json(&d))
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?;
            // Accept a lost-response retry only when the exact revision and
            // contents are still current for this owner.
            let Some(previous) = written else {
                let same = sqlx::query_scalar::<_,bool>(
                    "SELECT EXISTS(SELECT FROM workflowdefinitions WHERE id=$1 AND actorid=$2 AND definition=$3
                    AND ARRAY(SELECT tagid FROM resourcetags WHERE resourcetype='Workflow' AND resourceid=$1 ORDER BY tagid)=$4)"
                ).bind(d.id).bind(actor.value()).bind(Json(&d)).bind(&d.tag_ids)
                .fetch_one(&mut *tx).await.map_err(storage)?;
                return if same {
                    Ok(d)
                } else {
                    Err(WorkflowError::Changed)
                };
            };
            replace_tags(&mut tx, actor, d.id, &d.tag_ids).await?;
            let revision = d.version;
            let snapshot = Some(snapshot(&mut tx, &d, previous.as_deref()).await?);
            let info = if version == 0 {
                ActivityEventInfo::WorkflowCreated { revision, snapshot }
            } else {
                ActivityEventInfo::WorkflowUpdated { revision, snapshot }
            };
            record(&mut tx, actor, d.id, &d.name, info).await?;
            tx.commit().await.map_err(storage)?;
            Ok(d)
        })
    }

    fn remove(&self, actor: ActorId, id: Uuid, version: i64) -> ResultOf<'_, ()> {
        Box::pin(async move {
            let mut tx = self.0.begin().await.map_err(storage)?;
            // A delayed version-zero retry must never recreate an ID. A stale
            // start could otherwise run different nodes under the same revision.
            // Retain only the owner and revision key, never the saved contents.
            let Json(current) = sqlx::query_scalar::<_, Json<Definition>>(concat!(
                "UPDATE workflowdefinitions AS d
                 SET definition=jsonb_build_object('id',id,'version',rowversion,'deleted',true)
                 WHERE actorid=$1 AND id=$2 AND rowversion=$3 AND NOT (definition ? 'deleted')",
                previous_definition!()
            ))
            .bind(actor.value())
            .bind(id)
            .bind(version)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(WorkflowError::Changed)?;
            let snapshot = Some(snapshot(&mut tx, &current, None).await?);
            replace_tags(&mut tx, actor, id, &[]).await?;
            record(
                &mut tx,
                actor,
                id,
                &current.name,
                ActivityEventInfo::WorkflowDeleted {
                    revision: version,
                    snapshot,
                },
            )
            .await?;
            tx.commit().await.map_err(storage)
        })
    }
}

pub(super) async fn record(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: ActorId,
    id: Uuid,
    name: &str,
    info: ActivityEventInfo,
) -> Result<(), WorkflowError> {
    let event =
        ActivityEvent::new_workflow_event(id, redact_sensitive_text(name).to_owned(), actor, info)
            .map_err(|e| WorkflowError::Storage(e.to_string()))?;
    insert_activity(tx, &event)
        .await
        .map_err(|e| WorkflowError::Storage(e.to_string()))
}

// Workflows are personal. Only the owner's versioned write can change their links.
async fn replace_tags(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: ActorId,
    id: Uuid,
    tags: &[Uuid],
) -> Result<(), WorkflowError> {
    if links::replace(tx, "Workflow", id, tags, actor.value())
        .await
        .map_err(|e| match e {
            links::ResourceTagError::Missing => {
                WorkflowError::Invalid("One or more Tags do not exist.")
            }
            links::ResourceTagError::Database(e) => storage(e),
        })?
    {
        sqlx::query("SELECT pg_notify($1,'')")
            .bind(links::USAGE_CHANGED_CHANNEL)
            .execute(&mut **tx)
            .await
            .map_err(storage)?;
    }
    Ok(())
}
