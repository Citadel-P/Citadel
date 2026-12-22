use super::{
    files,
    secret_resolver::{PostgresSecretValueResolver, unavailable},
};
use citadel_bindings::{ResourceBindingScope, SecretValueError};
use citadel_primitives::{environment::BindingEvidence, file_binding::FileBinding};
use sqlx::Row;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) struct WorkloadBinding {
    pub name: String,
    pub kind: String,
    pub scope: String,
    pub value: Zeroizing<String>,
    pub secret_id: Option<Uuid>,
    pub delivery: Option<String>,
    pub target_path: Option<String>,
}

impl WorkloadBinding {
    pub fn snapshot_value(&self) -> String {
        if self.secret_id.is_some() {
            "********".into()
        } else {
            self.value.to_string()
        }
    }
}

fn storage(error: sqlx::Error) -> SecretValueError {
    SecretValueError::Storage(error.to_string())
}

impl PostgresSecretValueResolver {
    pub(crate) async fn verify_workload(
        &self,
        scope: ResourceBindingScope,
        target: Uuid,
        evidence: &BindingEvidence,
    ) -> Result<(), SecretValueError> {
        if files::still_current(&self.pool, scope.as_database_str(), target, evidence)
            .await
            .map_err(storage)?
        {
            Ok(())
        } else {
            Err(SecretValueError::Validation(
                "Bindings or credentials changed during preparation. Retry Apply.".into(),
            ))
        }
    }

    pub(crate) async fn resolve_workload(
        &self,
        scope: ResourceBindingScope,
        target: Uuid,
        names: &[String],
        links: &[FileBinding],
        apply_version: Option<i64>,
    ) -> Result<(Vec<WorkloadBinding>, BindingEvidence), SecretValueError> {
        let workload = scope.as_database_str();
        let rows = files::effective(&self.pool, workload, target, names, links, true)
            .await
            .map_err(storage)?
            .ok_or_else(|| SecretValueError::Validation(files::REVIEW.into()))?;
        if rows.iter().any(|row| !row.get::<bool, _>("allowed")) {
            return Err(unavailable());
        }
        let evidence = files::evidence(names, links, &rows);
        let ids = rows
            .iter()
            .filter_map(|row| row.get::<Option<Uuid>, _>("secretid"))
            .collect::<Vec<_>>();
        let secrets = self.resolve_many(&ids, workload, target).await?;
        if !rows.is_empty() {
            self.verify_workload(scope, target, &evidence).await?;
        }
        let mut entries = Vec::with_capacity(rows.len());
        for row in &rows {
            let name: String = row.try_get("name").map_err(storage)?;
            let kind: String = row.try_get("kind").map_err(storage)?;
            let secret_id: Option<Uuid> = row.try_get("secretid").map_err(storage)?;
            let delivery: Option<String> = row.try_get("secretdeliverymode").map_err(storage)?;
            let value = match (kind.as_str(), secret_id) {
                ("Secret", Some(id)) if delivery.as_deref() == Some("EnvironmentVariable") => {
                    let value = secrets.get(&id).ok_or_else(unavailable)?;
                    if value.contains('\0') {
                        return Err(SecretValueError::Validation(format!(
                            "Secret '{name}' contains a NUL and cannot be used in an environment variable."
                        )));
                    }
                    value.clone()
                }
                ("Variable", None) => Zeroizing::new(
                    row.try_get::<Option<String>, _>("value")
                        .map_err(storage)?
                        .ok_or_else(|| {
                            SecretValueError::Validation(format!("Variable '{name}' has no value."))
                        })?,
                ),
                _ => return Err(unavailable()),
            };
            entries.push(WorkloadBinding {
                name,
                kind,
                value,
                secret_id,
                delivery,
                scope: row.try_get("scope").map_err(storage)?,
                target_path: row.try_get("targetpath").map_err(storage)?,
            });
        }
        if let Some(version) = apply_version {
            files::stage_sources(&self.pool, workload, target, version, names, links, &rows)
                .await
                .map_err(storage)?;
        }
        Ok((entries, evidence))
    }
}
