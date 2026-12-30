use super::super::{credentials, identity::authorization_cache::AuthorizationCache};
use super::*;
use citadel_primitives::{ActorId, ResourceType, SpecificPermission};

fn stale() -> BindingError {
    BindingError::Conflict("Bindings changed. Review the current sources and retry.".into())
}

async fn lock_names(
    tx: &mut Transaction<'_, Postgres>,
    names: Vec<String>,
) -> Result<(), BindingError> {
    // Also lock absent keys so a global insert cannot race a local delete.
    sqlx::query("SELECT pg_advisory_xact_lock(k) FROM (SELECT DISTINCT hashtextextended(lower(n), 7812) k FROM unnest($1::text[]) n ORDER BY k) keys")
        .bind(names).execute(&mut **tx).await.map_err(storage)?;
    Ok(())
}

pub(super) async fn lock_sources(
    tx: &mut Transaction<'_, Postgres>,
    scope: ResourceBindingScope,
    target: Option<Uuid>,
    names: Vec<String>,
) -> Result<ResourceBindings, BindingError> {
    // Reference edits and credential rotation do not take the binding-name lock.
    let keys = names
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect::<Vec<_>>();
    lock_names(tx, names).await?;
    sqlx::query("SELECT d.id FROM secretdefinitions d JOIN resourcebindings b ON b.secretid=d.id
        WHERE lower(b.name)=ANY($3) AND ((b.scope=$1 AND b.resourceid IS NOT DISTINCT FROM $2) OR b.scope='Global')
        ORDER BY d.id FOR UPDATE OF d")
        .bind(scope.as_database_str()).bind(target).bind(&keys).execute(&mut **tx).await.map_err(storage)?;
    sqlx::query("SELECT c.id FROM credentials c JOIN secretdefinitions d ON d.credentialid=c.id JOIN resourcebindings b ON b.secretid=d.id
        WHERE lower(b.name)=ANY($3) AND ((b.scope=$1 AND b.resourceid IS NOT DISTINCT FROM $2) OR b.scope='Global')
        ORDER BY c.id FOR SHARE OF c")
        .bind(scope.as_database_str()).bind(target).bind(&keys).execute(&mut **tx).await.map_err(storage)?;
    snapshot(tx, scope, target).await
}

pub(super) async fn authorize_source(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
) -> Result<citadel_credentials::Method, BindingError> {
    credentials::check_grant(tx, actor, ResourceType::Binding, Uuid::nil(), 2, 0)
        .await
        .map_err(|_| BindingError::NotFound)?;
    credentials::authorize_use(tx, actor, id, citadel_primitives::PermissionLevel::Read)
        .await
        .map_err(|_| BindingError::NotFound)?;
    let method: String = sqlx::query_scalar(
        "SELECT method FROM credentials WHERE id=$1 AND usage='SecretProvider' FOR SHARE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(storage)?
    .ok_or(BindingError::NotFound)?;
    serde_json::from_value(method.into()).map_err(|_| BindingError::NotFound)
}

pub(super) fn check_method(
    reference: &citadel_bindings::ExternalReference,
    method: citadel_credentials::Method,
) -> Result<(), BindingError> {
    if reference.method() != method {
        return Err(BindingError::Validation(
            "Secret provider does not match the selected credential.".into(),
        ));
    }
    Ok(())
}

async fn insert_inline(
    tx: &mut Transaction<'_, Postgres>,
    change: &BindingChange,
    entry: &citadel_bindings::BindingEntry,
) -> Result<Uuid, BindingError> {
    let scope = change.scope.as_database_str();
    let target = change.resource_id.unwrap_or_default();
    match &entry.source {
        BindingSource::Encrypted(envelope) => {
            lifecycle::create_encrypted(tx, &entry.name, envelope, scope, target).await
        }
        BindingSource::External(input) => {
            let id = Uuid::now_v7();
            let input = input.normalized()?;
            check_method(
                &input.reference,
                authorize_source(tx, change.actor, input.reference.credential_id()).await?,
            )?;
            sqlx::query("INSERT INTO secretdefinitions(id,name,providertype,credentialid,externalpath,externalkey,externalversion,isinline) VALUES($1,$2,$7,$3,$4,$5,$6,true)")
                .bind(id).bind(&entry.name).bind(input.reference.credential_id()).bind(input.reference.path()).bind(input.reference.key()).bind(input.reference.version()).bind(input.reference.provider_type()).execute(&mut **tx).await.map_err(database_error)?;
            credentials::usage_event(
                tx,
                change.actor,
                None,
                Some(input.reference.credential_id()),
            )
            .await
            .map_err(storage)?;
            access::grant_consumer(tx, id, scope, target).await?;
            Ok(id)
        }
        _ => Err(BindingError::Validation(
            "Expected an inline secret.".into(),
        )),
    }
}

pub(super) async fn apply(
    pool: &PgPool,
    change: BindingChange,
) -> Result<citadel_bindings::BindingMutation<ResourceBindings>, BindingError> {
    let _guard = AuthorizationCache::attach(pool).read_fence().await;
    let mut tx = pool.begin().await.map_err(storage)?;
    let scope = change.scope;
    let target = change.resource_id;
    let resource = match scope {
        ResourceBindingScope::Global => ResourceType::Binding,
        ResourceBindingScope::Stack => ResourceType::Stack,
        ResourceBindingScope::Deployment => ResourceType::Deployment,
        ResourceBindingScope::SwarmService => ResourceType::SwarmService,
    };
    credentials::check_grant(
        &mut tx,
        change.actor,
        resource,
        target.unwrap_or_default(),
        2,
        if target.is_some() {
            SpecificPermission::ResourceBindings as i32
        } else {
            0
        },
    )
    .await
    .map_err(|_| BindingError::NotFound)?;
    ensure_binding_scope_exists_tx(&mut tx, scope, target).await?;
    let old_name:Option<String>=sqlx::query_scalar("SELECT name FROM resourcebindings WHERE id=$1 AND scope=$2 AND resourceid IS NOT DISTINCT FROM $3")
        .bind(change.id).bind(scope.as_database_str()).bind(target).fetch_optional(&mut *tx).await.map_err(storage)?;
    let new_name = change.entry.as_ref().map(|e| e.name.clone());
    if let Some(name) = &new_name
        && (name.len() > 128 || !citadel_primitives::environment::valid_name(name))
    {
        return Err(BindingError::Validation("Use letters, digits and underscores, starting with a letter or underscore, up to 128 characters.".into()));
    }
    let current = lock_sources(
        &mut tx,
        scope,
        target,
        old_name.iter().chain(&new_name).cloned().collect(),
    )
    .await?;
    let old = current.entries.iter().find(|row| Some(row.id) == change.id);
    if change.id != old.map(|r| r.id)
        || old_name.as_ref() != old.map(|r| &r.name)
        || old.map(|r| &r.revision) != change.expected.as_ref()
        || old.and_then(|r| r.inherited_revision.as_ref()) != change.inherited.as_ref()
    {
        return Err(stale());
    }
    if let Some(row) = old
        && row.inherited_revision.is_some()
        && !new_name
            .as_ref()
            .is_some_and(|name| name.eq_ignore_ascii_case(&row.name))
    {
        let available: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM resourcebindings b WHERE b.scope='Global'
             AND lower(b.name)=lower($1) AND (b.kind='Variable' OR EXISTS(
                SELECT FROM secretusegrants g WHERE g.secretid=b.secretid AND g.scope='Global'
                AND g.resourceid='00000000-0000-0000-0000-000000000000' FOR SHARE)))",
        )
        .bind(&row.name)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?;
        if !available {
            return Err(stale());
        }
    }
    let incoming = current.effective_entries.iter().find(|row| {
        Some(row.id) != change.id
            && new_name
                .as_ref()
                .is_some_and(|n| row.name.eq_ignore_ascii_case(n))
    });
    if incoming.is_some_and(|r| !r.is_inherited)
        || incoming.map(|r| &r.revision) != change.incoming.as_ref()
    {
        return Err(stale());
    }
    let id = change.id.unwrap_or_else(Uuid::now_v7);
    let mut secret = None;
    if let Some(entry) = &change.entry {
        let value = match &entry.source {
            BindingSource::Variable(value) => Some(value),
            BindingSource::Existing(secret_id) => {
                super::access::authorize_and_grant(
                    &mut tx,
                    *secret_id,
                    scope.as_database_str(),
                    target.unwrap_or_default(),
                    None,
                )
                .await?;
                secret = Some(*secret_id);
                None
            }
            _ => {
                secret = Some(insert_inline(&mut tx, &change, entry).await?);
                None
            }
        };
        let affected=sqlx::query("INSERT INTO resourcebindings(id,scope,resourceid,name,kind,value,secretid,secretdeliverymode)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8)
            ON CONFLICT(id) DO UPDATE SET name=$4,kind=$5,value=$6,secretid=$7,secretdeliverymode=$8,updatedat=now()
            WHERE resourcebindings.scope=$2 AND resourcebindings.resourceid IS NOT DISTINCT FROM $3")
            .bind(id).bind(scope.as_database_str()).bind(target).bind(&entry.name).bind(if secret.is_some(){"Secret"}else{"Variable"}).bind(value).bind(secret).bind(secret.map(|_|"EnvironmentVariable")).execute(&mut *tx).await.map_err(database_error)?;
        exactly_one(affected.rows_affected())?;
    } else {
        exactly_one(
            sqlx::query("DELETE FROM resourcebindings WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?
                .rows_affected(),
        )?;
    }
    let previous = old.and_then(|r| r.secret_id);
    let credential_usage_changed = previous != secret && sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM secretdefinitions d JOIN secretusegrants g ON g.secretid=d.id
         WHERE d.id IN ($1,$2) AND d.credentialid IS NOT NULL AND g.scope=$3 AND g.resourceid=$4 AND g.consumerowned
         AND NOT EXISTS(SELECT FROM resourcebindings b WHERE b.secretid=d.id AND b.id<>$5 AND b.scope=$3 AND b.resourceid IS NOT DISTINCT FROM $6))"
    ).bind(previous).bind(secret).bind(scope.as_database_str()).bind(target.unwrap_or_default()).bind(id).bind(target)
        .fetch_one(&mut *tx).await.map_err(storage)?;
    if let Some(previous) = previous.filter(|s| Some(*s) != secret) {
        super::lifecycle::release_binding(&mut tx, change.actor, previous, scope, target).await?;
    }
    let action = match (old, change.entry.as_ref()) {
        (None, _) => "Created",
        (Some(_), Some(_)) => "Updated",
        (Some(row), None) if row.inherited_revision.is_some() => "Restored",
        _ => "Deleted",
    };
    use citadel_activities::{ActivityEvent, ActivityResourceType};
    let (resource, resource_name) = match scope {
        ResourceBindingScope::Global => (
            ActivityResourceType::Binding,
            new_name.or(old_name).ok_or_else(stale)?,
        ),
        ResourceBindingScope::Stack => (
            ActivityResourceType::Stack,
            sqlx::query_scalar("SELECT name FROM stacks WHERE id=$1")
                .bind(target)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?,
        ),
        ResourceBindingScope::Deployment => (
            ActivityResourceType::Deployment,
            sqlx::query_scalar("SELECT name FROM deployments WHERE id=$1")
                .bind(target)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?,
        ),
        ResourceBindingScope::SwarmService => (
            ActivityResourceType::SwarmService,
            sqlx::query_scalar("SELECT name FROM swarmservices WHERE id=$1")
                .bind(target)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?,
        ),
    };
    let event = ActivityEvent::new_binding_event(
        target.unwrap_or(id),
        resource_name,
        resource,
        change.actor,
        action.into(),
    )
    .map_err(storage)?;
    super::super::activities::store::insert_activity(&mut tx, &event)
        .await
        .map_err(storage)?;
    let result = snapshot(&mut tx, scope, target).await?;
    tx.commit().await.map_err(storage)?;
    Ok(citadel_bindings::BindingMutation {
        value: result,
        credential_usage_changed,
    })
}
