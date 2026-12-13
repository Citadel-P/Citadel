use super::*;
use citadel_primitives::{
    ResourceType,
    environment::{EnvironmentImport, validate_import},
};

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
    let resource_type = match scope {
        ResourceBindingScope::Deployment => ResourceType::Deployment,
        ResourceBindingScope::SwarmService => ResourceType::SwarmService,
        _ => return Err(BindingError::Validation("Unsupported import scope.".into())),
    };
    let scope = scope.as_database_str();
    let existing = sqlx::query_as::<_, (String, String)>(
        "SELECT lower(name),scope FROM resourcebindings WHERE lower(name)=ANY($3)
         AND ((scope=$1 AND resourceid=$2) OR scope='Global')",
    )
    .bind(scope)
    .bind(id)
    .bind(
        entries
            .iter()
            .map(|e| e.name.to_ascii_lowercase())
            .collect::<Vec<_>>(),
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(storage)?;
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
        if existing.iter().any(|(name, origin)| {
            name.eq_ignore_ascii_case(&item.name) && (origin == scope || !item.override_inherited)
        }) {
            return Err(BindingError::Conflict(format!(
                "Binding '{}' already exists. Review the import before saving.",
                item.name
            )));
        }
        let secret = if item.secret {
            let secret = Uuid::now_v7();
            let encrypted = protector
                .ok_or(BindingError::Credential)?
                .protect(item.value.as_bytes())
                .map_err(|_| BindingError::Credential)?;
            sqlx::query("INSERT INTO secretdefinitions(id,name,providertype,createdat,updatedat) VALUES($1,$2,'InternalEncrypted',now(),now())")
                .bind(secret).bind(format!("IMPORTED_{}_{secret}",&item.name[..item.name.len().min(80)])).execute(&mut **tx).await.map_err(database_error)?;
            sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue,createdat,updatedat) VALUES($1,$2,now(),now())")
                .bind(secret).bind(encrypted).execute(&mut **tx).await.map_err(storage)?;
            access::grant(
                tx,
                secret,
                citadel_bindings::SecretUseScope::Resource {
                    resource_type,
                    resource_id: id,
                },
            )
            .await?;
            Some(secret)
        } else {
            None
        };
        sqlx::query("INSERT INTO resourcebindings(id,name,kind,scope,resourceid,value,secretid,secretdeliverymode,createdat,updatedat)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,now(),now())")
            .bind(Uuid::now_v7()).bind(&item.name).bind(if item.secret {"Secret"}else{"Variable"})
            .bind(scope).bind(id).bind((!item.secret).then_some(&item.value)).bind(secret)
            .bind(item.secret.then_some("EnvironmentVariable")).execute(&mut **tx).await.map_err(database_error)?;
    }
    Ok(())
}
