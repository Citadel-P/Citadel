//! Evaluate one explicitly selected rule. The terminal run is the durable
//! observation. Its result, alert and delivery outbox share a transaction.
use super::*;
use citadel_alerts::{
    AlertRuleStatus, AlertType,
    rules::evaluation::{rule_applies, select_observation_rules},
};
use citadel_workflows::{ResultOf, Run, WorkflowAlerts, WorkflowError};

fn failure(error: impl std::fmt::Display) -> WorkflowError {
    WorkflowError::Storage(error.to_string())
}

fn compatible(rule: &AlertRule, kind: AlertType, stack: Option<Uuid>) -> bool {
    rule.alert_type == kind.as_str()
        && rule.status == AlertRuleStatus::Enabled
        && stack.map_or_else(|| rule.limited_to.is_empty(), |id| rule_applies(rule, id))
}

impl WorkflowAlerts for PostgresAlertRepository {
    fn validate(&self, id: Uuid, kind: AlertType, stack: Option<Uuid>) -> ResultOf<'_, ()> {
        Box::pin(async move {
            let rule = match self.get_rule(id).await {
                Ok(rule) => rule,
                Err(AlertError::RuleNotFound) => {
                    return Err(WorkflowError::Invalid(
                        "The selected workflow alert rule no longer exists.",
                    ));
                }
                Err(e) => return Err(failure(e)),
            };
            if !compatible(&rule, kind, stack) {
                return Err(WorkflowError::Invalid(
                    "Choose an enabled workflow rule for this outcome and Stack.",
                ));
            }
            if rule.audit.created_by_actor_id.value() != Uuid::from_u128(1)
                && !self
                    .entitlements
                    .advanced_alerting()
                    .await
                    .map_err(failure)?
            {
                return Err(WorkflowError::Invalid(
                    "Custom workflow rules require Advanced Alerting.",
                ));
            }
            Ok(())
        })
    }

    fn evaluate<'a>(&'a self, run: &'a Run, authorized: bool) -> ResultOf<'a, ()> {
        Box::pin(async move {
            let rule_id = run.selected_rule().ok_or(WorkflowError::NotFound)?;
            let kind = run.outcome.alert_type().ok_or(WorkflowError::NotFound)?;
            let observed_at = run.finished_at.ok_or(WorkflowError::NotFound)?;
            // Read the entitlement outside the transaction to avoid nesting pool checkouts.
            let advanced = if authorized {
                self.entitlements
                    .advanced_alerting()
                    .await
                    .map_err(failure)?
            } else {
                false
            };
            let mut tx = self.pool.begin().await.map_err(failure)?;
            let (resource_type, target) = run.alert_target().ok_or(WorkflowError::NotFound)?;
            let target_name:Option<Option<String>>=sqlx::query_scalar(
                "SELECT CASE $3::text
                    WHEN 'Workflow' THEN w.plan->'definition'->>'name'
                    WHEN 'Stack' THEN (SELECT name FROM stacks WHERE id=$4)
                    WHEN 'GitRepository' THEN (SELECT name FROM gitrepositories WHERE id=$4)
                    WHEN 'Build' THEN (SELECT name FROM buildprojects WHERE id=$4)
                    WHEN 'Script' THEN (SELECT name FROM scripts WHERE id=$4)
                    WHEN 'Deployment' THEN (SELECT name FROM deployments WHERE id=$4)
                 END FROM workflowruns w
                 WHERE w.id=$1 AND w.rowversion=$2 AND w.alertstatus='Pending' AND w.finishedat IS NOT NULL FOR UPDATE OF w")
                .bind(run.id).bind(run.version).bind(resource_type).bind(target).fetch_optional(&mut *tx).await.map_err(failure)?;
            let Some(name) = target_name else {
                return Ok(());
            };
            let mut result = "Failed";
            let mut event_id = None;
            if authorized && let Some(name) = name {
                let rule=sqlx::query("SELECT r.*, ARRAY[]::uuid[] AS channelids FROM alertrules r WHERE r.id=$1 FOR SHARE")
                    .bind(rule_id).fetch_optional(&mut *tx).await.map_err(failure)?
                    .map(map_rule).transpose().map_err(failure)?;
                if let Some(rule) = rule
                    && rule.alert_type == kind.as_str()
                {
                    result = "Suppressed";
                    let observation = run
                        .observation(name, kind, observed_at)
                        .ok_or(WorkflowError::NotFound)?;
                    if compatible(&rule, kind, run.targets.stack)
                        && select_observation_rules(
                            std::slice::from_ref(&rule),
                            &observation,
                            advanced,
                        )
                        .1
                        .is_some()
                    {
                        let mut evaluation = rule_evaluation::RuleEvaluation::new(&mut tx);
                        if let Some(event) = self
                            .process_rule_in(
                                &mut evaluation,
                                &rule,
                                &observation,
                                None,
                                observation.resource_id,
                            )
                            .await
                            .map_err(failure)?
                        {
                            if rule.severity == citadel_alerts::AlertSeverity::Info {
                                sqlx::query("UPDATE alertevents SET resolvedat=CURRENT_TIMESTAMP,openincidentkey=NULL,
                                    resolvedbyactorid='00000000-0000-0000-0000-000000000001',resolutionnote='Informational workflow outcome.'
                                    WHERE id=$1").bind(event.id).execute(&mut *tx).await.map_err(failure)?;
                            }
                            event_id = Some(event.id);
                            result = "Created";
                        }
                    }
                }
            }
            sqlx::query("UPDATE workflowruns SET alertstatus=$2, alerteventid=$3,rowversion=rowversion+1 WHERE id=$1")
                .bind(run.id).bind(result).bind(event_id).execute(&mut *tx).await.map_err(failure)?;
            tx.commit().await.map_err(failure)?;
            if event_id.is_some() {
                self.changed();
            }
            Ok(())
        })
    }
}
