use super::execution::WorkflowService;
use crate::{Definition, Node, ResultOf, Run, Schedule, TriggerRefusal, WorkflowError as Error};
use chrono::{DateTime, Utc};
use citadel_identity::ActorPrincipal;
use citadel_primitives::{ActorId, schedule::CronSchedule};
use uuid::Uuid;

pub struct PendingTrigger {
    pub actor: ActorId,
    pub definition: Definition,
    pub revision: i64,
    pub request: Uuid,
    pub scheduled: bool,
    pub has_rejection: bool,
    pub stack_version: Option<i64>,
    pub policy_version: Option<i64>,
}

pub trait WorkflowTriggers: Send + Sync {
    fn schedule(&self, id: Uuid, minute: DateTime<Utc>) -> ResultOf<'_, bool>;
    /// Move the oldest eligible request's retry time forward atomically.
    /// This does not consume the request or authorize execution.
    fn claim_trigger(&self) -> ResultOf<'_, Option<PendingTrigger>>;
    /// Consume the exact unadmitted request and record its safe reason.
    /// A concurrent edit or successful admission makes this a no-op.
    fn reject_trigger(
        &self,
        request: Uuid,
        revision: i64,
        reason: TriggerRefusal,
    ) -> ResultOf<'_, bool>;
}

fn refusal(error: Error) -> Result<TriggerRefusal, Error> {
    match error {
        Error::Storage(_) => Err(error),
        Error::Forbidden => Ok(TriggerRefusal::Access),
        Error::NotFound => Ok(TriggerRefusal::Unavailable),
        Error::Changed => Ok(TriggerRefusal::Changed),
        Error::Conflict => Ok(TriggerRefusal::Busy),
        Error::Invalid(_) | Error::NotCancellable => Ok(TriggerRefusal::Configuration),
    }
}

impl Schedule {
    pub fn calendar(&self) -> Result<CronSchedule, Error> {
        if self.cron.len() > 128 || self.time_zone.len() > 128 {
            return Err(Error::Invalid(
                "Use up to 128 bytes each for cron and time zone.",
            ));
        }
        if !self.cron.bytes().all(|b| {
            b.is_ascii_digit() || b.is_ascii_whitespace() || matches!(b, b'*' | b',' | b'-' | b'/')
        }) {
            return Err(Error::Invalid("Use five numeric cron fields."));
        }
        CronSchedule::parse(&self.cron, &self.time_zone).map_err(Error::Invalid)
    }
}

impl Definition {
    pub(crate) fn validate_triggers(&self) -> Result<(), Error> {
        if self.schedule.is_some() && self.event.is_some() {
            return Err(Error::Invalid(
                "Choose either a schedule or a Script event.",
            ));
        }
        if let Some(schedule) = &self.schedule
            && schedule.calendar()?.next_after(Utc::now()).is_none()
        {
            return Err(Error::Invalid("The schedule has no upcoming occurrence."));
        }
        if self
            .event
            .as_ref()
            .is_some_and(|event| event.script_id.is_nil())
        {
            return Err(Error::Invalid("Choose a Script as the event source."));
        }
        Ok(())
    }
}

impl WorkflowService {
    async fn automation(&self) -> Result<(), Error> {
        if self.entitlements.automated_operations().await? {
            Ok(())
        } else {
            Err(Error::Forbidden)
        }
    }

    pub(super) async fn authorize_trigger(
        &self,
        principal: &ActorPrincipal,
        d: &Definition,
    ) -> Result<(), Error> {
        if let Some(event) = &d.event {
            self.authorize_node(
                principal,
                Node::Script {
                    script_id: event.script_id,
                },
            )
            .await?;
            let specs = self
                .scripts
                .store()
                .execution_specs(&[event.script_id])
                .await
                .map_err(|e| Error::Storage(e.to_string()))?;
            let source = specs.get(&event.script_id).ok_or(Error::NotFound)?;
            if !source.enabled && d.enabled != Some(false) {
                return Err(Error::Invalid(
                    "Choose an enabled Script as the event source.",
                ));
            }
        }
        if d.enabled != Some(false) && (d.schedule.is_some() || d.event.is_some()) {
            self.automation().await?;
        }
        Ok(())
    }

    pub(super) async fn check_dispatch(
        &self,
        principal: &ActorPrincipal,
        run: &Run,
    ) -> Result<(), Error> {
        if let Some(plan) = &run.plan
            && plan.trigger.is_some()
        {
            // Fail closed on an inconsistent persisted snapshot. Only an
            // explicit manual run can bypass the automation entitlement.
            let d = &plan.definition;
            if d.enabled == Some(false)
                || !matches!(
                    (plan.trigger.as_deref(), &d.schedule, &d.event),
                    (Some("Schedule"), Some(_), None) | (Some("Event"), None, Some(_))
                )
            {
                return Err(Error::Forbidden);
            }
            self.authorize_trigger(principal, d)
                .await
                .map_err(|error| {
                    if matches!(error, Error::NotFound | Error::Invalid(_)) {
                        Error::Forbidden
                    } else {
                        error
                    }
                })?;
        }
        Ok(())
    }

    pub async fn accept_occurrence(&self, id: Uuid, minute: DateTime<Utc>) -> Result<bool, Error> {
        self.automation().await?;
        self.store.schedule(id, minute).await
    }

    /// The pending request survives shutdown. Admission consumes it with the
    /// run insert. A transient failure leaves the key intact, with other
    /// eligible requests ahead of it. Permanent refusals consume no run ID.
    pub async fn admit_pending(&self) -> Result<bool, Error> {
        let Some(pending) = self.store.claim_trigger().await? else {
            return Ok(false);
        };
        let request = pending.request;
        let revision = pending.revision;
        let owner = pending.actor;
        let definition_id = pending.definition.id;
        let has_rejection = pending.has_rejection;
        let changed = match self.admit_trigger(pending).await {
            Ok(()) => has_rejection,
            Err(error) => {
                self.store
                    .reject_trigger(request, revision, refusal(error)?)
                    .await?
            }
        };
        if changed {
            self.notifier.definition_changed(owner, definition_id);
        }
        Ok(true)
    }

    async fn admit_trigger(&self, pending: PendingTrigger) -> Result<(), Error> {
        let d = pending.definition;
        if pending.revision != d.version || d.enabled == Some(false) {
            return Err(Error::Changed);
        }
        let kind = match (pending.scheduled, &d.schedule, &d.event) {
            (true, Some(_), None) => "Schedule",
            (false, None, Some(_)) => "Event",
            _ => return Err(Error::Changed),
        };
        let (stack, policy) = if d.targets.stack_pair()?.is_some() {
            (
                pending.stack_version.ok_or(Error::NotFound)?,
                pending.policy_version.ok_or(Error::NotFound)?,
            )
        } else {
            (0, 0)
        };
        self.start_triggered(
            pending.actor,
            pending.request,
            d.targets,
            (stack, policy),
            Some((d.id, d.version)),
            Some(kind),
        )
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventOutcome, ScriptEvent, Targets};

    #[test]
    fn refusals_never_publish_native_messages_or_discard_retryable_failures() {
        let detail = "private resource details";
        assert!(matches!(
            refusal(Error::Storage(detail.into())),
            Err(Error::Storage(_))
        ));
        let reason = refusal(Error::Invalid(detail)).unwrap();
        assert_eq!(reason, TriggerRefusal::Configuration);
        assert!(!reason.message().contains(detail));
        assert_eq!(refusal(Error::Forbidden).unwrap(), TriggerRefusal::Access);
        assert_eq!(
            refusal(Error::NotFound).unwrap(),
            TriggerRefusal::Unavailable
        );
        assert_eq!(refusal(Error::Conflict).unwrap(), TriggerRefusal::Busy);
        assert_eq!(refusal(Error::Changed).unwrap(), TriggerRefusal::Changed);
    }

    #[test]
    fn trigger_validation_rejects_empty_sources_ambiguous_starts_and_impossible_calendars() {
        let mut d = Definition {
            id: Uuid::now_v7(),
            name: "Monitor".into(),
            version: 0,
            nodes: vec![Node::Script {
                script_id: Uuid::now_v7(),
            }],
            targets: Targets {
                stack: None,
                policy: None,
                rules: Default::default(),
            },
            graph: vec![],
            tag_ids: vec![],
            positions: vec![],
            parallelism: None,
            description: None,
            enabled: None,
            schedule: Some(Schedule {
                cron: "15 9 * * 1-5".into(),
                time_zone: "Europe/Paris".into(),
            }),
            event: None,
        };
        d.validate().unwrap();
        for (cron, zone) in [
            ("bad", "UTC"),
            ("+15 9 * * *", "UTC"),
            ("0 9 * * *", "Unknown"),
            ("0 0 31 2 *", "UTC"),
        ] {
            let mut invalid = d.clone();
            invalid.schedule = Some(Schedule {
                cron: cron.into(),
                time_zone: zone.into(),
            });
            assert!(invalid.validate().is_err());
        }
        d.event = Some(ScriptEvent {
            script_id: Uuid::now_v7(),
            outcome: EventOutcome::Failed,
        });
        assert!(d.validate().is_err());
        d.schedule = None;
        d.validate().unwrap();
        d.event.as_mut().unwrap().script_id = Uuid::nil();
        assert!(d.validate().is_err());
    }
}
