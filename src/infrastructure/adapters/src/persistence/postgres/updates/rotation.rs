//! Offline field-key rotation. The lease and transaction share a PostgreSQL session.
use super::super::job_lease::CoreJobLease;
use super::{credentials::process_credentials, preflight::check_idle_catalog};
use crate::security::identity::crypto::AesGcmSecretProtector;
use citadel_updates::UpdateError;
use sqlx::{Postgres, Transaction};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub async fn rotate_encryption_key(
    database_url: &str,
    current: &[u8],
    replacement: &[u8],
    cancellation: &CancellationToken,
) -> Result<String, UpdateError> {
    if cancellation.is_cancelled() {
        return Err(UpdateError::Cancelled);
    }
    let current = AesGcmSecretProtector::new(current).map_err(|_| failed())?;
    let next = AesGcmSecretProtector::new(replacement).map_err(|_| failed())?;
    if current.key_id() == next.key_id() {
        return Err(UpdateError::Conflict(
            "Provide a different encryption key.".into(),
        ));
    }
    let mut lease = CoreJobLease::acquire(database_url).await.map_err(|_| {
        UpdateError::Conflict(
            "Cannot acquire the database lease. Stop Core and check the database connection."
                .into(),
        )
    })?;
    let mut tx = lease.begin().await.map_err(|_| failed())?;
    sqlx::raw_sql("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ; SET LOCAL lock_timeout='5s'; SET LOCAL statement_timeout='60s';")
        .execute(&mut *tx).await.map_err(|_| failed())?;
    // The Core lease excludes other servers, but an independent SQL writer
    // could otherwise commit old-key rows outside the verification snapshot.
    sqlx::query(
        "LOCK TABLE public.citadel_schema_migrations, public.instanceupdates,
         public.instancesetupstates, public.internalsecretvalues, public.credentials,
         public.oidcproviders, public.mfasetupsessions, public.usermfasettings,
         public.alertchannels, public.scripts, public.backuppolicies, public.buildprojects,
         public.gitrepositories, public.stackreleases, public.stacks, public.swarmservices,
         public.stackfilerevisions IN SHARE ROW EXCLUSIVE MODE NOWAIT",
    )
    .execute(&mut *tx)
    .await
    .map_err(|_| {
        UpdateError::Conflict(
            "Cannot lock the current schema for rotation. Check migrations and stop other writers."
                .into(),
        )
    })?;
    check_idle_catalog(&mut tx).await?;
    // The seed identifies the active key even on an otherwise empty installation.
    let marker: Option<String> = sqlx::query_scalar(
        "SELECT protectedrecoveryseed FROM public.instancesetupstates WHERE id=1 FOR UPDATE",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| failed())?;
    let marker = marker.ok_or_else(|| {
        UpdateError::Conflict("Initialize Core before rotating the encryption key.".into())
    })?;
    if current.open_recovery_seed(&marker).is_ok() {
        process_credentials(&mut tx, &current, Some(&next), cancellation)
            .await
            .map_err(rotation_error)?;
    } else if next.open_recovery_seed(&marker).is_err() {
        return Err(UpdateError::Conflict(
            "Neither key can open the instance recovery seed.".into(),
        ));
    }
    // A repeat after a lost commit response verifies the destination without writing again.
    // Validate typed credential scopes and all persisted ciphertext before commit.
    process_credentials(&mut tx, &next, None, cancellation)
        .await
        .map_err(rotation_error)?;
    if cancellation.is_cancelled() {
        return Err(UpdateError::Cancelled);
    }
    tx.commit().await.map_err(|_| UpdateError::Unavailable(
        "Rotation commit could not be confirmed. Keep both keys and verify the database before restarting Core.".into()
    ))?;
    Ok(next.key_id().to_owned())
}

fn rotation_error(error: UpdateError) -> UpdateError {
    match error {
        UpdateError::Cancelled => UpdateError::Cancelled,
        _ => failed(),
    }
}

fn failed() -> UpdateError {
    UpdateError::Unavailable(
        "Could not rotate all encrypted fields. No changes were committed.".into(),
    )
}

pub(super) async fn replace(
    tx: &mut Transaction<'_, Postgres>,
    kind: i32,
    id: Uuid,
    envelope: String,
) -> Result<(), UpdateError> {
    // Match credentials.sql. Never deserialize and replace a whole workload spec.
    let sql = match kind {
        1 => "UPDATE public.internalsecretvalues SET encryptedvalue=$2 WHERE secretid=$1",
        3 => "UPDATE public.credentials SET protectedconfiguration=$2 WHERE id=$1",
        4 => "UPDATE public.oidcproviders SET clientsecretciphertext=$2 WHERE id=$1",
        5 => "UPDATE public.mfasetupsessions SET protectedtotpsecret=$2 WHERE id=$1",
        6 => "UPDATE public.usermfasettings SET protectedtotpsecret=$2 WHERE userid=$1",
        7 => "UPDATE public.alertchannels SET url=$2 WHERE id=$1",
        8 => {
            "UPDATE public.scripts SET webhook=jsonb_set(webhook, '{secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        9 => {
            "UPDATE public.backuppolicies SET webhook=jsonb_set(webhook, '{secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        10 => {
            "UPDATE public.buildprojects SET webhook=jsonb_set(webhook, '{secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        11 => {
            "UPDATE public.gitrepositories SET webhook=jsonb_set(webhook, '{secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        12 => {
            "UPDATE public.stackreleases SET spec=jsonb_set(spec, '{Webhook,Secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        13 => {
            "UPDATE public.stacks SET lastappliedspec=jsonb_set(lastappliedspec, '{Webhook,Secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        14 => {
            "UPDATE public.stacks SET healthappliedspec=jsonb_set(healthappliedspec, '{Webhook,Secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        15 => {
            "UPDATE public.swarmservices SET spec=jsonb_set(spec, '{Webhook,Secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        16 => {
            "UPDATE public.swarmservices SET lastappliedspec=jsonb_set(lastappliedspec, '{Webhook,Secret}', to_jsonb($2::text), false) WHERE id=$1"
        }
        _ => return Err(failed()),
    };
    let changed = sqlx::query(sql)
        .bind(id)
        .bind(envelope)
        .execute(&mut **tx)
        .await
        .map_err(|_| failed())?;
    if changed.rows_affected() != 1 {
        return Err(failed());
    }
    Ok(())
}
