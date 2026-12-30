use super::repository::{PostgresInstanceRepository, storage};
use crate::{
    external::sops,
    persistence::postgres::activities::store::{insert_activity, invalid_activity},
};
use chrono::Utc;
use citadel_activities::{ActivityEvent, ActivityEventInfo, ActivityStatus};
use citadel_identity::ActorPrincipal;
use citadel_instance::{
    InstanceError,
    tools::{CoreTools, SopsChange, SopsStatus, ToolVersion},
};
use futures_util::future::BoxFuture;
use sqlx::{Postgres, Transaction};

const UNCONFIRMED: &str = "Completion unconfirmed. Check the current SOPS status before retrying.";
const UNSYNCED: &str = "SOPS changed, but Core could not sync the tools directory. Check the data volume and verify the installation after restart.";

fn outcome(result: &Result<sops::Activation, InstanceError>) -> (ActivityStatus, &str) {
    match result {
        Ok(sops::Activation::Synced) => (ActivityStatus::Success, "Completed"),
        Ok(sops::Activation::DirectorySyncFailed) => (ActivityStatus::Warning, UNSYNCED),
        Err(error) => failure(error),
    }
}

fn failure(error: &InstanceError) -> (ActivityStatus, &str) {
    let message = match error {
        InstanceError::Validation(message) | InstanceError::Conflict(message) => message.as_str(),
        _ => "Failed",
    };
    (ActivityStatus::Failure, message)
}

// Once the request has a durable audit record, refresh even if the request
// disconnects or the final commit is ambiguous after the filesystem changed.
struct NotifyOnExit<'a>(&'a PostgresInstanceRepository);

impl Drop for NotifyOnExit<'_> {
    fn drop(&mut self) {
        if let Some(notify) = &self.0.on_tool_change {
            notify();
        }
    }
}

async fn check_dependencies(
    tx: &mut Transaction<'_, Postgres>,
    remove: bool,
) -> Result<(), InstanceError> {
    // Stack mutations hold the shared half of this lock until commit.
    if !sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(23807303)")
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?
    {
        return Err(InstanceError::Conflict(
            "A Stack is using SOPS. Try again when it finishes.".into(),
        ));
    }
    let referenced="SELECT EXISTS(SELECT 1 FROM stacks s JOIN stackreleases r ON r.stackid=s.id
          WHERE r.spec->'Sops'->>'CredentialId' IS NOT NULL
            AND (s.currentstackreleaseid=r.id OR r.status='Applying' OR s.controlstate='Processing'))";
    if remove
        && sqlx::query_scalar::<_, bool>(referenced)
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?
    {
        return Err(InstanceError::Conflict(
            "Disconnect SOPS from all Stacks and wait for active operations before removing it."
                .into(),
        ));
    }
    Ok(())
}

impl CoreTools for PostgresInstanceRepository {
    fn inventory(&self) -> BoxFuture<'_, Vec<ToolVersion>> {
        Box::pin(sops::inventory())
    }
    fn status(&self) -> BoxFuture<'_, SopsStatus> {
        Box::pin(sops::status())
    }
    fn authorize<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
    ) -> BoxFuture<'a, Result<(), InstanceError>> {
        Box::pin(async move {
            let _fence = self.authorization.read_fence().await;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            super::authorization::authorize(&mut tx, principal).await?;
            tx.commit().await.map_err(storage)
        })
    }

    fn change<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
        action: SopsChange,
    ) -> BoxFuture<'a, Result<SopsStatus, InstanceError>> {
        Box::pin(async move {
            if !principal.is_human() || !principal.is_administrator() {
                return Err(InstanceError::Forbidden);
            }
            let _admission = sops::admission()?;
            let before = sops::status().await;
            let remove = matches!(action, SopsChange::Remove);
            let name = if remove {
                "Remove"
            } else {
                match before.state {
                    "Update available" => "Update",
                    "Damaged" => "Reinstall",
                    _ => "Install",
                }
            };
            // Stage and verify without keeping a database transaction open.
            let prepared = sops::prepare(action, &before).await;
            {
                let _fence = self.authorization.read_fence().await;
                let mut tx = self.pool.begin().await.map_err(storage)?;
                super::authorization::authorize(&mut tx, principal).await?;
                let now = Utc::now();
                let instance =
                    crate::persistence::postgres::licensing::store::get_or_create_identity(
                        &mut tx, now,
                    )
                    .await
                    .map_err(storage)?;
                // Reconcile an interrupted request before the idempotent return.
                // Record what was observed, without replaying a filesystem change
                // or claiming that an interrupted directory sync succeeded.
                let recovered = sqlx::query(
                    "UPDATE activityevents SET info=(info::jsonb || jsonb_build_object('Outcome',$3::text))::text
                     WHERE resourceid=$1 AND eventtype='InstanceToolChanged' AND status='Warning'
                       AND info::jsonb->>'Tool'='SOPS' AND info::jsonb->>'Outcome'=$2",
                )
                .bind(instance.instance_id)
                .bind(UNCONFIRMED)
                .bind(format!("Interrupted. Next check observed {}.", before.version.as_deref().unwrap_or(before.state)))
                .execute(&mut *tx).await.map_err(storage)?.rows_affected();
                let ready = match prepared {
                    Ok(None) => {
                        tx.commit().await.map_err(storage)?;
                        if recovered > 0
                            && let Some(notify) = &self.on_tool_change
                        {
                            notify();
                        }
                        return Ok(before);
                    }
                    Ok(Some(stage)) => Ok(stage),
                    Err(error) => Err(error),
                };
                let (status, message) = match &ready {
                    Ok(_) => (ActivityStatus::Warning, UNCONFIRMED),
                    Err(error) => failure(error),
                };
                let event = ActivityEvent::new_instance_event(
                    instance.instance_id,
                    principal.actor_id,
                    ActivityEventInfo::InstanceToolChanged {
                        tool: "SOPS".into(),
                        action: name.into(),
                        previous_version: before.version,
                        version: (!remove).then(|| before.approved_version.to_owned()),
                        outcome: message.to_owned(),
                    },
                    status,
                    now,
                )
                .map_err(|error| storage(invalid_activity(error)))?;
                // The event must survive a crash or DB failure after rename/unlink.
                insert_activity(&mut tx, &event).await.map_err(storage)?;
                tx.commit().await.map_err(storage)?;
                let _notify = NotifyOnExit(self);
                let mut stage = ready?;
                let mut tx = self.pool.begin().await.map_err(storage)?;
                // The first commit released the database locks. Fence both the
                // administrator and Stack references again through activation.
                super::authorization::authorize(&mut tx, principal).await?;
                let result = check_dependencies(&mut tx, remove)
                    .await
                    .and_then(|()| stage.activate());
                let (status, message) = outcome(&result);
                sqlx::query(
                    "UPDATE activityevents SET status=$2,info=(info::jsonb || jsonb_build_object('Outcome',$3::text))::text WHERE id=$1",
                )
                .bind(event.id())
                .bind(status.as_database_str())
                .bind(message)
                .execute(&mut *tx).await.map_err(storage)?;
                tx.commit().await.map_err(storage)?;
                if result? == sops::Activation::DirectorySyncFailed {
                    return Err(InstanceError::Conflict(UNSYNCED.into()));
                }
            }
            Ok(sops::status().await)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visible_change_with_failed_directory_sync_is_a_warning() {
        assert_eq!(
            outcome(&Ok(sops::Activation::DirectorySyncFailed)),
            (ActivityStatus::Warning, UNSYNCED)
        );
        assert_eq!(
            outcome(&Ok(sops::Activation::Synced)),
            (ActivityStatus::Success, "Completed")
        );
        assert_eq!(
            outcome(&Err(InstanceError::Conflict("In use".into()))),
            (ActivityStatus::Failure, "In use")
        );
    }
}
