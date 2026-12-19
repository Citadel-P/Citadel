use super::*;
pub(super) async fn load_bindings(
    pool: &PgPool,
    scope: ResourceBindingScope,
    resource_id: Option<Uuid>,
) -> Result<ResourceBindings, BindingError> {
    let mut conn = pool.acquire().await.map_err(storage)?;
    snapshot(&mut conn, scope, resource_id).await
}

pub(super) async fn snapshot(
    conn: &mut sqlx::PgConnection,
    scope: ResourceBindingScope,
    resource_id: Option<Uuid>,
) -> Result<ResourceBindings, BindingError> {
    let rows = sqlx::query(concat!(
        "SELECT b.*, d.source_version, lower(b.name) AS normalized, b.scope<>$1 AS inherited,
        encode(sha256(convert_to(concat_ws('/',b.id,b.xmin,d.source_version,i.xmin,g.xmin), 'UTF8')),'hex') AS evidence
        FROM resourcebindings b LEFT JOIN (", include_str!("secret_sources.sql"), ") d ON d.id=b.secretid
        LEFT JOIN internalsecretvalues i ON i.secretid=d.id
        LEFT JOIN secretusegrants g ON g.secretid=d.id AND g.scope=b.scope
            AND g.resourceid=coalesce(b.resourceid,'00000000-0000-0000-0000-000000000000')
        WHERE (b.scope=$1 AND b.resourceid IS NOT DISTINCT FROM $2) OR b.scope='Global'
        ORDER BY lower(b.name),b.scope='Global' DESC"))
        .bind(scope.as_database_str()).bind(resource_id).fetch_all(conn).await.map_err(storage)?;
    let mut entries = Vec::new();
    let mut winners = std::collections::BTreeMap::new();
    for row in rows {
        let inherited = row.get("inherited");
        let key: String = row.get("normalized");
        let mut entry = map_binding(row, inherited)?;
        if !inherited {
            entry.inherited_secret_id = winners
                .get(&key)
                .and_then(|g: &ResourceBinding| g.secret_id);
            entry.inherited_secret_revision =
                winners.get(&key).and_then(|g| g.secret_revision.clone());
            entry.inherited_kind = winners.get(&key).map(|g: &ResourceBinding| g.kind);
            entry.inherited_revision = winners
                .get(&key)
                .map(|g: &ResourceBinding| g.revision.clone());
            entries.push(entry.clone());
        }
        winners.insert(key, entry);
    }
    Ok(ResourceBindings {
        entries,
        effective_entries: winners.into_values().collect(),
    })
}

pub(super) async fn ensure_binding_scope_exists(
    pool: &PgPool,
    scope: ResourceBindingScope,
    resource_id: Option<Uuid>,
) -> Result<(), BindingError> {
    let mut transaction = pool.begin().await.map_err(storage)?;
    ensure_binding_scope_exists_tx(&mut transaction, scope, resource_id).await?;
    transaction.rollback().await.map_err(storage)
}

pub(super) async fn ensure_binding_scope_exists_tx(
    transaction: &mut Transaction<'_, Postgres>,
    scope: ResourceBindingScope,
    resource_id: Option<Uuid>,
) -> Result<(), BindingError> {
    let Some(resource_id) = resource_id else {
        return if scope == ResourceBindingScope::Global {
            Ok(())
        } else {
            Err(BindingError::Validation(
                "Resource-scoped bindings require a resource ID.".to_owned(),
            ))
        };
    };
    let table = match scope {
        ResourceBindingScope::Global => {
            return Err(BindingError::Validation(
                "Global bindings cannot target a resource.".to_owned(),
            ));
        }
        ResourceBindingScope::Stack => "stacks",
        ResourceBindingScope::Deployment => "deployments",
        ResourceBindingScope::SwarmService => "swarmservices",
    };
    let query = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=$1 FOR SHARE)");
    let exists = sqlx::query_scalar::<_, bool>(AssertSqlSafe(query.as_str()))
        .bind(resource_id)
        .fetch_one(&mut **transaction)
        .await
        .map_err(storage)?;
    if exists {
        Ok(())
    } else {
        Err(BindingError::NotFound)
    }
}

// Run after locking the definition. Backup attachments take FOR SHARE on the same row.
pub(super) async fn ensure_replaceable(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<(), BindingError> {
    let used: bool = sqlx::query_scalar(concat!(
        "SELECT EXISTS(SELECT FROM (",
        include_str!("backup_secret_ids.sql"),
        ") refs WHERE secretid=$1)",
    ))
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?;
    if used {
        return Err(BindingError::Validation(
            "A backup repository uses this secret. Keep its encryption password unchanged. To rotate S3 credentials, select replacement secrets in the repository editor.".into(),
        ));
    }
    Ok(())
}

pub(super) async fn get_secret_definition<'a>(
    executor: impl sqlx::Executor<'a, Database = Postgres>,
    id: Uuid,
    scope: citadel_bindings::SecretUseScope,
) -> Result<SecretDefinition, BindingError> {
    let (scope, resource) = super::access::database_parts(scope)?;
    sqlx::query(concat!(
        include_str!("secret_sources.sql"),
        "WHERE d.id=$1 AND EXISTS(SELECT FROM secretusegrants g WHERE g.secretid=d.id AND
            ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000')
              OR (g.scope=$2 AND g.resourceid=$3)))"
    ))
    .bind(id)
    .bind(scope)
    .bind(resource)
    .fetch_optional(executor)
    .await
    .map_err(storage)?
    .ok_or(BindingError::NotFound)
    .and_then(map_secret_definition)
}

pub(crate) fn exactly_one(value: u64) -> Result<(), BindingError> {
    match value {
        1 => Ok(()),
        0 => Err(BindingError::NotFound),
        _ => Err(BindingError::Storage(
            "Mutation affected an unexpected number of rows.".into(),
        )),
    }
}

pub(crate) fn database_error(error: sqlx::Error) -> BindingError {
    if let sqlx::Error::Database(db) = &error {
        if db.code().as_deref() == Some("23505") {
            return BindingError::Conflict(
                "A resource with the same unique value already exists.".into(),
            );
        }
        if db.code().as_deref() == Some("23503") {
            return BindingError::Conflict("The resource is still in use.".into());
        }
    }
    storage(error)
}

pub(crate) fn storage(error: impl std::fmt::Display) -> BindingError {
    BindingError::Storage(error.to_string())
}
