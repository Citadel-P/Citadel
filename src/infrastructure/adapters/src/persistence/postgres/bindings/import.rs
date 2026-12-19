use super::*;
use citadel_primitives::environment::{EnvironmentImport, validate_import};

/// Called after authorization, within the transaction that writes the workload.
pub(crate) async fn save(
    tx: &mut Transaction<'_, Postgres>,
    scope: ResourceBindingScope,
    id: Uuid,
    entries: &[EnvironmentImport],
    files: &[citadel_primitives::config_file::ConfigFile],
    mappings: &[String],
    protector: Option<&dyn citadel_identity::SecretProtector>,
) -> Result<(), BindingError> {
    validate_import(entries, mappings).map_err(|s| BindingError::Validation(s.into()))?;
    match scope {
        ResourceBindingScope::Deployment | ResourceBindingScope::SwarmService => (),
        _ => return Err(BindingError::Validation("Unsupported import scope.".into())),
    };
    if entries.is_empty() {
        return Ok(());
    }
    check_inherited(
        tx,
        scope,
        id,
        entries
            .iter()
            .map(|item| (item.name.as_str(), item.inherited_revision.as_deref())),
    )
    .await?;
    let scope = scope.as_database_str();
    // Only Global links can be shadowed by a new scoped binding. A deleted
    // scoped source stays pinned to its old ID until explicitly confirmed.
    if !files.is_empty() {
        let revisions = files.iter().filter_map(|f| f.revision).collect::<Vec<_>>();
        let bindings = sqlx::query_scalar::<_,sqlx::types::Json<Vec<citadel_primitives::file_binding::FileBinding>>>(
            "SELECT bindings FROM workloadconfigfiles WHERE id=ANY($1) AND (deploymentid=$2 OR swarmserviceid=$2)")
            .bind(revisions).bind(id).fetch_all(&mut **tx).await.map_err(storage)?;
        if let Some(link) = bindings.into_iter().flat_map(|b| b.0).find(|link| {
            link.scope == "Global"
                && entries
                    .iter()
                    .any(|entry| entry.name.eq_ignore_ascii_case(&link.name))
        }) {
            return Err(BindingError::Conflict(format!(
                "A configuration file uses the global variable '{}'. Skip this key or unlink it under Config → Configuration Files before importing.",
                link.name
            )));
        }
    }
    for item in entries {
        let binding = Uuid::now_v7();
        let secret = if item.secret {
            let encrypted = protector
                .ok_or(BindingError::Credential)?
                .protect(item.value.as_bytes())
                .map_err(|_| BindingError::Credential)?;
            Some(lifecycle::create_encrypted(tx, &item.name, &encrypted, scope, id).await?)
        } else {
            None
        };
        sqlx::query("INSERT INTO resourcebindings(id,name,kind,scope,resourceid,value,secretid,secretdeliverymode,createdat,updatedat)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,now(),now())")
            .bind(binding).bind(&item.name).bind(if item.secret {"Secret"}else{"Variable"})
            .bind(scope).bind(id).bind((!item.secret).then_some(&item.value)).bind(secret)
            .bind(item.secret.then_some("EnvironmentVariable")).execute(&mut **tx).await.map_err(database_error)?;
    }
    Ok(())
}

pub(crate) async fn check_inherited<'a>(
    tx: &mut Transaction<'_, Postgres>,
    scope: ResourceBindingScope,
    id: Uuid,
    entries: impl Iterator<Item = (&'a str, Option<&'a str>)>,
) -> Result<(), BindingError> {
    let entries: Vec<_> = entries.collect();
    let names = entries.iter().map(|(name, _)| (*name).to_owned()).collect();
    let current = super::changes::lock_sources(tx, scope, Some(id), names).await?;
    for (name, expected) in entries {
        let winner = current
            .effective_entries
            .iter()
            .find(|row| row.name.eq_ignore_ascii_case(name));
        if winner.is_some_and(|row| !row.is_inherited)
            || winner.map(|row| row.revision.as_str()) != expected
        {
            return Err(BindingError::Conflict(format!(
                "The source for '{name}' changed or already exists. Review the import before saving."
            )));
        }
    }
    Ok(())
}
