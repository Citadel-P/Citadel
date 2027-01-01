use super::runs::storage;
use citadel_activities::{
    WorkflowActivityReference, WorkflowActivitySnapshot, operation_logs::redact_sensitive_text,
};
use citadel_workflows::{Definition, Node, WorkflowError};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

// Allowlist the public definition fields. Never capture the editor source,
// execution plan, script bodies, channel settings or canvas coordinates.
fn view(d: &Definition) -> Value {
    let rules = d.targets.rules;
    json!({
        "id": d.id,
        "name": redact_sensitive_text(&d.name),
        "version": d.version,
        "description": d.description.as_deref().map(redact_sensitive_text),
        "enabled": d.enabled,
        "parallelism": d.parallelism,
        "schedule": d.schedule,
        "event": d.event,
        "nodes": d.nodes,
        "graph": d.graph,
        "stackId": d.targets.stack,
        "backupPolicyId": d.targets.policy,
        "successRuleId": rules.success,
        "failureRuleId": rules.failure,
        "cancellationRuleId": rules.cancellation,
        "unconfirmedRuleId": rules.unconfirmed,
        "tagIds": d.tag_ids,
    })
}

pub(super) async fn snapshot(
    tx: &mut Transaction<'_, Postgres>,
    current: &Definition,
    previous: Option<&Definition>,
) -> Result<WorkflowActivitySnapshot, WorkflowError> {
    // Resolve only the IDs in these two revisions in one bounded lookup.
    // Missing references still participate in the read-time permission check.
    let mut keys = std::collections::BTreeSet::new();
    for d in [Some(current), previous].into_iter().flatten() {
        keys.extend(d.targets.stack.map(|id| ("Stack", id)));
        keys.extend(d.targets.policy.map(|id| ("BackupPolicy", id)));
        keys.extend(d.event.as_ref().map(|event| ("Script", event.script_id)));
        keys.extend(d.targets.rules.selected().map(|(_, id)| ("AlertRule", id)));
        keys.extend(d.tag_ids.iter().map(|id| ("Tag", *id)));
        for node in &d.nodes {
            match *node {
                Node::ContainerAction { platform_id, .. } => {
                    keys.insert(("Platform", platform_id));
                }
                Node::StackAction { stack_id, .. } => {
                    keys.insert(("Stack", stack_id));
                }
                Node::Script { script_id } => {
                    keys.insert(("Script", script_id));
                }
                Node::GitSync { git_repository_id } => {
                    keys.insert(("GitRepository", git_repository_id));
                }
                Node::Build { build_project_id } => {
                    keys.insert(("Build", build_project_id));
                }
                Node::DeploymentAction { deployment_id, .. }
                | Node::Deployment { deployment_id } => {
                    keys.insert(("Deployment", deployment_id));
                }
                Node::Backup {} | Node::Health {} | Node::Deploy {} | Node::Delay { .. } => {}
            }
        }
    }
    let (kinds, ids): (Vec<_>, Vec<_>) = keys.into_iter().unzip();
    let references = sqlx::query_as::<_, (String, Uuid, Option<String>)>(
        "SELECT kind,id,CASE kind
            WHEN 'Platform' THEN (SELECT name FROM platforms WHERE id=r.id)
 WHEN 'Stack' THEN (SELECT name FROM stacks WHERE id=r.id)
            WHEN 'BackupPolicy' THEN (SELECT name FROM backuppolicies WHERE id=r.id)
            WHEN 'GitRepository' THEN (SELECT name FROM gitrepositories WHERE id=r.id)
            WHEN 'Build' THEN (SELECT name FROM buildprojects WHERE id=r.id)
            WHEN 'Deployment' THEN (SELECT name FROM deployments WHERE id=r.id)
            WHEN 'Script' THEN (SELECT name FROM scripts WHERE id=r.id)
            WHEN 'AlertRule' THEN (SELECT name FROM alertrules WHERE id=r.id)
            WHEN 'Tag' THEN (SELECT name FROM tags WHERE id=r.id)
         END FROM unnest($1::text[],$2::uuid[]) r(kind,id)",
    )
    .bind(kinds)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(storage)?
    .into_iter()
    .map(|(kind, id, name)| WorkflowActivityReference {
        kind,
        id,
        name: name
            .as_deref()
            .map(|label| redact_sensitive_text(label).to_owned()),
    })
    .collect();
    Ok(WorkflowActivitySnapshot {
        definition: view(current),
        previous: previous.map(view),
        layout_changed: previous.is_some_and(|d| d.positions != current.positions),
        references,
    })
}
