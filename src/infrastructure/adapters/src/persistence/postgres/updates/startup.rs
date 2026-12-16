use super::*;

/// Pre-migration, read-only admission check. Older/fresh databases may not have
/// update tables yet, but a missing table after migration 0002 is not a clean
/// installation. Do not deserialize operation JSON: even corrupt or future
/// operation formats must retain installation ownership.
pub async fn check_startup_updates(
    pool: &PgPool,
    registered_instance: Option<Uuid>,
) -> Result<(), UpdateError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    if has_update_owner(&mut tx).await? {
        return Err(UpdateError::Conflict(
            "An instance update retains installation ownership. Verify recovery before starting Core.".into(),
        ));
    }
    if let Some(expected) = registered_instance {
        let initialized_schema: bool = sqlx::query_scalar(
            "SELECT to_regclass('public.citadelinstanceidentity') IS NOT NULL AND to_regclass('public.instancesetupstates') IS NOT NULL",
        ).fetch_one(&mut *tx).await.map_err(storage)?;
        if !initialized_schema {
            return Err(UpdateError::Conflict(
                "Update registration requires an initialized Citadel database.".into(),
            ));
        }
        let actual: Option<Uuid> = sqlx::query_scalar(
            "SELECT instanceid FROM public.citadelinstanceidentity WHERE id=1 AND EXISTS(SELECT 1 FROM public.instancesetupstates WHERE id=1 AND initializedat IS NOT NULL)",
        ).fetch_optional(&mut *tx).await.map_err(storage)?;
        if expected.is_nil() || actual != Some(expected) {
            return Err(UpdateError::Conflict(
                "Update registration does not match this initialized database instance.".into(),
            ));
        }
    }
    tx.rollback().await.map_err(storage)
}

/// Recovery is only applicable to an existing claim. In particular, never
/// issue the ordinary operation query on a database awaiting migration 0002.
pub async fn startup_update_owned(pool: &PgPool) -> Result<bool, UpdateError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    let owned = has_update_owner(&mut tx).await?;
    tx.rollback().await.map_err(storage)?;
    Ok(owned)
}

async fn has_update_owner(tx: &mut Transaction<'_, Postgres>) -> Result<bool, UpdateError> {
    let updates_exist: bool =
        sqlx::query_scalar("SELECT to_regclass('public.instanceupdates') IS NOT NULL")
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?;
    if updates_exist {
        let owned: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM public.instanceupdates WHERE ownsinstallation)",
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
        return Ok(owned);
    }
    let history_exists: bool =
        sqlx::query_scalar("SELECT to_regclass('public.citadel_schema_migrations') IS NOT NULL")
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?;
    if history_exists {
        let applied: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM public.citadel_schema_migrations
             WHERE id='0002' AND completed_at IS NOT NULL)",
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
        if applied {
            return Err(UpdateError::Conflict(
                "Instance update state is missing from a migrated database. Verify recovery before starting Core.".into(),
            ));
        }
    }
    Ok(false)
}

/// Database permission to initialize registration. The host helper must still
/// check the directory and lock. Deferring without a helper additionally
/// requires Core to verify an empty read-only mount.
pub async fn can_initialize_registration(pool: &PgPool) -> Result<bool, UpdateError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    let (setup, history, updates, identity): (bool, bool, bool, bool) = sqlx::query_as(
        "SELECT to_regclass('public.instancesetupstates') IS NOT NULL,
                to_regclass('public.citadel_schema_migrations') IS NOT NULL,
                to_regclass('public.instanceupdates') IS NOT NULL,
                to_regclass('public.citadelinstanceidentity') IS NOT NULL",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(storage)?;
    let allowed = if !history {
        !setup && !updates && !identity
    } else if setup != identity {
        false
    } else if !updates {
        interrupted_first_install(&mut tx, setup).await?
    } else if setup {
        // Before migration 0015 there is no deferred flag. Never infer one from
        // missing registration files or a lack of recent update activity.
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM public.instancesetupstates s WHERE id=1
               AND ((initializedat IS NULL AND initialadministratoractorid IS NULL)
                    OR to_jsonb(s)->'updateregistrationdeferred' = 'true'::jsonb))
             AND NOT EXISTS(SELECT 1 FROM public.instanceupdates)",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?
    } else {
        false
    };
    tx.rollback().await.map_err(storage)?;
    Ok(allowed)
}

/// The runner journals each attempt before committing the schema and its
/// completion together. Only the last attempt may still be incomplete.
async fn interrupted_first_install(
    tx: &mut Transaction<'_, Postgres>,
    setup: bool,
) -> Result<bool, UpdateError> {
    let rows: Vec<(String, String, bool, bool)> = sqlx::query_as(
        "SELECT id, checksum, completed_at IS NOT NULL, failure IS NOT NULL
         FROM public.citadel_schema_migrations ORDER BY id LIMIT 3",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(storage)?;
    let expected = citadel_database::expected_checksums().map_err(|_| {
        UpdateError::Conflict("Cannot verify the embedded migration catalog.".into())
    })?;
    if rows.iter().any(|(id, checksum, completed, failed)| {
        expected.get(id) != Some(checksum) || (*completed && *failed)
    }) {
        return Ok(false);
    }
    match rows.as_slice() {
        [] => return Ok(!setup),
        [(id, _, false, _)] => return Ok(!setup && id == "0001"),
        [(id, _, true, _)] if setup && id == "0001" => {}
        [(first, _, true, _), (second, _, false, _)]
            if setup && first == "0001" && second == "0002" => {}
        _ => return Ok(false),
    }
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM public.instancesetupstates WHERE id=1
            AND initializedat IS NULL AND initialadministratoractorid IS NULL)
         AND NOT EXISTS(SELECT 1 FROM public.citadelinstanceidentity)",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)
}

/// Called under the Core lease after migrations, before setup or any update
/// worker can run. Once registration is verified, missing state blocks again.
pub async fn set_registration_deferred(pool: &PgPool, deferred: bool) -> Result<(), UpdateError> {
    if deferred {
        let saved = sqlx::query(
            "UPDATE public.instancesetupstates SET updateregistrationdeferred=true
             WHERE id=1 AND ((initializedat IS NULL AND initialadministratoractorid IS NULL)
                    OR updateregistrationdeferred)
               AND NOT EXISTS(SELECT 1 FROM public.instanceupdates)",
        )
        .execute(pool)
        .await
        .map_err(storage)?;
        if saved.rows_affected() != 1 {
            return Err(UpdateError::Conflict(
                "Cannot defer update registration for this installation.".into(),
            ));
        }
    } else {
        sqlx::query(
            "UPDATE public.instancesetupstates SET updateregistrationdeferred=false
             WHERE id=1 AND updateregistrationdeferred",
        )
        .execute(pool)
        .await
        .map_err(storage)?;
    }
    Ok(())
}
