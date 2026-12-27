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
    process_credentials(tx, &protector, None, cancellation).await
}

/// Rotation and recovery must visit exactly the same fields, including retained revisions.
pub(super) async fn process_credentials(
    tx: &mut Transaction<'_, Postgres>,
    protector: &AesGcmSecretProtector,
    replacement: Option<&AesGcmSecretProtector>,
    cancellation: &CancellationToken,
) -> Result<(), UpdateError> {
    if cancellation.is_cancelled() {
        return Err(UpdateError::Cancelled);
    }
    let seed: String = sqlx::query_scalar(
        "SELECT protectedrecoveryseed FROM public.instancesetupstates WHERE id=1",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| failed())?;
    let seed = protector.open_recovery_seed(&seed).map_err(|_| failed())?;
    if let Some(next) = replacement {
        sqlx::query("UPDATE public.instancesetupstates SET protectedrecoveryseed=$1 WHERE id=1")
            .bind(next.protect_recovery_seed(&seed).map_err(|_| failed())?)
            .execute(&mut **tx)
            .await
            .map_err(|_| failed())?;
    }
    // Keep one scan open on this transaction's snapshot. Re-sorting every
    // branch for each page rescans retained releases even at the last page.
    sqlx::query(include_str!("credentials.sql"))
        .execute(&mut **tx)
        .await
        .map_err(|_| failed())?;
    loop {
        if cancellation.is_cancelled() {
            return Err(UpdateError::Cancelled);
        }
        type Record = (i32, Uuid, Option<String>, Option<serde_json::Value>);
        let page: Vec<Record> = sqlx::query_as("FETCH FORWARD 16 FROM citadel_envelopes")
            .fetch_all(&mut **tx)
            .await
            .map_err(|_| failed())?;
        let mut changes = std::collections::BTreeMap::<_, Vec<_>>::new();
        for (kind, id, envelope, context) in &page {
            let envelope = envelope.as_deref().ok_or_else(failed)?;
            // The existing protector zeroizes plaintext when it is dropped.
            if let Some(next) = replacement {
                let plaintext = protector.unprotect(envelope).map_err(|_| failed())?;
                let sealed = next.protect(&plaintext).map_err(|_| failed())?;
                changes.entry(*kind).or_default().push((*id, sealed));
            } else if *kind == 3 {
                let (method, destination, mount_path, revision, project, environment, config) =
                    serde_json::from_value(context.clone().ok_or_else(failed)?)
                        .map_err(|_| failed())?;
                let sealed = citadel_credentials::SealedCredential {
                    scope: citadel_credentials::Scope {
                        mount_path,
                        project,
                        environment,
                        config,
                        method,
                        destination,
                    },
                    revision,
                    envelope: envelope.to_owned(),
                };
                sealed.open(*id, protector).map_err(|_| failed())?;
            } else {
                let plaintext = protector.unprotect(envelope).map_err(|_| failed())?;
                // Internal secrets, OIDC, TOTP, URLs and webhooks all have text readers.
                std::str::from_utf8(&plaintext).map_err(|_| failed())?;
            }
        }
        for (kind, batch) in changes {
            if cancellation.is_cancelled() {
                return Err(UpdateError::Cancelled);
            }
            super::rotation::replace(tx, kind, batch).await?;
        }
        if page.is_empty() {
            sqlx::query("CLOSE citadel_envelopes")
                .execute(&mut **tx)
                .await
                .map_err(|_| failed())?;
            process_stack_revisions(tx, protector, replacement, cancellation).await?;
            return process_host_sources(tx, protector, replacement, cancellation).await;
        }
    }
}

// A single encrypted Host capture can contain an entire project. Stream
// one at a time in the same snapshot as the other protected Stack fields.
async fn process_host_sources(
    tx: &mut Transaction<'_, Postgres>,
    protector: &AesGcmSecretProtector,
    replacement: Option<&AesGcmSecretProtector>,
    cancellation: &CancellationToken,
) -> Result<(), UpdateError> {
    sqlx::query(
        "DECLARE host_envelopes NO SCROLL CURSOR FOR
         SELECT 17, stackid, sealedbaseline FROM public.hoststacklinks
         UNION ALL SELECT 18, id, sealedevidence FROM public.hoststackreviews
         UNION ALL SELECT 19, stackid, sealedgraph FROM public.hoststacklinks WHERE sealedgraph IS NOT NULL
         UNION ALL SELECT 20, decisionid, sealedscope FROM public.hoststackdecisions
         UNION ALL SELECT 21, memberid, sealedevidence FROM public.hoststackmembers
         UNION ALL SELECT 22, id, sealedevidence FROM public.hoststackattempts
         UNION ALL SELECT 23, id, sealedjournal FROM public.hoststackattempts WHERE sealedjournal IS NOT NULL
         UNION ALL SELECT 24, id, sealedevidence FROM public.hoststackholds
         UNION ALL SELECT 25, releaseid, sealedinputs FROM public.hoststacksnapshots
         UNION ALL SELECT 26, stackid, sealedapplied FROM public.hoststacklinks WHERE sealedapplied IS NOT NULL",
    )
    .execute(&mut **tx)
    .await
    .map_err(|_| failed())?;
    loop {
        if cancellation.is_cancelled() {
            return Err(UpdateError::Cancelled);
        }
        let Some((kind, id, envelope)) =
            sqlx::query_as::<_, (i32, Uuid, String)>("FETCH FORWARD 1 FROM host_envelopes")
                .fetch_optional(&mut **tx)
                .await
                .map_err(|_| failed())?
        else {
            break;
        };
        let plaintext = protector.unprotect(&envelope).map_err(|_| failed())?;
        serde_json::from_slice::<serde::de::IgnoredAny>(&plaintext).map_err(|_| failed())?;
        if let Some(next) = replacement {
            let sealed = next.protect(&plaintext).map_err(|_| failed())?;
            super::rotation::replace(tx, kind, vec![(id, sealed)]).await?;
        }
    }
    sqlx::query("CLOSE host_envelopes")
        .execute(&mut **tx)
        .await
        .map_err(|_| failed())?;
    Ok(())
}

async fn process_stack_revisions(
    tx: &mut Transaction<'_, Postgres>,
    protector: &AesGcmSecretProtector,
    replacement: Option<&AesGcmSecretProtector>,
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
        let (mut stacks, mut ids, mut contents, mut links) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (stack, id, content, bindings) in &page {
            // Match the Stack reader's text and binding formats without resolving secrets.
            let text = protector.unprotect(content).map_err(|_| failed())?;
            std::str::from_utf8(&text).map_err(|_| failed())?;
            let bindings = bindings
                .as_deref()
                .map(|value| protector.unprotect(value))
                .transpose()
                .map_err(|_| failed())?;
            if let Some(bytes) = &bindings {
                serde_json::from_slice::<Vec<FileBinding>>(bytes).map_err(|_| failed())?;
            }
            if let Some(next) = replacement {
                let encrypted = next.protect(&text).map_err(|_| failed())?;
                let bindings = bindings
                    .as_deref()
                    .map(|bytes| next.protect(bytes))
                    .transpose()
                    .map_err(|_| failed())?;
                stacks.push(*stack);
                ids.push(*id);
                contents.push(encrypted);
                links.push(bindings);
            }
            cursor = Some((*stack, *id));
        }
        if !ids.is_empty() {
            if cancellation.is_cancelled() {
                return Err(UpdateError::Cancelled);
            }
            let changed = sqlx::query(
                "UPDATE public.stackfilerevisions r SET encryptedcontent=b.content, encryptedbindings=b.links
                 FROM unnest($1::uuid[], $2::uuid[], $3::text[], $4::text[]) AS b(stack, revision, content, links)
                 WHERE r.stackid=b.stack AND r.id=b.revision")
                .bind(stacks).bind(ids).bind(contents).bind(links)
                .execute(&mut **tx).await.map_err(|_| failed())?;
            if changed.rows_affected() != page.len() as u64 {
                return Err(failed());
            }
        }
        if page.len() < PAGE_SIZE as usize {
            return Ok(());
        }
    }
}

fn failed() -> UpdateError {
    UpdateError::Unavailable("Stored credentials or Stack files could not be verified.".into())
}
