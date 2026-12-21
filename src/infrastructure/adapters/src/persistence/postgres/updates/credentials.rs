//! Target-owned decryption checks using bounded, typed PostgreSQL reads.
use crate::security::identity::crypto::AesGcmSecretProtector;
use citadel_primitives::file_binding::FileBinding;
use citadel_updates::UpdateError;
use sqlx::{Postgres, Transaction};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const PAGE_SIZE: i64 = 16;

pub(super) async fn verify_credentials(
    tx: &mut Transaction<'_, Postgres>,
    encryption_key: &[u8],
    cancellation: &CancellationToken,
) -> Result<(), UpdateError> {
    // Bound memory even for maximum-sized internal secrets. No Docker/JSON
    // transport is involved: the target owns this database connection.
    let protector = AesGcmSecretProtector::new(encryption_key).map_err(|_| failed())?;
    let mut cursor = (0_i32, Uuid::nil());
    loop {
        if cancellation.is_cancelled() {
            return Err(UpdateError::Cancelled);
        }
        type Record = (i32, Uuid, Option<String>, Option<serde_json::Value>);
        let page: Vec<Record> = sqlx::query_as(include_str!("credentials.sql"))
            .bind(cursor.0)
            .bind(cursor.1)
            .bind(PAGE_SIZE)
            .fetch_all(&mut **tx)
            .await
            .map_err(|_| failed())?;
        for (kind, id, envelope, context) in &page {
            let envelope = envelope.as_deref().ok_or_else(failed)?;
            // The existing protector zeroizes plaintext when it is dropped.
            if *kind == 3 {
                let (method, destination, mount_path, revision) =
                    serde_json::from_value(context.clone().ok_or_else(failed)?)
                        .map_err(|_| failed())?;
                let sealed = citadel_credentials::SealedCredential {
                    scope: citadel_credentials::Scope {
                        mount_path,
                        method,
                        destination,
                    },
                    revision,
                    envelope: envelope.to_owned(),
                };
                sealed.open(*id, &protector).map_err(|_| failed())?;
            } else {
                let plaintext = protector.unprotect(envelope).map_err(|_| failed())?;
                // Channel URLs and webhook secrets are read as UTF-8 by protected_fields.
                if *kind >= 7 {
                    std::str::from_utf8(&plaintext).map_err(|_| failed())?;
                }
            }
            cursor = (*kind, *id);
        }
        if page.len() < PAGE_SIZE as usize {
            return verify_stack_revisions(tx, &protector, cancellation).await;
        }
    }
}

async fn verify_stack_revisions(
    tx: &mut Transaction<'_, Postgres>,
    protector: &AesGcmSecretProtector,
    cancellation: &CancellationToken,
) -> Result<(), UpdateError> {
    // Revision IDs are scoped to a Stack. Include history even when no current
    // file set references it, using the same snapshot as the credential checks.
    let mut cursor = None;
    loop {
        if cancellation.is_cancelled() {
            return Err(UpdateError::Cancelled);
        }
        // Keep the index bound unconditional even for a generic query plan.
        // Include the minimum key on the first page, then skip the last row seen.
        let (stack, revision) = cursor.unwrap_or((Uuid::nil(), Uuid::nil()));
        let page: Vec<(Uuid, Uuid, String, Option<String>)> = sqlx::query_as(
            "SELECT stackid, id, encryptedcontent, encryptedbindings
             FROM public.stackfilerevisions
             WHERE (stackid, id) >= ($1, $2) AND ($4 OR (stackid, id) <> ($1, $2))
             ORDER BY stackid, id LIMIT $3",
        )
        .bind(stack)
        .bind(revision)
        .bind(PAGE_SIZE)
        .bind(cursor.is_none())
        .fetch_all(&mut **tx)
        .await
        .map_err(|_| failed())?;
        for (stack, id, content, bindings) in &page {
            // Match the Stack reader's text and binding formats without resolving secrets.
            let text = protector.unprotect(content).map_err(|_| failed())?;
            std::str::from_utf8(&text).map_err(|_| failed())?;
            if let Some(bindings) = bindings {
                let bytes = protector.unprotect(bindings).map_err(|_| failed())?;
                serde_json::from_slice::<Vec<FileBinding>>(&bytes).map_err(|_| failed())?;
            }
            cursor = Some((*stack, *id));
        }
        if page.len() < PAGE_SIZE as usize {
            return Ok(());
        }
    }
}

fn failed() -> UpdateError {
    UpdateError::Unavailable(
        "Stored credentials or Stack files could not be verified. Maintenance remains active."
            .into(),
    )
}
